use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, ErrorKind, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub(crate) const MAX_RECORD_SIZE: usize = 16 * 1024 * 1024;
pub(crate) const FILE_MAGIC: &[u8; 8] = b"ZYLONDB\0";
pub(crate) const FILE_VERSION: u32 = 1;
pub(crate) const FILE_HEADER_SIZE: u64 = 12;
pub(crate) const RECORD_HEADER_SIZE: u64 = 8;
pub(crate) const OP_PUT: u8 = 1;
pub(crate) const OP_DELETE: u8 = 2;
pub(crate) const OP_PUT_TTL: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SyncPolicy {
    /// Sync to disk after every write operation.
    #[default]
    Always,
    /// Sync to disk on `apply_batch` and explicit `sync()` calls, skipping fsync on single `put`/`delete`.
    Batch,
    /// Sync to disk when at least the given duration has elapsed since the last sync.
    Periodic(Duration),
    /// Never sync automatically on writes; rely on explicit `sync()` calls.
    Never,
}

#[derive(Debug, Clone, Copy)]
struct IndexEntry {
    offset: u64,
    record_size: u64,
    expires_at_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageStats {
    pub live_keys: usize,
    pub file_size: u64,
    pub live_bytes: u64,
    pub reclaimable_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionStats {
    pub records_kept: usize,
    pub bytes_before: u64,
    pub bytes_after: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupStats {
    pub records_exported: usize,
    pub bytes_written: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SnapshotEntry {
    value: String,
    expires_at_ms: Option<u64>,
}

/// A point-in-time, read-only view of live database records.
#[derive(Debug, Clone)]
pub struct Snapshot {
    entries: BTreeMap<String, SnapshotEntry>,
}

impl Snapshot {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(|e| e.value.as_str())
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn keys(&self) -> Vec<&str> {
        self.entries.keys().map(String::as_str).collect()
    }

    pub fn scan_prefix(&self, prefix: &str) -> Vec<(&str, &str)> {
        self.entries
            .range(prefix.to_string()..)
            .take_while(|(k, _)| k.starts_with(prefix))
            .map(|(k, e)| (k.as_str(), e.value.as_str()))
            .collect()
    }

    /// Export this point-in-time snapshot as a standalone, compacted database file.
    pub fn export_to(&self, dest_path: impl AsRef<Path>) -> io::Result<BackupStats> {
        let dest_path = dest_path.as_ref();
        let temp_path = sibling_temp_path(dest_path, "backup");

        let write_result = write_snapshot_file(
            &temp_path,
            self.entries
                .iter()
                .map(|(k, e)| (k.as_bytes(), e.value.as_bytes(), e.expires_at_ms)),
        );

        let (_, bytes_written) = match write_result {
            Ok(res) => res,
            Err(err) => {
                let _ = fs::remove_file(&temp_path);
                return Err(err);
            }
        };

        if let Err(err) = fs::rename(&temp_path, dest_path) {
            let _ = fs::remove_file(&temp_path);
            return Err(err);
        }

        Ok(BackupStats {
            records_exported: self.entries.len(),
            bytes_written,
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) enum BatchOp {
    Put {
        key: String,
        value: String,
        ttl: Option<Duration>,
    },
    Delete {
        key: String,
    },
}

#[derive(Debug, Default, Clone)]
pub struct WriteBatch {
    pub(crate) ops: Vec<BatchOp>,
}

impl WriteBatch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn put(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.ops.push(BatchOp::Put {
            key: key.into(),
            value: value.into(),
            ttl: None,
        });
    }

    pub fn put_with_ttl(
        &mut self,
        key: impl Into<String>,
        value: impl Into<String>,
        ttl: Duration,
    ) {
        self.ops.push(BatchOp::Put {
            key: key.into(),
            value: value.into(),
            ttl: Some(ttl),
        });
    }

    pub fn delete(&mut self, key: impl Into<String>) {
        self.ops.push(BatchOp::Delete { key: key.into() });
    }

    pub fn len(&self) -> usize {
        self.ops.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    pub fn clear(&mut self) {
        self.ops.clear();
    }
}

pub(crate) const DEFAULT_READ_CACHE_CAPACITY: usize = 1024;

#[derive(Debug, Clone)]
pub(crate) struct ReadCache {
    capacity: usize,
    entries: HashMap<Vec<u8>, (String, Option<u64>)>,
    order: VecDeque<Vec<u8>>,
}

impl ReadCache {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            capacity,
            entries: HashMap::with_capacity(capacity.min(1024)),
            order: VecDeque::with_capacity(capacity.min(1024)),
        }
    }

    pub(crate) fn get(&mut self, key: &[u8], now: u64) -> Option<&str> {
        if self.capacity == 0 {
            return None;
        }
        let expired = self
            .entries
            .get(key)
            .is_some_and(|(_, exp)| is_expired(*exp, now));
        if expired {
            self.entries.remove(key);
            return None;
        }
        self.entries.get(key).map(|(val, _)| val.as_str())
    }

    pub(crate) fn insert(&mut self, key: Vec<u8>, value: String, expires_at_ms: Option<u64>) {
        if self.capacity == 0 {
            return;
        }
        if self.entries.contains_key(&key) {
            self.entries.insert(key, (value, expires_at_ms));
            return;
        }
        while self.entries.len() >= self.capacity {
            match self.order.pop_front() {
                Some(oldest) => {
                    self.entries.remove(&oldest);
                }
                None => break,
            }
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, (value, expires_at_ms));
    }

    pub(crate) fn invalidate(&mut self, key: &[u8]) {
        self.entries.remove(key);
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
    }
}

pub struct StorageEngine {
    path: PathBuf,
    file: Option<File>,
    index: HashMap<Vec<u8>, IndexEntry>,
    sync_policy: SyncPolicy,
    last_sync: Instant,
    dirty: bool,
    read_buf: Vec<u8>,
    write_buf: Vec<u8>,
    cache: ReadCache,
}

impl StorageEngine {
    /// Open a database log and rebuild its index.
    ///
    /// The open takes an exclusive lock on the file and holds it until this
    /// value is dropped. A second open fails while that lock is held. If the
    /// process crashes, the operating system releases the lock.
    ///
    /// A crash can leave a partial record, or a final record whose checksum
    /// does not match, at the end of the file. That torn suffix is truncated
    /// and synced. A damaged record with bytes after it is left unchanged and
    /// returned as an error, so recovery does not discard later records.
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        Self::open_with_sync_policy(path, SyncPolicy::default())
    }

    /// Open a database log with a specific [`SyncPolicy`].
    pub fn open_with_sync_policy(
        path: impl AsRef<Path>,
        sync_policy: SyncPolicy,
    ) -> io::Result<Self> {
        let path = path.as_ref().to_path_buf();
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)?;

        lock_exclusive(&file)?;
        initialize_or_validate_header(&mut file)?;
        let index = recover(&mut file)?;

        Ok(Self {
            path,
            file: Some(file),
            index,
            sync_policy,
            last_sync: Instant::now(),
            dirty: false,
            read_buf: Vec::new(),
            write_buf: Vec::new(),
            cache: ReadCache::new(DEFAULT_READ_CACHE_CAPACITY),
        })
    }

    pub fn sync_policy(&self) -> SyncPolicy {
        self.sync_policy
    }

    pub fn set_sync_policy(&mut self, sync_policy: SyncPolicy) {
        self.sync_policy = sync_policy;
    }

    /// Flush any pending writes to disk and reset the dirty state.
    pub fn sync(&mut self) -> io::Result<()> {
        if self.dirty {
            self.file_mut().sync_all()?;
            self.dirty = false;
            self.last_sync = Instant::now();
        }
        Ok(())
    }

    fn maybe_sync(&mut self, is_batch: bool) -> io::Result<()> {
        self.dirty = true;
        let should_sync = match self.sync_policy {
            SyncPolicy::Always => true,
            SyncPolicy::Batch => is_batch,
            SyncPolicy::Periodic(interval) => self.last_sync.elapsed() >= interval,
            SyncPolicy::Never => false,
        };
        if should_sync {
            self.sync()?;
        }
        Ok(())
    }

    fn file(&self) -> &File {
        self.file.as_ref().expect("storage file handle is open")
    }

    fn file_mut(&mut self) -> &mut File {
        self.file.as_mut().expect("storage file handle is open")
    }

    fn append(
        &mut self,
        operation: u8,
        key: &[u8],
        value: &[u8],
        expires_at_ms: Option<u64>,
    ) -> io::Result<IndexEntry> {
        self.write_buf.clear();
        encode_record_into(&mut self.write_buf, operation, key, value, expires_at_ms)?;
        let record_size = self.write_buf.len() as u64;
        let file = self.file.as_mut().expect("storage file handle is open");
        let offset = file.seek(SeekFrom::End(0))?;
        file.write_all(&self.write_buf)?;
        self.maybe_sync(false)?;

        Ok(IndexEntry {
            offset,
            record_size,
            expires_at_ms,
        })
    }

    pub fn put(&mut self, key: &str, value: &str) -> io::Result<()> {
        let entry = self.append(OP_PUT, key.as_bytes(), value.as_bytes(), None)?;
        self.index.insert(key.as_bytes().to_vec(), entry);
        self.cache.invalidate(key.as_bytes());
        Ok(())
    }

    pub fn put_with_ttl(&mut self, key: &str, value: &str, ttl: Duration) -> io::Result<()> {
        let expires_at_ms = compute_expires_at_ms(ttl)?;
        let entry = self.append(
            OP_PUT_TTL,
            key.as_bytes(),
            value.as_bytes(),
            Some(expires_at_ms),
        )?;
        self.index.insert(key.as_bytes().to_vec(), entry);
        self.cache.invalidate(key.as_bytes());
        Ok(())
    }

    pub fn get(&mut self, key: &str) -> io::Result<Option<String>> {
        let Some(&entry) = self.index.get(key.as_bytes()) else {
            return Ok(None);
        };

        let now = now_ms();
        if is_expired(entry.expires_at_ms, now) {
            self.index.remove(key.as_bytes());
            self.cache.invalidate(key.as_bytes());
            return Ok(None);
        }

        if let Some(cached) = self.cache.get(key.as_bytes(), now) {
            return Ok(Some(cached.to_string()));
        }

        let mut file = self.file.take().expect("storage file handle is open");
        let res = read_record_value_with_buf(
            &mut file,
            entry.offset,
            key.as_bytes(),
            &mut self.read_buf,
        );
        self.file = Some(file);
        let value = res?;
        self.cache
            .insert(key.as_bytes().to_vec(), value.clone(), entry.expires_at_ms);
        Ok(Some(value))
    }

    pub fn delete(&mut self, key: &str) -> io::Result<()> {
        self.append(OP_DELETE, key.as_bytes(), &[], None)?;
        self.index.remove(key.as_bytes());
        self.cache.invalidate(key.as_bytes());
        Ok(())
    }

    pub fn contains_key(&self, key: &str) -> bool {
        let now = now_ms();
        self.index
            .get(key.as_bytes())
            .is_some_and(|entry| !is_expired(entry.expires_at_ms, now))
    }

    pub fn ttl(&self, key: &str) -> Option<Duration> {
        let now = now_ms();
        let entry = self.index.get(key.as_bytes())?;
        let expires_at = entry.expires_at_ms?;
        if now >= expires_at {
            None
        } else {
            Some(Duration::from_millis(expires_at - now))
        }
    }

    pub fn len(&self) -> usize {
        let now = now_ms();
        self.index
            .values()
            .filter(|entry| !is_expired(entry.expires_at_ms, now))
            .count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn keys(&self) -> Vec<String> {
        let now = now_ms();
        let mut keys: Vec<String> = self
            .index
            .iter()
            .filter(|(_, entry)| !is_expired(entry.expires_at_ms, now))
            .filter_map(|(k, _)| String::from_utf8(k.clone()).ok())
            .collect();
        keys.sort();
        keys
    }

    pub fn scan_prefix(&mut self, prefix: &str) -> io::Result<Vec<(String, String)>> {
        let now = now_ms();
        let prefix_bytes = prefix.as_bytes();
        let mut expired_keys = Vec::new();
        let mut matches: Vec<(Vec<u8>, u64)> = Vec::new();

        for (k, entry) in &self.index {
            if is_expired(entry.expires_at_ms, now) {
                expired_keys.push(k.clone());
            } else if k.starts_with(prefix_bytes) {
                matches.push((k.clone(), entry.offset));
            }
        }
        for k in expired_keys {
            self.index.remove(&k);
        }

        matches.sort_by(|a, b| a.0.cmp(&b.0));

        let mut results = Vec::with_capacity(matches.len());
        for (key_bytes, offset) in matches {
            let value = read_record_value(self.file_mut(), offset, &key_bytes)?;
            let key = String::from_utf8(key_bytes)
                .map_err(|error| io::Error::new(ErrorKind::InvalidData, error))?;
            results.push((key, value));
        }
        Ok(results)
    }

    pub fn stats(&self) -> io::Result<StorageStats> {
        let now = now_ms();
        let file_size = self.file().metadata()?.len();
        let mut live_keys = 0usize;
        let mut live_payload_bytes = 0u64;

        for entry in self.index.values() {
            if !is_expired(entry.expires_at_ms, now) {
                live_keys += 1;
                live_payload_bytes = live_payload_bytes.saturating_add(entry.record_size);
            }
        }

        let live_bytes = FILE_HEADER_SIZE.saturating_add(live_payload_bytes);
        let reclaimable_bytes = file_size.saturating_sub(live_bytes);

        Ok(StorageStats {
            live_keys,
            file_size,
            live_bytes,
            reclaimable_bytes,
        })
    }

    /// Remove expired keys from the in-memory index and return how many were purged.
    pub fn purge_expired(&mut self) -> usize {
        let now = now_ms();
        let before = self.index.len();
        self.index
            .retain(|_, entry| !is_expired(entry.expires_at_ms, now));
        before - self.index.len()
    }

    /// Capture an isolated, point-in-time read-only snapshot of all live records.
    pub fn snapshot(&mut self) -> io::Result<Snapshot> {
        let now = now_ms();
        let mut live: Vec<(Vec<u8>, u64, Option<u64>)> = self
            .index
            .iter()
            .filter(|(_, entry)| !is_expired(entry.expires_at_ms, now))
            .map(|(k, entry)| (k.clone(), entry.offset, entry.expires_at_ms))
            .collect();
        live.sort_by(|a, b| a.0.cmp(&b.0));

        let mut entries = BTreeMap::new();
        for (key_bytes, offset, expires_at_ms) in live {
            let value = read_record_value(self.file_mut(), offset, &key_bytes)?;
            let key = String::from_utf8(key_bytes)
                .map_err(|error| io::Error::new(ErrorKind::InvalidData, error))?;
            entries.insert(
                key,
                SnapshotEntry {
                    value,
                    expires_at_ms,
                },
            );
        }

        Ok(Snapshot { entries })
    }

    /// Flush pending writes and export a point-in-time backup to `dest_path`.
    pub fn export_backup(&mut self, dest_path: impl AsRef<Path>) -> io::Result<BackupStats> {
        let dest_path = dest_path.as_ref();
        if paths_match(&self.path, dest_path) {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "backup destination cannot be the active database file",
            ));
        }
        self.sync()?;
        let snapshot = self.snapshot()?;
        snapshot.export_to(dest_path)
    }

    pub fn apply_batch(&mut self, batch: WriteBatch) -> io::Result<()> {
        if batch.ops.is_empty() {
            return Ok(());
        }

        self.write_buf.clear();
        let mut record_meta = Vec::with_capacity(batch.ops.len());
        for op in &batch.ops {
            let record_start = self.write_buf.len();
            let expires_at_ms = match op {
                BatchOp::Put { key, value, ttl } => {
                    let expires_at_ms = ttl.map(compute_expires_at_ms).transpose()?;
                    let operation = if expires_at_ms.is_some() {
                        OP_PUT_TTL
                    } else {
                        OP_PUT
                    };
                    encode_record_into(
                        &mut self.write_buf,
                        operation,
                        key.as_bytes(),
                        value.as_bytes(),
                        expires_at_ms,
                    )?;
                    expires_at_ms
                }
                BatchOp::Delete { key } => {
                    encode_record_into(&mut self.write_buf, OP_DELETE, key.as_bytes(), &[], None)?;
                    None
                }
            };
            record_meta.push(((self.write_buf.len() - record_start) as u64, expires_at_ms));
        }

        let file = self.file.as_mut().expect("storage file handle is open");
        let base_offset = file.seek(SeekFrom::End(0))?;
        let mut current_offset = base_offset;
        let mut staged_entries = Vec::with_capacity(record_meta.len());
        for (record_size, expires_at_ms) in record_meta {
            staged_entries.push((current_offset, record_size, expires_at_ms));
            current_offset += record_size;
        }

        file.write_all(&self.write_buf)?;
        self.maybe_sync(true)?;

        for ((offset, record_size, expires_at_ms), op) in
            staged_entries.into_iter().zip(&batch.ops)
        {
            match op {
                BatchOp::Put { key, .. } => {
                    self.cache.invalidate(key.as_bytes());
                    self.index.insert(
                        key.as_bytes().to_vec(),
                        IndexEntry {
                            offset,
                            record_size,
                            expires_at_ms,
                        },
                    );
                }
                BatchOp::Delete { key } => {
                    self.cache.invalidate(key.as_bytes());
                    self.index.remove(key.as_bytes());
                }
            }
        }

        Ok(())
    }

    /// Rewrite the log to contain only live records, reclaiming space from
    /// overwritten and deleted entries.
    pub fn compact(&mut self) -> io::Result<CompactionStats> {
        let bytes_before = self.file().metadata()?.len();
        let temp_path = sibling_temp_path(&self.path, "compact");

        let now = now_ms();
        let mut entries: Vec<(Vec<u8>, u64, Option<u64>)> = self
            .index
            .iter()
            .filter(|(_, e)| !is_expired(e.expires_at_ms, now))
            .map(|(k, e)| (k.clone(), e.offset, e.expires_at_ms))
            .collect();
        entries.sort_by_key(|(_, offset, _)| *offset);

        let mut materialized = Vec::with_capacity(entries.len());
        for (key_bytes, old_offset, expires_at_ms) in entries {
            let value = read_record_value(self.file_mut(), old_offset, &key_bytes)?;
            materialized.push((key_bytes, value, expires_at_ms));
        }

        let (new_index, bytes_after) = match write_snapshot_file(
            &temp_path,
            materialized
                .iter()
                .map(|(k, v, exp)| (k.as_slice(), v.as_bytes(), *exp)),
        ) {
            Ok(result) => result,
            Err(err) => {
                let _ = fs::remove_file(&temp_path);
                return Err(err);
            }
        };

        // Close the active file handle before replacing it so rename succeeds on Windows.
        drop(self.file.take());

        if let Err(err) = fs::rename(&temp_path, &self.path) {
            let _ = fs::remove_file(&temp_path);
            if let Ok(reopened) = OpenOptions::new().read(true).write(true).open(&self.path) {
                let _ = lock_exclusive(&reopened);
                self.file = Some(reopened);
            }
            return Err(err);
        }

        let new_file = OpenOptions::new().read(true).write(true).open(&self.path)?;
        lock_exclusive(&new_file)?;
        self.file = Some(new_file);
        self.index = new_index;
        self.cache.clear();
        self.dirty = false;
        self.last_sync = Instant::now();

        Ok(CompactionStats {
            records_kept: self.index.len(),
            bytes_before,
            bytes_after,
        })
    }
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}

pub(crate) fn compute_expires_at_ms(ttl: Duration) -> io::Result<u64> {
    let ttl_ms = u64::try_from(ttl.as_millis())
        .map_err(|_| io::Error::new(ErrorKind::InvalidInput, "TTL duration overflow"))?;
    now_ms()
        .checked_add(ttl_ms)
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "TTL timestamp overflow"))
}

pub(crate) fn is_expired(expires_at_ms: Option<u64>, now: u64) -> bool {
    matches!(expires_at_ms, Some(exp) if now >= exp)
}

fn sibling_temp_path(path: &Path, suffix: &str) -> PathBuf {
    let mut os_str = path.as_os_str().to_os_string();
    os_str.push(".");
    os_str.push(suffix);
    PathBuf::from(os_str)
}

fn paths_match(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

fn write_snapshot_file<'a>(
    temp_path: &Path,
    records: impl Iterator<Item = (&'a [u8], &'a [u8], Option<u64>)>,
) -> io::Result<(HashMap<Vec<u8>, IndexEntry>, u64)> {
    let mut temp_file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(temp_path)?;

    temp_file.write_all(FILE_MAGIC)?;
    temp_file.write_all(&FILE_VERSION.to_le_bytes())?;

    let mut new_index = HashMap::new();
    let mut new_offset = FILE_HEADER_SIZE;

    for (key_bytes, value_bytes, expires_at_ms) in records {
        let operation = if expires_at_ms.is_some() {
            OP_PUT_TTL
        } else {
            OP_PUT
        };
        let record = encode_record(operation, key_bytes, value_bytes, expires_at_ms)?;
        let record_size = record.len() as u64;
        temp_file.write_all(&record)?;
        new_index.insert(
            key_bytes.to_vec(),
            IndexEntry {
                offset: new_offset,
                record_size,
                expires_at_ms,
            },
        );
        new_offset += record_size;
    }

    temp_file.sync_all()?;
    let bytes_written = temp_file.metadata()?.len();
    Ok((new_index, bytes_written))
}

pub(crate) fn encode_record(
    operation: u8,
    key: &[u8],
    value: &[u8],
    expires_at_ms: Option<u64>,
) -> io::Result<Vec<u8>> {
    let mut record = Vec::new();
    encode_record_into(&mut record, operation, key, value, expires_at_ms)?;
    Ok(record)
}

pub(crate) fn encode_record_into(
    record: &mut Vec<u8>,
    operation: u8,
    key: &[u8],
    value: &[u8],
    expires_at_ms: Option<u64>,
) -> io::Result<()> {
    if key.is_empty() || key.len() > u32::MAX as usize || value.len() > u32::MAX as usize {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "Invalid key or value size",
        ));
    }

    let meta_len = if expires_at_ms.is_some() { 17usize } else { 9usize };
    let size = meta_len
        .checked_add(key.len())
        .and_then(|n| n.checked_add(value.len()))
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "Record too large"))?;

    if size > MAX_RECORD_SIZE {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "Record exceeds size limit",
        ));
    }

    let start = record.len();
    record.reserve(RECORD_HEADER_SIZE as usize + size);
    record.extend_from_slice(&(size as u32).to_le_bytes());
    record.extend_from_slice(&[0u8; 4]); // placeholder for checksum
    record.push(operation);
    record.extend_from_slice(&(key.len() as u32).to_le_bytes());
    record.extend_from_slice(&(value.len() as u32).to_le_bytes());
    if let Some(exp) = expires_at_ms {
        record.extend_from_slice(&exp.to_le_bytes());
    }
    record.extend_from_slice(key);
    record.extend_from_slice(value);

    let payload_start = start + RECORD_HEADER_SIZE as usize;
    let checksum = crc32fast::hash(&record[payload_start..]);
    record[start + 4..start + 8].copy_from_slice(&checksum.to_le_bytes());

    Ok(())
}

pub(crate) fn read_record_value(
    file: &mut File,
    offset: u64,
    expected_key: &[u8],
) -> io::Result<String> {
    let mut buf = Vec::new();
    read_record_value_with_buf(file, offset, expected_key, &mut buf)
}

pub(crate) fn read_record_bytes(
    file: &mut File,
    offset: u64,
    expected_key: &[u8],
) -> io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    read_record_bytes_with_buf(file, offset, expected_key, &mut buf)
}

pub(crate) fn read_record_value_with_buf(
    file: &mut File,
    offset: u64,
    expected_key: &[u8],
    buf: &mut Vec<u8>,
) -> io::Result<String> {
    let raw = read_record_bytes_with_buf(file, offset, expected_key, buf)?;
    let bytes = crate::compression::decompress_if_needed(raw)?;
    String::from_utf8(bytes).map_err(|error| io::Error::new(ErrorKind::InvalidData, error))
}

pub(crate) fn read_record_bytes_with_buf(
    file: &mut File,
    offset: u64,
    expected_key: &[u8],
    buf: &mut Vec<u8>,
) -> io::Result<Vec<u8>> {
    let mut header = [0u8; RECORD_HEADER_SIZE as usize];
    read_exact_at(file, offset, &mut header)?;

    let size = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
    if !(9..=MAX_RECORD_SIZE).contains(&size) {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "Invalid indexed record size",
        ));
    }

    let checksum = u32::from_le_bytes(header[4..8].try_into().unwrap());
    buf.resize(size, 0);
    read_exact_at(file, offset + RECORD_HEADER_SIZE, &mut buf[..size])?;

    let payload = &buf[..size];
    if crc32fast::hash(payload) != checksum {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "Indexed record checksum mismatch",
        ));
    }

    let meta_len = match payload[0] {
        OP_PUT => 9usize,
        OP_PUT_TTL => {
            if payload.len() < 17 {
                return Err(io::Error::new(
                    ErrorKind::InvalidData,
                    "Invalid TTL record layout",
                ));
            }
            17usize
        }
        _ => {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "Index points to non-value record",
            ));
        }
    };

    let key_len = u32::from_le_bytes(payload[1..5].try_into().unwrap()) as usize;
    let value_len = u32::from_le_bytes(payload[5..9].try_into().unwrap()) as usize;

    if key_len.checked_add(value_len) != Some(size - meta_len)
        || payload.get(meta_len..meta_len + key_len) != Some(expected_key)
    {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "Indexed record layout mismatch",
        ));
    }

    Ok(payload[meta_len + key_len..].to_vec())
}

fn read_exact_at(file: &mut File, mut offset: u64, mut dst: &mut [u8]) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        while !dst.is_empty() {
            let n = file.seek_read(dst, offset)?;
            if n == 0 {
                return Err(io::Error::new(
                    ErrorKind::UnexpectedEof,
                    "failed to fill whole buffer",
                ));
            }
            offset += n as u64;
            dst = &mut dst[n..];
        }
        Ok(())
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        while !dst.is_empty() {
            let n = file.read_at(dst, offset)?;
            if n == 0 {
                return Err(io::Error::new(
                    ErrorKind::UnexpectedEof,
                    "failed to fill whole buffer",
                ));
            }
            offset += n as u64;
            dst = &mut dst[n..];
        }
        Ok(())
    }
    #[cfg(not(any(windows, unix)))]
    {
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(dst)
    }
}

pub(crate) fn lock_exclusive(file: &File) -> io::Result<()> {
    match file.try_lock() {
        Ok(()) => Ok(()),
        Err(TryLockError::WouldBlock) => Err(io::Error::new(
            ErrorKind::WouldBlock,
            "database file is locked by another process",
        )),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

pub(crate) fn scan_records<F>(
    file: &mut File,
    allow_torn_tail: bool,
    mut on_record: F,
) -> io::Result<()>
where
    F: FnMut(u8, Vec<u8>, u64, u64, Option<u64>) -> io::Result<()>,
{
    let file_len = file.seek(SeekFrom::End(0))?;
    let mut offset = FILE_HEADER_SIZE;

    while offset < file_len {
        let remaining = file_len - offset;
        if remaining < RECORD_HEADER_SIZE {
            if allow_torn_tail {
                discard_torn_tail(file, offset)?;
                break;
            }
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "Truncated record header in sealed segment",
            ));
        }

        file.seek(SeekFrom::Start(offset))?;
        let mut header = [0u8; RECORD_HEADER_SIZE as usize];
        if let Err(error) = file.read_exact(&mut header) {
            if error.kind() == ErrorKind::UnexpectedEof && allow_torn_tail {
                discard_torn_tail(file, offset)?;
                break;
            }
            return Err(error);
        }

        let size = u32::from_le_bytes(header[..4].try_into().unwrap()) as u64;
        let checksum = u32::from_le_bytes(header[4..8].try_into().unwrap());
        let Some(record_end) = offset
            .checked_add(RECORD_HEADER_SIZE)
            .and_then(|end| end.checked_add(size))
        else {
            if allow_torn_tail {
                discard_torn_tail(file, offset)?;
                break;
            }
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "Record offset overflow",
            ));
        };

        if size < 9 || size > MAX_RECORD_SIZE as u64 {
            if record_end > file_len && allow_torn_tail {
                discard_torn_tail(file, offset)?;
                break;
            }
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "Invalid record size",
            ));
        }

        if record_end > file_len {
            if allow_torn_tail {
                discard_torn_tail(file, offset)?;
                break;
            }
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "Truncated record body",
            ));
        }

        let mut payload = vec![0u8; size as usize];
        if let Err(error) = file.read_exact(&mut payload) {
            if error.kind() == ErrorKind::UnexpectedEof && allow_torn_tail {
                discard_torn_tail(file, offset)?;
                break;
            }
            return Err(error);
        }

        if crc32fast::hash(&payload) != checksum {
            if record_end == file_len && allow_torn_tail {
                discard_torn_tail(file, offset)?;
                break;
            }
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "Record checksum mismatch",
            ));
        }

        let operation = payload[0];
        let key_len = u32::from_le_bytes(payload[1..5].try_into().unwrap()) as usize;
        let value_len = u32::from_le_bytes(payload[5..9].try_into().unwrap()) as usize;

        let (meta_len, expires_at_ms) = match operation {
            OP_PUT | OP_DELETE => (9usize, None),
            OP_PUT_TTL => {
                if payload.len() < 17 {
                    return Err(io::Error::new(
                        ErrorKind::InvalidData,
                        "Invalid TTL record layout",
                    ));
                }
                let exp = u64::from_le_bytes(payload[9..17].try_into().unwrap());
                (17usize, Some(exp))
            }
            _ => {
                return Err(io::Error::new(ErrorKind::InvalidData, "Invalid operation"));
            }
        };

        if key_len == 0 || key_len.checked_add(value_len) != Some(payload.len() - meta_len) {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "Invalid record layout",
            ));
        }
        if operation == OP_DELETE && value_len != 0 {
            return Err(io::Error::new(ErrorKind::InvalidData, "Invalid operation"));
        }

        let key = payload[meta_len..meta_len + key_len].to_vec();
        let record_size = RECORD_HEADER_SIZE + size;
        on_record(operation, key, offset, record_size, expires_at_ms)?;
        offset = record_end;
    }

    file.seek(SeekFrom::End(0))?;
    Ok(())
}

fn recover(file: &mut File) -> io::Result<HashMap<Vec<u8>, IndexEntry>> {
    let mut index = HashMap::new();
    scan_records(file, true, |operation, key, offset, record_size, expires_at_ms| {
        match operation {
            OP_PUT | OP_PUT_TTL => {
                index.insert(
                    key,
                    IndexEntry {
                        offset,
                        record_size,
                        expires_at_ms,
                    },
                );
            }
            OP_DELETE => {
                index.remove(&key);
            }
            _ => {
                return Err(io::Error::new(ErrorKind::InvalidData, "Invalid operation"));
            }
        }
        Ok(())
    })?;
    Ok(index)
}

pub(crate) fn initialize_or_validate_header(file: &mut File) -> io::Result<()> {
    let file_len = file.metadata()?.len();
    if file_len == 0 {
        file.seek(SeekFrom::Start(0))?;
        file.write_all(FILE_MAGIC)?;
        file.write_all(&FILE_VERSION.to_le_bytes())?;
        file.sync_all()?;
        return Ok(());
    }

    if file_len < FILE_HEADER_SIZE {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "Incomplete database file header",
        ));
    }

    file.seek(SeekFrom::Start(0))?;
    let mut header = [0u8; FILE_HEADER_SIZE as usize];
    file.read_exact(&mut header)?;
    if &header[..FILE_MAGIC.len()] != FILE_MAGIC {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "Invalid database file magic",
        ));
    }

    let version = u32::from_le_bytes(header[8..12].try_into().unwrap());
    if version != FILE_VERSION {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            format!("Unsupported database file version: {version}"),
        ));
    }
    Ok(())
}

fn discard_torn_tail(file: &File, len: u64) -> io::Result<()> {
    file.set_len(len)?;
    file.sync_all()
}
