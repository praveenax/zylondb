use std::{
    cmp::Ordering,
    collections::HashSet,
    io,
    ops::Bound,
};

use zylon_index::{
    DistanceMetric, IndexKey, IndexKind, IndexManager, bm25_score_inline, extract_vector, tokenize,
};
use zylon_storage::{Document, DocumentSource, Value};

use crate::ast::{CompareOp, Filter, SortOrder, SortSpec};

#[derive(Debug, Clone, PartialEq)]
pub struct QueryPage {
    pub items: Vec<Document>,
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryExplain {
    pub plan: &'static str,
    pub index_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VectorSearchSpec {
    pub field: String,
    pub vector: Vec<f32>,
    pub metric: DistanceMetric,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextSearchSpec {
    pub field: String,
    pub query: String,
}

/// Fluent query builder and executor supporting filtering, sorting, pagination,
/// projections, aggregations, vector similarity, full-text search, and index acceleration.
#[derive(Debug, Clone, Default)]
pub struct Query {
    filter: Option<Filter>,
    sorts: Vec<SortSpec>,
    offset: usize,
    limit: Option<usize>,
    after_cursor: Option<String>,
    projection: Option<Vec<String>>,
    vector_search: Option<VectorSearchSpec>,
    text_search: Option<TextSearchSpec>,
}

impl Query {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn filter(mut self, filter: Filter) -> Self {
        self.filter = Some(filter);
        self
    }

    pub fn and_where(mut self, filter: Filter) -> Self {
        self.filter = Some(match self.filter {
            Some(existing) => existing.and(filter),
            None => filter,
        });
        self
    }

    pub fn or_where(mut self, filter: Filter) -> Self {
        self.filter = Some(match self.filter {
            Some(existing) => existing.or(filter),
            None => filter,
        });
        self
    }

    pub fn sort(mut self, field: impl Into<String>, order: SortOrder) -> Self {
        self.sorts.push(SortSpec {
            field: field.into(),
            order,
        });
        self
    }

    pub fn offset(mut self, offset: usize) -> Self {
        self.offset = offset;
        self
    }

    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = Some(limit);
        self
    }

    pub fn after_cursor(mut self, cursor_id: impl Into<String>) -> Self {
        self.after_cursor = Some(cursor_id.into());
        self
    }

    pub fn select<I, S>(mut self, fields: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.projection = Some(fields.into_iter().map(Into::into).collect());
        self
    }

    /// Rank results by vector similarity on `field` (higher = closer).
    pub fn similar_to(
        mut self,
        field: impl Into<String>,
        vector: Vec<f32>,
        metric: DistanceMetric,
    ) -> Self {
        self.vector_search = Some(VectorSearchSpec {
            field: field.into(),
            vector,
            metric,
        });
        self
    }

    /// Rank results by full-text BM25 relevance on `field`.
    pub fn search_text(mut self, field: impl Into<String>, query: impl Into<String>) -> Self {
        self.text_search = Some(TextSearchSpec {
            field: field.into(),
            query: query.into(),
        });
        self
    }

    pub fn explain(&self, indexes: Option<&IndexManager>) -> QueryExplain {
        if let Some(mgr) = indexes {
            if let Some(vs) = &self.vector_search {
                if let Some(idx) = mgr.find_vector_index_for_field(&vs.field) {
                    return QueryExplain {
                        plan: "vector_index",
                        index_name: Some(idx.name.clone()),
                    };
                }
            }
            if let Some(ts) = &self.text_search {
                if let Some(idx) = mgr.find_fulltext_index_for_field(&ts.field) {
                    return QueryExplain {
                        plan: "fulltext_index",
                        index_name: Some(idx.name.clone()),
                    };
                }
            }
            if self.limit.is_some() && self.sorts.len() == 1 {
                let sort = &self.sorts[0];
                if let Some(filter) = &self.filter {
                    if find_range_condition(filter, &sort.field).is_some() {
                        if let Some(def) = mgr.list_indexes().into_iter().find(|d| {
                            d.kind == IndexKind::BTree
                                && d.fields.len() == 1
                                && d.fields[0] == sort.field
                        }) {
                            return QueryExplain {
                                plan: "btree_top_k",
                                index_name: Some(def.name.clone()),
                            };
                        }
                    }
                }
            }
            if let Some(filter) = &self.filter {
                if try_index_candidates(mgr, filter).is_some() {
                    return QueryExplain {
                        plan: "secondary_index_scan",
                        index_name: None,
                    };
                }
            }
        }
        QueryExplain {
            plan: "collection_scan",
            index_name: None,
        }
    }

    /// Execute the query against an in-memory slice of documents.
    pub fn execute(&self, docs: &[Document]) -> Vec<Document> {
        self.execute_page(docs).items
    }

    /// Execute the query and return a paginated result with cursor metadata.
    pub fn execute_page(&self, docs: &[Document]) -> QueryPage {
        let mut matched: Vec<Document> = docs
            .iter()
            .filter(|doc| self.matches(doc))
            .cloned()
            .collect();

        if self.vector_search.is_some() || self.text_search.is_some() {
            let query_tokens = self
                .text_search
                .as_ref()
                .map(|t| tokenize(&t.query))
                .unwrap_or_default();
            let mut scored: Vec<(f64, Document)> = matched
                .into_iter()
                .filter_map(|mut doc| {
                    let mut total = 0.0f64;
                    if let Some(vs) = &self.vector_search {
                        let val = resolve_field(&doc, &vs.field)?;
                        let vec = extract_vector(val)?;
                        if vec.len() != vs.vector.len() {
                            return None;
                        }
                        total += vs.metric.similarity(&vs.vector, &vec);
                    }
                    if let Some(ts) = &self.text_search {
                        let text = resolve_field(&doc, &ts.field).and_then(Value::as_str)?;
                        let bm25 = bm25_score_inline(text, &query_tokens);
                        if self.vector_search.is_none() && bm25 <= 0.0 {
                            return None;
                        }
                        total += bm25;
                    }
                    doc.insert_field("_score", total);
                    Some((total, doc))
                })
                .collect();

            if self.sorts.is_empty() {
                scored.sort_by(|a, b| {
                    b.0.total_cmp(&a.0)
                        .then_with(|| a.1.id().unwrap_or("").cmp(b.1.id().unwrap_or("")))
                });
            }
            matched = scored.into_iter().map(|(_, d)| d).collect();
        }

        if !self.sorts.is_empty() {
            matched.sort_by(|a, b| compare_docs(a, b, &self.sorts));
        }

        if let Some(cursor) = &self.after_cursor {
            if let Some(pos) = matched.iter().position(|d| d.id() == Some(cursor.as_str())) {
                matched.drain(..=pos);
            }
        }

        if self.offset > 0 {
            if self.offset >= matched.len() {
                matched.clear();
            } else {
                matched.drain(..self.offset);
            }
        }

        let has_more = match self.limit {
            Some(limit) if matched.len() > limit => {
                matched.truncate(limit);
                true
            }
            _ => false,
        };

        let next_cursor = if has_more {
            matched.last().and_then(|d| d.id().map(str::to_string))
        } else {
            None
        };

        let items = match &self.projection {
            Some(fields) => matched.iter().map(|d| project_doc(d, fields)).collect(),
            None => matched,
        };

        QueryPage {
            items,
            next_cursor,
            has_more,
        }
    }

    /// Execute the query against a `Collection` or `ReadCollection`, using `IndexManager` when applicable.
    pub fn execute_with_collection<C: DocumentSource>(
        &self,
        collection: &C,
        indexes: Option<&IndexManager>,
    ) -> io::Result<Vec<Document>> {
        if let Some(indexes) = indexes {
            if self.vector_search.is_none() && self.text_search.is_none() {
                if let Some(docs) = self.execute_ordered_top_k(collection, indexes)? {
                    return Ok(docs);
                }
            }
        }

        if let Some(indexes) = indexes {
            if let Some(docs) = self.try_hybrid_indexed(collection, indexes)? {
                return Ok(docs);
            }
        }

        let candidates = match (indexes, &self.filter) {
            (Some(idx_mgr), Some(filter)) => {
                if let Some(ids) = try_index_candidates(idx_mgr, filter) {
                    let id_refs: Vec<&str> = ids.iter().map(String::as_str).collect();
                    collection
                        .get_many_docs(&id_refs)?
                        .into_iter()
                        .flatten()
                        .collect()
                } else {
                    collection.all_docs()?
                }
            }
            _ => collection.all_docs()?,
        };
        Ok(self.execute(&candidates))
    }

    fn try_hybrid_indexed<C: DocumentSource>(
        &self,
        collection: &C,
        indexes: &IndexManager,
    ) -> io::Result<Option<Vec<Document>>> {
        if self.filter.is_some() || !self.sorts.is_empty() || self.after_cursor.is_some() {
            return Ok(None);
        }
        let Some(limit) = self.limit else {
            return Ok(None);
        };
        let fetch_k = limit.saturating_add(self.offset).saturating_mul(4).max(32);

        let mut candidate_ids: HashSet<String> = HashSet::new();
        let mut used_index = false;

        if let Some(vs) = &self.vector_search {
            if let Some(v_idx) = indexes.find_vector_index_for_field(&vs.field) {
                if v_idx.dimensions == vs.vector.len() && v_idx.metric == vs.metric {
                    for (id, _) in v_idx.search(&vs.vector, fetch_k) {
                        candidate_ids.insert(id);
                    }
                    used_index = true;
                }
            }
        }

        if let Some(ts) = &self.text_search {
            if let Some(ft_idx) = indexes.find_fulltext_index_for_field(&ts.field) {
                for (id, _) in ft_idx.search(&ts.query, fetch_k) {
                    candidate_ids.insert(id);
                }
                used_index = true;
            }
        }

        if !used_index {
            return Ok(None);
        }
        if candidate_ids.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let id_refs: Vec<&str> = candidate_ids.iter().map(String::as_str).collect();
        let docs: Vec<Document> = collection
            .get_many_docs(&id_refs)?
            .into_iter()
            .flatten()
            .collect();
        Ok(Some(self.execute(&docs)))
    }

    fn execute_ordered_top_k<C: DocumentSource>(
        &self,
        collection: &C,
        indexes: &IndexManager,
    ) -> io::Result<Option<Vec<Document>>> {
        let Some(limit) = self.limit else {
            return Ok(None);
        };
        if self.sorts.len() != 1 {
            return Ok(None);
        }

        let sort = &self.sorts[0];
        let Some(filter) = self.filter.as_ref() else {
            return Ok(None);
        };
        let Some((op, value)) = find_range_condition(filter, &sort.field) else {
            return Ok(None);
        };
        let Some(key) = IndexKey::from_value(value) else {
            return Ok(None);
        };

        let Some(definition) = indexes.list_indexes().into_iter().find(|definition| {
            definition.kind == IndexKind::BTree
                && definition.fields.len() == 1
                && definition.fields[0] == sort.field
        }) else {
            return Ok(None);
        };
        // IndexKey keeps integers and floats as separate variants, while query sorting
        // compares them numerically. Fall back when the index contains both variants.
        if indexes.has_mixed_numeric_keys(&definition.name) {
            return Ok(None);
        }

        let (min, max) = match op {
            CompareOp::Gt(_) => (Bound::Excluded(&key), Bound::Unbounded),
            CompareOp::Gte(_) => (Bound::Included(&key), Bound::Unbounded),
            CompareOp::Lt(_) => (Bound::Unbounded, Bound::Excluded(&key)),
            CompareOp::Lte(_) => (Bound::Unbounded, Bound::Included(&key)),
            _ => return Ok(None),
        };
        let reverse = sort.order == SortOrder::Desc;
        let Ok(entries) = indexes.range_iter(&definition.name, min, max, reverse) else {
            return Ok(None);
        };

        if limit == 0 {
            return Ok(Some(Vec::new()));
        }

        let mut docs = Vec::with_capacity(limit.min(256));
        let mut skipped = 0usize;
        let mut cursor_seen = self.after_cursor.is_none();
        let filter_matches_all_indexed = is_single_field_filter(filter, &sort.field);

        if cursor_seen && filter_matches_all_indexed {
            let mut batch_ids: Vec<&str> = Vec::with_capacity(limit.min(256));
            let mut entries_iter = entries.into_iter().flat_map(|(_, ids)| ids.iter().map(String::as_str));

            while docs.len() < limit {
                let needed = limit - docs.len();
                batch_ids.clear();
                for id in entries_iter.by_ref() {
                    if skipped < self.offset {
                        skipped += 1;
                        continue;
                    }
                    batch_ids.push(id);
                    if batch_ids.len() == needed {
                        break;
                    }
                }
                if batch_ids.is_empty() {
                    break;
                }
                for doc in collection.get_many_docs(&batch_ids)?.into_iter().flatten() {
                    docs.push(doc);
                }
            }
        } else {
            let chunk_size = limit.saturating_add(self.offset).clamp(16, 128);
            let mut chunk_ids: Vec<&str> = Vec::with_capacity(chunk_size);
            let mut entries_iter = entries.into_iter().flat_map(|(_, ids)| ids.iter().map(String::as_str));

            'range: loop {
                chunk_ids.clear();
                for id in entries_iter.by_ref() {
                    chunk_ids.push(id);
                    if chunk_ids.len() == chunk_size {
                        break;
                    }
                }
                if chunk_ids.is_empty() {
                    break;
                }
                for doc in collection.get_many_docs(&chunk_ids)?.into_iter().flatten() {
                    if !self.matches(&doc) {
                        continue;
                    }
                    if !cursor_seen {
                        if doc.id() == self.after_cursor.as_deref() {
                            cursor_seen = true;
                        }
                        continue;
                    }
                    if skipped < self.offset {
                        skipped += 1;
                        continue;
                    }
                    docs.push(doc);
                    if docs.len() == limit {
                        break 'range;
                    }
                }
            }
        }

        // Existing cursor behavior leaves the result untouched if the cursor is absent.
        // Fall back so that case retains its prior semantics.
        if !cursor_seen {
            return Ok(None);
        }

        if let Some(fields) = &self.projection {
            docs = docs.iter().map(|doc| project_doc(doc, fields)).collect();
        }
        Ok(Some(docs))
    }

    pub fn count(&self, docs: &[Document]) -> usize {
        docs.iter().filter(|doc| self.matches(doc)).count()
    }

    pub fn sum(&self, docs: &[Document], field: &str) -> f64 {
        docs.iter()
            .filter(|doc| self.matches(doc))
            .filter_map(|doc| resolve_field(doc, field).and_then(Value::as_f64))
            .sum()
    }

    pub fn avg(&self, docs: &[Document], field: &str) -> Option<f64> {
        let mut total = 0.0;
        let mut count = 0usize;
        for doc in docs.iter().filter(|doc| self.matches(doc)) {
            if let Some(val) = resolve_field(doc, field).and_then(Value::as_f64) {
                total += val;
                count += 1;
            }
        }
        if count == 0 {
            None
        } else {
            Some(total / count as f64)
        }
    }

    pub fn min(&self, docs: &[Document], field: &str) -> Option<Value> {
        docs.iter()
            .filter(|doc| self.matches(doc))
            .filter_map(|doc| resolve_field(doc, field).cloned())
            .min_by(compare_values)
    }

    pub fn max(&self, docs: &[Document], field: &str) -> Option<Value> {
        docs.iter()
            .filter(|doc| self.matches(doc))
            .filter_map(|doc| resolve_field(doc, field).cloned())
            .max_by(compare_values)
    }

    fn matches(&self, doc: &Document) -> bool {
        match &self.filter {
            Some(filter) => eval_filter(filter, doc),
            None => true,
        }
    }
}

fn find_range_condition<'a>(filter: &'a Filter, field: &str) -> Option<(&'a CompareOp, &'a Value)> {
    match filter {
        Filter::Field {
            field: filter_field,
            op,
        } if filter_field == field => match op {
            CompareOp::Gt(value)
            | CompareOp::Gte(value)
            | CompareOp::Lt(value)
            | CompareOp::Lte(value) => Some((op, value)),
            _ => None,
        },
        Filter::And(branches) => branches
            .iter()
            .find_map(|branch| find_range_condition(branch, field)),
        Filter::Field { .. } | Filter::Or(_) | Filter::Not(_) => None,
    }
}

fn try_index_candidates(indexes: &IndexManager, filter: &Filter) -> Option<Vec<String>> {
    match filter {
        Filter::Field { field, op } => {
            let key = match op {
                CompareOp::Eq(v)
                | CompareOp::Gt(v)
                | CompareOp::Gte(v)
                | CompareOp::Lt(v)
                | CompareOp::Lte(v) => IndexKey::from_value(v)?,
                _ => return None,
            };

            let matching_idx = indexes
                .list_indexes()
                .into_iter()
                .find(|def| def.fields.len() == 1 && def.fields[0] == *field)?;

            match op {
                CompareOp::Eq(_) => indexes.lookup(&matching_idx.name, &key).ok(),
                CompareOp::Gt(_) if matching_idx.kind == IndexKind::BTree => {
                    indexes.gt(&matching_idx.name, &key).ok()
                }
                CompareOp::Gte(_) if matching_idx.kind == IndexKind::BTree => {
                    indexes.gte(&matching_idx.name, &key).ok()
                }
                CompareOp::Lt(_) if matching_idx.kind == IndexKind::BTree => {
                    indexes.lt(&matching_idx.name, &key).ok()
                }
                CompareOp::Lte(_) if matching_idx.kind == IndexKind::BTree => {
                    indexes.lte(&matching_idx.name, &key).ok()
                }
                _ => None,
            }
        }
        Filter::And(branches) => {
            for branch in branches {
                if let Some(ids) = try_index_candidates(indexes, branch) {
                    return Some(ids);
                }
            }
            None
        }
        Filter::Or(_) | Filter::Not(_) => None,
    }
}

fn eval_filter(filter: &Filter, doc: &Document) -> bool {
    match filter {
        Filter::Field { field, op } => eval_compare(resolve_field(doc, field), op),
        Filter::And(filters) => filters.iter().all(|f| eval_filter(f, doc)),
        Filter::Or(filters) => filters.iter().any(|f| eval_filter(f, doc)),
        Filter::Not(inner) => !eval_filter(inner, doc),
    }
}

fn eval_compare(field_val: Option<&Value>, op: &CompareOp) -> bool {
    match op {
        CompareOp::Eq(target) => field_val.is_some_and(|v| values_equal(v, target)),
        CompareOp::Ne(target) => field_val.is_none_or(|v| !values_equal(v, target)),
        CompareOp::Gt(target) => {
            field_val.is_some_and(|v| compare_values(v, target) == Ordering::Greater)
        }
        CompareOp::Gte(target) => field_val.is_some_and(|v| {
            matches!(compare_values(v, target), Ordering::Greater | Ordering::Equal)
        }),
        CompareOp::Lt(target) => {
            field_val.is_some_and(|v| compare_values(v, target) == Ordering::Less)
        }
        CompareOp::Lte(target) => field_val.is_some_and(|v| {
            matches!(compare_values(v, target), Ordering::Less | Ordering::Equal)
        }),
        CompareOp::In(list) => {
            field_val.is_some_and(|v| list.iter().any(|item| values_equal(v, item)))
        }
        CompareOp::Contains(needle) => match (field_val, needle) {
            (Some(Value::String(haystack)), Value::String(sub)) => haystack.contains(sub.as_str()),
            (Some(Value::Array(items)), target) => items.iter().any(|item| values_equal(item, target)),
            _ => false,
        },
    }
}

fn values_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Int(x), Value::Float(y)) => (*x as f64) == *y,
        (Value::Float(x), Value::Int(y)) => *x == (*y as f64),
        _ => a == b,
    }
}

fn compare_docs(a: &Document, b: &Document, sorts: &[SortSpec]) -> Ordering {
    for spec in sorts {
        let va = resolve_field(a, &spec.field);
        let vb = resolve_field(b, &spec.field);
        let ord = match (va, vb) {
            (Some(x), Some(y)) => compare_values(x, y),
            (None, Some(_)) => Ordering::Less,
            (Some(_), None) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        };
        if ord != Ordering::Equal {
            return match spec.order {
                SortOrder::Asc => ord,
                SortOrder::Desc => ord.reverse(),
            };
        }
    }
    Ordering::Equal
}

fn compare_values(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Null, Value::Null) => Ordering::Equal,
        (Value::Null, _) => Ordering::Less,
        (_, Value::Null) => Ordering::Greater,
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        (Value::Int(x), Value::Int(y)) => x.cmp(y),
        (Value::Float(x), Value::Float(y)) => x.total_cmp(y),
        (Value::Int(x), Value::Float(y)) => (*x as f64).total_cmp(y),
        (Value::Float(x), Value::Int(y)) => x.total_cmp(&(*y as f64)),
        (Value::String(x), Value::String(y)) => x.cmp(y),
        _ => value_rank(a).cmp(&value_rank(b)),
    }
}

fn value_rank(v: &Value) -> u8 {
    match v {
        Value::Null => 0,
        Value::Bool(_) => 1,
        Value::Int(_) | Value::Float(_) => 2,
        Value::String(_) => 3,
        Value::Array(_) => 4,
        Value::Object(_) => 5,
    }
}

fn resolve_field<'a>(doc: &'a Document, path: &str) -> Option<&'a Value> {
    let mut parts = path.split('.');
    let first = parts.next()?;
    let mut current = doc.get(first)?;
    for part in parts {
        current = current.as_object()?.get(part)?;
    }
    Some(current)
}

fn project_doc(doc: &Document, fields: &[String]) -> Document {
    let mut projected = Document::new();
    for field in fields {
        if let Some(val) = doc.get(field) {
            projected.insert_field(field.clone(), val.clone());
        }
    }
    projected
}

fn is_single_field_filter(filter: &Filter, field: &str) -> bool {
    match filter {
        Filter::Field { field: f, .. } => f == field,
        Filter::And(branches) => {
            branches.len() == 1 && is_single_field_filter(&branches[0], field)
        }
        _ => false,
    }
}
