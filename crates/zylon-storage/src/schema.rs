use crate::document::{Document, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldType {
    String,
    Number,
    Bool,
    Array,
    Object,
    Any,
}

impl FieldType {
    fn matches(self, value: &Value) -> bool {
        match self {
            FieldType::String => matches!(value, Value::String(_)),
            FieldType::Number => matches!(value, Value::Int(_) | Value::Float(_)),
            FieldType::Bool => matches!(value, Value::Bool(_)),
            FieldType::Array => matches!(value, Value::Array(_)),
            FieldType::Object => matches!(value, Value::Object(_)),
            FieldType::Any => !matches!(value, Value::Null),
        }
    }
}

/// Optional schema validation hook invoked before persisting documents.
pub trait SchemaValidator: Send + Sync {
    fn validate(&self, doc: &Document) -> Result<(), String>;
}

#[derive(Debug, Clone)]
struct FieldRule {
    name: String,
    field_type: FieldType,
    required: bool,
}

/// Declarative field-type and required-field schema validator.
#[derive(Debug, Clone, Default)]
pub struct Schema {
    rules: Vec<FieldRule>,
    strict: bool,
}

impl Schema {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reject unknown fields not declared in the schema (excluding `_id`).
    pub fn strict(mut self, strict: bool) -> Self {
        self.strict = strict;
        self
    }

    pub fn require(mut self, name: impl Into<String>, field_type: FieldType) -> Self {
        self.rules.push(FieldRule {
            name: name.into(),
            field_type,
            required: true,
        });
        self
    }

    pub fn optional(mut self, name: impl Into<String>, field_type: FieldType) -> Self {
        self.rules.push(FieldRule {
            name: name.into(),
            field_type,
            required: false,
        });
        self
    }
}

impl SchemaValidator for Schema {
    fn validate(&self, doc: &Document) -> Result<(), String> {
        for rule in &self.rules {
            match doc.get(&rule.name) {
                None => {
                    if rule.required {
                        return Err(format!("Missing required field '{}'", rule.name));
                    }
                }
                Some(val) => {
                    if !rule.field_type.matches(val) {
                        return Err(format!(
                            "Field '{}' expected {:?}, got {:?}",
                            rule.name, rule.field_type, val
                        ));
                    }
                }
            }
        }

        if self.strict {
            for key in doc.fields().keys() {
                if key == "_id" || key == "_version" {
                    continue;
                }
                if !self.rules.iter().any(|r| &r.name == key) {
                    return Err(format!("Unknown field '{}' in strict schema", key));
                }
            }
        }

        Ok(())
    }
}
