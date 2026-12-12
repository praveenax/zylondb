use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

use zylon_core::{SegmentedConfig, SegmentedStorageEngine, SyncPolicy, WriteBatch};

static NEXT_DIR_ID: AtomicUsize = AtomicUsize::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let id = NEXT_DIR_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "zylondb-seg-{name}-{}-{id}",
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
fn rotates_segments_and_persists_across_reopen() {
    let dir = TempDir::new("rotate");
    let config = SegmentedConfig {
        max_segment_bytes: 96,
        sync_policy: SyncPolicy::Always,
        auto_compact_threshold: None,
        ..Default::default()
    };

    {
        let mut db = SegmentedStorageEngine::open(dir.path(), config.clone()).unwrap();
        for i in 0..8 {
            db.put(&format!("key:{i}"), &format!("value-number-{i}"))
                .unwrap();
        }
        assert!(db.segment_count() > 2);
        assert!(db.sealed_segment_count() >= 2);
    }

    let db = SegmentedStorageEngine::open(dir.path(), config).unwrap();
    assert_eq!(db.len(), 8);
    for i in 0..8 {
        assert_eq!(
            db.get(&format!("key:{i}")).unwrap(),
            Some(format!("value-number-{i}"))
        );
    }
}

#[test]
fn exclusive_directory_lock_rejects_second_open() {
    let dir = TempDir::new("lock");
    let db = SegmentedStorageEngine::open(dir.path(), SegmentedConfig::default()).unwrap();

    let err = match SegmentedStorageEngine::open(dir.path(), SegmentedConfig::default()) {
        Ok(_) => panic!("second open succeeded while directory was locked"),
        Err(err) => err,
    };
    assert_eq!(err.kind(), ErrorKind::WouldBlock);

    drop(db);
    let reopened = SegmentedStorageEngine::open(dir.path(), SegmentedConfig::default()).unwrap();
    assert!(reopened.is_empty());
}

#[test]
fn compacts_sealed_segments_in_background_without_clobbering_new_writes() {
    let dir = TempDir::new("bg-compact");
    let config = SegmentedConfig {
        max_segment_bytes: 80,
        sync_policy: SyncPolicy::Batch,
        auto_compact_threshold: None,
        ..Default::default()
    };

    let mut db = SegmentedStorageEngine::open(dir.path(), config.clone()).unwrap();
    for i in 0..10 {
        db.put(&format!("k:{i:02}"), "initial-value-payload").unwrap();
    }
    // Overwrite and delete several keys, plus add a TTL key that expires.
    for i in 0..5 {
        db.put(&format!("k:{i:02}"), "updated-value-payload").unwrap();
    }
    db.delete("k:08").unwrap();
    db.delete("k:09").unwrap();
    db.put_with_ttl("temp:1", "ephemeral", Duration::ZERO).unwrap();

    let segments_before = db.segment_count();
    assert!(db.sealed_segment_count() >= 3);

    assert!(db.start_background_compaction());

    // Foreground writes while background compaction is running must not be lost or overwritten.
    db.put("k:00", "foreground-latest").unwrap();
    db.put("k:10", "brand-new-key").unwrap();

    let compaction = db
        .wait_for_compaction()
        .expect("compaction handle should exist")
        .unwrap();
    assert!(compaction.bytes_after < compaction.bytes_before);
    assert!(db.segment_count() < segments_before);

    assert_eq!(db.get("k:00").unwrap(), Some("foreground-latest".to_string()));
    assert_eq!(db.get("k:01").unwrap(), Some("updated-value-payload".to_string()));
    assert_eq!(db.get("k:07").unwrap(), Some("initial-value-payload".to_string()));
    assert_eq!(db.get("k:08").unwrap(), None);
    assert_eq!(db.get("k:09").unwrap(), None);
    assert_eq!(db.get("k:10").unwrap(), Some("brand-new-key".to_string()));
    assert_eq!(db.get("temp:1").unwrap(), None);

    drop(db);

    let reopened = SegmentedStorageEngine::open(dir.path(), config).unwrap();
    assert_eq!(
        reopened.get("k:00").unwrap(),
        Some("foreground-latest".to_string())
    );
    assert_eq!(
        reopened.get("k:10").unwrap(),
        Some("brand-new-key".to_string())
    );
    assert_eq!(reopened.get("k:08").unwrap(), None);
}

#[test]
fn triggers_auto_background_compaction_and_supports_batch_and_scan() {
    let dir = TempDir::new("auto-compact");
    let config = SegmentedConfig {
        max_segment_bytes: 90,
        sync_policy: SyncPolicy::Always,
        auto_compact_threshold: Some(2),
        ..Default::default()
    };

    let mut db = SegmentedStorageEngine::open(dir.path(), config.clone()).unwrap();
    for i in 0..8 {
        db.put(&format!("user:{i}"), "payload-aaaaaaaaaaaaaaaa").unwrap();
    }
    // Wait if auto background compaction was triggered.
    if let Some(res) = db.wait_for_compaction() {
        res.unwrap();
    }

    let mut batch = WriteBatch::new();
    batch.put("user:8", "batch-user-8");
    batch.delete("user:0");
    db.apply_batch(batch).unwrap();

    let users = db.scan_prefix("user:").unwrap();
    assert_eq!(users.len(), 8);
    assert!(!db.contains_key("user:0"));
    assert_eq!(db.get("user:8").unwrap(), Some("batch-user-8".to_string()));

    let stats = db.stats().unwrap();
    assert_eq!(stats.live_keys, 8);
    assert!(stats.file_size >= stats.live_bytes);

    let sync_compact = db.compact().unwrap();
    assert!(sync_compact.records_kept <= 8);
}

#[test]
fn compresses_large_values_and_persists_across_reopen() {
    let dir = TempDir::new("compression");
    let big_payload = format!("{{\"worldChunk\":\"{}\",\"tiles\":1024}}", "grass_tile_".repeat(120));

    let compressed_config = SegmentedConfig {
        compression: true,
        sync_policy: SyncPolicy::Always,
        ..Default::default()
    };

    {
        let db = SegmentedStorageEngine::open(dir.path(), compressed_config.clone()).unwrap();
        db.put("chunk:1", &big_payload).unwrap();
        db.put("small:1", "ok").unwrap();
        let stats = db.stats().unwrap();
        assert!(stats.live_bytes < big_payload.len() as u64);
        assert_eq!(db.get("chunk:1").unwrap(), Some(big_payload.clone()));
        assert_eq!(db.get("small:1").unwrap(), Some("ok".to_string()));
    }

    let reopened = SegmentedStorageEngine::open(dir.path(), compressed_config).unwrap();
    assert_eq!(reopened.get("chunk:1").unwrap(), Some(big_payload));
    assert_eq!(reopened.get("small:1").unwrap(), Some("ok".to_string()));
}

#[test]
fn encrypts_and_authenticates_records_with_chacha20_poly1305() {
    let dir = TempDir::new("encryption");
    let key = [0x42u8; 32];
    let wrong_key = [0x99u8; 32];
    let secret_json = r#"{"saveSlot":1,"secret":"dragon_castle_key"}"#;
    let raw_blob = vec![0xFF, 0x00, 0x13, 0x37, 0xFE, 0xAB];

    let enc_config = SegmentedConfig {
        compression: true,
        encryption_key: Some(key),
        sync_policy: SyncPolicy::Always,
        ..Default::default()
    };

    {
        let db = SegmentedStorageEngine::open(dir.path(), enc_config.clone()).unwrap();
        db.put("save:1", secret_json).unwrap();
        db.put_bytes("blob:map", &raw_blob).unwrap();
    }

    // Plaintext must not appear in segment files on disk.
    for entry in fs::read_dir(dir.path()).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) == Some("zylon") {
            let bytes = fs::read(&path).unwrap();
            assert!(!bytes.windows(b"dragon_castle_key".len()).any(|w| w == b"dragon_castle_key"));
        }
    }

    // Reopening with the right key succeeds.
    {
        let reopened = SegmentedStorageEngine::open(dir.path(), enc_config).unwrap();
        assert_eq!(reopened.get("save:1").unwrap(), Some(secret_json.to_string()));
        assert_eq!(reopened.get_bytes("blob:map").unwrap(), Some(raw_blob));
    }

    // Reopening with the wrong key rejects decryption.
    let wrong_config = SegmentedConfig {
        encryption_key: Some(wrong_key),
        ..Default::default()
    };
    let wrong_db = SegmentedStorageEngine::open(dir.path(), wrong_config).unwrap();
    let err = wrong_db.get("save:1").unwrap_err();
    assert_eq!(err.kind(), ErrorKind::InvalidData);
}
