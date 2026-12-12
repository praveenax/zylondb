use std::{
    collections::HashMap,
    io::{self, ErrorKind},
    sync::Arc,
    time::Duration,
};

use zylon_core::{SegmentedStorageEngine, WriteBatch};

use crate::{
    collection::{validate_collection_name, version_conflict_error},
    document::Document,
    id::generate_ulid,
    patch::Patch,
    schema::SchemaValidator,
};

#[derive(Debug, Clone)]
enum StagedWrite {
    Put {
        json: String,
        ttl: Option<Duration>,
    },
    Delete,
}

/// Multi-collection ACID transaction with read-your-own-writes isolation.
///
/// All writes are staged in memory and persisted atomically in a single
/// `WriteBatch` when [`Transaction::commit`] is called. Dropping the transaction
/// or calling [`Transaction::rollback`] discards all staged changes.
pub struct Transaction<'a> {
    engine: &'a mut SegmentedStorageEngine,
    staged: HashMap<String, StagedWrite>,
    validators: HashMap<String, Arc<dyn SchemaValidator>>,
}

impl<'a> Transaction<'a> {
    pub(crate) fn new(engine: &'a mut SegmentedStorageEngine) -> Self {
        Self {
            engine,
            staged: HashMap::new(),
            validators: HashMap::new(),
        }
    }

    /// Register an optional schema validator for `collection` within this transaction.
    pub fn with_validator(
        &mut self,
        collection: impl Into<String>,
        validator: Arc<dyn SchemaValidator>,
    ) -> io::Result<&mut Self> {
        let name = collection.into();
        validate_collection_name(&name)?;
        self.validators.insert(name, validator);
        Ok(self)
    }

    fn doc_key(collection: &str, id: &str) -> io::Result<String> {
        validate_collection_name(collection)?;
        if id.is_empty() {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "Document ID cannot be empty",
            ));
        }
        Ok(format!("{collection}:{id}"))
    }

    fn validate_doc(&self, collection: &str, doc: &Document) -> io::Result<()> {
        if let Some(validator) = self.validators.get(collection) {
            validator
                .validate(doc)
                .map_err(|msg| io::Error::new(ErrorKind::InvalidInput, msg))?;
        }
        Ok(())
    }

    fn get_raw_by_key(&self, key: &str) -> io::Result<Option<String>> {
        if let Some(entry) = self.staged.get(key) {
            return Ok(match entry {
                StagedWrite::Put { json, .. } => Some(json.clone()),
                StagedWrite::Delete => None,
            });
        }
        self.engine.get(key)
    }

    fn contains_key(&self, key: &str) -> bool {
        if let Some(entry) = self.staged.get(key) {
            return matches!(entry, StagedWrite::Put { .. });
        }
        self.engine.contains_key(key)
    }

    /// Read a document inside the transaction, reflecting prior uncommitted writes.
    pub fn get(&self, collection: &str, id: &str) -> io::Result<Option<Document>> {
        let key = Self::doc_key(collection, id)?;
        let Some(raw) = self.get_raw_by_key(&key)? else {
            return Ok(None);
        };
        let doc = Document::from_json(&raw)
            .map_err(|err| io::Error::new(ErrorKind::InvalidData, err))?;
        Ok(Some(doc))
    }

    /// Check whether a document exists inside the transaction.
    pub fn contains(&self, collection: &str, id: &str) -> io::Result<bool> {
        let key = Self::doc_key(collection, id)?;
        Ok(self.contains_key(&key))
    }

    /// Stage a new document insert in `collection`.
    pub fn insert(&mut self, collection: &str, doc: Document) -> io::Result<Document> {
        self.insert_inner(collection, doc, None)
    }

    /// Stage a new document insert with TTL in `collection`.
    pub fn insert_with_ttl(
        &mut self,
        collection: &str,
        doc: Document,
        ttl: Duration,
    ) -> io::Result<Document> {
        self.insert_inner(collection, doc, Some(ttl))
    }

    fn insert_inner(
        &mut self,
        collection: &str,
        mut doc: Document,
        ttl: Option<Duration>,
    ) -> io::Result<Document> {
        let id = resolve_doc_id(&mut doc)?;
        let key = Self::doc_key(collection, &id)?;
        if self.contains_key(&key) {
            return Err(io::Error::new(
                ErrorKind::AlreadyExists,
                format!("Document '{id}' already exists in collection '{collection}'"),
            ));
        }
        if doc.version().is_none() {
            doc.insert_field("_version", 1i64);
        }
        self.validate_doc(collection, &doc)?;
        self.staged.insert(
            key,
            StagedWrite::Put {
                json: doc.to_json(),
                ttl,
            },
        );
        Ok(doc)
    }

    /// Stage an insert or replacement in `collection`, incrementing `_version` if it exists.
    pub fn upsert(&mut self, collection: &str, mut doc: Document) -> io::Result<Document> {
        let id = resolve_doc_id(&mut doc)?;
        let key = Self::doc_key(collection, &id)?;
        let next_version = match self.get_raw_by_key(&key)? {
            Some(raw) => {
                let prev = Document::from_json(&raw)
                    .map_err(|err| io::Error::new(ErrorKind::InvalidData, err))?;
                prev.version().unwrap_or(0) + 1
            }
            None => 1,
        };
        doc.insert_field("_version", next_version);
        self.validate_doc(collection, &doc)?;
        self.staged.insert(
            key,
            StagedWrite::Put {
                json: doc.to_json(),
                ttl: None,
            },
        );
        Ok(doc)
    }

    /// Stage an update to a document in `collection`.
    pub fn update(
        &mut self,
        collection: &str,
        id: &str,
        mutator: impl FnOnce(&mut Document),
    ) -> io::Result<Option<Document>> {
        self.update_inner(collection, id, None, mutator)
    }

    /// Stage an optimistic CAS update if `_version` matches `expected_version`.
    pub fn update_if_version(
        &mut self,
        collection: &str,
        id: &str,
        expected_version: i64,
        mutator: impl FnOnce(&mut Document),
    ) -> io::Result<Option<Document>> {
        self.update_inner(collection, id, Some(expected_version), mutator)
    }

    fn update_inner(
        &mut self,
        collection: &str,
        id: &str,
        expected_version: Option<i64>,
        mutator: impl FnOnce(&mut Document),
    ) -> io::Result<Option<Document>> {
        let key = Self::doc_key(collection, id)?;
        let Some(raw) = self.get_raw_by_key(&key)? else {
            return Ok(None);
        };
        let mut doc = Document::from_json(&raw)
            .map_err(|err| io::Error::new(ErrorKind::InvalidData, err))?;
        let current_version = doc.version().unwrap_or(0);
        if let Some(expected) = expected_version {
            if current_version != expected {
                return Err(version_conflict_error(
                    collection,
                    id,
                    expected,
                    current_version,
                ));
            }
        }
        mutator(&mut doc);
        doc.insert_field("_id", id);
        doc.insert_field("_version", current_version + 1);
        self.validate_doc(collection, &doc)?;
        let ttl = self.staged.get(&key).and_then(|entry| match entry {
            StagedWrite::Put { ttl, .. } => *ttl,
            StagedWrite::Delete => None,
        });
        self.staged.insert(
            key,
            StagedWrite::Put {
                json: doc.to_json(),
                ttl,
            },
        );
        Ok(Some(doc))
    }

    /// Stage an atomic [`Patch`] (`$set`, `$unset`, `$inc`, `$push`) on a document.
    pub fn patch(
        &mut self,
        collection: &str,
        id: &str,
        patch: &Patch,
    ) -> io::Result<Option<Document>> {
        self.patch_inner(collection, id, None, patch)
    }

    /// Stage an optimistic CAS [`Patch`] if `_version` matches `expected_version`.
    pub fn patch_if_version(
        &mut self,
        collection: &str,
        id: &str,
        expected_version: i64,
        patch: &Patch,
    ) -> io::Result<Option<Document>> {
        self.patch_inner(collection, id, Some(expected_version), patch)
    }

    fn patch_inner(
        &mut self,
        collection: &str,
        id: &str,
        expected_version: Option<i64>,
        patch: &Patch,
    ) -> io::Result<Option<Document>> {
        let key = Self::doc_key(collection, id)?;
        let Some(raw) = self.get_raw_by_key(&key)? else {
            return Ok(None);
        };
        let mut doc = Document::from_json(&raw)
            .map_err(|err| io::Error::new(ErrorKind::InvalidData, err))?;
        let current_version = doc.version().unwrap_or(0);
        if let Some(expected) = expected_version {
            if current_version != expected {
                return Err(version_conflict_error(
                    collection,
                    id,
                    expected,
                    current_version,
                ));
            }
        }
        patch
            .apply(&mut doc)
            .map_err(|err| io::Error::new(ErrorKind::InvalidInput, err))?;
        doc.insert_field("_id", id);
        doc.insert_field("_version", current_version + 1);
        self.validate_doc(collection, &doc)?;
        let ttl = self.staged.get(&key).and_then(|entry| match entry {
            StagedWrite::Put { ttl, .. } => *ttl,
            StagedWrite::Delete => None,
        });
        self.staged.insert(
            key,
            StagedWrite::Put {
                json: doc.to_json(),
                ttl,
            },
        );
        Ok(Some(doc))
    }

    /// Stage a document deletion in `collection`.
    pub fn delete(&mut self, collection: &str, id: &str) -> io::Result<bool> {
        let key = Self::doc_key(collection, id)?;
        let existed = self.contains_key(&key);
        if existed {
            self.staged.insert(key, StagedWrite::Delete);
        }
        Ok(existed)
    }

    /// Stage an optimistic CAS deletion if `_version` matches `expected_version`.
    pub fn delete_if_version(
        &mut self,
        collection: &str,
        id: &str,
        expected_version: i64,
    ) -> io::Result<bool> {
        let key = Self::doc_key(collection, id)?;
        let Some(raw) = self.get_raw_by_key(&key)? else {
            return Ok(false);
        };
        let doc = Document::from_json(&raw)
            .map_err(|err| io::Error::new(ErrorKind::InvalidData, err))?;
        let current_version = doc.version().unwrap_or(0);
        if current_version != expected_version {
            return Err(version_conflict_error(
                collection,
                id,
                expected_version,
                current_version,
            ));
        }
        self.staged.insert(key, StagedWrite::Delete);
        Ok(true)
    }

    /// Atomically persist all staged writes in a single WAL batch.
    pub fn commit(mut self) -> io::Result<()> {
        if self.staged.is_empty() {
            return Ok(());
        }
        let mut batch = WriteBatch::new();
        for (key, entry) in self.staged.drain() {
            match entry {
                StagedWrite::Put { json, ttl: Some(ttl) } => batch.put_with_ttl(key, json, ttl),
                StagedWrite::Put { json, ttl: None } => batch.put(key, json),
                StagedWrite::Delete => batch.delete(key),
            }
        }
        self.engine.apply_batch(batch)?;
        Ok(())
    }

    /// Discard all staged writes without modifying the database.
    pub fn rollback(mut self) {
        self.staged.clear();
    }
}

fn resolve_doc_id(doc: &mut Document) -> io::Result<String> {
    match doc.id() {
        Some(existing) if !existing.is_empty() => Ok(existing.to_string()),
        Some(_) => Err(io::Error::new(
            ErrorKind::InvalidInput,
            "Document '_id' cannot be empty",
        )),
        None => {
            let generated = generate_ulid();
            doc.insert_field("_id", generated.clone());
            Ok(generated)
        }
    }
}
