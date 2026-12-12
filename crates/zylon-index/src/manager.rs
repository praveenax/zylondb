use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt, fs,
    io::{self, ErrorKind},
    ops::Bound,
    path::Path,
};

use zylon_storage::{Document, Value};

use crate::{
    key::{IndexKey, OrderedFloat},
    semantic::{DistanceMetric, FullTextIndex, VectorIndex},
};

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

    fn insert(&mut self, key: IndexKey, doc_id: String) -> bool {
        match self {
            IndexStore::BTree(map) => map.entry(key).or_default().insert(doc_id),
            IndexStore::Hash(map) => map.entry(key).or_default().insert(doc_id),
        }
    }

    fn remove(&mut self, key: &IndexKey, doc_id: &str) -> bool {
        match self {
            IndexStore::BTree(map) => {
                if let Some(ids) = map.get_mut(key) {
                    let removed = ids.remove(doc_id);
                    if ids.is_empty() {
                        map.remove(key);
                    }
                    removed
                } else {
                    false
                }
            }
            IndexStore::Hash(map) => {
                if let Some(ids) = map.get_mut(key) {
                    let removed = ids.remove(doc_id);
                    if ids.is_empty() {
                        map.remove(key);
                    }
                    removed
                } else {
                    false
                }
            }
        }
    }
}

pub struct SecondaryIndex {
    definition: IndexDefinition,
    store: IndexStore,
    int_keys: usize,
    float_keys: usize,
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
        Ok(Self {
            definition,
            store,
            int_keys: 0,
            float_keys: 0,
        })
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
        self.insert_key(key, doc_id.to_string());
        Ok(())
    }

    fn insert_key(&mut self, key: IndexKey, doc_id: String) {
        if self.store.insert(key.clone(), doc_id) {
            match key {
                IndexKey::Int(_) => self.int_keys += 1,
                IndexKey::Float(_) => self.float_keys += 1,
                _ => {}
            }
        }
    }

    pub fn remove(&mut self, doc: &Document) {
        let Some(doc_id) = doc.id() else {
            return;
        };
        if let Some(key) = IndexKey::from_document(doc, &self.definition.fields) {
            if self.store.remove(&key, doc_id) {
                match key {
                    IndexKey::Int(_) => self.int_keys -= 1,
                    IndexKey::Float(_) => self.float_keys -= 1,
                    _ => {}
                }
            }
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

    /// Iterate matching B-Tree keys in order without materializing all document IDs.
    /// IDs within each key remain ascending, including for reverse key traversal.
    pub fn range_iter<'a>(
        &'a self,
        min: Bound<&'a IndexKey>,
        max: Bound<&'a IndexKey>,
        reverse: bool,
    ) -> Result<Box<dyn Iterator<Item = (&'a IndexKey, &'a BTreeSet<String>)> + 'a>, IndexError>
    {
        let IndexStore::BTree(map) = &self.store else {
            return Err(IndexError::UnsupportedRangeQuery(
                self.definition.name.clone(),
            ));
        };
        let entries = map.range((min, max));
        if reverse {
            Ok(Box::new(entries.rev()))
        } else {
            Ok(Box::new(entries))
        }
    }

    /// Whether numeric keys use one representation, so index order agrees with value order.
    pub fn has_mixed_numeric_keys(&self) -> bool {
        self.int_keys > 0 && self.float_keys > 0
    }
}

/// Coordinates multiple secondary indexes (B-Tree, Hash, Vector, FullText) for a collection.
#[derive(Default)]
pub struct IndexManager {
    indexes: BTreeMap<String, SecondaryIndex>,
    vector_indexes: BTreeMap<String, VectorIndex>,
    fulltext_indexes: BTreeMap<String, FullTextIndex>,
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
        if self.indexes.remove(name).is_some()
            || self.vector_indexes.remove(name).is_some()
            || self.fulltext_indexes.remove(name).is_some()
        {
            Ok(())
        } else {
            Err(IndexError::IndexNotFound(name.to_string()))
        }
    }

    pub fn create_vector_index(
        &mut self,
        name: impl Into<String>,
        field: impl Into<String>,
        dimensions: usize,
        metric: DistanceMetric,
        existing_docs: &[Document],
    ) -> Result<(), IndexError> {
        let name = name.into();
        if name.is_empty() || dimensions == 0 {
            return Err(IndexError::InvalidDefinition(
                "Vector index requires non-empty name and dimensions > 0".to_string(),
            ));
        }
        if self.indexes.contains_key(&name)
            || self.vector_indexes.contains_key(&name)
            || self.fulltext_indexes.contains_key(&name)
        {
            return Err(IndexError::IndexAlreadyExists(name));
        }
        let mut idx = VectorIndex::new(name.clone(), field, dimensions, metric);
        for doc in existing_docs {
            idx.upsert_doc(doc);
        }
        self.vector_indexes.insert(name, idx);
        Ok(())
    }

    pub fn create_fulltext_index(
        &mut self,
        name: impl Into<String>,
        field: impl Into<String>,
        existing_docs: &[Document],
    ) -> Result<(), IndexError> {
        let name = name.into();
        if name.is_empty() {
            return Err(IndexError::InvalidDefinition(
                "Full-text index name cannot be empty".to_string(),
            ));
        }
        if self.indexes.contains_key(&name)
            || self.vector_indexes.contains_key(&name)
            || self.fulltext_indexes.contains_key(&name)
        {
            return Err(IndexError::IndexAlreadyExists(name));
        }
        let mut idx = FullTextIndex::new(name.clone(), field);
        for doc in existing_docs {
            idx.upsert_doc(doc);
        }
        self.fulltext_indexes.insert(name, idx);
        Ok(())
    }

    pub fn find_vector_index_for_field(&self, field: &str) -> Option<&VectorIndex> {
        self.vector_indexes.values().find(|idx| idx.field == field)
    }

    pub fn find_fulltext_index_for_field(&self, field: &str) -> Option<&FullTextIndex> {
        self.fulltext_indexes.values().find(|idx| idx.field == field)
    }

    pub fn search_vector(
        &self,
        index_name: &str,
        query: &[f32],
        top_k: usize,
    ) -> Result<Vec<(String, f64)>, IndexError> {
        let idx = self
            .vector_indexes
            .get(index_name)
            .ok_or_else(|| IndexError::IndexNotFound(index_name.to_string()))?;
        Ok(idx.search(query, top_k))
    }

    pub fn search_text(
        &self,
        index_name: &str,
        query: &str,
        top_k: usize,
    ) -> Result<Vec<(String, f64)>, IndexError> {
        let idx = self
            .fulltext_indexes
            .get(index_name)
            .ok_or_else(|| IndexError::IndexNotFound(index_name.to_string()))?;
        Ok(idx.search(query, top_k))
    }

    pub fn list_indexes(&self) -> Vec<&IndexDefinition> {
        self.indexes.values().map(SecondaryIndex::definition).collect()
    }

    pub fn get_index(&self, name: &str) -> Option<&SecondaryIndex> {
        self.indexes.get(name)
    }

    /// Check unique constraints for an entire insert batch before it is persisted.
    pub fn validate_inserts(&self, docs: &[Document]) -> Result<(), IndexError> {
        for index in self.indexes.values().filter(|index| index.definition.unique) {
            let mut staged: HashMap<IndexKey, String> = HashMap::new();
            for doc in docs {
                let Some(doc_id) = doc.id() else {
                    return Err(IndexError::InvalidDefinition(
                        "document must have '_id' to be indexed".to_string(),
                    ));
                };
                let Some(key) = IndexKey::from_document(doc, &index.definition.fields) else {
                    continue;
                };
                index.check_unique(&key, doc_id)?;
                if let Some(existing_id) = staged.get(&key) {
                    if existing_id != doc_id {
                        return Err(IndexError::UniqueViolation {
                            index: index.definition.name.clone(),
                            key,
                            existing_id: existing_id.clone(),
                        });
                    }
                } else {
                    staged.insert(key, doc_id.to_string());
                }
            }
        }
        Ok(())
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
                index.insert_key(key, doc_id.to_string());
            }
        }
        for idx in self.vector_indexes.values_mut() {
            idx.upsert_doc(doc);
        }
        for idx in self.fulltext_indexes.values_mut() {
            idx.upsert_doc(doc);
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
                index.insert_key(new_key, doc_id.to_string());
            }
        }
        for idx in self.vector_indexes.values_mut() {
            idx.upsert_doc(new_doc);
        }
        for idx in self.fulltext_indexes.values_mut() {
            idx.upsert_doc(new_doc);
        }
        Ok(())
    }

    pub fn on_delete(&mut self, doc: &Document) {
        for index in self.indexes.values_mut() {
            index.remove(doc);
        }
        if let Some(id) = doc.id() {
            for idx in self.vector_indexes.values_mut() {
                idx.remove_doc(id);
            }
            for idx in self.fulltext_indexes.values_mut() {
                idx.remove_doc(id);
            }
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

    /// Iterate matching B-Tree keys in order without collecting candidate IDs.
    pub fn range_iter<'a>(
        &'a self,
        index_name: &str,
        min: Bound<&'a IndexKey>,
        max: Bound<&'a IndexKey>,
        reverse: bool,
    ) -> Result<Box<dyn Iterator<Item = (&'a IndexKey, &'a BTreeSet<String>)> + 'a>, IndexError>
    {
        self.indexes
            .get(index_name)
            .ok_or_else(|| IndexError::IndexNotFound(index_name.to_string()))?
            .range_iter(min, max, reverse)
    }

    pub fn has_mixed_numeric_keys(&self, index_name: &str) -> bool {
        self.indexes
            .get(index_name)
            .is_some_and(SecondaryIndex::has_mixed_numeric_keys)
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

    /// Serialize all index definitions and entries to a `Value` for checkpointing.
    pub fn to_value(&self) -> Value {
        let mut indexes_arr = Vec::with_capacity(self.indexes.len());
        for index in self.indexes.values() {
            let mut obj = BTreeMap::new();
            obj.insert("name".to_string(), Value::String(index.definition.name.clone()));
            obj.insert(
                "fields".to_string(),
                Value::Array(
                    index
                        .definition
                        .fields
                        .iter()
                        .cloned()
                        .map(Value::String)
                        .collect(),
                ),
            );
            obj.insert(
                "kind".to_string(),
                Value::String(match index.definition.kind {
                    IndexKind::BTree => "btree".to_string(),
                    IndexKind::Hash => "hash".to_string(),
                }),
            );
            obj.insert("unique".to_string(), Value::Bool(index.definition.unique));

            let mut entries_arr = Vec::new();
            let push_entry = |k: &IndexKey, ids: &BTreeSet<String>, out: &mut Vec<Value>| {
                let mut pair = BTreeMap::new();
                pair.insert("key".to_string(), index_key_to_value(k));
                pair.insert(
                    "ids".to_string(),
                    Value::Array(ids.iter().cloned().map(Value::String).collect()),
                );
                out.push(Value::Object(pair));
            };
            match &index.store {
                IndexStore::BTree(map) => {
                    for (k, ids) in map {
                        push_entry(k, ids, &mut entries_arr);
                    }
                }
                IndexStore::Hash(map) => {
                    for (k, ids) in map {
                        push_entry(k, ids, &mut entries_arr);
                    }
                }
            }
            obj.insert("entries".to_string(), Value::Array(entries_arr));
            indexes_arr.push(Value::Object(obj));
        }
        for idx in self.vector_indexes.values() {
            indexes_arr.push(idx.to_value());
        }
        for idx in self.fulltext_indexes.values() {
            indexes_arr.push(idx.to_value());
        }
        Value::Array(indexes_arr)
    }

    /// Reconstruct an `IndexManager` from a serialized `Value`.
    pub fn from_value(value: &Value) -> io::Result<Self> {
        let arr = value
            .as_array()
            .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "Expected array of indexes"))?;
        let mut mgr = Self::new();
        for item in arr {
            let obj = item
                .as_object()
                .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "Expected index object"))?;
            let kind_str = obj.get("kind").and_then(Value::as_str);
            if kind_str == Some("vector") {
                let v_idx = VectorIndex::from_value(item)?;
                mgr.vector_indexes.insert(v_idx.name.clone(), v_idx);
                continue;
            }
            if kind_str == Some("fulltext") {
                let ft_idx = FullTextIndex::from_value(item)?;
                mgr.fulltext_indexes.insert(ft_idx.name.clone(), ft_idx);
                continue;
            }
            let name = obj
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "Missing index name"))?;
            let fields = obj
                .get("fields")
                .and_then(Value::as_array)
                .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "Missing index fields"))?
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(str::to_string)
                        .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "Field must be string"))
                })
                .collect::<io::Result<Vec<_>>>()?;
            let kind = match obj.get("kind").and_then(Value::as_str) {
                Some("btree") => IndexKind::BTree,
                Some("hash") => IndexKind::Hash,
                _ => {
                    return Err(io::Error::new(
                        ErrorKind::InvalidData,
                        "Invalid or missing index kind",
                    ));
                }
            };
            let unique = obj.get("unique").and_then(Value::as_bool).unwrap_or(false);
            let def = match kind {
                IndexKind::BTree => IndexDefinition::btree(name, fields),
                IndexKind::Hash => IndexDefinition::hash(name, fields),
            }
            .unique(unique);

            let mut index = SecondaryIndex::new(def)
                .map_err(|e| io::Error::new(ErrorKind::InvalidData, e.to_string()))?;

            if let Some(entries) = obj.get("entries").and_then(Value::as_array) {
                for entry in entries {
                    let entry_obj = entry.as_object().ok_or_else(|| {
                        io::Error::new(ErrorKind::InvalidData, "Expected index entry object")
                    })?;
                    let key_val = entry_obj.get("key").ok_or_else(|| {
                        io::Error::new(ErrorKind::InvalidData, "Missing index entry key")
                    })?;
                    let key = value_to_index_key(key_val)?;
                    let ids = entry_obj
                        .get("ids")
                        .and_then(Value::as_array)
                        .ok_or_else(|| {
                            io::Error::new(ErrorKind::InvalidData, "Missing index entry ids")
                        })?;
                    for id_val in ids {
                        let doc_id = id_val.as_str().ok_or_else(|| {
                            io::Error::new(ErrorKind::InvalidData, "Index doc id must be string")
                        })?;
                        if index.store.insert(key.clone(), doc_id.to_string()) {
                            match key {
                                IndexKey::Int(_) => index.int_keys += 1,
                                IndexKey::Float(_) => index.float_keys += 1,
                                _ => {}
                            }
                        }
                    }
                }
            }
            mgr.indexes.insert(name.to_string(), index);
        }
        Ok(mgr)
    }

    /// Persist all indexes in this manager atomically to `path`.
    pub fn save_to_file(&self, path: impl AsRef<Path>) -> io::Result<()> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let tmp_path = path.with_extension("json.tmp");
        fs::write(&tmp_path, self.to_value().to_json())?;
        fs::rename(&tmp_path, path)?;
        Ok(())
    }

    /// Load an `IndexManager` from `path` if it exists, or return an empty manager if not found.
    pub fn load_from_file(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref();
        match fs::read_to_string(path) {
            Ok(raw) => {
                let val = Value::from_json(&raw)
                    .map_err(|e| io::Error::new(ErrorKind::InvalidData, e.to_string()))?;
                Self::from_value(&val)
            }
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(Self::new()),
            Err(err) => Err(err),
        }
    }
}

fn index_key_to_value(key: &IndexKey) -> Value {
    match key {
        IndexKey::Null => Value::Null,
        IndexKey::Bool(b) => Value::Bool(*b),
        IndexKey::Int(i) => Value::Int(*i),
        IndexKey::Float(f) => Value::Float(f.get()),
        IndexKey::String(s) => Value::String(s.clone()),
        IndexKey::Compound(parts) => Value::Array(parts.iter().map(index_key_to_value).collect()),
    }
}

fn value_to_index_key(val: &Value) -> io::Result<IndexKey> {
    match val {
        Value::Null => Ok(IndexKey::Null),
        Value::Bool(b) => Ok(IndexKey::Bool(*b)),
        Value::Int(i) => Ok(IndexKey::Int(*i)),
        Value::Float(f) => OrderedFloat::new(*f)
            .map(IndexKey::Float)
            .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "Non-finite float in index")),
        Value::String(s) => Ok(IndexKey::String(s.clone())),
        Value::Array(parts) => Ok(IndexKey::Compound(
            parts
                .iter()
                .map(value_to_index_key)
                .collect::<io::Result<Vec<_>>>()?,
        )),
        Value::Object(_) => Err(io::Error::new(
            ErrorKind::InvalidData,
            "Unexpected object in persisted index key",
        )),
    }
}
