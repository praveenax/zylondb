use std::{
    io::{self, BufRead, BufReader, ErrorKind, Write},
    net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    path::PathBuf,
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use zylon_node::{BridgeError, NativeEngine};
use zylon_storage::Value;

/// Configuration for [`ZylonServer`].
#[derive(Clone)]
pub struct ServerConfig {
    pub data_dir: PathBuf,
    pub bind_addr: String,
    pub engine_config_json: Option<String>,
    pub auth_token: Option<String>,
}

impl std::fmt::Debug for ServerConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerConfig")
            .field("data_dir", &self.data_dir)
            .field("bind_addr", &self.bind_addr)
            .field("engine_config_json", &self.engine_config_json)
            .field("auth_token", &self.auth_token.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

impl ServerConfig {
    pub fn new(data_dir: impl Into<PathBuf>, bind_addr: impl Into<String>) -> Self {
        Self {
            data_dir: data_dir.into(),
            bind_addr: bind_addr.into(),
            engine_config_json: None,
            auth_token: None,
        }
    }

    pub fn with_engine_config(mut self, config_json: impl Into<String>) -> Self {
        self.engine_config_json = Some(config_json.into());
        self
    }

    pub fn with_auth_token(mut self, token: impl Into<String>) -> Self {
        self.auth_token = Some(token.into());
        self
    }
}

/// Multi-client TCP/NDJSON server daemon wrapping a single [`NativeEngine`].
///
/// Read operations (`get`, `query`, `count`, `ttl`, `stats`, `collections`) run
/// concurrently under a shared `RwLock` read guard, while writes take an
/// exclusive write guard.
pub struct ZylonServer {
    local_addr: SocketAddr,
    engine: Arc<RwLock<NativeEngine>>,
    running: Arc<AtomicBool>,
    accept_thread: Option<JoinHandle<()>>,
}

impl ZylonServer {
    pub fn start(config: ServerConfig) -> io::Result<Self> {
        let dir_str = config.data_dir.to_str().ok_or_else(|| {
            io::Error::new(ErrorKind::InvalidInput, "Database path must be valid UTF-8")
        })?;
        let engine = match &config.engine_config_json {
            Some(cfg) if !cfg.trim().is_empty() => NativeEngine::open_with_config(dir_str, cfg),
            _ => NativeEngine::open(dir_str),
        }
        .map_err(|e| io::Error::new(ErrorKind::Other, e.message))?;

        let listener = TcpListener::bind(&config.bind_addr)?;
        listener.set_nonblocking(true)?;
        let local_addr = listener.local_addr()?;

        let engine = Arc::new(RwLock::new(engine));
        let running = Arc::new(AtomicBool::new(true));
        let auth_token = config.auth_token.map(Arc::new);

        let accept_engine = Arc::clone(&engine);
        let accept_running = Arc::clone(&running);
        let accept_thread = thread::spawn(move || {
            while accept_running.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _peer)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_nodelay(true);
                        let conn_engine = Arc::clone(&accept_engine);
                        let conn_running = Arc::clone(&accept_running);
                        let conn_token = auth_token.clone();
                        thread::spawn(move || {
                            handle_connection(stream, conn_engine, conn_running, conn_token);
                        });
                    }
                    Err(err) if err.kind() == ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        Ok(Self {
            local_addr,
            engine,
            running,
            accept_thread: Some(accept_thread),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn shutdown(mut self) -> io::Result<()> {
        self.stop_inner()
    }

    fn stop_inner(&mut self) -> io::Result<()> {
        self.running.store(false, Ordering::Release);
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
        let mut guard = self.engine.write().expect("engine rwlock poisoned");
        guard
            .close()
            .map_err(|e| io::Error::new(ErrorKind::Other, e.message))
    }
}

impl Drop for ZylonServer {
    fn drop(&mut self) {
        let _ = self.stop_inner();
    }
}

fn handle_connection(
    stream: TcpStream,
    engine: Arc<RwLock<NativeEngine>>,
    running: Arc<AtomicBool>,
    auth_token: Option<Arc<String>>,
) {
    let Ok(writer_stream) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    let mut writer = writer_stream;
    let mut line = String::new();

    while running.load(Ordering::Acquire) {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let response = process_request(trimmed, &engine, auth_token.as_deref());
                if writer.write_all(response.as_bytes()).is_err()
                    || writer.write_all(b"\n").is_err()
                    || writer.flush().is_err()
                {
                    break;
                }
            }
            Err(_) => break,
        }
    }
}

fn process_request(
    line: &str,
    engine: &RwLock<NativeEngine>,
    expected_token: Option<&String>,
) -> String {
    let req = match Value::from_json(line) {
        Ok(v) => v,
        Err(err) => return error_json(&BridgeError::new("INVALID_INPUT", err.to_string())),
    };
    let Some(obj) = req.as_object() else {
        return error_json(&BridgeError::new(
            "INVALID_INPUT",
            "Request must be a JSON object",
        ));
    };

    if let Some(expected) = expected_token {
        let provided = obj.get("token").and_then(Value::as_str).unwrap_or("");
        if !constant_time_eq(provided.as_bytes(), expected.as_bytes()) {
            return error_json(&BridgeError::new(
                "UNAUTHORIZED",
                "Invalid or missing auth token",
            ));
        }
    }

    let Some(op) = obj.get("op").and_then(Value::as_str) else {
        return error_json(&BridgeError::new("INVALID_INPUT", "Missing string field 'op'"));
    };

    if op == "ping" {
        return "{\"ok\":true,\"data\":\"pong\"}".to_string();
    }

    let payload_json = obj
        .get("payload")
        .map(Value::to_json)
        .unwrap_or_else(|| "{}".to_string());

    let outcome = if NativeEngine::is_read_op(op) {
        let guard = engine.read().expect("engine rwlock poisoned");
        guard.dispatch_read(op, &payload_json)
    } else {
        let mut guard = engine.write().expect("engine rwlock poisoned");
        guard.dispatch(op, &payload_json)
    };

    match outcome {
        Ok(data_json) => format!("{{\"ok\":true,\"data\":{data_json}}}"),
        Err(err) => error_json(&err),
    }
}

fn error_json(err: &BridgeError) -> String {
    format!(
        "{{\"ok\":false,\"code\":{},\"message\":{}}}",
        Value::String(err.code.to_string()).to_json(),
        Value::String(err.message.clone()).to_json()
    )
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Persistent TCP/NDJSON client for [`ZylonServer`].
pub struct ZylonClient {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
    token: Option<String>,
}

impl ZylonClient {
    pub fn connect(addr: impl ToSocketAddrs) -> io::Result<Self> {
        let stream = TcpStream::connect(addr)?;
        let _ = stream.set_nodelay(true);
        let writer = stream.try_clone()?;
        Ok(Self {
            reader: BufReader::new(stream),
            writer,
            token: None,
        })
    }

    pub fn with_token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    pub fn call(&mut self, op: &str, payload_json: &str) -> Result<String, BridgeError> {
        let token_part = match &self.token {
            Some(tok) => format!(",\"token\":{}", Value::String(tok.clone()).to_json()),
            None => String::new(),
        };
        let req_line = format!(
            "{{\"op\":{},\"payload\":{}{}}}\n",
            Value::String(op.to_string()).to_json(),
            payload_json,
            token_part
        );

        self.writer
            .write_all(req_line.as_bytes())
            .and_then(|_| self.writer.flush())
            .map_err(|e| BridgeError::new("IO_ERROR", e.to_string()))?;

        let mut resp_line = String::new();
        let n = self
            .reader
            .read_line(&mut resp_line)
            .map_err(|e| BridgeError::new("IO_ERROR", e.to_string()))?;
        if n == 0 {
            return Err(BridgeError::new("CLOSED", "Server closed connection"));
        }

        let val = Value::from_json(resp_line.trim())
            .map_err(|e| BridgeError::new("INVALID_DATA", e.to_string()))?;
        let obj = val
            .as_object()
            .ok_or_else(|| BridgeError::new("INVALID_DATA", "Expected JSON object response"))?;

        if obj.get("ok").and_then(Value::as_bool) == Some(true) {
            Ok(obj
                .get("data")
                .map(Value::to_json)
                .unwrap_or_else(|| "null".to_string()))
        } else {
            let code = obj
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or("SERVER_ERROR");
            let msg = obj
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Unknown server error")
                .to_string();
            let static_code: &'static str = match code {
                "LOCKED" => "LOCKED",
                "NOT_FOUND" => "NOT_FOUND",
                "ALREADY_EXISTS" => "ALREADY_EXISTS",
                "INVALID_INPUT" => "INVALID_INPUT",
                "CORRUPT_DATA" => "CORRUPT_DATA",
                "UNIQUE_VIOLATION" => "UNIQUE_VIOLATION",
                "VERSION_CONFLICT" => "VERSION_CONFLICT",
                "UNAUTHORIZED" => "UNAUTHORIZED",
                "CLOSED" => "CLOSED",
                _ => "SERVER_ERROR",
            };
            Err(BridgeError::new(static_code, msg))
        }
    }
}
