//! Index structures for ZylonDB.

pub mod key;
pub mod manager;

pub use key::{IndexKey, OrderedFloat};
pub use manager::{IndexDefinition, IndexError, IndexKind, IndexManager, SecondaryIndex};
