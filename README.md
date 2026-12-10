# ZylonDB

**Fast by nature. Simple by design.**

A lightweight, high-performance embedded document database for Node.js, powered by Rust.

> **Project status:** Active development. Core storage, document collections, indexing, query execution, Node-API bindings, TypeScript SDK, CLI/REPL, MCP server, benchmarks, and Windows GUI Studio are implemented and tested; not yet published as a v1.0 release.

## Why ZylonDB?

Modern applications shouldn't need complicated infrastructure just to store and query data.

ZylonDB combines the simplicity of document databases with the convenience of embedded storage and the performance of Rust.

### Design Principles

- **Zero Setup** — No separate database server or Docker container.
- **Simple Queries** — An intuitive TypeScript API for querying JSON documents.
- **Performance First** — Efficient B-Tree & Hash indexing, native query execution, and segmented WAL storage.
- **Persistent Storage** — CRC32-checksummed append-only logs, crash recovery, snapshots, and compaction.
- **Developer Friendly** — Built for Node.js & TypeScript with CLI, REPL, MCP server, and Windows GUI tooling.
- **Open Source** — Built transparently with community contributions.

## Developer Experience

```typescript
import { ZylonDB } from "./packages/zylondb/src/index.ts";

const db = await ZylonDB.open("./data", {
  syncPolicy: "always",
  maxSegmentBytes: 4 * 1024 * 1024,
  autoCompactThreshold: 4,
});

const users = db.collection("users");

await users.createIndex({
  name: "idx_age",
  fields: ["age"],
  kind: "btree",
});

await users.insert({
  name: "Alice",
  age: 28,
  city: "Chennai",
});

const results = await users
  .where("age")
  .gte(18)
  .sort("age", "desc")
  .limit(10)
  .get();

console.log(results);
await db.close();
```

## Implemented Features

See [docs/FEATURES.md](docs/FEATURES.md) for the full feature checklist.

- **Storage Engine (`crates/zylon-core`)**:
  - Versioned (`ZYLONDB\0` v1) append-only log with CRC32 checksums, exclusive file locking, and crash recovery.
  - Multi-file segmented WAL (`SegmentedStorageEngine`) with automatic segment rotation and lock-free background compaction.
  - Configurable sync policies (`Always`, `Batch`, `Periodic`, `Never`), atomic `WriteBatch`, key-value TTL / automatic expiration, prefix scans, storage stats, point-in-time `Snapshot`, and backup export.
- **Disk & Document Engine (`crates/zylon-storage`)**:
  - Namespaced `Database` & `Collection` abstractions with JSON `Document` / `Value` serialization, 26-char time-ordered ULID generation, and optional `Schema` / `SchemaValidator` hooks.
- **Indexing (`crates/zylon-index`)**:
  - B-Tree secondary indexes (exact + `gt`/`gte`/`lt`/`lte` range queries), Hash indexes, compound multi-field indexes (with dot-notation paths), and unique constraint enforcement.
- **Query Engine (`crates/zylon-query`)**:
  - Fluent AST (`And`, `Or`, `Not`, `eq`, `ne`, `gt`, `gte`, `lt`, `lte`, `in_list`, `contains`), multi-field sorting, offset/limit & cursor-based pagination, field projections, aggregations (`count`, `sum`, `avg`, `min`, `max`), and index-accelerated execution.
- **Node.js Native Bindings & TypeScript SDK (`crates/zylon-node`, `packages/zylondb`)**:
  - Node-API (`napi_register_module_v1`) native addon with structured `ZylonError` mapping and typed `ZylonDB` / `Collection` / `QueryBuilder` SDK.
- **Developer Tooling (`packages/zylondb-cli`, `packages/zylondb-mcp`, `packages/zylondb-gui`, `benchmarks/`)**:
  - **CLI & REPL**: `zylondb` commands (`stats`, `collections`, `insert`, `get`, `query`, `delete`, `compact`, `repl`).
  - **Windows GUI (`ZylonDB Studio`)**: Desktop window (`launch-windows.bat` / `--open`) to add/open databases, view & apply settings, browse/store/update/delete documents, view stats, and run compaction.
  - **MCP Server**: Stdio JSON-RPC 2.0 server (`zylondb-mcp`) exposing `zylon_stats`, `zylon_get`, `zylon_insert`, `zylon_query`, and `zylon_compact`.
  - **Benchmarks**: Throughput and p50/p95/p99 latency suite in `benchmarks/benchmark.ts`.

## Architecture

ZylonDB is organized as a Rust Cargo workspace paired with Node.js / TypeScript packages:

- **Rust Crates (`crates/`):**
  - `zylon-core` — Single-file & segmented WAL storage engines, crash recovery, TTL, snapshots, compaction
  - `zylon-storage` — `Database`, `Collection`, JSON `Document` model, ULID generator, schema validation
  - `zylon-index` — B-Tree, Hash, compound, and unique secondary indexes
  - `zylon-query` — Query AST, fluent builder, sorting, pagination, projections, aggregations
  - `zylon-node` — Node-API (`cdylib`) native bindings
- **TypeScript Packages (`packages/`):**
  - `zylondb` — TypeScript SDK
  - `zylondb-cli` — CLI and interactive REPL shell
  - `zylondb-mcp` — MCP server for AI agents
  - `zylondb-gui` — Windows GUI desktop application

### Architecture Flow

```mermaid
flowchart LR
    subgraph Clients[Applications and tools]
        App[Node.js app]
        CLI[CLI / REPL]
        MCP[MCP server]
        GUI[GUI server]
    end

    subgraph JS[TypeScript layer]
        SDK[ZylonDB SDK<br/>Collection API and QueryBuilder]
        Loader[Native addon loader]
    end

    subgraph Native[Rust native layer]
        NAPI[Node-API bindings]
        Bridge[NativeEngine bridge<br/>operation dispatch and error mapping]
        Docs[zylon-storage<br/>Database, Collection, Document, ULID, schema]
        Query[zylon-query<br/>filters, sorting, pagination, projections]
        Index[zylon-index<br/>B-Tree, Hash, compound indexes]
        Core[zylon-core<br/>segmented WAL, recovery, sync, compaction]
    end

    Disk[(Database files<br/>segments and checksummed records)]

    App --> SDK
    CLI --> SDK
    MCP --> SDK
    GUI --> SDK
    SDK --> Loader -->|JSON operation and payload| NAPI
    NAPI --> Bridge
    Bridge -->|CRUD, stats, compaction| Docs
    Bridge -->|query request| Query
    Query -->|select candidates / accelerate filters| Index
    Query -->|read collection documents| Docs
    Docs -->|namespaced keys and serialized documents| Core
    Core <--> Disk
    Disk -->|open and recover WAL| Core
    Core --> Docs --> Bridge
    Query --> Bridge
    Bridge -->|JSON result or structured error| NAPI
    NAPI --> Loader --> SDK
    SDK -->|result / mapped error| App
    SDK -->|result / mapped error| CLI
    SDK -->|result / mapped error| MCP
    SDK -->|result / mapped error| GUI
```

The CLI, MCP server, and GUI use the same SDK path as Node.js applications. Indexes accelerate query execution, while document data is stored by the core engine in the database files.

## Getting Started & Running Tests

Requires **Rust** (Cargo) and **Node.js 22+**.

```powershell
# 1. Run all Rust workspace tests and build the native addon
cargo test --workspace

# 2. Stage the compiled native addon for Node.js (Windows)
Copy-Item target\debug\zylon_node.dll packages\zylondb\native\zylon_node.node -Force

# 3. Run all Node.js SDK, CLI, MCP, and GUI tests
node --test packages\zylondb\test\zylondb.test.ts packages\zylondb-cli\test\cli.test.ts packages\zylondb-mcp\test\mcp.test.ts packages\zylondb-gui\test\gui.test.ts

# 4. Run benchmarks
node benchmarks\benchmark.ts

# 5. Launch the Windows GUI (ZylonDB Studio)
node packages\zylondb-gui\src\server.ts --open
```

## Roadmap

### v0.1 — Core Storage
- [x] Append-only storage engine
- [x] Basic key-value operations
- [x] Primary-key indexing
- [x] Persistence and crash recovery
- [x] Node.js native bindings

### v0.2 — Document Database
- [x] JSON document collections
- [x] CRUD operations
- [x] Simple query builder
- [x] Secondary indexes
- [x] Sorting and pagination

### v0.3 — Reliability
- [x] Compaction (single-file & background segmented WAL)
- [x] Database locking
- [x] Crash and corruption testing
- [x] Backup and restore (snapshots & point-in-time export)
- [x] File-format versioning

### v0.4 — Performance & Tooling
- [x] Query optimization (index-accelerated lookups & range scans)
- [x] Configurable sync policies & TTL expiration
- [x] Batched operations (`WriteBatch`)
- [x] Reproducible benchmarks (`benchmarks/benchmark.ts`)
- [x] CLI, REPL, MCP server, and Windows GUI

### v1.0 — Stable Release
- [ ] Stable public API & npm publish
- [ ] Prebuilt native binaries for Windows, macOS, and Linux
- [ ] Full API reference documentation
- [ ] Compatibility policy

## Contributing

ZylonDB is an open-source project. Contributions, discussions, bug reports, and architectural feedback are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md) to get started.

## License

ZylonDB is licensed under the MIT License. See [LICENSE](LICENSE) for details.
