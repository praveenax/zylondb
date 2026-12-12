use std::{
    collections::{BTreeMap, HashMap},
    io::{self, ErrorKind},
};

use zylon_storage::{Document, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DistanceMetric {
    Cosine,
    Dot,
    L2,
}

impl DistanceMetric {
    pub fn as_str(self) -> &'static str {
        match self {
            DistanceMetric::Cosine => "cosine",
            DistanceMetric::Dot => "dot",
            DistanceMetric::L2 => "l2",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "cosine" => Some(DistanceMetric::Cosine),
            "dot" => Some(DistanceMetric::Dot),
            "l2" => Some(DistanceMetric::L2),
            _ => None,
        }
    }

    /// Higher score always means more similar.
    pub fn similarity(self, a: &[f32], b: &[f32]) -> f64 {
        match self {
            DistanceMetric::Cosine => {
                let mut dot = 0.0f64;
                let mut na = 0.0f64;
                let mut nb = 0.0f64;
                for (&x, &y) in a.iter().zip(b.iter()) {
                    let xf = x as f64;
                    let yf = y as f64;
                    dot += xf * yf;
                    na += xf * xf;
                    nb += yf * yf;
                }
                let denom = na.sqrt() * nb.sqrt();
                if denom == 0.0 { 0.0 } else { dot / denom }
            }
            DistanceMetric::Dot => a
                .iter()
                .zip(b.iter())
                .map(|(&x, &y)| (x as f64) * (y as f64))
                .sum(),
            DistanceMetric::L2 => {
                let sq: f64 = a
                    .iter()
                    .zip(b.iter())
                    .map(|(&x, &y)| {
                        let d = (x as f64) - (y as f64);
                        d * d
                    })
                    .sum();
                1.0 / (1.0 + sq.sqrt())
            }
        }
    }
}

/// Extract a nested field value via dot-notation path.
pub(crate) fn extract_field<'a>(doc: &'a Document, path: &str) -> Option<&'a Value> {
    let mut parts = path.split('.');
    let first = parts.next()?;
    let mut current = doc.get(first)?;
    for part in parts {
        current = current.as_object()?.get(part)?;
    }
    Some(current)
}

pub fn extract_vector(val: &Value) -> Option<Vec<f32>> {
    let arr = val.as_array()?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let f = item.as_f64()?;
        if !f.is_finite() {
            return None;
        }
        out.push(f as f32);
    }
    Some(out)
}

#[derive(Debug, Clone)]
pub struct VectorIndex {
    pub name: String,
    pub field: String,
    pub dimensions: usize,
    pub metric: DistanceMetric,
    vectors: HashMap<String, Vec<f32>>,
}

impl VectorIndex {
    pub fn new(
        name: impl Into<String>,
        field: impl Into<String>,
        dimensions: usize,
        metric: DistanceMetric,
    ) -> Self {
        Self {
            name: name.into(),
            field: field.into(),
            dimensions,
            metric,
            vectors: HashMap::new(),
        }
    }

    pub fn upsert_doc(&mut self, doc: &Document) {
        let Some(id) = doc.id() else {
            return;
        };
        if let Some(val) = extract_field(doc, &self.field) {
            if let Some(vec) = extract_vector(val) {
                if vec.len() == self.dimensions {
                    self.vectors.insert(id.to_string(), vec);
                    return;
                }
            }
        }
        self.vectors.remove(id);
    }

    pub fn remove_doc(&mut self, doc_id: &str) {
        self.vectors.remove(doc_id);
    }

    pub fn search(&self, query: &[f32], top_k: usize) -> Vec<(String, f64)> {
        if query.len() != self.dimensions || top_k == 0 {
            return Vec::new();
        }
        let mut scored: Vec<(String, f64)> = self
            .vectors
            .iter()
            .map(|(id, vec)| (id.clone(), self.metric.similarity(query, vec)))
            .collect();
        scored.sort_by(|a, b| {
            b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0))
        });
        scored.truncate(top_k);
        scored
    }

    pub fn to_value(&self) -> Value {
        let mut obj = BTreeMap::new();
        obj.insert("name".to_string(), Value::String(self.name.clone()));
        obj.insert("field".to_string(), Value::String(self.field.clone()));
        obj.insert("kind".to_string(), Value::String("vector".to_string()));
        obj.insert("dimensions".to_string(), Value::Int(self.dimensions as i64));
        obj.insert(
            "metric".to_string(),
            Value::String(self.metric.as_str().to_string()),
        );
        let mut entries = BTreeMap::new();
        for (id, vec) in &self.vectors {
            entries.insert(
                id.clone(),
                Value::Array(vec.iter().map(|&f| Value::Float(f as f64)).collect()),
            );
        }
        obj.insert("vectors".to_string(), Value::Object(entries));
        Value::Object(obj)
    }

    pub fn from_value(val: &Value) -> io::Result<Self> {
        let obj = val
            .as_object()
            .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "Expected vector index object"))?;
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "Missing vector index name"))?;
        let field = obj
            .get("field")
            .and_then(Value::as_str)
            .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "Missing vector index field"))?;
        let dimensions = obj
            .get("dimensions")
            .and_then(Value::as_i64)
            .filter(|&d| d > 0)
            .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "Invalid vector dimensions"))?
            as usize;
        let metric = obj
            .get("metric")
            .and_then(Value::as_str)
            .and_then(DistanceMetric::from_str)
            .unwrap_or(DistanceMetric::Cosine);

        let mut idx = Self::new(name, field, dimensions, metric);
        if let Some(entries) = obj.get("vectors").and_then(Value::as_object) {
            for (id, v) in entries {
                if let Some(vec) = extract_vector(v) {
                    if vec.len() == dimensions {
                        idx.vectors.insert(id.clone(), vec);
                    }
                }
            }
        }
        Ok(idx)
    }
}

pub fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                current.push(lc);
            }
        } else if !current.is_empty() {
            tokens.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

pub fn bm25_score_inline(text: &str, query_tokens: &[String]) -> f64 {
    if query_tokens.is_empty() {
        return 0.0;
    }
    let doc_tokens = tokenize(text);
    if doc_tokens.is_empty() {
        return 0.0;
    }
    let mut freqs: HashMap<&str, usize> = HashMap::new();
    for t in &doc_tokens {
        *freqs.entry(t.as_str()).or_insert(0) += 1;
    }
    let mut score = 0.0f64;
    let dl = doc_tokens.len() as f64;
    for q in query_tokens {
        if let Some(&tf) = freqs.get(q.as_str()) {
            let tf_f = tf as f64;
            score += (tf_f * 2.2) / (tf_f + 1.2 * (0.25 + 0.75 * (dl / 10.0)));
        }
    }
    score
}

#[derive(Debug, Clone)]
pub struct FullTextIndex {
    pub name: String,
    pub field: String,
    postings: HashMap<String, HashMap<String, usize>>,
    doc_lengths: HashMap<String, usize>,
    total_len: usize,
}

impl FullTextIndex {
    pub fn new(name: impl Into<String>, field: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            field: field.into(),
            postings: HashMap::new(),
            doc_lengths: HashMap::new(),
            total_len: 0,
        }
    }

    pub fn upsert_doc(&mut self, doc: &Document) {
        let Some(id) = doc.id() else {
            return;
        };
        self.remove_doc(id);
        let Some(text) = extract_field(doc, &self.field).and_then(Value::as_str) else {
            return;
        };
        let tokens = tokenize(text);
        if tokens.is_empty() {
            return;
        }
        let len = tokens.len();
        self.doc_lengths.insert(id.to_string(), len);
        self.total_len += len;
        for token in tokens {
            *self
                .postings
                .entry(token)
                .or_default()
                .entry(id.to_string())
                .or_insert(0) += 1;
        }
    }

    pub fn remove_doc(&mut self, doc_id: &str) {
        if let Some(old_len) = self.doc_lengths.remove(doc_id) {
            self.total_len = self.total_len.saturating_sub(old_len);
            self.postings.retain(|_, docs| {
                docs.remove(doc_id);
                !docs.is_empty()
            });
        }
    }

    pub fn search(&self, query: &str, top_k: usize) -> Vec<(String, f64)> {
        if top_k == 0 || self.doc_lengths.is_empty() {
            return Vec::new();
        }
        let query_tokens = tokenize(query);
        if query_tokens.is_empty() {
            return Vec::new();
        }

        let n = self.doc_lengths.len() as f64;
        let avg_dl = (self.total_len as f64 / n).max(1.0);
        let k1 = 1.2f64;
        let b = 0.75f64;

        let mut scores: HashMap<String, f64> = HashMap::new();
        for token in &query_tokens {
            let Some(docs) = self.postings.get(token) else {
                continue;
            };
            let df = docs.len() as f64;
            let idf = ((n - df + 0.5) / (df + 0.5) + 1.0).ln();
            for (doc_id, &tf) in docs {
                let dl = *self.doc_lengths.get(doc_id).unwrap_or(&1) as f64;
                let tf_f = tf as f64;
                let num = tf_f * (k1 + 1.0);
                let den = tf_f + k1 * (1.0 - b + b * (dl / avg_dl));
                *scores.entry(doc_id.clone()).or_insert(0.0) += idf * (num / den);
            }
        }

        let mut ranked: Vec<(String, f64)> = scores.into_iter().collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        ranked.truncate(top_k);
        ranked
    }

    pub fn to_value(&self) -> Value {
        let mut obj = BTreeMap::new();
        obj.insert("name".to_string(), Value::String(self.name.clone()));
        obj.insert("field".to_string(), Value::String(self.field.clone()));
        obj.insert("kind".to_string(), Value::String("fulltext".to_string()));
        let mut lens = BTreeMap::new();
        for (id, &len) in &self.doc_lengths {
            lens.insert(id.clone(), Value::Int(len as i64));
        }
        obj.insert("docLengths".to_string(), Value::Object(lens));

        let mut postings_obj = BTreeMap::new();
        for (term, docs) in &self.postings {
            let mut docs_obj = BTreeMap::new();
            for (id, &tf) in docs {
                docs_obj.insert(id.clone(), Value::Int(tf as i64));
            }
            postings_obj.insert(term.clone(), Value::Object(docs_obj));
        }
        obj.insert("postings".to_string(), Value::Object(postings_obj));
        Value::Object(obj)
    }

    pub fn from_value(val: &Value) -> io::Result<Self> {
        let obj = val
            .as_object()
            .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "Expected fulltext index object"))?;
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "Missing fulltext index name"))?;
        let field = obj
            .get("field")
            .and_then(Value::as_str)
            .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "Missing fulltext index field"))?;

        let mut idx = Self::new(name, field);
        if let Some(lens) = obj.get("docLengths").and_then(Value::as_object) {
            for (id, v) in lens {
                if let Some(len) = v.as_i64().filter(|&n| n >= 0) {
                    idx.doc_lengths.insert(id.clone(), len as usize);
                    idx.total_len += len as usize;
                }
            }
        }
        if let Some(postings) = obj.get("postings").and_then(Value::as_object) {
            for (term, docs_val) in postings {
                if let Some(docs_obj) = docs_val.as_object() {
                    let mut map = HashMap::new();
                    for (id, tf_val) in docs_obj {
                        if let Some(tf) = tf_val.as_i64().filter(|&n| n > 0) {
                            map.insert(id.clone(), tf as usize);
                        }
                    }
                    if !map.is_empty() {
                        idx.postings.insert(term.clone(), map);
                    }
                }
            }
        }
        Ok(idx)
    }
}
