use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};

use zylon_server::{ServerConfig, ZylonClient, ZylonServer};

static NEXT_DIR_ID: AtomicUsize = AtomicUsize::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let id = NEXT_DIR_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "zylondb-server-{name}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn serves_concurrent_clients_with_auth_and_persistence() {
    let dir = TempDir::new("multi-client");
    let token = "super-secret-game-token";

    let addr = {
        let server = ZylonServer::start(
            ServerConfig::new(dir.path(), "127.0.0.1:0")
                .with_auth_token(token)
                .with_engine_config(r#"{"compression":true,"syncPolicy":"batch"}"#),
        )
        .unwrap();
        let addr = server.local_addr();

        // Missing or wrong token is rejected.
        let mut unauth = ZylonClient::connect(addr).unwrap();
        let err = unauth.call("ping", "{}").unwrap_err();
        assert_eq!(err.code, "UNAUTHORIZED");

        let mut admin = ZylonClient::connect(addr).unwrap().with_token(token);
        assert_eq!(admin.call("ping", "{}").unwrap(), "\"pong\"");
        admin
            .call(
                "createIndex",
                r#"{"collection":"players","name":"idx_score","fields":["score"],"kind":"btree"}"#,
            )
            .unwrap();

        // Multiple game server workers connect concurrently.
        thread::scope(|s| {
            for worker in 0..4 {
                s.spawn(move || {
                    let mut client = ZylonClient::connect(addr).unwrap().with_token(token);
                    for i in 0..5 {
                        let id = format!("p-{worker}-{i}");
                        let score = (worker * 10 + i) as i64;
                        client
                            .call(
                                "insert",
                                &format!(
                                    r#"{{"collection":"players","doc":{{"_id":"{id}","score":{score}}}}}"#
                                ),
                            )
                            .unwrap();
                    }
                    let count = client
                        .call("count", r#"{"collection":"players"}"#)
                        .unwrap();
                    assert!(count.parse::<usize>().unwrap() >= 5);
                });
            }
        });

        let total = admin.call("count", r#"{"collection":"players"}"#).unwrap();
        assert_eq!(total, "20");

        server.shutdown().unwrap();
        addr
    };

    // Port is closed after shutdown, and data + indexes persist on restart.
    assert!(ZylonClient::connect(addr).is_err());

    let restarted = ZylonServer::start(
        ServerConfig::new(dir.path(), "127.0.0.1:0").with_auth_token(token),
    )
    .unwrap();
    let mut client = ZylonClient::connect(restarted.local_addr())
        .unwrap()
        .with_token(token);
    let top = client
        .call(
            "query",
            r#"{"collection":"players","spec":{"filter":{"type":"field","field":"score","op":"gte","value":30},"sorts":[{"field":"score","order":"desc"}],"limit":5}}"#,
        )
        .unwrap();
    assert!(top.contains("p-3-4"));
    restarted.shutdown().unwrap();
}
