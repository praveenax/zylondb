use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    time::Duration,
};

use zylon_core::{SegmentedConfig, SyncPolicy};
use zylon_index::{DistanceMetric, IndexDefinition, IndexError, IndexManager, extract_vector};
use zylon_query::{
    Filter, GraphTraversal, Query, SortOrder, TraversalDirection, where_field,
};
use zylon_storage::{Database, Document, Patch, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeError {
    pub code: &'static str,
    pub message: String,
}

impl BridgeError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn from_io(err: &io::Error) -> Self {
        if err.to_string().starts_with("VERSION_CONFLICT:") {
            return Self::new("VERSION_CONFLICT", err.to_string());
        }
        let code = match err.kind() {
            ErrorKind::WouldBlock => "LOCKED",
            ErrorKind::NotFound => "NOT_FOUND",
            ErrorKind::AlreadyExists => "ALREADY_EXISTS",
            ErrorKind::InvalidInput => "INVALID_INPUT",
            ErrorKind::InvalidData => "CORRUPT_DATA",
            _ => "IO_ERROR",
        };
        Self::new(code, err.to_string())
    }

    pub fn from_index(err: &IndexError) -> Self {
        let code = match err {
            IndexError::UniqueViolation { .. } => "UNIQUE_VIOLATION",
            IndexError::IndexAlreadyExists(_) => "ALREADY_EXISTS",
            IndexError::IndexNotFound(_) => "NOT_FOUND",
            IndexError::UnsupportedRangeQuery(_) | IndexError::InvalidDefinition(_) => {
                "INVALID_INPUT"
            }
        };
        Self::new(code, err.to_string())
    }
}

pub struct NativeEngine {
    dir: PathBuf,
    db: Option<Database>,
    indexes: HashMap<String, IndexManager>,
}

impl NativeEngine {
    pub fn open(path: &str) -> Result<Self, BridgeError> {
        let db = Database::open(path).map_err(|e| BridgeError::from_io(&e))?;
        let dir = PathBuf::from(path);
        let indexes = load_all_indexes(&dir).map_err(|e| BridgeError::from_io(&e))?;
        Ok(Self {
            dir,
            db: Some(db),
            indexes,
        })
    }

    pub fn open_with_config(path: &str, config_json: &str) -> Result<Self, BridgeError> {
        let val = Value::from_json(config_json)
            .map_err(|e| BridgeError::new("INVALID_INPUT", e.to_string()))?;
        let mut config = SegmentedConfig::default();

        if let Some(obj) = val.as_object() {
            if let Some(max_bytes) = obj.get("maxSegmentBytes").and_then(Value::as_i64) {
                if max_bytes > 0 {
                    config.max_segment_bytes = max_bytes as u64;
                }
            }
            if let Some(threshold) = obj.get("autoCompactThreshold") {
                if threshold.is_null() {
                    config.auto_compact_threshold = None;
                } else if let Some(n) = threshold.as_i64() {
                    if n > 0 {
                        config.auto_compact_threshold = Some(n as usize);
                    }
                }
            }
            if let Some(compression) = obj.get("compression").and_then(Value::as_bool) {
                config.compression = compression;
            }
            if let Some(hex_key) = obj.get("encryptionKeyHex").and_then(Value::as_str) {
                config.encryption_key = Some(parse_hex_key_32(hex_key)?);
            }
            if let Some(policy) = obj.get("syncPolicy").and_then(Value::as_str) {
                config.sync_policy = match policy {
                    "always" => SyncPolicy::Always,
                    "batch" => SyncPolicy::Batch,
                    "never" => SyncPolicy::Never,
                    "periodic" => {
                        let ms = obj
                            .get("syncIntervalMs")
                            .and_then(Value::as_i64)
                            .unwrap_or(1000)
                            .max(1) as u64;
                        SyncPolicy::Periodic(std::time::Duration::from_millis(ms))
                    }
                    _ => {
                        return Err(BridgeError::new(
                            "INVALID_INPUT",
                            format!("Unknown syncPolicy '{policy}'"),
                        ))
                    }
                };
            }
        }

        let db = Database::open_with_config(path, config).map_err(|e| BridgeError::from_io(&e))?;
        let dir = PathBuf::from(path);
        let indexes = load_all_indexes(&dir).map_err(|e| BridgeError::from_io(&e))?;
        Ok(Self {
            dir,
            db: Some(db),
            indexes,
        })
    }

    /// Store raw binary data directly without JSON serialization overhead.
    pub fn put_blob(&mut self, collection: &str, id: &str, data: &[u8]) -> Result<(), BridgeError> {
        let db = self.db_mut()?;
        let mut col = db.collection(collection).map_err(|e| BridgeError::from_io(&e))?;
        col.put_blob(id, data).map_err(|e| BridgeError::from_io(&e))
    }

    /// Retrieve raw binary data directly without JSON serialization overhead.
    pub fn get_blob(&self, collection: &str, id: &str) -> Result<Option<Vec<u8>>, BridgeError> {
        let db = self.db()?;
        let col = db.read_collection(collection).map_err(|e| BridgeError::from_io(&e))?;
        col.get_blob(id).map_err(|e| BridgeError::from_io(&e))
    }

    /// Delete raw binary data directly.
    pub fn delete_blob(&mut self, collection: &str, id: &str) -> Result<bool, BridgeError> {
        let db = self.db_mut()?;
        let mut col = db.collection(collection).map_err(|e| BridgeError::from_io(&e))?;
        col.delete_blob(id).map_err(|e| BridgeError::from_io(&e))
    }

    pub fn close(&mut self) -> Result<(), BridgeError> {
        if let Some(mut db) = self.db.take() {
            save_all_indexes(&self.dir, &self.indexes).map_err(|e| BridgeError::from_io(&e))?;
            db.sync().map_err(|e| BridgeError::from_io(&e))?;
        }
        Ok(())
    }

    fn db(&self) -> Result<&Database, BridgeError> {
        self.db
            .as_ref()
            .ok_or_else(|| BridgeError::new("CLOSED", "Database is closed"))
    }

    fn db_mut(&mut self) -> Result<&mut Database, BridgeError> {
        self.db
            .as_mut()
            .ok_or_else(|| BridgeError::new("CLOSED", "Database is closed"))
    }

    /// Returns `true` if `op` only reads state and can run concurrently under a shared lock.
    pub fn is_read_op(op: &str) -> bool {
        matches!(
            op,
            "get" | "ttl" | "count" | "query" | "explain" | "traverse" | "stats" | "collections"
        )
    }

    /// Execute a read-only operation using only `&self`, enabling concurrent readers.
    pub fn dispatch_read(&self, op: &str, payload_json: &str) -> Result<String, BridgeError> {
        let payload = Value::from_json(payload_json)
            .map_err(|e| BridgeError::new("INVALID_INPUT", e.to_string()))?;

        match op {
            "get" => self.op_get(&payload),
            "ttl" => self.op_ttl(&payload),
            "count" => self.op_count(&payload),
            "query" => self.op_query(&payload),
            "explain" => self.op_explain(&payload),
            "traverse" => self.op_traverse(&payload),
            "stats" => self.op_stats(),
            "collections" => self.op_collections(),
            _ => Err(BridgeError::new(
                "INVALID_INPUT",
                format!("Operation '{op}' requires write access or is unknown"),
            )),
        }
    }

    pub fn dispatch(&mut self, op: &str, payload_json: &str) -> Result<String, BridgeError> {
        let payload = Value::from_json(payload_json)
            .map_err(|e| BridgeError::new("INVALID_INPUT", e.to_string()))?;

        match op {
            "insert" => self.op_insert(&payload),
            "insertMany" => self.op_insert_many(&payload),
            "insertWithTtl" => self.op_insert_with_ttl(&payload),
            "upsert" => self.op_upsert(&payload),
            "patch" => self.op_patch(&payload),
            "commitTx" => self.op_commit_tx(&payload),
            "get" => self.op_get(&payload),
            "ttl" => self.op_ttl(&payload),
            "delete" => self.op_delete(&payload),
            "count" => self.op_count(&payload),
            "createIndex" => self.op_create_index(&payload),
            "checkpointIndexes" => self.op_checkpoint_indexes(),
            "query" => self.op_query(&payload),
            "explain" => self.op_explain(&payload),
            "traverse" => self.op_traverse(&payload),
            "compact" => self.op_compact(),
            "stats" => self.op_stats(),
            "collections" => self.op_collections(),
            _ => Err(BridgeError::new(
                "INVALID_INPUT",
                format!("Unknown operation '{op}'"),
            )),
        }
    }

    fn op_insert(&mut self, payload: &Value) -> Result<String, BridgeError> {
        let col_name = req_str(payload, "collection")?;
        let doc = req_doc(payload, "doc")?;

        let db = self.db.as_mut().ok_or_else(|| BridgeError::new("CLOSED", "Database is closed"))?;
        let mut col = db.collection(col_name).map_err(|e| BridgeError::from_io(&e))?;
        let saved = col.insert(doc).map_err(|e| BridgeError::from_io(&e))?;

        if let Some(idx_mgr) = self.indexes.get_mut(col_name) {
            if let Err(err) = idx_mgr.on_insert(&saved) {
                if let Some(id) = saved.id() {
                    let _ = col.delete(id);
                }
                return Err(BridgeError::from_index(&err));
            }
        }
        Ok(saved.to_json())
    }

    fn op_insert_many(&mut self, payload: &Value) -> Result<String, BridgeError> {
        let col_name = req_str(payload, "collection")?;
        let docs_value = payload
            .as_object()
            .and_then(|m| m.get("docs"))
            .and_then(Value::as_array)
            .ok_or_else(|| BridgeError::new("INVALID_INPUT", "Missing array field 'docs'"))?;
        let docs = docs_value
            .iter()
            .map(|value| {
                Document::from_json(&value.to_json())
                    .map_err(|e| BridgeError::new("INVALID_INPUT", e.to_string()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(indexes) = self.indexes.get(col_name) {
            indexes
                .validate_inserts(&docs)
                .map_err(|e| BridgeError::from_index(&e))?;
        }

        let db = self.db.as_mut().ok_or_else(|| BridgeError::new("CLOSED", "Database is closed"))?;
        let mut col = db.collection(col_name).map_err(|e| BridgeError::from_io(&e))?;
        let saved = col.insert_many(docs).map_err(|e| BridgeError::from_io(&e))?;
        if let Some(indexes) = self.indexes.get_mut(col_name) {
            for doc in &saved {
                indexes
                    .on_insert(doc)
                    .map_err(|e| BridgeError::from_index(&e))?;
            }
        }
        Ok(Value::Array(saved.into_iter().map(Value::from).collect()).to_json())
    }

    fn op_insert_with_ttl(&mut self, payload: &Value) -> Result<String, BridgeError> {
        let col_name = req_str(payload, "collection")?;
        let doc = req_doc(payload, "doc")?;
        let ttl_ms = payload
            .as_object()
            .and_then(|m| m.get("ttlMs"))
            .and_then(Value::as_i64)
            .filter(|&v| v >= 0)
            .ok_or_else(|| BridgeError::new("INVALID_INPUT", "Missing non-negative 'ttlMs'"))?;

        let db = self.db.as_mut().ok_or_else(|| BridgeError::new("CLOSED", "Database is closed"))?;
        let mut col = db.collection(col_name).map_err(|e| BridgeError::from_io(&e))?;
        let saved = col
            .insert_with_ttl(doc, Duration::from_millis(ttl_ms as u64))
            .map_err(|e| BridgeError::from_io(&e))?;

        if let Some(idx_mgr) = self.indexes.get_mut(col_name) {
            if let Err(err) = idx_mgr.on_insert(&saved) {
                if let Some(id) = saved.id() {
                    let _ = col.delete(id);
                }
                return Err(BridgeError::from_index(&err));
            }
        }
        Ok(saved.to_json())
    }

    fn op_upsert(&mut self, payload: &Value) -> Result<String, BridgeError> {
        let col_name = req_str(payload, "collection")?;
        let doc = req_doc(payload, "doc")?;

        let db = self.db.as_mut().ok_or_else(|| BridgeError::new("CLOSED", "Database is closed"))?;
        let mut col = db.collection(col_name).map_err(|e| BridgeError::from_io(&e))?;
        let old_doc = match doc.id() {
            Some(id) => col.get(id).map_err(|e| BridgeError::from_io(&e))?,
            None => None,
        };
        let saved = col.upsert(doc).map_err(|e| BridgeError::from_io(&e))?;

        if let Some(idx_mgr) = self.indexes.get_mut(col_name) {
            let res = match old_doc {
                Some(old) => idx_mgr.on_update(&old, &saved),
                None => idx_mgr.on_insert(&saved),
            };
            if let Err(err) = res {
                return Err(BridgeError::from_index(&err));
            }
        }
        Ok(saved.to_json())
    }

    fn op_patch(&mut self, payload: &Value) -> Result<String, BridgeError> {
        let col_name = req_str(payload, "collection")?;
        let id = req_str(payload, "id")?;
        let patch_val = payload
            .as_object()
            .and_then(|m| m.get("patch"))
            .ok_or_else(|| BridgeError::new("INVALID_INPUT", "Missing 'patch' object"))?;
        let patch = Patch::from_value(patch_val)
            .map_err(|e| BridgeError::new("INVALID_INPUT", e.to_string()))?;
        let expected_version = opt_i64(payload, "expectedVersion")?;

        let db = self.db.as_mut().ok_or_else(|| BridgeError::new("CLOSED", "Database is closed"))?;
        let mut col = db.collection(col_name).map_err(|e| BridgeError::from_io(&e))?;
        let old_doc = col.get(id).map_err(|e| BridgeError::from_io(&e))?;
        let updated = match expected_version {
            Some(ver) => col.patch_if_version(id, ver, &patch),
            None => col.patch(id, &patch),
        }
        .map_err(|e| BridgeError::from_io(&e))?;

        let Some(saved) = updated else {
            return Ok("null".to_string());
        };
        if let (Some(old), Some(idx_mgr)) = (old_doc, self.indexes.get_mut(col_name)) {
            if let Err(err) = idx_mgr.on_update(&old, &saved) {
                let _ = col.upsert(old);
                return Err(BridgeError::from_index(&err));
            }
        }
        Ok(saved.to_json())
    }

    fn op_commit_tx(&mut self, payload: &Value) -> Result<String, BridgeError> {
        let ops = payload
            .as_object()
            .and_then(|m| m.get("ops"))
            .and_then(Value::as_array)
            .ok_or_else(|| BridgeError::new("INVALID_INPUT", "Missing 'ops' array"))?;

        enum IndexChange {
            Insert(String, Document),
            Update(String, Document, Document),
            Delete(String, Document),
        }

        let db = self.db.as_mut().ok_or_else(|| BridgeError::new("CLOSED", "Database is closed"))?;
        let mut tx = db.begin_tx();
        let mut results = Vec::with_capacity(ops.len());
        let mut index_changes = Vec::new();

        for item in ops {
            let kind = req_str(item, "op")?;
            let col_name = req_str(item, "collection")?;
            match kind {
                "insert" => {
                    let doc = req_doc(item, "doc")?;
                    let saved = tx.insert(col_name, doc).map_err(|e| BridgeError::from_io(&e))?;
                    index_changes.push(IndexChange::Insert(col_name.to_string(), saved.clone()));
                    results.push(Value::from(saved));
                }
                "upsert" => {
                    let doc = req_doc(item, "doc")?;
                    let old_doc = match doc.id() {
                        Some(id) => tx.get(col_name, id).map_err(|e| BridgeError::from_io(&e))?,
                        None => None,
                    };
                    let saved = tx.upsert(col_name, doc).map_err(|e| BridgeError::from_io(&e))?;
                    match old_doc {
                        Some(old) => index_changes.push(IndexChange::Update(
                            col_name.to_string(),
                            old,
                            saved.clone(),
                        )),
                        None => {
                            index_changes.push(IndexChange::Insert(col_name.to_string(), saved.clone()))
                        }
                    }
                    results.push(Value::from(saved));
                }
                "patch" => {
                    let id = req_str(item, "id")?;
                    let patch_val = item
                        .as_object()
                        .and_then(|m| m.get("patch"))
                        .ok_or_else(|| BridgeError::new("INVALID_INPUT", "Missing 'patch' object"))?;
                    let patch = Patch::from_value(patch_val)
                        .map_err(|e| BridgeError::new("INVALID_INPUT", e.to_string()))?;
                    let expected_version = opt_i64(item, "expectedVersion")?;
                    let old_doc = tx.get(col_name, id).map_err(|e| BridgeError::from_io(&e))?;
                    let updated = match expected_version {
                        Some(ver) => tx.patch_if_version(col_name, id, ver, &patch),
                        None => tx.patch(col_name, id, &patch),
                    }
                    .map_err(|e| BridgeError::from_io(&e))?;
                    match updated {
                        Some(saved) => {
                            if let Some(old) = old_doc {
                                index_changes.push(IndexChange::Update(
                                    col_name.to_string(),
                                    old,
                                    saved.clone(),
                                ));
                            }
                            results.push(Value::from(saved));
                        }
                        None => results.push(Value::Null),
                    }
                }
                "delete" => {
                    let id = req_str(item, "id")?;
                    let expected_version = opt_i64(item, "expectedVersion")?;
                    let old_doc = tx.get(col_name, id).map_err(|e| BridgeError::from_io(&e))?;
                    let deleted = match expected_version {
                        Some(ver) => tx.delete_if_version(col_name, id, ver),
                        None => tx.delete(col_name, id),
                    }
                    .map_err(|e| BridgeError::from_io(&e))?;
                    if deleted {
                        if let Some(old) = old_doc {
                            index_changes.push(IndexChange::Delete(col_name.to_string(), old));
                        }
                    }
                    results.push(Value::Bool(deleted));
                }
                other => {
                    return Err(BridgeError::new(
                        "INVALID_INPUT",
                        format!("Unknown tx op '{other}'"),
                    ));
                }
            }
        }

        tx.commit().map_err(|e| BridgeError::from_io(&e))?;

        for change in index_changes {
            match change {
                IndexChange::Insert(col, doc) => {
                    if let Some(idx_mgr) = self.indexes.get_mut(&col) {
                        idx_mgr.on_insert(&doc).map_err(|e| BridgeError::from_index(&e))?;
                    }
                }
                IndexChange::Update(col, old, new) => {
                    if let Some(idx_mgr) = self.indexes.get_mut(&col) {
                        idx_mgr
                            .on_update(&old, &new)
                            .map_err(|e| BridgeError::from_index(&e))?;
                    }
                }
                IndexChange::Delete(col, old) => {
                    if let Some(idx_mgr) = self.indexes.get_mut(&col) {
                        idx_mgr.on_delete(&old);
                    }
                }
            }
        }

        Ok(Value::Array(results).to_json())
    }

    fn op_get(&self, payload: &Value) -> Result<String, BridgeError> {
        let col_name = req_str(payload, "collection")?;
        let id = req_str(payload, "id")?;
        let db = self.db()?;
        let col = db.read_collection(col_name).map_err(|e| BridgeError::from_io(&e))?;
        match col.get_raw(id).map_err(|e| BridgeError::from_io(&e))? {
            Some(raw_json) => Ok(raw_json),
            None => Ok("null".to_string()),
        }
    }

    fn op_ttl(&self, payload: &Value) -> Result<String, BridgeError> {
        let col_name = req_str(payload, "collection")?;
        let id = req_str(payload, "id")?;
        let db = self.db()?;
        let col = db.read_collection(col_name).map_err(|e| BridgeError::from_io(&e))?;
        match col.ttl(id).map_err(|e| BridgeError::from_io(&e))? {
            Some(dur) => Ok(dur.as_millis().to_string()),
            None => Ok("null".to_string()),
        }
    }

    fn op_delete(&mut self, payload: &Value) -> Result<String, BridgeError> {
        let col_name = req_str(payload, "collection")?;
        let id = req_str(payload, "id")?;
        let expected_version = opt_i64(payload, "expectedVersion")?;

        let db = self.db.as_mut().ok_or_else(|| BridgeError::new("CLOSED", "Database is closed"))?;
        let mut col = db.collection(col_name).map_err(|e| BridgeError::from_io(&e))?;
        let old_doc = col.get(id).map_err(|e| BridgeError::from_io(&e))?;
        let deleted = match expected_version {
            Some(ver) => col.delete_if_version(id, ver),
            None => col.delete(id),
        }
        .map_err(|e| BridgeError::from_io(&e))?;

        if deleted {
            if let (Some(old), Some(idx_mgr)) = (old_doc, self.indexes.get_mut(col_name)) {
                idx_mgr.on_delete(&old);
            }
        }
        Ok(if deleted { "true" } else { "false" }.to_string())
    }

    fn op_count(&self, payload: &Value) -> Result<String, BridgeError> {
        let col_name = req_str(payload, "collection")?;
        let db = self.db()?;
        let col = db.read_collection(col_name).map_err(|e| BridgeError::from_io(&e))?;
        Ok(col.count().to_string())
    }

    fn op_create_index(&mut self, payload: &Value) -> Result<String, BridgeError> {
        let col_name = req_str(payload, "collection")?;
        let name = req_str(payload, "name")?;
        let kind_str = opt_str(payload, "kind").unwrap_or("btree");
        let unique = payload
            .as_object()
            .and_then(|m| m.get("unique"))
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let fields_arr = payload
            .as_object()
            .and_then(|m| m.get("fields"))
            .and_then(Value::as_array)
            .ok_or_else(|| BridgeError::new("INVALID_INPUT", "Missing 'fields' array"))?;
        let mut fields = Vec::with_capacity(fields_arr.len());
        for item in fields_arr {
            let s = item
                .as_str()
                .ok_or_else(|| BridgeError::new("INVALID_INPUT", "Index field must be string"))?;
            fields.push(s.to_string());
        }

        let db = self.db.as_mut().ok_or_else(|| BridgeError::new("CLOSED", "Database is closed"))?;
        let col = db.collection(col_name).map_err(|e| BridgeError::from_io(&e))?;
        let existing = col.all().map_err(|e| BridgeError::from_io(&e))?;
        let idx_mgr = self.indexes.entry(col_name.to_string()).or_default();

        match kind_str {
            "btree" | "hash" => {
                let def = match kind_str {
                    "btree" => IndexDefinition::btree(name, fields),
                    _ => IndexDefinition::hash(name, fields),
                }
                .unique(unique);
                idx_mgr
                    .create_index(def, &existing)
                    .map_err(|e| BridgeError::from_index(&e))?;
            }
            "vector" => {
                if fields.len() != 1 {
                    return Err(BridgeError::new(
                        "INVALID_INPUT",
                        "Vector index requires exactly 1 field",
                    ));
                }
                let dimensions = opt_i64(payload, "dimensions")?
                    .filter(|&d| d > 0)
                    .ok_or_else(|| {
                        BridgeError::new("INVALID_INPUT", "Vector index requires positive 'dimensions'")
                    })? as usize;
                let metric_str = opt_str(payload, "metric").unwrap_or("cosine");
                let metric = DistanceMetric::from_str(metric_str).ok_or_else(|| {
                    BridgeError::new(
                        "INVALID_INPUT",
                        format!("Unknown vector distance metric '{metric_str}'"),
                    )
                })?;
                idx_mgr
                    .create_vector_index(name, &fields[0], dimensions, metric, &existing)
                    .map_err(|e| BridgeError::from_index(&e))?;
            }
            "fulltext" => {
                if fields.len() != 1 {
                    return Err(BridgeError::new(
                        "INVALID_INPUT",
                        "Full-text index requires exactly 1 field",
                    ));
                }
                idx_mgr
                    .create_fulltext_index(name, &fields[0], &existing)
                    .map_err(|e| BridgeError::from_index(&e))?;
            }
            _ => {
                return Err(BridgeError::new(
                    "INVALID_INPUT",
                    format!("Unknown index kind '{kind_str}'"),
                ))
            }
        }
        save_all_indexes(&self.dir, &self.indexes).map_err(|e| BridgeError::from_io(&e))?;
        Ok("true".to_string())
    }

    fn op_checkpoint_indexes(&mut self) -> Result<String, BridgeError> {
        let _ = self.db()?;
        save_all_indexes(&self.dir, &self.indexes).map_err(|e| BridgeError::from_io(&e))?;
        Ok("true".to_string())
    }

    fn op_query(&self, payload: &Value) -> Result<String, BridgeError> {
        let col_name = req_str(payload, "collection")?;
        let spec = payload
            .as_object()
            .and_then(|m| m.get("spec"))
            .ok_or_else(|| BridgeError::new("INVALID_INPUT", "Missing 'spec' object"))?;
        let query = parse_query(spec)?;

        let idx_mgr = self.indexes.get(col_name);
        let db = self.db()?;
        let col = db.read_collection(col_name).map_err(|e| BridgeError::from_io(&e))?;
        let docs = query
            .execute_with_collection(&col, idx_mgr)
            .map_err(|e| BridgeError::from_io(&e))?;

        let values: Vec<Value> = docs.into_iter().map(Value::from).collect();
        Ok(Value::Array(values).to_json())
    }

    fn op_explain(&self, payload: &Value) -> Result<String, BridgeError> {
        let col_name = req_str(payload, "collection")?;
        let spec = payload
            .as_object()
            .and_then(|m| m.get("spec"))
            .ok_or_else(|| BridgeError::new("INVALID_INPUT", "Missing 'spec' object"))?;
        let query = parse_query(spec)?;
        let idx_mgr = self.indexes.get(col_name);
        let db = self.db()?;
        let col = db.read_collection(col_name).map_err(|e| BridgeError::from_io(&e))?;
        let explained = query.explain(idx_mgr);

        let mut out = BTreeMap::new();
        out.insert("plan".to_string(), Value::String(explained.plan.to_string()));
        out.insert(
            "indexName".to_string(),
            explained
                .index_name
                .map(Value::String)
                .unwrap_or(Value::Null),
        );
        out.insert("collectionCount".to_string(), Value::Int(col.count() as i64));
        Ok(Value::Object(out).to_json())
    }

    fn op_traverse(&self, payload: &Value) -> Result<String, BridgeError> {
        let edge_col_name = req_str(payload, "edgeCollection")?;
        let start_id = req_str(payload, "startId")?;
        let dir_str = opt_str(payload, "direction").unwrap_or("out");
        let direction = TraversalDirection::from_str(dir_str).ok_or_else(|| {
            BridgeError::new(
                "INVALID_INPUT",
                format!("Invalid traversal direction '{dir_str}'"),
            )
        })?;

        let mut traversal = GraphTraversal::new(start_id).direction(direction);
        if let Some(depth) = opt_i64(payload, "maxDepth")? {
            if depth >= 0 {
                traversal = traversal.max_depth(depth as usize);
            }
        }
        if let Some(min_w) = payload
            .as_object()
            .and_then(|m| m.get("minWeight"))
            .and_then(Value::as_f64)
        {
            traversal = traversal.min_weight(min_w);
        }
        if let Some(ts) = opt_i64(payload, "activeAtMs")? {
            traversal = traversal.active_at_ms(ts);
        }
        if let Some(types) = payload
            .as_object()
            .and_then(|m| m.get("edgeTypes"))
            .and_then(Value::as_array)
        {
            let mut set = Vec::with_capacity(types.len());
            for item in types {
                let s = item.as_str().ok_or_else(|| {
                    BridgeError::new("INVALID_INPUT", "edgeTypes entries must be strings")
                })?;
                set.push(s.to_string());
            }
            traversal = traversal.edge_types(set);
        }

        let db = self.db()?;
        let edge_col = db
            .read_collection(edge_col_name)
            .map_err(|e| BridgeError::from_io(&e))?;
        let edge_idx = self.indexes.get(edge_col_name);
        let res = traversal
            .execute(&edge_col, edge_idx)
            .map_err(|e| BridgeError::from_io(&e))?;

        let mut out = BTreeMap::new();
        out.insert("startId".to_string(), Value::String(res.start_id));
        out.insert(
            "nodeIds".to_string(),
            Value::Array(res.node_ids.into_iter().map(Value::String).collect()),
        );
        out.insert(
            "edges".to_string(),
            Value::Array(res.edges.into_iter().map(Value::from).collect()),
        );
        Ok(Value::Object(out).to_json())
    }

    fn op_compact(&mut self) -> Result<String, BridgeError> {
        let db = self.db_mut()?;
        let stats = db.compact().map_err(|e| BridgeError::from_io(&e))?;
        Ok(format!(
            "{{\"recordsKept\":{},\"bytesBefore\":{},\"bytesAfter\":{}}}",
            stats.records_kept, stats.bytes_before, stats.bytes_after
        ))
    }

    fn op_stats(&self) -> Result<String, BridgeError> {
        let db = self.db()?;
        let stats = db.stats().map_err(|e| BridgeError::from_io(&e))?;
        Ok(format!(
            "{{\"liveKeys\":{},\"fileSize\":{},\"liveBytes\":{},\"reclaimableBytes\":{}}}",
            stats.live_keys, stats.file_size, stats.live_bytes, stats.reclaimable_bytes
        ))
    }

    fn op_collections(&self) -> Result<String, BridgeError> {
        let db = self.db()?;
        let names: Vec<Value> = db.collections().into_iter().map(Value::String).collect();
        Ok(Value::Array(names).to_json())
    }
}

fn index_checkpoint_path(dir: &Path) -> PathBuf {
    dir.join("_indexes.json")
}

fn save_all_indexes(dir: &Path, indexes: &HashMap<String, IndexManager>) -> io::Result<()> {
    let path = index_checkpoint_path(dir);
    if indexes.is_empty() {
        return Ok(());
    }
    let mut root = BTreeMap::new();
    for (col, mgr) in indexes {
        root.insert(col.clone(), mgr.to_value());
    }
    let tmp_path = path.with_extension("json.tmp");
    fs::write(&tmp_path, Value::Object(root).to_json())?;
    fs::rename(&tmp_path, &path)?;
    Ok(())
}

fn load_all_indexes(dir: &Path) -> io::Result<HashMap<String, IndexManager>> {
    let path = index_checkpoint_path(dir);
    let raw = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(err) => return Err(err),
    };
    let val = Value::from_json(&raw)
        .map_err(|e| io::Error::new(ErrorKind::InvalidData, e.to_string()))?;
    let obj = val
        .as_object()
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "Expected object in _indexes.json"))?;
    let mut map = HashMap::with_capacity(obj.len());
    for (col, idx_val) in obj {
        map.insert(col.clone(), IndexManager::from_value(idx_val)?);
    }
    Ok(map)
}

fn parse_hex_key_32(hex: &str) -> Result<[u8; 32], BridgeError> {
    let bytes = hex.as_bytes();
    if bytes.len() != 64 {
        return Err(BridgeError::new(
            "INVALID_INPUT",
            "encryptionKeyHex must be exactly 64 hex characters (32 bytes)",
        ));
    }
    let mut key = [0u8; 32];
    for (i, chunk) in bytes.chunks_exact(2).enumerate() {
        let hi = hex_nibble(chunk[0]).ok_or_else(|| {
            BridgeError::new("INVALID_INPUT", "Invalid hex character in encryptionKeyHex")
        })?;
        let lo = hex_nibble(chunk[1]).ok_or_else(|| {
            BridgeError::new("INVALID_INPUT", "Invalid hex character in encryptionKeyHex")
        })?;
        key[i] = (hi << 4) | lo;
    }
    Ok(key)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn req_str<'a>(obj: &'a Value, key: &str) -> Result<&'a str, BridgeError> {
    obj.as_object()
        .and_then(|m| m.get(key))
        .and_then(Value::as_str)
        .ok_or_else(|| BridgeError::new("INVALID_INPUT", format!("Missing string field '{key}'")))
}

fn opt_str<'a>(obj: &'a Value, key: &str) -> Option<&'a str> {
    obj.as_object()
        .and_then(|m| m.get(key))
        .and_then(Value::as_str)
}

fn opt_i64(obj: &Value, key: &str) -> Result<Option<i64>, BridgeError> {
    match obj.as_object().and_then(|m| m.get(key)) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Int(v)) => Ok(Some(*v)),
        Some(_) => Err(BridgeError::new(
            "INVALID_INPUT",
            format!("Field '{key}' must be an integer"),
        )),
    }
}

fn req_doc(obj: &Value, key: &str) -> Result<Document, BridgeError> {
    let val = obj
        .as_object()
        .and_then(|m| m.get(key))
        .ok_or_else(|| BridgeError::new("INVALID_INPUT", format!("Missing object field '{key}'")))?;
    let json = val.to_json();
    Document::from_json(&json).map_err(|e| BridgeError::new("INVALID_INPUT", e.to_string()))
}

fn parse_query(spec: &Value) -> Result<Query, BridgeError> {
    let map = spec
        .as_object()
        .ok_or_else(|| BridgeError::new("INVALID_INPUT", "Query spec must be an object"))?;

    let mut query = Query::new();

    if let Some(filter_val) = map.get("filter") {
        if !filter_val.is_null() {
            query = query.filter(parse_filter(filter_val)?);
        }
    }

    if let Some(sorts) = map.get("sorts").and_then(Value::as_array) {
        for sort_item in sorts {
            let field = req_str(sort_item, "field")?;
            let order_str = opt_str(sort_item, "order").unwrap_or("asc");
            let order = match order_str {
                "asc" => SortOrder::Asc,
                "desc" => SortOrder::Desc,
                _ => {
                    return Err(BridgeError::new(
                        "INVALID_INPUT",
                        format!("Invalid sort order '{order_str}'"),
                    ))
                }
            };
            query = query.sort(field, order);
        }
    }

    if let Some(offset) = map.get("offset").and_then(Value::as_i64) {
        if offset >= 0 {
            query = query.offset(offset as usize);
        }
    }

    if let Some(limit) = map.get("limit").and_then(Value::as_i64) {
        if limit >= 0 {
            query = query.limit(limit as usize);
        }
    }

    if let Some(cursor) = map.get("afterCursor").and_then(Value::as_str) {
        query = query.after_cursor(cursor);
    }

    if let Some(select) = map.get("select").and_then(Value::as_array) {
        let mut fields = Vec::with_capacity(select.len());
        for f in select {
            let s = f
                .as_str()
                .ok_or_else(|| BridgeError::new("INVALID_INPUT", "Select field must be string"))?;
            fields.push(s.to_string());
        }
        query = query.select(fields);
    }

    if let Some(sim) = map.get("similarTo") {
        let field = req_str(sim, "field")?;
        let vec_val = sim
            .as_object()
            .and_then(|m| m.get("vector"))
            .ok_or_else(|| BridgeError::new("INVALID_INPUT", "Missing 'vector' in similarTo"))?;
        let vector = extract_vector(vec_val)
            .ok_or_else(|| BridgeError::new("INVALID_INPUT", "'vector' must be a finite number array"))?;
        let metric_str = opt_str(sim, "metric").unwrap_or("cosine");
        let metric = DistanceMetric::from_str(metric_str).ok_or_else(|| {
            BridgeError::new("INVALID_INPUT", format!("Unknown metric '{metric_str}'"))
        })?;
        query = query.similar_to(field, vector, metric);
    }

    if let Some(ts) = map.get("textSearch") {
        let field = req_str(ts, "field")?;
        let text = req_str(ts, "query")?;
        query = query.search_text(field, text);
    }

    Ok(query)
}

fn parse_filter(val: &Value) -> Result<Filter, BridgeError> {
    let kind = req_str(val, "type")?;
    match kind {
        "field" => {
            let field = req_str(val, "field")?;
            let op = req_str(val, "op")?;
            let target = val
                .as_object()
                .and_then(|m| m.get("value"))
                .cloned()
                .ok_or_else(|| BridgeError::new("INVALID_INPUT", "Missing filter 'value'"))?;
            let cond = where_field(field);
            let filter = match op {
                "eq" => cond.eq(target),
                "ne" => cond.ne(target),
                "gt" => cond.gt(target),
                "gte" => cond.gte(target),
                "lt" => cond.lt(target),
                "lte" => cond.lte(target),
                "contains" => cond.contains(target),
                "in" => {
                    let list = target.as_array().ok_or_else(|| {
                        BridgeError::new("INVALID_INPUT", "'in' operator requires array value")
                    })?;
                    cond.in_list(list.to_vec())
                }
                _ => {
                    return Err(BridgeError::new(
                        "INVALID_INPUT",
                        format!("Unknown comparison operator '{op}'"),
                    ))
                }
            };
            Ok(filter)
        }
        "and" | "or" => {
            let arr = val
                .as_object()
                .and_then(|m| m.get("filters"))
                .and_then(Value::as_array)
                .ok_or_else(|| BridgeError::new("INVALID_INPUT", "Missing 'filters' array"))?;
            let mut parsed = Vec::with_capacity(arr.len());
            for item in arr {
                parsed.push(parse_filter(item)?);
            }
            if kind == "and" {
                Ok(Filter::And(parsed))
            } else {
                Ok(Filter::Or(parsed))
            }
        }
        "not" => {
            let inner = val
                .as_object()
                .and_then(|m| m.get("filter"))
                .ok_or_else(|| BridgeError::new("INVALID_INPUT", "Missing 'filter' in 'not'"))?;
            Ok(Filter::negate(parse_filter(inner)?))
        }
        _ => Err(BridgeError::new(
            "INVALID_INPUT",
            format!("Unknown filter type '{kind}'"),
        )),
    }
}
