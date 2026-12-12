use std::collections::BTreeMap;

use crate::document::{Document, DocumentError, Value};

/// A single atomic field mutation operation inside a [`Patch`].
#[derive(Debug, Clone, PartialEq)]
pub enum PatchOp {
    Set { path: String, value: Value },
    Unset { path: String },
    Inc { path: String, delta: Value },
    Push { path: String, value: Value },
}

/// Declarative partial-update specification supporting `$set`, `$unset`, `$inc`, and `$push`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Patch {
    ops: Vec<PatchOp>,
}

impl Patch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    pub fn ops(&self) -> &[PatchOp] {
        &self.ops
    }

    pub fn set(mut self, path: impl Into<String>, value: impl Into<Value>) -> Self {
        self.ops.push(PatchOp::Set {
            path: path.into(),
            value: value.into(),
        });
        self
    }

    pub fn unset(mut self, path: impl Into<String>) -> Self {
        self.ops.push(PatchOp::Unset { path: path.into() });
        self
    }

    pub fn inc(mut self, path: impl Into<String>, delta: impl Into<Value>) -> Self {
        self.ops.push(PatchOp::Inc {
            path: path.into(),
            delta: delta.into(),
        });
        self
    }

    pub fn push(mut self, path: impl Into<String>, value: impl Into<Value>) -> Self {
        self.ops.push(PatchOp::Push {
            path: path.into(),
            value: value.into(),
        });
        self
    }

    /// Parse a JSON patch object with optional `$set`, `$unset`, `$inc`, and `$push` sections.
    pub fn from_value(value: &Value) -> Result<Self, DocumentError> {
        let obj = value
            .as_object()
            .ok_or_else(|| DocumentError::new("Patch must be a JSON object"))?;

        let mut patch = Patch::new();
        for (op_name, spec) in obj {
            match op_name.as_str() {
                "$set" => {
                    let fields = spec
                        .as_object()
                        .ok_or_else(|| DocumentError::new("'$set' must be a JSON object"))?;
                    for (path, val) in fields {
                        patch = patch.set(path.clone(), val.clone());
                    }
                }
                "$inc" => {
                    let fields = spec
                        .as_object()
                        .ok_or_else(|| DocumentError::new("'$inc' must be a JSON object"))?;
                    for (path, val) in fields {
                        if !matches!(val, Value::Int(_) | Value::Float(_)) {
                            return Err(DocumentError::new(format!(
                                "'$inc' delta for '{path}' must be a number"
                            )));
                        }
                        patch = patch.inc(path.clone(), val.clone());
                    }
                }
                "$push" => {
                    let fields = spec
                        .as_object()
                        .ok_or_else(|| DocumentError::new("'$push' must be a JSON object"))?;
                    for (path, val) in fields {
                        patch = patch.push(path.clone(), val.clone());
                    }
                }
                "$unset" => match spec {
                    Value::Array(paths) => {
                        for item in paths {
                            let path = item.as_str().ok_or_else(|| {
                                DocumentError::new("'$unset' array entries must be strings")
                            })?;
                            patch = patch.unset(path.to_string());
                        }
                    }
                    Value::Object(fields) => {
                        for path in fields.keys() {
                            patch = patch.unset(path.clone());
                        }
                    }
                    _ => {
                        return Err(DocumentError::new(
                            "'$unset' must be an array of field paths or an object",
                        ));
                    }
                },
                other => {
                    return Err(DocumentError::new(format!(
                        "Unsupported patch operator '{other}'"
                    )));
                }
            }
        }
        Ok(patch)
    }

    /// Apply all patch operations in order to `doc`.
    pub fn apply(&self, doc: &mut Document) -> Result<(), DocumentError> {
        for op in &self.ops {
            match op {
                PatchOp::Set { path, value } => {
                    let segments = parse_path(path)?;
                    let map = navigate_or_create_parent(doc.fields_mut(), &segments[..segments.len() - 1])?;
                    map.insert(segments[segments.len() - 1].to_string(), value.clone());
                }
                PatchOp::Unset { path } => {
                    let segments = parse_path(path)?;
                    if let Some(map) = navigate_parent_mut(doc.fields_mut(), &segments[..segments.len() - 1])? {
                        map.remove(segments[segments.len() - 1]);
                    }
                }
                PatchOp::Inc { path, delta } => {
                    let segments = parse_path(path)?;
                    let map = navigate_or_create_parent(doc.fields_mut(), &segments[..segments.len() - 1])?;
                    let leaf = segments[segments.len() - 1];
                    let next = match map.get(leaf) {
                        None => match delta {
                            Value::Int(d) => Value::Int(*d),
                            Value::Float(d) => Value::Float(*d),
                            _ => {
                                return Err(DocumentError::new(format!(
                                    "'$inc' delta for '{path}' must be numeric"
                                )));
                            }
                        },
                        Some(existing) => add_numeric(existing, delta, path)?,
                    };
                    map.insert(leaf.to_string(), next);
                }
                PatchOp::Push { path, value } => {
                    let segments = parse_path(path)?;
                    let map = navigate_or_create_parent(doc.fields_mut(), &segments[..segments.len() - 1])?;
                    let leaf = segments[segments.len() - 1];
                    match map.get_mut(leaf) {
                        None => {
                            map.insert(leaf.to_string(), Value::Array(vec![value.clone()]));
                        }
                        Some(Value::Array(items)) => {
                            items.push(value.clone());
                        }
                        Some(_) => {
                            return Err(DocumentError::new(format!(
                                "Cannot '$push' onto non-array field '{path}'"
                            )));
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

fn parse_path(path: &str) -> Result<Vec<&str>, DocumentError> {
    if path.is_empty() {
        return Err(DocumentError::new("Patch field path cannot be empty"));
    }
    let segments: Vec<&str> = path.split('.').collect();
    if segments.iter().any(|s| s.is_empty()) {
        return Err(DocumentError::new(format!(
            "Invalid patch field path '{path}'"
        )));
    }
    if segments[0] == "_id" || segments[0] == "_version" {
        return Err(DocumentError::new(format!(
            "Cannot modify reserved field '{}'",
            segments[0]
        )));
    }
    Ok(segments)
}

fn navigate_or_create_parent<'a>(
    mut current: &'a mut BTreeMap<String, Value>,
    parents: &[&str],
) -> Result<&'a mut BTreeMap<String, Value>, DocumentError> {
    for &seg in parents {
        let entry = current
            .entry(seg.to_string())
            .or_insert_with(|| Value::Object(BTreeMap::new()));
        current = match entry {
            Value::Object(map) => map,
            _ => {
                return Err(DocumentError::new(format!(
                    "Cannot traverse non-object field '{seg}'"
                )));
            }
        };
    }
    Ok(current)
}

fn navigate_parent_mut<'a>(
    mut current: &'a mut BTreeMap<String, Value>,
    parents: &[&str],
) -> Result<Option<&'a mut BTreeMap<String, Value>>, DocumentError> {
    for &seg in parents {
        let Some(entry) = current.get_mut(seg) else {
            return Ok(None);
        };
        current = match entry {
            Value::Object(map) => map,
            _ => {
                return Err(DocumentError::new(format!(
                    "Cannot traverse non-object field '{seg}'"
                )));
            }
        };
    }
    Ok(Some(current))
}

fn add_numeric(existing: &Value, delta: &Value, path: &str) -> Result<Value, DocumentError> {
    match (existing, delta) {
        (Value::Int(a), Value::Int(b)) => a
            .checked_add(*b)
            .map(Value::Int)
            .ok_or_else(|| DocumentError::new(format!("Integer overflow in '$inc' on '{path}'"))),
        (Value::Int(a), Value::Float(b)) => Ok(Value::Float(*a as f64 + *b)),
        (Value::Float(a), Value::Int(b)) => Ok(Value::Float(*a + *b as f64)),
        (Value::Float(a), Value::Float(b)) => Ok(Value::Float(*a + *b)),
        (_, Value::Int(_) | Value::Float(_)) => Err(DocumentError::new(format!(
            "Cannot '$inc' non-numeric field '{path}'"
        ))),
        _ => Err(DocumentError::new(format!(
            "'$inc' delta for '{path}' must be numeric"
        ))),
    }
}
