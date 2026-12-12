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

#[test]
fn dispatches_patch_version_cas_and_commit_tx() {
    let dir = TempDir::new("bridge-tx");
    let dir_str = dir.path().to_str().unwrap();

    let mut engine = NativeEngine::open(dir_str).unwrap();

    engine
        .dispatch(
            "insert",
            r#"{"collection":"players","doc":{"_id":"p1","gold":100,"items":["dagger"]}}"#,
        )
        .unwrap();

    let patched = engine
        .dispatch(
            "patch",
            r#"{"collection":"players","id":"p1","expectedVersion":1,"patch":{"$inc":{"gold":25},"$push":{"items":"shield"}}}"#,
        )
        .unwrap();
    assert!(patched.contains("\"gold\":125"));
    assert!(patched.contains("\"_version\":2"));

    let conflict = engine
        .dispatch(
            "patch",
            r#"{"collection":"players","id":"p1","expectedVersion":1,"patch":{"$inc":{"gold":10}}}"#,
        )
        .unwrap_err();
    assert_eq!(conflict.code, "VERSION_CONFLICT");

    let tx_res = engine
        .dispatch(
            "commitTx",
            r#"{"ops":[
                {"op":"patch","collection":"players","id":"p1","expectedVersion":2,"patch":{"$inc":{"gold":-50}}},
                {"op":"insert","collection":"inventory","doc":{"_id":"inv1","owner":"p1","item":"bow"}}
            ]}"#,
        )
        .unwrap();
    assert!(tx_res.contains("\"gold\":75"));
    assert!(tx_res.contains("\"item\":\"bow\""));
}

#[test]
fn persists_indexes_and_compression_across_reopen() {
    let dir = TempDir::new("bridge-persist");
    let dir_str = dir.path().to_str().unwrap();

    {
        let mut engine = NativeEngine::open_with_config(
            dir_str,
            r#"{"compression":true,"syncPolicy":"always"}"#,
        )
        .unwrap();

        engine
            .dispatch(
                "createIndex",
                r#"{"collection":"players","name":"idx_tag","fields":["tag"],"kind":"hash","unique":true}"#,
            )
            .unwrap();
        engine
            .dispatch(
                "insert",
                &format!(
                    r#"{{"collection":"players","doc":{{"_id":"p1","tag":"hero-1","bio":"{}"}}}}"#,
                    "long_bio_".repeat(20)
                ),
            )
            .unwrap();
        engine.close().unwrap();
    }

    let mut reopened = NativeEngine::open(dir_str).unwrap();
    // Unique index was restored from _indexes.json without calling createIndex again.
    let err = reopened
        .dispatch(
            "insert",
            r#"{"collection":"players","doc":{"_id":"p2","tag":"hero-1"}}"#,
        )
        .unwrap_err();
    assert_eq!(err.code, "UNIQUE_VIOLATION");

    let got = reopened
        .dispatch_read("get", r#"{"collection":"players","id":"p1"}"#)
        .unwrap();
    assert!(got.contains("long_bio_"));
}

#[test]
fn supports_encryption_key_hex_and_binary_blobs() {
    let dir = TempDir::new("bridge-enc-blob");
    let dir_str = dir.path().to_str().unwrap();
    let hex_key = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    let wrong_hex_key = "ffeeddccbbaa99887766554433221100ffeeddccbbaa99887766554433221100";
    let blob = vec![0xDE, 0xAD, 0xBE, 0xEF, 0x00, 0xFF];

    {
        let mut engine = NativeEngine::open_with_config(
            dir_str,
            &format!(r#"{{"encryptionKeyHex":"{hex_key}","compression":true}}"#),
        )
        .unwrap();
        engine
            .dispatch(
                "insert",
                r#"{"collection":"saves","doc":{"_id":"slot1","chapter":3}}"#,
            )
            .unwrap();
        engine.put_blob("chunks", "0_0", &blob).unwrap();
        engine.close().unwrap();
    }

    {
        let mut reopened = NativeEngine::open_with_config(
            dir_str,
            &format!(r#"{{"encryptionKeyHex":"{hex_key}"}}"#),
        )
        .unwrap();
        let doc = reopened
            .dispatch_read("get", r#"{"collection":"saves","id":"slot1"}"#)
            .unwrap();
        assert!(doc.contains("\"chapter\":3"));
        assert_eq!(reopened.get_blob("chunks", "0_0").unwrap(), Some(blob));
        assert!(reopened.delete_blob("chunks", "0_0").unwrap());
        assert_eq!(reopened.get_blob("chunks", "0_0").unwrap(), None);
        reopened.close().unwrap();
    }

    let wrong = NativeEngine::open_with_config(
        dir_str,
        &format!(r#"{{"encryptionKeyHex":"{wrong_hex_key}"}}"#),
    )
    .unwrap();
    let err = wrong
        .dispatch_read("get", r#"{"collection":"saves","id":"slot1"}"#)
        .unwrap_err();
    assert_eq!(err.code, "CORRUPT_DATA");
}
