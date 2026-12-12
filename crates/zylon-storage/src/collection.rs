use std::{
    collections::{BTreeSet, HashSet},
    io::{self, ErrorKind},
    path::Path,
    sync::Arc,
    time::Duration,
};

use zylon_core::{
    CompactionStats, SegmentedConfig, SegmentedStorageEngine, StorageStats, WriteBatch,
};

use crate::{
    document::Document,
    id::generate_ulid,
    patch::Patch,
    schema::SchemaValidator,
    tx::Transaction,
};

/// High-level document database backed by `SegmentedStorageEngine`.
pub struct Database {
    engine: SegmentedStorageEngine,
}

impl Database {
    pub fn open(dir: impl AsRef<Path>) -> io::Result<Self> {
        Self::open_with_config(dir, SegmentedConfig::default())
    }

    pub fn open_with_config(dir: impl AsRef<Path>, config: SegmentedConfig) -> io::Result<Self> {
        let engine = SegmentedStorageEngine::open(dir, config)?;
        Ok(Self { engine })
    }

    pub fn collection(&mut self, name: &str) -> io::Result<Collection<'_>> {
        validate_collection_name(name)?;
        Ok(Collection {
            name: name.to_string(),
            engine: &mut self.engine,
            validator: None,
        })
    }

    /// Open a shared, read-only view of a collection for concurrent readers.
    pub fn read_collection(&self, name: &str) -> io::Result<ReadCollection<'_>> {
        validate_collection_name(name)?;
        Ok(ReadCollection {
            name: name.to_string(),
            engine: &self.engine,
        })
    }

    pub fn collection_with_validator(
        &mut self,
        name: &str,
        validator: Arc<dyn SchemaValidator>,
    ) -> io::Result<Collection<'_>> {
        validate_collection_name(name)?;
        Ok(Collection {
            name: name.to_string(),
            engine: &mut self.engine,
            validator: Some(validator),
        })
    }

    /// List distinct collection names that currently contain at least one live document.
    pub fn collections(&self) -> Vec<String> {
        let mut names = BTreeSet::new();
        for key in self.engine.keys() {
            if let Some((col, _)) = key.split_once(':') {
                names.insert(col.to_string());
            }
        }
        names.into_iter().collect()
    }

    pub fn compact(&mut self) -> io::Result<CompactionStats> {
        self.engine.compact()
    }

    pub fn stats(&self) -> io::Result<StorageStats> {
        self.engine.stats()
    }

    pub fn sync(&mut self) -> io::Result<()> {
        self.engine.sync()
    }

    /// Begin a multi-collection ACID transaction with snapshot isolation over uncommitted writes.
    pub fn begin_tx(&mut self) -> Transaction<'_> {
        Transaction::new(&mut self.engine)
    }
}

/// A namespaced collection of JSON-serialized documents with optional schema validation.
pub struct Collection<'a> {
    name: String,
    engine: &'a mut SegmentedStorageEngine,
    validator: Option<Arc<dyn SchemaValidator>>,
}

impl<'a> Collection<'a> {
    pub fn name(&self) -> &str {
        &self.name
    }

    fn doc_key(&self, id: &str) -> io::Result<String> {
        if id.is_empty() {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "Document ID cannot be empty",
            ));
        }
        Ok(format!("{}:{id}", self.name))
    }

    fn blob_key(&self, id: &str) -> io::Result<String> {
        if id.is_empty() {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "Blob ID cannot be empty",
            ));
        }
        Ok(format!("blob:{}:{id}", self.name))
    }

    fn prefix(&self) -> String {
        format!("{}:", self.name)
    }

    fn validate_doc(&self, doc: &Document) -> io::Result<()> {
        if let Some(validator) = &self.validator {
            validator
                .validate(doc)
                .map_err(|msg| io::Error::new(ErrorKind::InvalidInput, msg))?;
        }
        Ok(())
    }

    fn prepare_doc(&self, mut doc: Document) -> io::Result<(String, Document)> {
        let id = match doc.id() {
            Some(existing) if !existing.is_empty() => existing.to_string(),
            Some(_) => {
                return Err(io::Error::new(
                    ErrorKind::InvalidInput,
                    "Document '_id' cannot be empty",
                ));
            }
            None => {
                let generated = generate_ulid();
                doc.insert_field("_id", generated.clone());
                generated
            }
        };
        if doc.version().is_none() {
            doc.insert_field("_version", 1i64);
        }
        self.validate_doc(&doc)?;
        Ok((id, doc))
    }

    /// Insert a new document, auto-generating a ULID `_id` if not already set.
    /// Returns `ErrorKind::AlreadyExists` if a document with the same `_id` exists.
    pub fn insert(&mut self, doc: Document) -> io::Result<Document> {
        let (id, doc) = self.prepare_doc(doc)?;
        let key = self.doc_key(&id)?;
        if self.engine.contains_key(&key) {
            return Err(io::Error::new(
                ErrorKind::AlreadyExists,
                format!("Document '{id}' already exists in collection '{}'", self.name),
            ));
        }
        self.engine.put(&key, &doc.to_json())?;
        Ok(doc)
    }

    /// Insert multiple documents using one storage batch and one durability sync.
    pub fn insert_many(&mut self, docs: Vec<Document>) -> io::Result<Vec<Document>> {
        let mut batch = WriteBatch::new();
        let mut ids = HashSet::with_capacity(docs.len());
        let mut saved_docs = Vec::with_capacity(docs.len());
        for doc in docs {
            let (id, doc) = self.prepare_doc(doc)?;
            if !ids.insert(id.clone()) {
                return Err(io::Error::new(
                    ErrorKind::AlreadyExists,
                    format!("Duplicate document '{id}' in insert batch"),
                ));
            }
            let key = self.doc_key(&id)?;
            if self.engine.contains_key(&key) {
                return Err(io::Error::new(
                    ErrorKind::AlreadyExists,
                    format!("Document '{id}' already exists in collection '{}'", self.name),
                ));
            }
            batch.put(key, doc.to_json());
            saved_docs.push(doc);
        }
        self.engine.apply_batch(batch)?;
        Ok(saved_docs)
    }

    /// Insert a new document with a TTL, auto-generating `_id` if not set.
    pub fn insert_with_ttl(&mut self, doc: Document, ttl: Duration) -> io::Result<Document> {
        let (id, doc) = self.prepare_doc(doc)?;
        let key = self.doc_key(&id)?;
        if self.engine.contains_key(&key) {
            return Err(io::Error::new(
                ErrorKind::AlreadyExists,
                format!("Document '{id}' already exists in collection '{}'", self.name),
            ));
        }
        self.engine.put_with_ttl(&key, &doc.to_json(), ttl)?;
        Ok(doc)
    }

    /// Insert or replace a document, auto-generating `_id` if not set.
    pub fn upsert(&mut self, mut doc: Document) -> io::Result<Document> {
        let id = match doc.id() {
            Some(existing) if !existing.is_empty() => existing.to_string(),
            Some(_) => {
                return Err(io::Error::new(
                    ErrorKind::InvalidInput,
                    "Document '_id' cannot be empty",
                ));
            }
            None => {
                let generated = generate_ulid();
                doc.insert_field("_id", generated.clone());
                generated
            }
        };
        let key = self.doc_key(&id)?;
        let next_version = match self.engine.get(&key)? {
            Some(raw) => {
                let prev = Document::from_json(&raw)
                    .map_err(|err| io::Error::new(ErrorKind::InvalidData, err))?;
                prev.version().unwrap_or(0) + 1
            }
            None => 1,
        };
        doc.insert_field("_version", next_version);
        self.validate_doc(&doc)?;
        self.engine.put(&key, &doc.to_json())?;
        Ok(doc)
    }

    pub fn get(&self, id: &str) -> io::Result<Option<Document>> {
        let Some(raw) = self.get_raw(id)? else {
            return Ok(None);
        };
        let doc = Document::from_json(&raw)
            .map_err(|err| io::Error::new(ErrorKind::InvalidData, err))?;
        Ok(Some(doc))
    }

    /// Return the stored JSON string directly without parsing into a `Document`.
    pub fn get_raw(&self, id: &str) -> io::Result<Option<String>> {
        let key = self.doc_key(id)?;
        self.engine.get(&key)
    }

    /// Batch-fetch multiple documents by ID under a single storage lock.
    pub fn get_many<S: AsRef<str>>(&self, ids: &[S]) -> io::Result<Vec<Option<Document>>> {
        let raw_list = self.get_many_raw(ids)?;
        let mut docs = Vec::with_capacity(raw_list.len());
        for raw_opt in raw_list {
            match raw_opt {
                Some(raw) => {
                    let doc = Document::from_json(&raw)
                        .map_err(|err| io::Error::new(ErrorKind::InvalidData, err))?;
                    docs.push(Some(doc));
                }
                None => docs.push(None),
            }
        }
        Ok(docs)
    }

    /// Batch-fetch raw JSON strings for multiple document IDs under a single storage lock.
    pub fn get_many_raw<S: AsRef<str>>(&self, ids: &[S]) -> io::Result<Vec<Option<String>>> {
        let mut keys = Vec::with_capacity(ids.len());
        for id in ids {
            keys.push(self.doc_key(id.as_ref())?);
        }
        self.engine.get_many(&keys)
    }

    /// Load a document by `id`, apply `mutator`, validate against any schema, and persist.
    pub fn update(
        &mut self,
        id: &str,
        mutator: impl FnOnce(&mut Document),
    ) -> io::Result<Option<Document>> {
        self.update_inner(id, None, mutator)
    }

    /// Optimistically update a document only if its `_version` matches `expected_version`.
    pub fn update_if_version(
        &mut self,
        id: &str,
        expected_version: i64,
        mutator: impl FnOnce(&mut Document),
    ) -> io::Result<Option<Document>> {
        self.update_inner(id, Some(expected_version), mutator)
    }

    fn update_inner(
        &mut self,
        id: &str,
        expected_version: Option<i64>,
        mutator: impl FnOnce(&mut Document),
    ) -> io::Result<Option<Document>> {
        let key = self.doc_key(id)?;
        let Some(raw) = self.engine.get(&key)? else {
            return Ok(None);
        };
        let mut doc = Document::from_json(&raw)
            .map_err(|err| io::Error::new(ErrorKind::InvalidData, err))?;
        let current_version = doc.version().unwrap_or(0);
        if let Some(expected) = expected_version {
            if current_version != expected {
                return Err(version_conflict_error(&self.name, id, expected, current_version));
            }
        }
        mutator(&mut doc);
        doc.insert_field("_id", id);
        doc.insert_field("_version", current_version + 1);
        self.validate_doc(&doc)?;
        self.engine.put(&key, &doc.to_json())?;
        Ok(Some(doc))
    }

    /// Apply a partial [`Patch`] (`$set`, `$unset`, `$inc`, `$push`) atomically to a document.
    pub fn patch(&mut self, id: &str, patch: &Patch) -> io::Result<Option<Document>> {
        self.patch_inner(id, None, patch)
    }

    /// Optimistically apply a [`Patch`] only if `_version` matches `expected_version`.
    pub fn patch_if_version(
        &mut self,
        id: &str,
        expected_version: i64,
        patch: &Patch,
    ) -> io::Result<Option<Document>> {
        self.patch_inner(id, Some(expected_version), patch)
    }

    fn patch_inner(
        &mut self,
        id: &str,
        expected_version: Option<i64>,
        patch: &Patch,
    ) -> io::Result<Option<Document>> {
        let key = self.doc_key(id)?;
        let Some(raw) = self.engine.get(&key)? else {
            return Ok(None);
        };
        let mut doc = Document::from_json(&raw)
            .map_err(|err| io::Error::new(ErrorKind::InvalidData, err))?;
        let current_version = doc.version().unwrap_or(0);
        if let Some(expected) = expected_version {
            if current_version != expected {
                return Err(version_conflict_error(&self.name, id, expected, current_version));
            }
        }
        patch
            .apply(&mut doc)
            .map_err(|err| io::Error::new(ErrorKind::InvalidInput, err))?;
        doc.insert_field("_id", id);
        doc.insert_field("_version", current_version + 1);
        self.validate_doc(&doc)?;
        self.engine.put(&key, &doc.to_json())?;
        Ok(Some(doc))
    }

    pub fn delete(&mut self, id: &str) -> io::Result<bool> {
        let key = self.doc_key(id)?;
        let existed = self.engine.contains_key(&key);
        if existed {
            self.engine.delete(&key)?;
        }
        Ok(existed)
    }

    /// Store raw binary data (e.g., world chunks, replays, thumbnails) under `id`.
    pub fn put_blob(&mut self, id: &str, data: &[u8]) -> io::Result<()> {
        let key = self.blob_key(id)?;
        self.engine.put_bytes(&key, data)
    }

    /// Store raw binary data under `id` with an expiration TTL.
    pub fn put_blob_with_ttl(&mut self, id: &str, data: &[u8], ttl: Duration) -> io::Result<()> {
        let key = self.blob_key(id)?;
        self.engine.put_bytes_with_ttl(&key, data, ttl)
    }

    /// Retrieve raw binary data stored under `id`.
    pub fn get_blob(&self, id: &str) -> io::Result<Option<Vec<u8>>> {
        let key = self.blob_key(id)?;
        self.engine.get_bytes(&key)
    }

    /// Delete a binary blob stored under `id`.
    pub fn delete_blob(&mut self, id: &str) -> io::Result<bool> {
        let key = self.blob_key(id)?;
        let existed = self.engine.contains_key(&key);
        if existed {
            self.engine.delete(&key)?;
        }
        Ok(existed)
    }

    /// Optimistically delete a document only if its `_version` matches `expected_version`.
    pub fn delete_if_version(&mut self, id: &str, expected_version: i64) -> io::Result<bool> {
        let key = self.doc_key(id)?;
        let Some(raw) = self.engine.get(&key)? else {
            return Ok(false);
        };
        let doc = Document::from_json(&raw)
            .map_err(|err| io::Error::new(ErrorKind::InvalidData, err))?;
        let current_version = doc.version().unwrap_or(0);
        if current_version != expected_version {
            return Err(version_conflict_error(&self.name, id, expected_version, current_version));
        }
        self.engine.delete(&key)?;
        Ok(true)
    }

    pub fn contains(&self, id: &str) -> bool {
        self.doc_key(id)
            .is_ok_and(|key| self.engine.contains_key(&key))
    }

    pub fn ttl(&self, id: &str) -> io::Result<Option<Duration>> {
        let key = self.doc_key(id)?;
        Ok(self.engine.ttl(&key))
    }

    pub fn ids(&self) -> Vec<String> {
        let prefix = self.prefix();
        self.engine
            .keys()
            .into_iter()
            .filter_map(|k| k.strip_prefix(&prefix).map(str::to_string))
            .collect()
    }

    pub fn count(&self) -> usize {
        self.ids().len()
    }

    pub fn all(&self) -> io::Result<Vec<Document>> {
        let prefix = self.prefix();
        let pairs = self.engine.scan_prefix(&prefix)?;
        let mut docs = Vec::with_capacity(pairs.len());
        for (_, raw) in pairs {
            let doc = Document::from_json(&raw)
                .map_err(|err| io::Error::new(ErrorKind::InvalidData, err))?;
            docs.push(doc);
        }
        Ok(docs)
    }

    /// Delete all documents in this collection and return how many were removed.
    pub fn drop_collection(&mut self) -> io::Result<usize> {
        let prefix = self.prefix();
        let keys: Vec<String> = self
            .engine
            .keys()
            .into_iter()
            .filter(|k| k.starts_with(&prefix))
            .collect();
        let count = keys.len();
        if count == 0 {
            return Ok(0);
        }
        let mut batch = WriteBatch::new();
        for k in keys {
            batch.delete(k);
        }
        self.engine.apply_batch(batch)?;
        Ok(count)
    }
}

pub(crate) fn validate_collection_name(name: &str) -> io::Result<()> {
    if name.is_empty() || name.contains(':') {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "Collection name must be non-empty and cannot contain ':'",
        ));
    }
    Ok(())
}

/// Shared read-only document source implemented by both [`Collection`] and [`ReadCollection`].
pub trait DocumentSource {
    fn get_many_docs(&self, ids: &[&str]) -> io::Result<Vec<Option<Document>>>;
    fn all_docs(&self) -> io::Result<Vec<Document>>;
}

impl DocumentSource for Collection<'_> {
    fn get_many_docs(&self, ids: &[&str]) -> io::Result<Vec<Option<Document>>> {
        self.get_many(ids)
    }

    fn all_docs(&self) -> io::Result<Vec<Document>> {
        self.all()
    }
}

/// Read-only handle to a namespaced collection, allowing concurrent reads via `&Database`.
pub struct ReadCollection<'a> {
    name: String,
    engine: &'a SegmentedStorageEngine,
}

impl<'a> ReadCollection<'a> {
    pub fn name(&self) -> &str {
        &self.name
    }

    fn doc_key(&self, id: &str) -> io::Result<String> {
        if id.is_empty() {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "Document ID cannot be empty",
            ));
        }
        Ok(format!("{}:{id}", self.name))
    }

    fn blob_key(&self, id: &str) -> io::Result<String> {
        if id.is_empty() {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "Blob ID cannot be empty",
            ));
        }
        Ok(format!("blob:{}:{id}", self.name))
    }

    fn prefix(&self) -> String {
        format!("{}:", self.name)
    }

    pub fn get(&self, id: &str) -> io::Result<Option<Document>> {
        let Some(raw) = self.get_raw(id)? else {
            return Ok(None);
        };
        let doc = Document::from_json(&raw)
            .map_err(|err| io::Error::new(ErrorKind::InvalidData, err))?;
        Ok(Some(doc))
    }

    pub fn get_raw(&self, id: &str) -> io::Result<Option<String>> {
        let key = self.doc_key(id)?;
        self.engine.get(&key)
    }

    /// Retrieve raw binary data stored under `id`.
    pub fn get_blob(&self, id: &str) -> io::Result<Option<Vec<u8>>> {
        let key = self.blob_key(id)?;
        self.engine.get_bytes(&key)
    }

    pub fn get_many<S: AsRef<str>>(&self, ids: &[S]) -> io::Result<Vec<Option<Document>>> {
        let raw_list = self.get_many_raw(ids)?;
        let mut docs = Vec::with_capacity(raw_list.len());
        for raw_opt in raw_list {
            match raw_opt {
                Some(raw) => {
                    let doc = Document::from_json(&raw)
                        .map_err(|err| io::Error::new(ErrorKind::InvalidData, err))?;
                    docs.push(Some(doc));
                }
                None => docs.push(None),
            }
        }
        Ok(docs)
    }

    pub fn get_many_raw<S: AsRef<str>>(&self, ids: &[S]) -> io::Result<Vec<Option<String>>> {
        let mut keys = Vec::with_capacity(ids.len());
        for id in ids {
            keys.push(self.doc_key(id.as_ref())?);
        }
        self.engine.get_many(&keys)
    }

    pub fn contains(&self, id: &str) -> bool {
        self.doc_key(id)
            .is_ok_and(|key| self.engine.contains_key(&key))
    }

    pub fn ttl(&self, id: &str) -> io::Result<Option<Duration>> {
        let key = self.doc_key(id)?;
        Ok(self.engine.ttl(&key))
    }

    pub fn ids(&self) -> Vec<String> {
        let prefix = self.prefix();
        self.engine
            .keys()
            .into_iter()
            .filter_map(|k| k.strip_prefix(&prefix).map(str::to_string))
            .collect()
    }

    pub fn count(&self) -> usize {
        self.ids().len()
    }

    pub fn all(&self) -> io::Result<Vec<Document>> {
        let prefix = self.prefix();
        let pairs = self.engine.scan_prefix(&prefix)?;
        let mut docs = Vec::with_capacity(pairs.len());
        for (_, raw) in pairs {
            let doc = Document::from_json(&raw)
                .map_err(|err| io::Error::new(ErrorKind::InvalidData, err))?;
            docs.push(doc);
        }
        Ok(docs)
    }
}

impl DocumentSource for ReadCollection<'_> {
    fn get_many_docs(&self, ids: &[&str]) -> io::Result<Vec<Option<Document>>> {
        self.get_many(ids)
    }

    fn all_docs(&self) -> io::Result<Vec<Document>> {
        self.all()
    }
}

pub(crate) fn version_conflict_error(
    collection: &str,
    id: &str,
    expected: i64,
    actual: i64,
) -> io::Error {
    io::Error::new(
        ErrorKind::InvalidInput,
        format!(
            "VERSION_CONFLICT: Document '{id}' in collection '{collection}' has version {actual}, expected {expected}"
        ),
    )
}
