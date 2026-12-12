use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::{
    compression::{compress_if_smaller, decompress_if_needed},
    crypto::{decrypt_if_needed, encrypt_record},
    storage::{
        BatchOp, CompactionStats, DEFAULT_READ_CACHE_CAPACITY, FILE_HEADER_SIZE, FILE_MAGIC,
        FILE_VERSION, OP_DELETE, OP_PUT, OP_PUT_TTL, ReadCache, StorageStats, SyncPolicy, WriteBatch,
        compute_expires_at_ms, encode_record, encode_record_into, initialize_or_validate_header,
        is_expired, lock_exclusive, now_ms, read_record_bytes, read_record_bytes_with_buf,
        scan_records,
    },
};

const DEFAULT_MAX_SEGMENT_BYTES: u64 = 4 * 1024 * 1024;
const DEFAULT_AUTO_COMPACT_THRESHOLD: usize = 4;

#[derive(Clone)]
pub struct SegmentedConfig {
    /// Maximum size in bytes of an active segment before rotating to a new segment.
    pub max_segment_bytes: u64,
    /// Sync policy applied to writes on the active segment.
    pub sync_policy: SyncPolicy,
    /// Optional number of sealed segments that triggers background compaction automatically.
    pub auto_compact_threshold: Option<usize>,
    /// Enable transparent block compression for large record values.
    pub compression: bool,
    /// Optional 256-bit ChaCha20-Poly1305 key for authenticated encryption at rest.
    pub encryption_key: Option<[u8; 32]>,
}

impl std::fmt::Debug for SegmentedConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SegmentedConfig")
            .field("max_segment_bytes", &self.max_segment_bytes)
            .field("sync_policy", &self.sync_policy)
            .field("auto_compact_threshold", &self.auto_compact_threshold)
            .field("compression", &self.compression)
            .field("encryption_key", &self.encryption_key.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

impl Default for SegmentedConfig {
    fn default() -> Self {
        Self {
            max_segment_bytes: DEFAULT_MAX_SEGMENT_BYTES,
            sync_policy: SyncPolicy::Always,
            auto_compact_threshold: Some(DEFAULT_AUTO_COMPACT_THRESHOLD),
            compression: false,
            encryption_key: None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct SegmentedIndexEntry {
    segment_id: u64,
    offset: u64,
    record_size: u64,
    expires_at_ms: Option<u64>,
}

struct PendingWriteGuard<'a> {
    pending: &'a AtomicUsize,
    notify: &'a Condvar,
}

impl Drop for PendingWriteGuard<'_> {
    fn drop(&mut self) {
        self.pending.fetch_sub(1, Ordering::AcqRel);
        self.notify.notify_all();
    }
}

struct EngineState {
    dir: PathBuf,
    active_id: u64,
    active_file: File,
    active_size: u64,
    sealed_ids: Vec<u64>,
    sealed_files: HashMap<u64, File>,
    index: HashMap<Vec<u8>, SegmentedIndexEntry>,
    sync_policy: SyncPolicy,
    last_sync: Instant,
    dirty: bool,
    read_buf: Vec<u8>,
    write_buf: Vec<u8>,
    cache: ReadCache,
    write_generation: u64,
    synced_generation: u64,
    sync_in_progress: bool,
    encryption_key: Option<[u8; 32]>,
}

impl EngineState {
    fn sync_active(&mut self) -> io::Result<()> {
        if self.dirty {
            self.active_file.sync_all()?;
            self.dirty = false;
            self.last_sync = Instant::now();
            self.synced_generation = self.write_generation;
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
            self.sync_active()?;
        }
        Ok(())
    }

    fn rotate_segment(&mut self) -> io::Result<()> {
        self.sync_active()?;
        let old_id = self.active_id;
        let new_id = old_id + 1;
        let new_path = segment_path(&self.dir, new_id);
        let mut new_file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&new_path)?;
        initialize_or_validate_header(&mut new_file)?;
        let new_size = new_file.metadata()?.len();

        let old_file = std::mem::replace(&mut self.active_file, new_file);
        self.sealed_ids.push(old_id);
        self.sealed_files.insert(old_id, old_file);
        self.active_id = new_id;
        self.active_size = new_size;
        self.dirty = false;
        self.last_sync = Instant::now();
        Ok(())
    }

    fn read_bytes(&mut self, entry: SegmentedIndexEntry, key: &[u8]) -> io::Result<Vec<u8>> {
        let mut buf = std::mem::take(&mut self.read_buf);
        let res = if entry.segment_id == self.active_id {
            read_record_bytes_with_buf(&mut self.active_file, entry.offset, key, &mut buf)
        } else if let Some(file) = self.sealed_files.get_mut(&entry.segment_id) {
            read_record_bytes_with_buf(file, entry.offset, key, &mut buf)
        } else {
            let mut file = File::open(segment_path(&self.dir, entry.segment_id))?;
            let r = read_record_bytes_with_buf(&mut file, entry.offset, key, &mut buf);
            self.sealed_files.insert(entry.segment_id, file);
            r
        };
        self.read_buf = buf;
        let decrypted = decrypt_if_needed(res?, key, self.encryption_key.as_ref())?;
        decompress_if_needed(decrypted)
    }

    fn read_value(&mut self, entry: SegmentedIndexEntry, key: &[u8]) -> io::Result<String> {
        let bytes = self.read_bytes(entry, key)?;
        String::from_utf8(bytes).map_err(|err| io::Error::new(ErrorKind::InvalidData, err))
    }
}

/// Multi-file segmented WAL storage engine with background compaction.
pub struct SegmentedStorageEngine {
    _lock_file: File,
    config: SegmentedConfig,
    state: Arc<Mutex<EngineState>>,
    sync_cv: Condvar,
    pending_writers: AtomicUsize,
    compaction_in_progress: Arc<AtomicBool>,
    bg_handle: Mutex<Option<JoinHandle<io::Result<CompactionStats>>>>,
}

impl SegmentedStorageEngine {
    /// Open or create a segmented WAL database in `dir`.
    pub fn open(dir: impl AsRef<Path>, config: SegmentedConfig) -> io::Result<Self> {
        let dir = dir.as_ref().to_path_buf();
        fs::create_dir_all(&dir)?;

        let lock_path = dir.join("LOCK");
        let lock_file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)?;
        lock_exclusive(&lock_file)?;

        let mut segment_ids = discover_segments(&dir)?;
        if segment_ids.is_empty() {
            let first_path = segment_path(&dir, 1);
            let mut file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&first_path)?;
            initialize_or_validate_header(&mut file)?;
            segment_ids.push(1);
        }

        let active_id = *segment_ids.last().expect("at least one segment exists");
        let sealed_ids = segment_ids[..segment_ids.len() - 1].to_vec();
        let mut index = HashMap::new();

        let mut sealed_files = HashMap::with_capacity(sealed_ids.len());
        for &seg_id in &sealed_ids {
            let mut file = File::open(segment_path(&dir, seg_id))?;
            initialize_or_validate_header(&mut file)?;
            recover_segment(&mut file, seg_id, false, &mut index)?;
            sealed_files.insert(seg_id, file);
        }

        let mut active_file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(segment_path(&dir, active_id))?;
        initialize_or_validate_header(&mut active_file)?;
        recover_segment(&mut active_file, active_id, true, &mut index)?;
        let active_size = active_file.metadata()?.len();

        let state = Arc::new(Mutex::new(EngineState {
            dir,
            active_id,
            active_file,
            active_size,
            sealed_ids,
            sealed_files,
            index,
            sync_policy: config.sync_policy,
            last_sync: Instant::now(),
            dirty: false,
            read_buf: Vec::new(),
            write_buf: Vec::new(),
            cache: ReadCache::new(DEFAULT_READ_CACHE_CAPACITY),
            write_generation: 0,
            synced_generation: 0,
            sync_in_progress: false,
            encryption_key: config.encryption_key,
        }));

        Ok(Self {
            _lock_file: lock_file,
            config,
            state,
            sync_cv: Condvar::new(),
            pending_writers: AtomicUsize::new(0),
            compaction_in_progress: Arc::new(AtomicBool::new(false)),
            bg_handle: Mutex::new(None),
        })
    }

    pub fn put(&self, key: &str, value: &str) -> io::Result<()> {
        self.append_single(OP_PUT, key.as_bytes(), value.as_bytes(), None)
    }

    /// Store raw binary bytes under `key` (supports compression and encryption when configured).
    pub fn put_bytes(&self, key: &str, value: &[u8]) -> io::Result<()> {
        self.append_single(OP_PUT, key.as_bytes(), value, None)
    }

    pub fn put_with_ttl(&self, key: &str, value: &str, ttl: Duration) -> io::Result<()> {
        let expires_at_ms = compute_expires_at_ms(ttl)?;
        self.append_single(
            OP_PUT_TTL,
            key.as_bytes(),
            value.as_bytes(),
            Some(expires_at_ms),
        )
    }

    /// Store raw binary bytes under `key` with an expiration TTL.
    pub fn put_bytes_with_ttl(&self, key: &str, value: &[u8], ttl: Duration) -> io::Result<()> {
        let expires_at_ms = compute_expires_at_ms(ttl)?;
        self.append_single(OP_PUT_TTL, key.as_bytes(), value, Some(expires_at_ms))
    }

    pub fn delete(&self, key: &str) -> io::Result<()> {
        self.append_single(OP_DELETE, key.as_bytes(), &[], None)
    }

    fn append_single(
        &self,
        operation: u8,
        key: &[u8],
        value: &[u8],
        expires_at_ms: Option<u64>,
    ) -> io::Result<()> {
        self.pending_writers.fetch_add(1, Ordering::AcqRel);
        let pending_guard = PendingWriteGuard {
            pending: &self.pending_writers,
            notify: &self.sync_cv,
        };
        let compressed = if self.config.compression && matches!(operation, OP_PUT | OP_PUT_TTL) {
            compress_if_smaller(value)
        } else {
            None
        };
        let after_comp = compressed.as_deref().unwrap_or(value);
        let encrypted = if matches!(operation, OP_PUT | OP_PUT_TTL) {
            self.config
                .encryption_key
                .as_ref()
                .map(|enc_key| encrypt_record(enc_key, key, after_comp))
        } else {
            None
        };
        let payload_bytes = encrypted.as_deref().unwrap_or(after_comp);
        let (should_auto_compact, sync_generation) = {
            let mut state = self.state.lock().expect("engine mutex poisoned");
            state.write_buf.clear();
            encode_record_into(
                &mut state.write_buf,
                operation,
                key,
                payload_bytes,
                expires_at_ms,
            )?;
            let record_size = state.write_buf.len() as u64;
            if state.active_size > FILE_HEADER_SIZE
                && state.active_size.saturating_add(record_size) > self.config.max_segment_bytes
            {
                state.rotate_segment()?;
            }

            let offset = state.active_file.seek(SeekFrom::End(0))?;
            {
                let EngineState { active_file, write_buf, .. } = &mut *state;
                active_file.write_all(write_buf)?;
            }
            state.active_size = offset + record_size;
            state.write_generation = state.write_generation.saturating_add(1);
            let sync_generation = if state.sync_policy == SyncPolicy::Always {
                state.dirty = true;
                Some(state.write_generation)
            } else {
                state.maybe_sync(false)?;
                None
            };

            let segment_id = state.active_id;
            state.cache.invalidate(key);
            match operation {
                OP_PUT | OP_PUT_TTL => {
                    state.index.insert(
                        key.to_vec(),
                        SegmentedIndexEntry {
                            segment_id,
                            offset,
                            record_size,
                            expires_at_ms,
                        },
                    );
                }
                OP_DELETE => {
                    state.index.remove(key);
                }
                _ => {}
            }

            (
                self.config
                    .auto_compact_threshold
                    .is_some_and(|threshold| state.sealed_ids.len() >= threshold),
                sync_generation,
            )
        };

        drop(pending_guard);
        if let Some(generation) = sync_generation {
            self.group_commit(generation)?;
        }

        if should_auto_compact {
            self.start_background_compaction();
        }
        Ok(())
    }

    fn group_commit(&self, generation: u64) -> io::Result<()> {
        let mut state = self.state.lock().expect("engine mutex poisoned");
        loop {
            if state.synced_generation >= generation {
                return Ok(());
            }
            if state.sync_in_progress {
                state = self
                    .sync_cv
                    .wait(state)
                    .expect("engine mutex poisoned while waiting for group commit");
                continue;
            }

            state.sync_in_progress = true;
            while self.pending_writers.load(Ordering::Acquire) > 0 {
                state = self
                    .sync_cv
                    .wait(state)
                    .expect("engine mutex poisoned while gathering group commit");
                if state.synced_generation >= generation {
                    break;
                }
            }

            let sync_result = if state.synced_generation >= generation {
                Ok(())
            } else {
                state.sync_active()
            };
            state.sync_in_progress = false;
            self.sync_cv.notify_all();
            sync_result?;
        }
    }

    pub fn apply_batch(&self, batch: WriteBatch) -> io::Result<()> {
        if batch.ops.is_empty() {
            return Ok(());
        }

        let should_auto_compact = {
            let mut state = self.state.lock().expect("engine mutex poisoned");
            state.write_buf.clear();
            let mut record_meta = Vec::with_capacity(batch.ops.len());
            for op in &batch.ops {
                let record_start = state.write_buf.len();
                let expires_at_ms = match op {
                    BatchOp::Put { key, value, ttl } => {
                        let expires_at_ms = ttl.map(compute_expires_at_ms).transpose()?;
                        let operation = if expires_at_ms.is_some() {
                            OP_PUT_TTL
                        } else {
                            OP_PUT
                        };
                        let compressed = if self.config.compression {
                            compress_if_smaller(value.as_bytes())
                        } else {
                            None
                        };
                        let after_comp = compressed.as_deref().unwrap_or(value.as_bytes());
                        let encrypted = self
                            .config
                            .encryption_key
                            .as_ref()
                            .map(|enc_key| encrypt_record(enc_key, key.as_bytes(), after_comp));
                        let payload_bytes = encrypted.as_deref().unwrap_or(after_comp);
                        encode_record_into(
                            &mut state.write_buf,
                            operation,
                            key.as_bytes(),
                            payload_bytes,
                            expires_at_ms,
                        )?;
                        expires_at_ms
                    }
                    BatchOp::Delete { key } => {
                        encode_record_into(
                            &mut state.write_buf,
                            OP_DELETE,
                            key.as_bytes(),
                            &[],
                            None,
                        )?;
                        None
                    }
                };
                record_meta.push((
                    (state.write_buf.len() - record_start) as u64,
                    expires_at_ms,
                ));
            }
            let total_bytes = state.write_buf.len() as u64;
            if state.active_size > FILE_HEADER_SIZE
                && state.active_size.saturating_add(total_bytes) > self.config.max_segment_bytes
            {
                state.rotate_segment()?;
            }

            let base_offset = state.active_file.seek(SeekFrom::End(0))?;
            let mut current_offset = base_offset;
            let mut staged = Vec::with_capacity(record_meta.len());
            for (record_size, expires_at_ms) in record_meta {
                staged.push((current_offset, record_size, expires_at_ms));
                current_offset += record_size;
            }

            {
                let EngineState { active_file, write_buf, .. } = &mut *state;
                active_file.write_all(write_buf)?;
            }
            state.active_size = current_offset;
            state.write_generation = state
                .write_generation
                .saturating_add(batch.ops.len() as u64);
            state.maybe_sync(true)?;

            let segment_id = state.active_id;
            for ((offset, record_size, expires_at_ms), op) in
                staged.into_iter().zip(&batch.ops)
            {
                match op {
                    BatchOp::Put { key, .. } => {
                        state.cache.invalidate(key.as_bytes());
                        state.index.insert(
                            key.as_bytes().to_vec(),
                            SegmentedIndexEntry {
                                segment_id,
                                offset,
                                record_size,
                                expires_at_ms,
                            },
                        );
                    }
                    BatchOp::Delete { key } => {
                        state.cache.invalidate(key.as_bytes());
                        state.index.remove(key.as_bytes());
                    }
                }
            }

            self.config
                .auto_compact_threshold
                .is_some_and(|threshold| state.sealed_ids.len() >= threshold)
        };

        self.sync_cv.notify_all();

        if should_auto_compact {
            self.start_background_compaction();
        }
        Ok(())
    }

    pub fn get(&self, key: &str) -> io::Result<Option<String>> {
        let mut state = self.state.lock().expect("engine mutex poisoned");
        let Some(&entry) = state.index.get(key.as_bytes()) else {
            return Ok(None);
        };
        let now = now_ms();
        if is_expired(entry.expires_at_ms, now) {
            state.index.remove(key.as_bytes());
            state.cache.invalidate(key.as_bytes());
            return Ok(None);
        }
        if let Some(cached) = state.cache.get(key.as_bytes(), now) {
            return Ok(Some(cached.to_string()));
        }
        let value = state.read_value(entry, key.as_bytes())?;
        state
            .cache
            .insert(key.as_bytes().to_vec(), value.clone(), entry.expires_at_ms);
        Ok(Some(value))
    }

    /// Retrieve raw binary bytes stored under `key`.
    pub fn get_bytes(&self, key: &str) -> io::Result<Option<Vec<u8>>> {
        let mut state = self.state.lock().expect("engine mutex poisoned");
        let Some(&entry) = state.index.get(key.as_bytes()) else {
            return Ok(None);
        };
        let now = now_ms();
        if is_expired(entry.expires_at_ms, now) {
            state.index.remove(key.as_bytes());
            state.cache.invalidate(key.as_bytes());
            return Ok(None);
        }
        let bytes = state.read_bytes(entry, key.as_bytes())?;
        Ok(Some(bytes))
    }

    /// Fetch multiple keys under a single lock acquisition, reusing the read buffer and cache.
    pub fn get_many<S: AsRef<str>>(&self, keys: &[S]) -> io::Result<Vec<Option<String>>> {
        let mut state = self.state.lock().expect("engine mutex poisoned");
        let now = now_ms();
        let mut results = Vec::with_capacity(keys.len());

        for key_ref in keys {
            let key = key_ref.as_ref();
            let Some(&entry) = state.index.get(key.as_bytes()) else {
                results.push(None);
                continue;
            };
            if is_expired(entry.expires_at_ms, now) {
                state.index.remove(key.as_bytes());
                state.cache.invalidate(key.as_bytes());
                results.push(None);
                continue;
            }
            if let Some(cached) = state.cache.get(key.as_bytes(), now) {
                results.push(Some(cached.to_string()));
                continue;
            }
            let value = state.read_value(entry, key.as_bytes())?;
            state
                .cache
                .insert(key.as_bytes().to_vec(), value.clone(), entry.expires_at_ms);
            results.push(Some(value));
        }

        Ok(results)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        let state = self.state.lock().expect("engine mutex poisoned");
        let now = now_ms();
        state
            .index
            .get(key.as_bytes())
            .is_some_and(|entry| !is_expired(entry.expires_at_ms, now))
    }

    pub fn ttl(&self, key: &str) -> Option<Duration> {
        let state = self.state.lock().expect("engine mutex poisoned");
        let now = now_ms();
        let entry = state.index.get(key.as_bytes())?;
        let expires_at = entry.expires_at_ms?;
        if now >= expires_at {
            None
        } else {
            Some(Duration::from_millis(expires_at - now))
        }
    }

    pub fn len(&self) -> usize {
        let state = self.state.lock().expect("engine mutex poisoned");
        let now = now_ms();
        state
            .index
            .values()
            .filter(|entry| !is_expired(entry.expires_at_ms, now))
            .count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn keys(&self) -> Vec<String> {
        let state = self.state.lock().expect("engine mutex poisoned");
        let now = now_ms();
        let mut keys: Vec<String> = state
            .index
            .iter()
            .filter(|(_, entry)| !is_expired(entry.expires_at_ms, now))
            .filter_map(|(k, _)| String::from_utf8(k.clone()).ok())
            .collect();
        keys.sort();
        keys
    }

    pub fn scan_prefix(&self, prefix: &str) -> io::Result<Vec<(String, String)>> {
        let mut state = self.state.lock().expect("engine mutex poisoned");
        let now = now_ms();
        let prefix_bytes = prefix.as_bytes();
        let mut expired = Vec::new();
        let mut matches = Vec::new();

        for (k, entry) in &state.index {
            if is_expired(entry.expires_at_ms, now) {
                expired.push(k.clone());
            } else if k.starts_with(prefix_bytes) {
                matches.push((k.clone(), *entry));
            }
        }
        for k in expired {
            state.index.remove(&k);
        }
        matches.sort_by(|a, b| a.0.cmp(&b.0));

        let mut results = Vec::with_capacity(matches.len());
        for (key_bytes, entry) in matches {
            let value = state.read_value(entry, &key_bytes)?;
            let key = String::from_utf8(key_bytes)
                .map_err(|error| io::Error::new(ErrorKind::InvalidData, error))?;
            results.push((key, value));
        }
        Ok(results)
    }

    pub fn sync(&self) -> io::Result<()> {
        let mut state = self.state.lock().expect("engine mutex poisoned");
        state.sync_active()
    }

    pub fn segment_count(&self) -> usize {
        let state = self.state.lock().expect("engine mutex poisoned");
        state.sealed_ids.len() + 1
    }

    pub fn sealed_segment_count(&self) -> usize {
        let state = self.state.lock().expect("engine mutex poisoned");
        state.sealed_ids.len()
    }

    pub fn stats(&self) -> io::Result<StorageStats> {
        let state = self.state.lock().expect("engine mutex poisoned");
        let now = now_ms();
        let mut file_size = state.active_file.metadata()?.len();
        for &seg_id in &state.sealed_ids {
            file_size += fs::metadata(segment_path(&state.dir, seg_id))?.len();
        }

        let mut live_keys = 0usize;
        let mut live_payload_bytes = 0u64;
        for entry in state.index.values() {
            if !is_expired(entry.expires_at_ms, now) {
                live_keys += 1;
                live_payload_bytes = live_payload_bytes.saturating_add(entry.record_size);
            }
        }

        let header_bytes = FILE_HEADER_SIZE * (state.sealed_ids.len() as u64 + 1);
        let live_bytes = header_bytes.saturating_add(live_payload_bytes);
        let reclaimable_bytes = file_size.saturating_sub(live_bytes);

        Ok(StorageStats {
            live_keys,
            file_size,
            live_bytes,
            reclaimable_bytes,
        })
    }

    pub fn is_compacting(&self) -> bool {
        self.compaction_in_progress.load(Ordering::Acquire)
    }

    /// Start background compaction of all currently sealed segments.
    ///
    /// Returns `false` if a compaction is already running or there are no sealed
    /// segments to compact.
    pub fn start_background_compaction(&self) -> bool {
        let mut bg_handle = self.bg_handle.lock().expect("compaction handle mutex poisoned");
        if let Some(handle) = bg_handle.as_ref()
            && handle.is_finished()
        {
            let _ = bg_handle.take().expect("checked").join();
        }

        if self
            .compaction_in_progress
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return false;
        }

        let has_sealed = {
            let state = self.state.lock().expect("engine mutex poisoned");
            !state.sealed_ids.is_empty()
        };
        if !has_sealed {
            self.compaction_in_progress.store(false, Ordering::Release);
            return false;
        }

        let state_arc = Arc::clone(&self.state);
        let flag = Arc::clone(&self.compaction_in_progress);
        let handle = thread::spawn(move || {
            let result = run_sealed_compaction(&state_arc);
            flag.store(false, Ordering::Release);
            result
        });

        *bg_handle = Some(handle);
        true
    }

    /// Wait for any in-flight background compaction to finish and return its result.
    pub fn wait_for_compaction(&self) -> Option<io::Result<CompactionStats>> {
        self.bg_handle.lock().expect("compaction handle mutex poisoned").take().map(|handle| {
            handle
                .join()
                .unwrap_or_else(|_| Err(io::Error::other("compaction thread panicked")))
        })
    }

    /// Compact all sealed segments synchronously (or wait for an in-flight
    /// background compaction to complete).
    pub fn compact(&self) -> io::Result<CompactionStats> {
        if let Some(result) = self.wait_for_compaction() {
            return result;
        }
        run_sealed_compaction(&self.state)
    }
}

impl Drop for SegmentedStorageEngine {
    fn drop(&mut self) {
        if let Ok(bg_handle) = self.bg_handle.get_mut()
            && let Some(handle) = bg_handle.take()
        {
            let _ = handle.join();
        }
        if let Ok(mut state) = self.state.lock() {
            let _ = state.sync_active();
        }
    }
}

fn run_sealed_compaction(state_arc: &Arc<Mutex<EngineState>>) -> io::Result<CompactionStats> {
    // Phase 1: snapshot sealed segment IDs and candidate live records under brief lock.
    let (dir, target_segments, candidates) = {
        let state = state_arc.lock().expect("engine mutex poisoned");
        if state.sealed_ids.is_empty() {
            return Ok(CompactionStats {
                records_kept: 0,
                bytes_before: 0,
                bytes_after: 0,
            });
        }

        let target_set: HashSet<u64> = state.sealed_ids.iter().copied().collect();
        let now = now_ms();
        let mut candidates: Vec<(Vec<u8>, SegmentedIndexEntry)> = state
            .index
            .iter()
            .filter(|(_, entry)| {
                target_set.contains(&entry.segment_id) && !is_expired(entry.expires_at_ms, now)
            })
            .map(|(k, e)| (k.clone(), *e))
            .collect();
        candidates.sort_by_key(|(_, e)| (e.segment_id, e.offset));

        (state.dir.clone(), state.sealed_ids.clone(), candidates)
    };

    let mut bytes_before = 0u64;
    for &seg_id in &target_segments {
        bytes_before += fs::metadata(segment_path(&dir, seg_id))?.len();
    }

    // Phase 2: read from immutable sealed segments and write compacted file without holding lock.
    let compacted_id = target_segments[0];
    let temp_path = dir.join("compact.tmp");
    let mut compacted_records = Vec::new();
    let mut bytes_after = 0u64;

    if !candidates.is_empty() {
        let write_result = (|| -> io::Result<u64> {
            let mut temp_file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(true)
                .open(&temp_path)?;
            temp_file.write_all(FILE_MAGIC)?;
            temp_file.write_all(&FILE_VERSION.to_le_bytes())?;

            let mut offset = FILE_HEADER_SIZE;
            let mut open_seg: Option<(u64, File)> = None;

            for (key_bytes, entry) in &candidates {
                if open_seg.as_ref().is_none_or(|(id, _)| *id != entry.segment_id) {
                    let file = File::open(segment_path(&dir, entry.segment_id))?;
                    open_seg = Some((entry.segment_id, file));
                }
                let (_, seg_file) = open_seg.as_mut().expect("opened");
                let value = read_record_bytes(seg_file, entry.offset, key_bytes)?;
                let operation = if entry.expires_at_ms.is_some() {
                    OP_PUT_TTL
                } else {
                    OP_PUT
                };
                let record = encode_record(
                    operation,
                    key_bytes,
                    &value,
                    entry.expires_at_ms,
                )?;
                let record_size = record.len() as u64;
                temp_file.write_all(&record)?;
                compacted_records.push((
                    key_bytes.clone(),
                    SegmentedIndexEntry {
                        segment_id: compacted_id,
                        offset,
                        record_size,
                        expires_at_ms: entry.expires_at_ms,
                    },
                ));
                offset += record_size;
            }

            temp_file.sync_all()?;
            Ok(temp_file.metadata()?.len())
        })();

        match write_result {
            Ok(len) => bytes_after = len,
            Err(err) => {
                let _ = fs::remove_file(&temp_path);
                return Err(err);
            }
        }
    }

    // Phase 3: atomically swap segment files and update index entries that were not overwritten.
    let target_set: HashSet<u64> = target_segments.iter().copied().collect();
    let mut state = state_arc.lock().expect("engine mutex poisoned");

    let mut records_kept = 0usize;
    for (key_bytes, new_entry) in compacted_records {
        if let Some(current) = state.index.get(&key_bytes)
            && target_set.contains(&current.segment_id)
        {
            state.index.insert(key_bytes, new_entry);
            records_kept += 1;
        }
    }

    for &seg_id in &target_segments {
        state.sealed_files.remove(&seg_id);
        let _ = fs::remove_file(segment_path(&dir, seg_id));
    }
    state.sealed_ids.retain(|id| !target_set.contains(id));

    if records_kept > 0 {
        let compacted_path = segment_path(&dir, compacted_id);
        fs::rename(&temp_path, &compacted_path)?;
        if let Ok(file) = File::open(&compacted_path) {
            state.sealed_files.insert(compacted_id, file);
        }
        state.sealed_ids.push(compacted_id);
        state.sealed_ids.sort_unstable();
    } else {
        let _ = fs::remove_file(&temp_path);
        bytes_after = 0;
    }

    Ok(CompactionStats {
        records_kept,
        bytes_before,
        bytes_after,
    })
}

fn segment_path(dir: &Path, id: u64) -> PathBuf {
    dir.join(format!("{id:08}.seg"))
}

fn discover_segments(dir: &Path) -> io::Result<Vec<u64>> {
    let mut ids = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if let Some(stem) = name_str.strip_suffix(".seg")
            && let Ok(id) = stem.parse::<u64>()
        {
            ids.push(id);
        }
    }
    ids.sort_unstable();
    Ok(ids)
}

fn recover_segment(
    file: &mut File,
    segment_id: u64,
    allow_torn_tail: bool,
    index: &mut HashMap<Vec<u8>, SegmentedIndexEntry>,
) -> io::Result<()> {
    scan_records(
        file,
        allow_torn_tail,
        |operation, key, offset, record_size, expires_at_ms| {
            match operation {
                OP_PUT | OP_PUT_TTL => {
                    index.insert(
                        key,
                        SegmentedIndexEntry {
                            segment_id,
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
        },
    )
}
