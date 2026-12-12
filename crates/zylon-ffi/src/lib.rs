//! C-ABI FFI bindings for ZylonDB.

use std::{
    collections::HashMap,
    ffi::{CStr, CString, c_char},
    sync::{
        Arc, Mutex, OnceLock, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};

use zylon_node::{BridgeError, NativeEngine};
use zylon_storage::Value;

static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);

fn engines() -> &'static Mutex<HashMap<u64, Arc<RwLock<NativeEngine>>>> {
    static ENGINES: OnceLock<Mutex<HashMap<u64, Arc<RwLock<NativeEngine>>>>> = OnceLock::new();
    ENGINES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn into_c_string(s: String) -> *mut c_char {
    CString::new(s)
        .unwrap_or_else(|_| CString::new("{\"ok\":false,\"code\":\"NATIVE_ERROR\",\"message\":\"Interior NUL byte\"}").unwrap())
        .into_raw()
}

fn error_json(err: &BridgeError) -> String {
    format!(
        "{{\"ok\":false,\"code\":{},\"message\":{}}}",
        Value::String(err.code.to_string()).to_json(),
        Value::String(err.message.clone()).to_json()
    )
}

unsafe fn read_c_str(ptr: *const c_char) -> Result<String, BridgeError> {
    if ptr.is_null() {
        return Err(BridgeError::new("INVALID_INPUT", "Null pointer argument"));
    }
    CStr::from_ptr(ptr)
        .to_str()
        .map(str::to_string)
        .map_err(|_| BridgeError::new("INVALID_INPUT", "Invalid UTF-8 string"))
}

#[no_mangle]
pub unsafe extern "C" fn zylon_open(
    path: *const c_char,
    config_json: *const c_char,
) -> *mut c_char {
    let path_str = match read_c_str(path) {
        Ok(s) => s,
        Err(err) => return into_c_string(error_json(&err)),
    };

    let engine = if !config_json.is_null() {
        match read_c_str(config_json) {
            Ok(cfg) if !cfg.trim().is_empty() => NativeEngine::open_with_config(&path_str, &cfg),
            Ok(_) => NativeEngine::open(&path_str),
            Err(err) => return into_c_string(error_json(&err)),
        }
    } else {
        NativeEngine::open(&path_str)
    };

    match engine {
        Ok(e) => {
            let id = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
            engines()
                .lock()
                .expect("engines mutex")
                .insert(id, Arc::new(RwLock::new(e)));
            into_c_string(format!("{{\"ok\":true,\"handle\":{id}}}"))
        }
        Err(err) => into_c_string(error_json(&err)),
    }
}

#[no_mangle]
pub unsafe extern "C" fn zylon_dispatch(
    handle: u64,
    op: *const c_char,
    payload_json: *const c_char,
) -> *mut c_char {
    let op_str = match read_c_str(op) {
        Ok(s) => s,
        Err(err) => return into_c_string(error_json(&err)),
    };
    let payload_str = match read_c_str(payload_json) {
        Ok(s) => s,
        Err(err) => return into_c_string(error_json(&err)),
    };

    let handle_lock = {
        let guard = engines().lock().expect("engines mutex");
        guard.get(&handle).cloned()
    };

    let outcome = match handle_lock {
        Some(engine_lock) if NativeEngine::is_read_op(&op_str) => {
            let engine = engine_lock.read().expect("engine rwlock poisoned");
            engine.dispatch_read(&op_str, &payload_str)
        }
        Some(engine_lock) => {
            let mut engine = engine_lock.write().expect("engine rwlock poisoned");
            engine.dispatch(&op_str, &payload_str)
        }
        None => Err(BridgeError::new("CLOSED", "Database handle is closed")),
    };

    let envelope = match outcome {
        Ok(data_json) => format!("{{\"ok\":true,\"data\":{data_json}}}"),
        Err(err) => error_json(&err),
    };
    into_c_string(envelope)
}

#[no_mangle]
pub unsafe extern "C" fn zylon_close(handle: u64) -> *mut c_char {
    let removed = engines().lock().expect("engines mutex").remove(&handle);
    match removed {
        Some(engine_lock) => {
            let mut engine = engine_lock.write().expect("engine rwlock poisoned");
            match engine.close() {
                Ok(()) => into_c_string("{\"ok\":true}".to_string()),
                Err(err) => into_c_string(error_json(&err)),
            }
        }
        None => into_c_string("{\"ok\":true}".to_string()),
    }
}

#[no_mangle]
pub unsafe extern "C" fn zylon_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        drop(CString::from_raw(ptr));
    }
}

#[no_mangle]
pub unsafe extern "C" fn zylon_put_blob(
    handle: u64,
    collection: *const c_char,
    id: *const c_char,
    data: *const u8,
    len: usize,
) -> i32 {
    let Ok(col_str) = read_c_str(collection) else {
        return -1;
    };
    let Ok(id_str) = read_c_str(id) else {
        return -1;
    };
    if len > 0 && data.is_null() {
        return -1;
    }
    let slice = if len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(data, len)
    };

    let handle_lock = {
        let guard = engines().lock().expect("engines mutex");
        guard.get(&handle).cloned()
    };
    let Some(engine_lock) = handle_lock else {
        return -1;
    };
    let mut engine = engine_lock.write().expect("engine rwlock poisoned");
    match engine.put_blob(&col_str, &id_str, slice) {
        Ok(()) => 0,
        Err(_) => -1,
    }
}

#[no_mangle]
pub unsafe extern "C" fn zylon_get_blob(
    handle: u64,
    collection: *const c_char,
    id: *const c_char,
    out_data: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    if out_data.is_null() || out_len.is_null() {
        return -1;
    }
    *out_data = std::ptr::null_mut();
    *out_len = 0;

    let Ok(col_str) = read_c_str(collection) else {
        return -1;
    };
    let Ok(id_str) = read_c_str(id) else {
        return -1;
    };

    let handle_lock = {
        let guard = engines().lock().expect("engines mutex");
        guard.get(&handle).cloned()
    };
    let Some(engine_lock) = handle_lock else {
        return -1;
    };
    let engine = engine_lock.read().expect("engine rwlock poisoned");
    match engine.get_blob(&col_str, &id_str) {
        Ok(Some(bytes)) => {
            let len = bytes.len();
            let mut boxed = bytes.into_boxed_slice();
            let ptr = boxed.as_mut_ptr();
            std::mem::forget(boxed);
            *out_data = ptr;
            *out_len = len;
            1
        }
        Ok(None) => 0,
        Err(_) => -1,
    }
}

#[no_mangle]
pub unsafe extern "C" fn zylon_delete_blob(
    handle: u64,
    collection: *const c_char,
    id: *const c_char,
) -> i32 {
    let Ok(col_str) = read_c_str(collection) else {
        return -1;
    };
    let Ok(id_str) = read_c_str(id) else {
        return -1;
    };

    let handle_lock = {
        let guard = engines().lock().expect("engines mutex");
        guard.get(&handle).cloned()
    };
    let Some(engine_lock) = handle_lock else {
        return -1;
    };
    let mut engine = engine_lock.write().expect("engine rwlock poisoned");
    match engine.delete_blob(&col_str, &id_str) {
        Ok(true) => 1,
        Ok(false) => 0,
        Err(_) => -1,
    }
}

#[no_mangle]
pub unsafe extern "C" fn zylon_free_bytes(ptr: *mut u8, len: usize) {
    if !ptr.is_null() {
        let slice = std::ptr::slice_from_raw_parts_mut(ptr, len);
        drop(Box::from_raw(slice));
    }
}
