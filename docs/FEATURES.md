# ZylonDB Feature Checklist

This checklist tracks implemented capabilities and planned features across the ZylonDB workspace.

## 1. Storage Engine (`crates/zylon-core`)

### Implemented
- [x] Append-only log file format with magic header (`ZYLONDB\0`) and versioning (`v1`)
- [x] Exclusive file locking on open (`WouldBlock` on concurrent open, released on drop/crash)
- [x] CRC32 checksums per record (`crc32fast`)
- [x] Crash recovery: automatic truncation of torn tails and corrupt final records
- [x] Corruption detection: reject mid-file checksum mismatches and invalid record lengths without data loss
- [x] Basic CRUD primitives: `put`, `get`, `delete`
- [x] Key inspection & metadata: `contains_key`, `len`, `is_empty`, `keys`
- [x] Prefix range scan: `scan_prefix`
- [x] Storage statistics: `stats` (live key count, file size, live bytes, reclaimable bytes)
- [x] Batched writes: `WriteBatch` (`put`, `delete`, `apply_batch`) with single `sync_all` flush
- [x] Log compaction: `compact` to reclaim space from overwritten and deleted records
- [x] Configurable sync policy (`SyncPolicy::Always`, `SyncPolicy::Batch`, `SyncPolicy::Periodic`, `SyncPolicy::Never`) with explicit `sync()`
- [x] Key-value TTL / automatic record expiration (`put_with_ttl`, `WriteBatch::put_with_ttl`, `ttl`, `purge_expired`)
- [x] Snapshots & point-in-time backup export (`snapshot`, `Snapshot::export_to`, `export_backup`)
- [x] Multi-file segmented WAL with background compaction (`SegmentedStorageEngine`, `SegmentedConfig`, `start_background_compaction`, `wait_for_compaction`)

## 2. Disk & Document Engine (`crates/zylon-storage`)
- [x] Collection abstraction (namespaced document storage via `Database` & `Collection`)
- [x] Auto-generated document IDs (26-char time-ordered ULID via `generate_ulid`)
- [x] JSON document serialization (`Document`, `Value`, `to_json`, `from_json`)
- [x] Schema validation hooks (`Schema`, `FieldType`, `SchemaValidator`)

## 3. Indexing (`crates/zylon-index`)
- [x] B-Tree secondary indexes for range queries (`gt`, `gte`, `lt`, `lte`)
- [x] Hash indexes for exact-match lookups
- [x] Compound / multi-field indexes (including nested dot-notation paths)
- [x] Unique constraint enforcement (`IndexDefinition::unique`)

## 4. Query Engine (`crates/zylon-query`)
- [x] Fluent query builder AST (`Query`, `where_field`, `Filter::{And, Or, Not}`)
- [x] Comparison operators (`eq`, `ne`, `gt`, `gte`, `lt`, `lte`, `in_list`, `contains`)
- [x] Sorting (`sort` ascending/descending, multi-field)
- [x] Pagination (`limit`, `offset`, cursor-based `after_cursor` + `QueryPage`)
- [x] Projections (`select`) and aggregations (`count`, `sum`, `avg`, `min`, `max`)

## 5. Node.js Native Bindings & TypeScript SDK (`crates/zylon-node`, `packages/zylondb`)
- [x] Node-API (`napi_register_module_v1`) native bindings exposing `open`, `close`, and collection/query operations
- [x] Idiomatic TypeScript SDK (`ZylonDB.open`, `db.collection`, typed queries)
- [x] Error mapping from Rust `io::Error` & `IndexError` to typed `ZylonError`
- [ ] Prebuilt native binaries for Windows, macOS, and Linux

## 6. CLI & Developer Tooling (`packages/zylondb-cli`, `packages/zylondb-mcp`)
- [x] CLI (`zylondb`) for inspecting, compacting, and querying databases
- [x] Interactive REPL shell (`zylondb repl <dbDir>`)
- [x] Benchmarks suite (`benchmarks/benchmark.ts`) measuring throughput and latency
- [x] MCP server (`zylondb-mcp`) for AI agent database inspection
- [x] Windows GUI application (`packages/zylondb-gui`) for managing databases, settings, data CRUD/queries, and stats
