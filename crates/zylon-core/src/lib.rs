pub fn add(left: u64, right: u64) -> u64 {
    left + right
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_works() {
        let result = add(2, 2);
        assert_eq!(result, 4);
    }
}

pub(crate) mod compression;
pub(crate) mod crypto;
pub mod segmented;
pub mod storage;

pub use segmented::{SegmentedConfig, SegmentedStorageEngine};
pub use storage::{
    BackupStats, CompactionStats, Snapshot, StorageEngine, StorageStats, SyncPolicy, WriteBatch,
};
