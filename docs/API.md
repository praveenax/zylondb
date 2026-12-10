# ZylonDB API Reference

Complete reference for the TypeScript SDK, Rust crates, CLI/REPL, MCP server, and Windows GUI.

---

## 1. TypeScript SDK (`packages/zylondb`)

### `ZylonDB`

#### `ZylonDB.open(path: string, options?: OpenOptions): Promise<ZylonDB>`
Opens or creates a segmented WAL database directory and acquires an exclusive `LOCK` file.

`OpenOptions`:
- `syncPolicy?: "always" | "batch" | "periodic" | "never"` (default: `"always"`)
- `syncIntervalMs?: number` (used when `syncPolicy === "periodic"`, default: `1000`)
- `maxSegmentBytes?: number` (default: `4 * 1024 * 1024`)
- `autoCompactThreshold?: number | null` (sealed segment count trigger, default: `4`)

#### Instance Methods
- `db.collection<T>(name: string): Collection<T>` — Returns a handle to a namespaced collection.
- `db.stats(): Promise<StorageStats>` — Returns `{ liveKeys, fileSize, liveBytes, reclaimableBytes }`.
- `db.collections(): Promise<string[]>` — Lists collection names with live documents.
- `db.compact(): Promise<CompactionStats>` — Compacts sealed segments and returns `{ recordsKept, bytesBefore, bytesAfter }`.
- `db.close(): Promise<void>` — Flushes pending writes and releases the exclusive directory lock.

### `Collection<T>`

- `insert(doc: T): Promise<T & { _id: string }>` — Inserts a document (auto-generating a 26-char ULID `_id` if omitted). Throws `ALREADY_EXISTS` on duplicate `_id` or `UNIQUE_VIOLATION` on unique index conflict.
- `insertWithTtl(doc: T, ttlMs: number): Promise<T & { _id: string }>` — Inserts a document that expires automatically after `ttlMs` milliseconds.
- `upsert(doc: T): Promise<T & { _id: string }>` — Inserts or replaces a document.
- `get(id: string): Promise<(T & { _id: string }) | null>` — Fetches a document by `_id`.
- `ttl(id: string): Promise<number | null>` — Returns remaining TTL in milliseconds, or `null` if none/expired/missing.
- `delete(id: string): Promise<boolean>` — Deletes a document by `_id`.
- `count(): Promise<number>` — Returns the number of live documents in the collection.
- `createIndex(options: IndexOptions): Promise<void>` — Creates a secondary index (`{ name, fields, kind?: "btree" | "hash", unique?: boolean }`).
- `where(field: string): FieldFilterBuilder<T & { _id: string }>` — Starts a fluent query.
- `query(): QueryBuilder<T & { _id: string }>` — Creates an unfiltered `QueryBuilder`.

### `QueryBuilder<T>` & `FieldFilterBuilder<T>`

- Field operators: `.eq(v)`, `.ne(v)`, `.gt(v)`, `.gte(v)`, `.lt(v)`, `.lte(v)`, `.in(values)`, `.contains(v)`
- Combinators: `.where(field)` (AND), `.orWhere(field)` (OR)
- Modifiers: `.sort(field, "asc" | "desc")`, `.offset(n)`, `.limit(n)`, `.afterCursor(id)`, `.select(fields)`
- Execution: `.get(): Promise<T[]>`, `.first(): Promise<T | null>`

### `ZylonError`

All native/storage errors throw `ZylonError` with a typed `code`:
- `"LOCKED"` — Database directory/file is locked by another process
- `"NOT_FOUND"` — Database, index, or resource not found
- `"ALREADY_EXISTS"` — Duplicate document `_id` or index name
- `"INVALID_INPUT"` — Invalid arguments, collection name, or schema/query syntax
- `"CORRUPT_DATA"` — Checksum mismatch or unsupported file version
- `"UNIQUE_VIOLATION"` — Unique index constraint violated
- `"IO_ERROR"` — Underlying filesystem error
- `"CLOSED"` — Operation attempted after `db.close()`
- `"NATIVE_ERROR"` — Native addon loading or FFI failure

---

## 2. Rust Crates

- **`zylon-core`**:
  - `StorageEngine` — Single-file CRC32-checksummed append-only log (`open`, `open_with_sync_policy`, `put`, `put_with_ttl`, `get`, `delete`, `apply_batch`, `scan_prefix`, `stats`, `compact`, `snapshot`, `export_backup`, `purge_expired`).
  - `SegmentedStorageEngine` — Multi-file segmented WAL (`open`, `put`, `put_with_ttl`, `get`, `delete`, `apply_batch`, `scan_prefix`, `stats`, `start_background_compaction`, `wait_for_compaction`, `compact`).
- **`zylon-storage`**:
  - `Database` & `Collection` — Namespaced JSON document storage, `generate_ulid()`, `Schema` / `SchemaValidator` hooks, and `Document` / `Value` JSON parser/serializer.
- **`zylon-index`**:
  - `IndexManager` & `SecondaryIndex` — `IndexKind::BTree` (range + exact), `IndexKind::Hash` (exact), compound multi-field `IndexKey`, and `unique(true)` enforcement.
- **`zylon-query`**:
  - `Query`, `Filter` (`Field`, `And`, `Or`, `Not`), `where_field`, `SortOrder`, `QueryPage`, `execute_with_collection`, and aggregations (`count`, `sum`, `avg`, `min`, `max`).

Generate local Rust API docs with:
```powershell
cargo doc --workspace --no-deps --open
```

---

## 3. CLI, MCP Server & Windows GUI

### CLI & REPL (`packages/zylondb-cli`)
```powershell
node packages\zylondb-cli\src\cli.ts stats <dbDir>
node packages\zylondb-cli\src\cli.ts collections <dbDir>
node packages\zylondb-cli\src\cli.ts insert <dbDir> <collection> '{"name":"Alice"}'
node packages\zylondb-cli\src\cli.ts get <dbDir> <collection> <id>
node packages\zylondb-cli\src\cli.ts query <dbDir> <collection> --where name=Alice --sort age:desc --limit 10
node packages\zylondb-cli\src\cli.ts delete <dbDir> <collection> <id>
node packages\zylondb-cli\src\cli.ts compact <dbDir>
node packages\zylondb-cli\src\cli.ts repl <dbDir>
```

### MCP Server (`packages/zylondb-mcp`)
Long-lived Streamable HTTP JSON-RPC 2.0 service that opens the configured database once, serializes operations through a per-database queue, and enforces `_version` optimistic concurrency checks:
```powershell
node packages\zylondb-mcp\src\server.ts --db <dbDir> --host 127.0.0.1 --port 3100 --token <secret>
```
For stdio-only agents, connect via the stdio-to-service proxy:
```powershell
node packages\zylondb-mcp\src\proxy.ts --url http://127.0.0.1:3100/mcp --token <secret>
```
Exposed tools:
- `zylon_stats`
- `zylon_get`
- `zylon_insert` (initializes `_version: 1`)
- `zylon_update` (requires `expectedVersion`; rejects stale updates with `CONFLICT`)
- `zylon_delete` (supports optional `expectedVersion` guard)
- `zylon_query`
- `zylon_compact`

### Windows GUI (`packages/zylondb-gui`)
Launch ZylonDB Studio via `packages\zylondb-gui\launch-windows.bat` or:
```powershell
node packages\zylondb-gui\src\server.ts --open
```
Provides **Data Explorer**, **Database Stats**, **Settings**, and **Connect App** tabs.
