use std::{
    fs::{self, OpenOptions},
    io::{ErrorKind, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use zylon_core::{StorageEngine, SyncPolicy, WriteBatch};

#[test]
fn persists_updates_and_deletes() {
    let path = TempLog::new("persist");

    {
        let mut db = StorageEngine::open(path.path()).unwrap();

        db.put("user:1", "Alice").unwrap();
        db.put("user:2", "Bob").unwrap();

        assert_eq!(db.get("user:1").unwrap(), Some("Alice".to_string()));

        db.put("user:1", "Alicia").unwrap();
        db.delete("user:2").unwrap();
    }

    let mut db = StorageEngine::open(path.path()).unwrap();

    assert_eq!(db.get("user:1").unwrap(), Some("Alicia".to_string()));
    assert_eq!(db.get("user:2").unwrap(), None);
}

#[test]
fn writes_and_validates_versioned_file_header() {
    let path = TempLog::new("versioned-header");
    {
        let mut db = StorageEngine::open(path.path()).unwrap();
        db.put("user:1", "Alice").unwrap();
    }

    let bytes = fs::read(path.path()).unwrap();
    assert_eq!(&bytes[..8], b"ZYLONDB\0");
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 1);

    let mut db = StorageEngine::open(path.path()).unwrap();
    assert_eq!(db.get("user:1").unwrap(), Some("Alice".to_string()));
}

#[test]
fn rejects_unknown_file_version_without_modifying_file() {
    let path = TempLog::new("unknown-version");
    let mut bytes = b"ZYLONDB\0".to_vec();
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(b"untouched");
    fs::write(path.path(), &bytes).unwrap();

    let error = match StorageEngine::open(path.path()) {
        Ok(_) => panic!("open accepted an unknown file version"),
        Err(error) => error,
    };
    assert_eq!(error.kind(), ErrorKind::InvalidData);
    assert_eq!(fs::read(path.path()).unwrap(), bytes);
}

#[test]
fn truncates_a_partial_header_and_accepts_new_writes() {
    let path = TempLog::new("partial-header");

    {
        let mut db = StorageEngine::open(path.path()).unwrap();
        db.put("user:1", "Alice").unwrap();
    }

    let committed = file_len(path.path());
    append_bytes(path.path(), &[0x01, 0x02, 0x03]);

    {
        let mut db = StorageEngine::open(path.path()).unwrap();
        assert_eq!(file_len(path.path()), committed);
        assert_eq!(db.get("user:1").unwrap(), Some("Alice".to_string()));
        db.put("user:2", "Bob").unwrap();
    }

    let mut db = StorageEngine::open(path.path()).unwrap();
    assert_eq!(db.get("user:1").unwrap(), Some("Alice".to_string()));
    assert_eq!(db.get("user:2").unwrap(), Some("Bob".to_string()));
}

#[test]
fn truncates_a_partial_record_body() {
    let path = TempLog::new("partial-body");

    {
        let mut db = StorageEngine::open(path.path()).unwrap();
        db.put("user:1", "Alice").unwrap();
        db.delete("user:1").unwrap();
    }

    let committed = file_len(path.path());
    let mut torn = Vec::new();
    torn.extend_from_slice(&64u32.to_le_bytes());
    torn.extend_from_slice(&0u32.to_le_bytes());
    torn.extend_from_slice(&[0u8; 4]);
    append_bytes(path.path(), &torn);

    let mut db = StorageEngine::open(path.path()).unwrap();
    assert_eq!(file_len(path.path()), committed);
    assert_eq!(db.get("user:1").unwrap(), None);
}

#[test]
fn drops_a_final_record_whose_checksum_does_not_match() {
    let path = TempLog::new("bad-tail-checksum");

    {
        let mut db = StorageEngine::open(path.path()).unwrap();
        db.put("user:1", "Alice").unwrap();
        db.put("user:2", "Bob").unwrap();
    }

    let first_end = record_end(path.path(), first_record_offset());
    flip_byte(path.path(), file_len(path.path()) - 1);

    let mut db = StorageEngine::open(path.path()).unwrap();
    assert_eq!(file_len(path.path()), first_end);
    assert_eq!(db.get("user:1").unwrap(), Some("Alice".to_string()));
    assert_eq!(db.get("user:2").unwrap(), None);
}

#[test]
fn rejects_checksum_damage_when_later_records_follow() {
    let path = TempLog::new("bad-middle-checksum");

    {
        let mut db = StorageEngine::open(path.path()).unwrap();
        db.put("user:1", "Alice").unwrap();
        db.put("user:2", "Bob").unwrap();
    }

    let original_len = file_len(path.path());
    let first_end = record_end(path.path(), first_record_offset());
    flip_byte(path.path(), first_end - 1);

    let error = match StorageEngine::open(path.path()) {
        Ok(_) => panic!("open recovered a checksum mismatch that is not at the tail"),
        Err(error) => error,
    };
    assert_eq!(error.kind(), ErrorKind::InvalidData);
    assert_eq!(file_len(path.path()), original_len);
}

#[test]
fn rejects_an_illegal_record_length_that_is_not_a_torn_tail() {
    let path = TempLog::new("illegal-length");

    {
        let mut db = StorageEngine::open(path.path()).unwrap();
        db.put("user:1", "Alice").unwrap();
    }

    let original_len = file_len(path.path());
    let mut embedded = Vec::new();
    embedded.extend_from_slice(&1u32.to_le_bytes());
    embedded.extend_from_slice(&0u32.to_le_bytes());
    embedded.extend_from_slice(&[0u8; 8]);
    append_bytes(path.path(), &embedded);

    let error = match StorageEngine::open(path.path()) {
        Ok(_) => panic!("open truncated an illegal record that is not a torn tail"),
        Err(error) => error,
    };
    assert_eq!(error.kind(), ErrorKind::InvalidData);
    assert_eq!(file_len(path.path()), original_len + embedded.len() as u64);
}

#[test]
fn exclusive_lock_rejects_a_second_open_until_drop() {
    let path = TempLog::new("lock");
    let mut db = StorageEngine::open(path.path()).unwrap();
    db.put("user:1", "Alice").unwrap();

    let error = match StorageEngine::open(path.path()) {
        Ok(_) => panic!("second open succeeded while the database was locked"),
        Err(error) => error,
    };
    assert_eq!(error.kind(), ErrorKind::WouldBlock);

    drop(db);

    let mut reopened = StorageEngine::open(path.path()).unwrap();
    assert_eq!(reopened.get("user:1").unwrap(), Some("Alice".to_string()));
}

#[test]
fn tracks_key_existence_count_and_sorted_keys() {
    let path = TempLog::new("key-metadata");
    let mut db = StorageEngine::open(path.path()).unwrap();

    assert!(db.is_empty());
    assert_eq!(db.len(), 0);
    assert!(!db.contains_key("user:1"));

    db.put("user:2", "Bob").unwrap();
    db.put("user:1", "Alice").unwrap();
    db.put("post:1", "Hello").unwrap();

    assert!(!db.is_empty());
    assert_eq!(db.len(), 3);
    assert!(db.contains_key("user:1"));
    assert_eq!(
        db.keys(),
        vec![
            "post:1".to_string(),
            "user:1".to_string(),
            "user:2".to_string()
        ]
    );

    db.delete("user:1").unwrap();
    assert!(!db.contains_key("user:1"));
    assert_eq!(db.len(), 2);
}

#[test]
fn scans_keys_by_prefix_in_sorted_order() {
    let path = TempLog::new("prefix-scan");
    let mut db = StorageEngine::open(path.path()).unwrap();

    db.put("user:2", "Bob").unwrap();
    db.put("post:1", "Hello").unwrap();
    db.put("user:1", "Alice").unwrap();
    db.put("user:3", "Charlie").unwrap();

    let users = db.scan_prefix("user:").unwrap();
    assert_eq!(
        users,
        vec![
            ("user:1".to_string(), "Alice".to_string()),
            ("user:2".to_string(), "Bob".to_string()),
            ("user:3".to_string(), "Charlie".to_string()),
        ]
    );

    assert_eq!(db.scan_prefix("order:").unwrap(), vec![]);
}

#[test]
fn applies_write_batch_atomically_and_rejects_invalid_batch() {
    let path = TempLog::new("write-batch");
    {
        let mut db = StorageEngine::open(path.path()).unwrap();
        db.put("user:1", "Alice").unwrap();

        let empty_batch = WriteBatch::new();
        assert!(empty_batch.is_empty());
        db.apply_batch(empty_batch).unwrap();

        let mut batch = WriteBatch::new();
        batch.put("user:2", "Bob");
        batch.put("user:3", "Charlie");
        batch.delete("user:1");
        assert_eq!(batch.len(), 3);
        db.apply_batch(batch).unwrap();

        assert_eq!(db.get("user:1").unwrap(), None);
        assert_eq!(db.get("user:2").unwrap(), Some("Bob".to_string()));
        assert_eq!(db.get("user:3").unwrap(), Some("Charlie".to_string()));

        // Invalid empty key should fail before writing any record in the batch.
        let size_before = file_len(path.path());
        let mut bad_batch = WriteBatch::new();
        bad_batch.put("user:4", "Dave");
        bad_batch.put("", "Invalid");
        let err = db.apply_batch(bad_batch).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidInput);
        assert_eq!(file_len(path.path()), size_before);
        assert_eq!(db.get("user:4").unwrap(), None);
    }

    let mut reopened = StorageEngine::open(path.path()).unwrap();
    assert_eq!(reopened.get("user:1").unwrap(), None);
    assert_eq!(reopened.get("user:2").unwrap(), Some("Bob".to_string()));
    assert_eq!(reopened.get("user:3").unwrap(), Some("Charlie".to_string()));
}

#[test]
fn reports_stats_and_compacts_dead_records() {
    let path = TempLog::new("compact");
    let mut db = StorageEngine::open(path.path()).unwrap();

    db.put("user:1", "Alice").unwrap();
    db.put("user:2", "Bob").unwrap();
    db.put("user:1", "Alicia").unwrap();
    db.delete("user:2").unwrap();

    let stats_before = db.stats().unwrap();
    assert_eq!(stats_before.live_keys, 1);
    assert!(stats_before.reclaimable_bytes > 0);
    assert_eq!(
        stats_before.file_size,
        stats_before.live_bytes + stats_before.reclaimable_bytes
    );

    let compaction = db.compact().unwrap();
    assert_eq!(compaction.records_kept, 1);
    assert_eq!(compaction.bytes_before, stats_before.file_size);
    assert!(compaction.bytes_after < compaction.bytes_before);

    let stats_after = db.stats().unwrap();
    assert_eq!(stats_after.live_keys, 1);
    assert_eq!(stats_after.reclaimable_bytes, 0);
    assert_eq!(stats_after.file_size, stats_after.live_bytes);

    // Exclusive lock must still be held after compaction.
    let lock_err = match StorageEngine::open(path.path()) {
        Ok(_) => panic!("second open succeeded while compacted database was locked"),
        Err(error) => error,
    };
    assert_eq!(lock_err.kind(), ErrorKind::WouldBlock);

    assert_eq!(db.get("user:1").unwrap(), Some("Alicia".to_string()));
    assert_eq!(db.get("user:2").unwrap(), None);

    // Verify new writes after compaction and persistence across reopen.
    db.put("user:3", "Charlie").unwrap();
    drop(db);

    let mut reopened = StorageEngine::open(path.path()).unwrap();
    assert_eq!(reopened.get("user:1").unwrap(), Some("Alicia".to_string()));
    assert_eq!(reopened.get("user:3").unwrap(), Some("Charlie".to_string()));

    // Compacting an empty database leaves only the 12-byte header.
    reopened.delete("user:1").unwrap();
    reopened.delete("user:3").unwrap();
    let empty_compaction = reopened.compact().unwrap();
    assert_eq!(empty_compaction.records_kept, 0);
    assert_eq!(empty_compaction.bytes_after, 12);
}

#[test]
fn supports_configurable_sync_policies_and_explicit_sync() {
    let path = TempLog::new("sync-policy");

    {
        let mut db =
            StorageEngine::open_with_sync_policy(path.path(), SyncPolicy::Never).unwrap();
        assert_eq!(db.sync_policy(), SyncPolicy::Never);

        db.put("k1", "v1").unwrap();
        db.sync().unwrap();

        db.set_sync_policy(SyncPolicy::Batch);
        assert_eq!(db.sync_policy(), SyncPolicy::Batch);
        db.put("k2", "v2").unwrap();

        let mut batch = WriteBatch::new();
        batch.put("k3", "v3");
        batch.delete("k1");
        db.apply_batch(batch).unwrap();

        db.set_sync_policy(SyncPolicy::Periodic(std::time::Duration::from_millis(5)));
        std::thread::sleep(std::time::Duration::from_millis(10));
        db.put("k4", "v4").unwrap();
        db.sync().unwrap();
    }

    let mut reopened = StorageEngine::open(path.path()).unwrap();
    assert_eq!(reopened.sync_policy(), SyncPolicy::Always);
    assert_eq!(reopened.get("k1").unwrap(), None);
    assert_eq!(reopened.get("k2").unwrap(), Some("v2".to_string()));
    assert_eq!(reopened.get("k3").unwrap(), Some("v3".to_string()));
    assert_eq!(reopened.get("k4").unwrap(), Some("v4".to_string()));
}

#[test]
fn expires_ttl_records_automatically_and_compacts_them() {
    let path = TempLog::new("ttl-expiration");

    {
        let mut db = StorageEngine::open(path.path()).unwrap();
        db.put("perm", "forever").unwrap();
        db.put_with_ttl(
            "short",
            "ephemeral",
            std::time::Duration::from_millis(40),
        )
        .unwrap();
        db.put_with_ttl("long", "still-here", std::time::Duration::from_secs(60))
            .unwrap();

        let mut batch = WriteBatch::new();
        batch.put_with_ttl(
            "batch-short",
            "temp",
            std::time::Duration::from_millis(40),
        );
        db.apply_batch(batch).unwrap();

        assert_eq!(db.get("short").unwrap(), Some("ephemeral".to_string()));
        assert!(db.ttl("short").is_some());
        assert!(db.ttl("perm").is_none());
        assert_eq!(db.len(), 4);

        std::thread::sleep(std::time::Duration::from_millis(70));

        assert!(!db.contains_key("short"));
        assert!(!db.contains_key("batch-short"));
        assert!(db.ttl("short").is_none());
        assert_eq!(db.len(), 2);
        assert_eq!(
            db.keys(),
            vec!["long".to_string(), "perm".to_string()]
        );
        assert_eq!(
            db.scan_prefix("batch-").unwrap(),
            Vec::<(String, String)>::new()
        );
        assert_eq!(db.get("short").unwrap(), None);
        assert_eq!(db.purge_expired(), 0);

        // Put another short-lived record and purge it explicitly.
        db.put_with_ttl("instant", "gone", std::time::Duration::ZERO)
            .unwrap();
        assert_eq!(db.purge_expired(), 1);

        let compaction = db.compact().unwrap();
        assert_eq!(compaction.records_kept, 2);
    }

    let mut reopened = StorageEngine::open(path.path()).unwrap();
    assert_eq!(reopened.get("perm").unwrap(), Some("forever".to_string()));
    assert_eq!(reopened.get("long").unwrap(), Some("still-here".to_string()));
    assert!(reopened.ttl("long").is_some());
    assert_eq!(reopened.get("short").unwrap(), None);
    assert_eq!(reopened.get("batch-short").unwrap(), None);
}

#[test]
fn captures_isolated_snapshots_and_exports_point_in_time_backups() {
    let path = TempLog::new("snapshot-source");
    let backup_path = TempLog::new("snapshot-backup");
    let direct_backup_path = TempLog::new("direct-backup");

    let mut db = StorageEngine::open(path.path()).unwrap();
    db.put("user:1", "Alice").unwrap();
    db.put("user:2", "Bob").unwrap();
    db.put_with_ttl("session:1", "active", std::time::Duration::from_secs(60))
        .unwrap();
    db.put_with_ttl("expired:1", "gone", std::time::Duration::ZERO)
        .unwrap();

    let snapshot = db.snapshot().unwrap();
    assert!(!snapshot.is_empty());
    assert_eq!(snapshot.len(), 3);
    assert!(snapshot.contains_key("user:1"));
    assert!(!snapshot.contains_key("expired:1"));
    assert_eq!(snapshot.get("user:1"), Some("Alice"));
    assert_eq!(
        snapshot.keys(),
        vec!["session:1", "user:1", "user:2"]
    );
    assert_eq!(
        snapshot.scan_prefix("user:"),
        vec![("user:1", "Alice"), ("user:2", "Bob")]
    );

    // Mutate the live database after capturing the snapshot.
    db.put("user:1", "Alicia").unwrap();
    db.delete("user:2").unwrap();
    db.put("user:3", "Charlie").unwrap();

    // Snapshot remains isolated at the point in time it was taken.
    assert_eq!(snapshot.get("user:1"), Some("Alice"));
    assert_eq!(snapshot.get("user:2"), Some("Bob"));
    assert_eq!(snapshot.get("user:3"), None);

    // Export the earlier snapshot and open it as an independent database.
    let snap_stats = snapshot.export_to(backup_path.path()).unwrap();
    assert_eq!(snap_stats.records_exported, 3);
    assert!(snap_stats.bytes_written > 12);

    let mut restored = StorageEngine::open(backup_path.path()).unwrap();
    assert_eq!(restored.get("user:1").unwrap(), Some("Alice".to_string()));
    assert_eq!(restored.get("user:2").unwrap(), Some("Bob".to_string()));
    assert_eq!(restored.get("user:3").unwrap(), None);
    assert_eq!(
        restored.get("session:1").unwrap(),
        Some("active".to_string())
    );
    assert!(restored.ttl("session:1").is_some());

    // Exporting directly to the active database path must be rejected.
    let same_path_err = db.export_backup(path.path()).unwrap_err();
    assert_eq!(same_path_err.kind(), ErrorKind::InvalidInput);

    // Direct backup captures the latest mutated state.
    let direct_stats = db.export_backup(direct_backup_path.path()).unwrap();
    assert_eq!(direct_stats.records_exported, 3);

    let mut direct_restored = StorageEngine::open(direct_backup_path.path()).unwrap();
    assert_eq!(
        direct_restored.get("user:1").unwrap(),
        Some("Alicia".to_string())
    );
    assert_eq!(direct_restored.get("user:2").unwrap(), None);
    assert_eq!(
        direct_restored.get("user:3").unwrap(),
        Some("Charlie".to_string())
    );
}

struct TempLog(PathBuf);

impl TempLog {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("zylondb-{name}-{}.log", std::process::id()));
        let _ = fs::remove_file(&path);
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempLog {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn file_len(path: &Path) -> u64 {
    fs::metadata(path).unwrap().len()
}

fn append_bytes(path: &Path, bytes: &[u8]) {
    let mut file = OpenOptions::new().append(true).open(path).unwrap();
    file.write_all(bytes).unwrap();
    file.sync_all().unwrap();
}

fn flip_byte(path: &Path, index: u64) {
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    file.seek(SeekFrom::Start(index)).unwrap();
    let mut byte = [0u8; 1];
    file.read_exact(&mut byte).unwrap();
    byte[0] ^= 0xff;
    file.seek(SeekFrom::Start(index)).unwrap();
    file.write_all(&byte).unwrap();
    file.sync_all().unwrap();
}

fn record_end(path: &Path, offset: u64) -> u64 {
    let mut file = fs::File::open(path).unwrap();
    file.seek(SeekFrom::Start(offset)).unwrap();
    let mut header = [0u8; 8];
    file.read_exact(&mut header).unwrap();
    let size = u32::from_le_bytes(header[..4].try_into().unwrap()) as u64;
    offset + 8 + size
}

fn first_record_offset() -> u64 {
    12
}
