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

### Planned
- [ ] Concurrent readers (`RwLock` + parallel read pool) for non-blocking queries and point lookups
- [ ] Block compression (LZ4/Zstd) for large JSON documents and WAL segments
- [ ] Automated backup scheduling and point-in-time WAL restore

## 2. Disk & Document Engine (`crates/zylon-storage`)
- [x] Collection abstraction (namespaced document storage via `Database` & `Collection`)
- [x] Auto-generated document IDs (26-char time-ordered ULID via `generate_ulid`)
- [x] JSON document serialization (`Document`, `Value`, `to_json`, `from_json`)
- [x] Schema validation hooks (`Schema`, `FieldType`, `SchemaValidator`)

### Planned
- [ ] Native Compare-And-Swap (CAS) & `_version` optimistic concurrency in `zylon-storage`
- [ ] Multi-collection ACID transactions (`begin_tx`, `commit`, `rollback`) with snapshot isolation
- [ ] Atomic partial updates & patch operators (`$set`, `$unset`, `$inc`, `$push`)
- [ ] Change streams / collection watchers for live `insert`, `update`, and `delete` events
- [ ] Schema evolution & built-in migration runner (`_migrations`)

## 3. Indexing (`crates/zylon-index`)
- [x] B-Tree secondary indexes for range queries (`gt`, `gte`, `lt`, `lte`)
- [x] Hash indexes for exact-match lookups
- [x] Compound / multi-field indexes (including nested dot-notation paths)
- [x] Unique constraint enforcement (`IndexDefinition::unique`)

### Planned
- [ ] On-disk index persistence & incremental checkpoints for faster startup on large databases
- [ ] Full-text search (FTS) inverted index with stemming, prefix matching, and BM25 ranking
- [ ] Vector similarity index (HNSW / flat cosine) for hybrid structured + vector AI agent queries

## 4. Query Engine (`crates/zylon-query`)
- [x] Fluent query builder AST (`Query`, `where_field`, `Filter::{And, Or, Not}`)
- [x] Comparison operators (`eq`, `ne`, `gt`, `gte`, `lt`, `lte`, `in_list`, `contains`)
- [x] Sorting (`sort` ascending/descending, multi-field)
- [x] Pagination (`limit`, `offset`, cursor-based `after_cursor` + `QueryPage`)
- [x] Projections (`select`) and aggregations (`count`, `sum`, `avg`, `min`, `max`)

### Planned
- [ ] Query `EXPLAIN` plan inspection and index selection hints
- [ ] `groupBy` aggregations for analytics and dashboard queries

## 5. Node.js Native Bindings & TypeScript SDK (`crates/zylon-node`, `packages/zylondb`)
- [x] Node-API (`napi_register_module_v1`) native bindings exposing `open`, `close`, and collection/query operations
- [x] Idiomatic TypeScript SDK (`ZylonDB.open`, `db.collection`, typed queries)
- [x] Error mapping from Rust `io::Error` & `IndexError` to typed `ZylonError`
- [ ] Prebuilt native binaries for Windows, macOS, and Linux

## 6. CLI & Developer Tooling (`packages/zylondb-cli`, `packages/zylondb-mcp`)
- [x] CLI (`zylondb`) for inspecting, compacting, and querying databases
- [x] Interactive REPL shell (`zylondb repl <dbDir>`)
- [x] Benchmarks suite (`benchmarks/benchmark.ts`) measuring throughput and latency
- [x] MCP server (`zylondb-mcp`) for AI agent database inspection, Streamable HTTP multi-agent access, stdio proxy, per-DB queue, bearer auth, and `_version` concurrency checks
- [x] Windows GUI application (`packages/zylondb-gui`) for managing databases, settings, data CRUD/queries, and stats

### Planned
- [ ] MCP index & schema management tools (`zylon_create_index`, `zylon_list_indexes`, `zylon_explain`, `zylon_backup`) and scoped read-only vs. read-write bearer tokens
- [ ] Live MCP SSE change notifications (`notifications/resources/updated`) backed by collection watchers

## 7. Vector Graph & Agent External Memory (Planned)

### Vector Storage & Hybrid Search (`crates/zylon-storage`, `crates/zylon-index`)
- [ ] Native `Vector` field type (`f32` / `f16` / `int8`) with compact binary storage
- [ ] Vector index support (`kind: "hnsw" | "flat"`) with configurable `dimensions` and distance metrics (`cosine`, `dot`, `l2`)
- [ ] Filtered hybrid search combining metadata predicates (`where`) with `similarTo` vector ranking
- [ ] Optional scalar quantization (SQ8) in RAM with disk-backed full-vector re-ranking

### Graph Primitives & Traversal (`crates/zylon-storage`, `crates/zylon-query`)
- [ ] First-class typed edge records (`from`, `to`, `type`, `weight`, `properties`, `_version`) with outgoing `(from, type, to)` and incoming `(to, type, from)` adjacency indexes
- [ ] Multi-hop graph traversal in `zylon-query` (`traverse` with direction, `edgeTypes`, `maxDepth`, `minWeight`, and cycle detection)
- [ ] Weighted & temporal edges (`validFrom`, `validTo`, `supersededBy`) for tracking evolving facts

### Hybrid Retrieval & Agent Memory (`zylon-query`, `packages/zylondb-mcp`)
- [ ] Seed-and-expand (GraphRAG) retrieval pipeline: top-K vector seeds -> k-hop graph expansion -> combined `vectorScore * recencyDecay * edgeWeight` re-ranking
- [ ] Memory tiers combining TTL-backed working/episodic memory with access-reinforced long-term semantic memory
- [ ] Conflict & contradiction detection on fact updates using `_version` CAS and `supersededBy` links
- [ ] Agent-memory MCP tools (`zylon_remember`, `zylon_recall`, `zylon_link`, `zylon_unlink`, `zylon_traverse`, `zylon_consolidate`) with similarity-based deduplication

## 8. Encryption & Data Security (Planned)

### Encryption at Rest (`crates/zylon-core`)
- [ ] Authenticated AEAD segment/record encryption (`AES-256-GCM` / `ChaCha20-Poly1305`) binding `(segment_id, record_offset, key_id)` in AAD
- [ ] Envelope encryption (`KEK` + `DEK`) manifest supporting fast `rekey` and lazy `DEK` rotation during `compact()`
- [ ] Pluggable key providers (env, OS keychain / DPAPI, external KMS) and Argon2id passphrase derivation for CLI/GUI
- [ ] Encrypted `Snapshot::export_to` and `export_backup` with optional backup key re-wrapping

### Field-Level & Multi-Tenant Encryption (`crates/zylon-storage`, `crates/zylon-index`)
- [ ] Schema-driven field-level encryption (`encrypted: true`) for sensitive fields while keeping metadata indexable
- [ ] Keyed HMAC-SHA256 blind indexes (`kind: "hash"`) for exact-match queries on encrypted fields
- [ ] Per-tenant / per-agent subkey isolation so one agent cannot decrypt another agent's namespace

### Transport & Memory Hygiene (`packages/zylondb-mcp`, `crates/zylon-core`)
- [ ] Native TLS / mTLS (`--tls-cert`, `--tls-key`, `--tls-ca`) for `zylondb-mcp` Streamable HTTP and `zylondb-mcp-proxy`
- [ ] Key material zeroization (`zeroize`) on drop and optional `cache_decrypted: false` mode on `ReadCache`
- [ ] Crypto-shredding support via per-tenant/per-record key destruction alongside TTL and `delete`

## 9. ZylonDB Studio / Dev Studio (`packages/zylondb-gui`) (Planned)

### Query Workbench & Index Management
- [ ] Visual query builder (`eq`, `ne`, `gt`, `gte`, `lt`, `lte`, `in`, `contains`, `sort`, `limit`/`offset`), raw aggregation mode, and saved queries per database
- [ ] Indexes tab to inspect/create B-Tree, Hash, Compound, and Unique indexes (`createIndex`) and view `EXPLAIN` execution metrics

### Data Explorer, Import/Export & Schema Tooling
- [ ] Table + JSON tree/diff view showing `_id`, `_version`, and live TTL expiration countdowns (`ttl(id)`)
- [ ] Bulk JSON / NDJSON / CSV import (`insertMany`), collection export, and one-click `export_backup` snapshots
- [ ] Interactive `SchemaValidator` editor and pre-write document validation preview

### Live MCP Service & Multi-Agent Monitoring
- [ ] Optional **Connect to `zylondb-mcp`** mode (Streamable HTTP + bearer token) so Studio can inspect live databases alongside running AI agents without file-lock conflicts
- [ ] Live SSE activity feed showing agent operations, `_version` conflict events, and WAL segment/compaction trends

### Vector Graph, Security & Ergonomics
- [ ] Interactive vector graph explorer (`traverse` node-edge canvas, `similarTo` search playground, edge weights & `validFrom`/`validTo` timeline)
- [ ] Passphrase unlock prompt, `rekey` status UI, and click-to-reveal masking for `encrypted: true` fields
- [ ] Cross-platform `zylondb studio` launcher (Windows, macOS, Linux), embedded REPL pane, and keyboard shortcuts (`Ctrl+Enter`)
