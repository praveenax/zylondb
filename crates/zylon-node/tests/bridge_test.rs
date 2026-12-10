use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

use zylon_node::NativeEngine;

static NEXT_DIR_ID: AtomicUsize = AtomicUsize::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let id = NEXT_DIR_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "zylondb-node-{name}-{}-{id}",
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
fn dispatches_crud_index_query_and_maps_errors() {
    let dir = TempDir::new("bridge");
    let dir_str = dir.path().to_str().unwrap();

    let mut engine = NativeEngine::open(dir_str).unwrap();

    // Concurrent open maps to LOCKED.
    let lock_err = match NativeEngine::open(dir_str) {
        Ok(_) => panic!("second open succeeded while locked"),
        Err(e) => e,
    };
    assert_eq!(lock_err.code, "LOCKED");

    engine
        .dispatch(
            "createIndex",
            r#"{"collection":"users","name":"idx_email","fields":["email"],"kind":"hash","unique":true}"#,
        )
        .unwrap();

    let inserted = engine
        .dispatch(
            "insert",
            r#"{"collection":"users","doc":{"_id":"u1","name":"Alice","age":28,"email":"a@test.com"}}"#,
        )
        .unwrap();
    assert!(inserted.contains("Alice"));

    // Duplicate unique email maps to UNIQUE_VIOLATION.
    let uniq_err = engine
        .dispatch(
            "insert",
            r#"{"collection":"users","doc":{"_id":"u2","name":"Bob","age":30,"email":"a@test.com"}}"#,
        )
        .unwrap_err();
    assert_eq!(uniq_err.code, "UNIQUE_VIOLATION");

    let queried = engine
        .dispatch(
            "query",
            r#"{"collection":"users","spec":{"filter":{"type":"field","field":"age","op":"gte","value":18},"sorts":[{"field":"age","order":"desc"}],"limit":10}}"#,
        )
        .unwrap();
    assert!(queried.contains("Alice"));

    engine.close().unwrap();
    let closed_err = engine.dispatch("count", r#"{"collection":"users"}"#).unwrap_err();
    assert_eq!(closed_err.code, "CLOSED");
}
