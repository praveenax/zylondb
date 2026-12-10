use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt,
    ops::Bound,
};

use zylon_storage::Document;

use crate::key::IndexKey;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexKind {
    BTree,
    Hash,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexDefinition {
    pub name: String,
    pub fields: Vec<String>,
    pub kind: IndexKind,
    pub unique: bool,
}

impl IndexDefinition {
    pub fn btree(name: impl Into<String>, fields: Vec<String>) -> Self {
        Self {
            name: name.into(),
            fields,
            kind: IndexKind::BTree,
            unique: false,
        }
    }

    pub fn hash(name: impl Into<String>, fields: Vec<String>) -> Self {
        Self {
            name: name.into(),
            fields,
            kind: IndexKind::Hash,
            unique: false,
        }
    }

    pub fn unique(mut self, unique: bool) -> Self {
        self.unique = unique;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IndexError {
    UniqueViolation {
        index: String,
        key: IndexKey,
        existing_id: String,
    },
    IndexAlreadyExists(String),
    IndexNotFound(String),
    UnsupportedRangeQuery(String),
    InvalidDefinition(String),
}

impl fmt::Display for IndexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IndexError::UniqueViolation {
                index,
                key,
                existing_id,
            } => write!(
                f,
                "Unique constraint violation on index '{index}' for key {key:?} (existing doc '{existing_id}')"
            ),
            IndexError::IndexAlreadyExists(name) => {
                write!(f, "Index '{name}' already exists")
            }
            IndexError::IndexNotFound(name) => write!(f, "Index '{name}' not found"),
            IndexError::UnsupportedRangeQuery(name) => {
                write!(f, "Index '{name}' is a Hash index and does not support range queries")
            }
            IndexError::InvalidDefinition(msg) => write!(f, "Invalid index definition: {msg}"),
        }
    }
}

impl std::error::Error for IndexError {}

enum IndexStore {
    BTree(BTreeMap<IndexKey, BTreeSet<String>>),
    Hash(HashMap<IndexKey, BTreeSet<String>>),
}

impl IndexStore {
    fn new(kind: IndexKind) -> Self {
        match kind {
            IndexKind::BTree => IndexStore::BTree(BTreeMap::new()),
            IndexKind::Hash => IndexStore::Hash(HashMap::new()),
        }
    }

    fn get(&self, key: &IndexKey) -> Option<&BTreeSet<String>> {
        match self {
            IndexStore::BTree(map) => map.get(key),
            IndexStore::Hash(map) => map.get(key),
        }
    }

    fn insert(&mut self, key: IndexKey, doc_id: String) {
        match self {
            IndexStore::BTree(map) => {
                map.entry(key).or_default().insert(doc_id);
            }
            IndexStore::Hash(map) => {
                map.entry(key).or_default().insert(doc_id);
            }
        }
    }

    fn remove(&mut self, key: &IndexKey, doc_id: &str) {
        match self {
            IndexStore::BTree(map) => {
                if let Some(ids) = map.get_mut(key) {
                    ids.remove(doc_id);
                    if ids.is_empty() {
                        map.remove(key);
                    }
                }
            }
            IndexStore::Hash(map) => {
                if let Some(ids) = map.get_mut(key) {
                    ids.remove(doc_id);
                    if ids.is_empty() {
                        map.remove(key);
                    }
                }
            }
        }
    }
}

pub struct SecondaryIndex {
    definition: IndexDefinition,
    store: IndexStore,
}

impl SecondaryIndex {
    pub fn new(definition: IndexDefinition) -> Result<Self, IndexError> {
        if definition.name.is_empty() {
            return Err(IndexError::InvalidDefinition(
                "index name cannot be empty".to_string(),
            ));
        }
        if definition.fields.is_empty() || definition.fields.iter().any(String::is_empty) {
            return Err(IndexError::InvalidDefinition(
                "index must specify at least one non-empty field".to_string(),
            ));
        }
        let store = IndexStore::new(definition.kind);
        Ok(Self { definition, store })
    }

    pub fn definition(&self) -> &IndexDefinition {
        &self.definition
    }

    fn check_unique(&self, key: &IndexKey, doc_id: &str) -> Result<(), IndexError> {
        if !self.definition.unique {
            return Ok(());
        }
        if let Some(existing) = self.store.get(key) {
            if let Some(other_id) = existing.iter().find(|id| id.as_str() != doc_id) {
                return Err(IndexError::UniqueViolation {
                    index: self.definition.name.clone(),
                    key: key.clone(),
                    existing_id: other_id.clone(),
                });
            }
        }
        Ok(())
    }

    pub fn insert(&mut self, doc: &Document) -> Result<(), IndexError> {
        let Some(doc_id) = doc.id() else {
            return Err(IndexError::InvalidDefinition(
                "document must have '_id' to be indexed".to_string(),
            ));
        };
        let Some(key) = IndexKey::from_document(doc, &self.definition.fields) else {
            return Ok(());
        };
        self.check_unique(&key, doc_id)?;
        self.store.insert(key, doc_id.to_string());
        Ok(())
    }

    pub fn remove(&mut self, doc: &Document) {
        let Some(doc_id) = doc.id() else {
            return;
        };
        if let Some(key) = IndexKey::from_document(doc, &self.definition.fields) {
            self.store.remove(&key, doc_id);
        }
    }

    pub fn eq(&self, key: &IndexKey) -> Vec<String> {
        self.store
            .get(key)
            .map(|ids| ids.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn range(&self, min: Bound<&IndexKey>, max: Bound<&IndexKey>) -> Result<Vec<String>, IndexError> {
        let IndexStore::BTree(map) = &self.store else {
            return Err(IndexError::UnsupportedRangeQuery(
                self.definition.name.clone(),
            ));
        };
        let mut results = BTreeSet::new();
        for (_, ids) in map.range((min, max)) {
            results.extend(ids.iter().cloned());
        }
        Ok(results.into_iter().collect())
    }
}

/// Coordinates multiple secondary indexes (B-Tree, Hash, compound, unique) for a collection.
#[derive(Default)]
pub struct IndexManager {
    indexes: BTreeMap<String, SecondaryIndex>,
}

impl IndexManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn create_index(
        &mut self,
        definition: IndexDefinition,
        existing_docs: &[Document],
    ) -> Result<(), IndexError> {
        if self.indexes.contains_key(&definition.name) {
            return Err(IndexError::IndexAlreadyExists(definition.name));
        }
        let name = definition.name.clone();
        let mut index = SecondaryIndex::new(definition)?;
        for doc in existing_docs {
            index.insert(doc)?;
        }
        self.indexes.insert(name, index);
        Ok(())
    }

    pub fn drop_index(&mut self, name: &str) -> Result<(), IndexError> {
        self.indexes
            .remove(name)
            .map(|_| ())
            .ok_or_else(|| IndexError::IndexNotFound(name.to_string()))
    }

    pub fn list_indexes(&self) -> Vec<&IndexDefinition> {
        self.indexes.values().map(SecondaryIndex::definition).collect()
    }

    pub fn get_index(&self, name: &str) -> Option<&SecondaryIndex> {
        self.indexes.get(name)
    }

    /// Validate all unique constraints before inserting into any index.
    pub fn on_insert(&mut self, doc: &Document) -> Result<(), IndexError> {
        let Some(doc_id) = doc.id() else {
            return Err(IndexError::InvalidDefinition(
                "document must have '_id' to be indexed".to_string(),
            ));
        };

        let mut extracted = Vec::with_capacity(self.indexes.len());
        for (name, index) in &self.indexes {
            if let Some(key) = IndexKey::from_document(doc, &index.definition.fields) {
                index.check_unique(&key, doc_id)?;
                extracted.push((name.clone(), key));
            }
        }

        for (name, key) in extracted {
            if let Some(index) = self.indexes.get_mut(&name) {
                index.store.insert(key, doc_id.to_string());
            }
        }
        Ok(())
    }

    /// Validate unique constraints for the updated document, then atomically update all indexes.
    pub fn on_update(&mut self, old_doc: &Document, new_doc: &Document) -> Result<(), IndexError> {
        let Some(doc_id) = new_doc.id() else {
            return Err(IndexError::InvalidDefinition(
                "document must have '_id' to be indexed".to_string(),
            ));
        };

        for index in self.indexes.values() {
            if let Some(new_key) = IndexKey::from_document(new_doc, &index.definition.fields) {
                index.check_unique(&new_key, doc_id)?;
            }
        }

        for index in self.indexes.values_mut() {
            index.remove(old_doc);
            if let Some(new_key) = IndexKey::from_document(new_doc, &index.definition.fields) {
                index.store.insert(new_key, doc_id.to_string());
            }
        }
        Ok(())
    }

    pub fn on_delete(&mut self, doc: &Document) {
        for index in self.indexes.values_mut() {
            index.remove(doc);
        }
    }

    pub fn lookup(&self, index_name: &str, key: &IndexKey) -> Result<Vec<String>, IndexError> {
        let index = self
            .indexes
            .get(index_name)
            .ok_or_else(|| IndexError::IndexNotFound(index_name.to_string()))?;
        Ok(index.eq(key))
    }

    pub fn range(
        &self,
        index_name: &str,
        min: Bound<&IndexKey>,
        max: Bound<&IndexKey>,
    ) -> Result<Vec<String>, IndexError> {
        let index = self
            .indexes
            .get(index_name)
            .ok_or_else(|| IndexError::IndexNotFound(index_name.to_string()))?;
        index.range(min, max)
    }

    pub fn gt(&self, index_name: &str, key: &IndexKey) -> Result<Vec<String>, IndexError> {
        self.range(index_name, Bound::Excluded(key), Bound::Unbounded)
    }

    pub fn gte(&self, index_name: &str, key: &IndexKey) -> Result<Vec<String>, IndexError> {
        self.range(index_name, Bound::Included(key), Bound::Unbounded)
    }

    pub fn lt(&self, index_name: &str, key: &IndexKey) -> Result<Vec<String>, IndexError> {
        self.range(index_name, Bound::Unbounded, Bound::Excluded(key))
    }

    pub fn lte(&self, index_name: &str, key: &IndexKey) -> Result<Vec<String>, IndexError> {
        self.range(index_name, Bound::Unbounded, Bound::Included(key))
    }
}
