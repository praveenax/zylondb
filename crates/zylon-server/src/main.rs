use std::{env, process};

use zylon_server::{ServerConfig, ZylonServer};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut dir: Option<String> = None;
    let mut bind = "127.0.0.1:7654".to_string();
    let mut token: Option<String> = None;
    let mut config: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--dir" if i + 1 < args.len() => {
                dir = Some(args[i + 1].clone());
                i += 2;
            }
            "--bind" if i + 1 < args.len() => {
                bind = args[i + 1].clone();
                i += 2;
            }
            "--token" if i + 1 < args.len() => {
                token = Some(args[i + 1].clone());
                i += 2;
            }
            "--config" if i + 1 < args.len() => {
                config = Some(args[i + 1].clone());
                i += 2;
            }
            "--help" | "-h" => {
                eprintln!(
                    "Usage: zylon-server --dir <DATA_DIR> [--bind 127.0.0.1:7654] [--token <SECRET>] [--config <JSON>]"
                );
                process::exit(0);
            }
            other => {
                eprintln!("Unknown argument: {other}");
                process::exit(2);
            }
        }
    }

    let Some(data_dir) = dir else {
        eprintln!("Missing required --dir <DATA_DIR>");
        process::exit(2);
    };

    let mut cfg = ServerConfig::new(data_dir, bind);
    if let Some(c) = config {
        cfg = cfg.with_engine_config(c);
    }
    if let Some(t) = token {
        cfg = cfg.with_auth_token(t);
    }

    let server = match ZylonServer::start(cfg) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("Failed to start zylon-server: {err}");
            process::exit(1);
        }
    };

    println!("zylon-server listening on {}", server.local_addr());
    loop {
        std::thread::park();
    }
}
