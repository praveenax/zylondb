use zylon_storage::Value;

#[derive(Debug, Clone, PartialEq)]
pub enum CompareOp {
    Eq(Value),
    Ne(Value),
    Gt(Value),
    Gte(Value),
    Lt(Value),
    Lte(Value),
    In(Vec<Value>),
    Contains(Value),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Filter {
    Field { field: String, op: CompareOp },
    And(Vec<Filter>),
    Or(Vec<Filter>),
    Not(Box<Filter>),
}

impl Filter {
    pub fn and(self, other: Filter) -> Self {
        match self {
            Filter::And(mut list) => {
                list.push(other);
                Filter::And(list)
            }
            _ => Filter::And(vec![self, other]),
        }
    }

    pub fn or(self, other: Filter) -> Self {
        match self {
            Filter::Or(mut list) => {
                list.push(other);
                Filter::Or(list)
            }
            _ => Filter::Or(vec![self, other]),
        }
    }

    pub fn negate(filter: Filter) -> Self {
        Filter::Not(Box::new(filter))
    }
}

/// Fluent builder for creating field comparison filters.
pub struct FieldCondition {
    field: String,
}

pub fn where_field(field: impl Into<String>) -> FieldCondition {
    FieldCondition {
        field: field.into(),
    }
}

impl FieldCondition {
    pub fn eq(self, value: impl Into<Value>) -> Filter {
        Filter::Field {
            field: self.field,
            op: CompareOp::Eq(value.into()),
        }
    }

    pub fn ne(self, value: impl Into<Value>) -> Filter {
        Filter::Field {
            field: self.field,
            op: CompareOp::Ne(value.into()),
        }
    }

    pub fn gt(self, value: impl Into<Value>) -> Filter {
        Filter::Field {
            field: self.field,
            op: CompareOp::Gt(value.into()),
        }
    }

    pub fn gte(self, value: impl Into<Value>) -> Filter {
        Filter::Field {
            field: self.field,
            op: CompareOp::Gte(value.into()),
        }
    }

    pub fn lt(self, value: impl Into<Value>) -> Filter {
        Filter::Field {
            field: self.field,
            op: CompareOp::Lt(value.into()),
        }
    }

    pub fn lte(self, value: impl Into<Value>) -> Filter {
        Filter::Field {
            field: self.field,
            op: CompareOp::Lte(value.into()),
        }
    }

    pub fn in_list<I, V>(self, values: I) -> Filter
    where
        I: IntoIterator<Item = V>,
        V: Into<Value>,
    {
        Filter::Field {
            field: self.field,
            op: CompareOp::In(values.into_iter().map(Into::into).collect()),
        }
    }

    pub fn contains(self, value: impl Into<Value>) -> Filter {
        Filter::Field {
            field: self.field,
            op: CompareOp::Contains(value.into()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    Asc,
    Desc,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortSpec {
    pub field: String,
    pub order: SortOrder,
}
