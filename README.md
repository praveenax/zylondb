<div align="center">

<img src="docs/assets/zylondb-icon.png" alt="ZylonDB Icon" width="120" height="120" />

# ZylonDB

**Fast by nature. Simple by design.**

An embedded, zero-setup JSON document database powered by Rust — with native bindings for **Node.js / TypeScript**, **Python**, **Go**, and **Rust**, plus a built-in **Windows GUI Studio**, **CLI/REPL**, and **MCP Server**.

[![CI](https://github.com/praveenax/zylondb/actions/workflows/ci.yml/badge.svg)](https://github.com/praveenax/zylondb/actions/workflows/ci.yml)
[![npm](https://img.shields.io/npm/v/zylondb?color=cb3837&logo=npm)](https://www.npmjs.com/package/zylondb)
[![crates.io](https://img.shields.io/crates/v/zylon-core?color=fc8d62&logo=rust)](https://crates.io/crates/zylon-core)
[![PyPI](https://img.shields.io/pypi/v/zylondb?color=3775a9&logo=python)](https://pypi.org/project/zylondb/)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

[Quickstart](#30-second-quickstart) • [Benchmarks](#benchmarks) • [Features](#implemented-features) • [API Reference](docs/API.md) • [Compatibility](docs/COMPATIBILITY.md)

</div>

---

## 30-Second Quickstart

### Node.js / TypeScript
```bash
npm install zylondb
```

```typescript
import { ZylonDB } from "zylondb";

const db = await ZylonDB.open("./data");
const users = db.collection("users");

await users.createIndex({ name: "idx_age", fields: ["age"], kind: "btree" });
await users.insert({ name: "Alice", age: 28, city: "Chennai" });

const adults = await users
  .where("age")
  .gte(18)
  .sort("age", "desc")
  .limit(10)
  .get();

console.log(adults);
await db.close();
```

### Python
```bash
pip install zylondb
```

```python
from zylondb import ZylonDB

with ZylonDB.open("./data") as db:
    users = db.collection("users")
    users.insert({"name": "Alice", "age": 28, "city": "Chennai"})
    adults = users.where("age").gte(18).sort("age", "desc").limit(10).get()
    print(adults)
```

### Go
```go
package main

import (
	"fmt"
	zylondb "github.com/zylondb/zylondb-go"
)

func main() {
	db, _ := zylondb.Open("./data")
	defer db.Close()

	users := db.Collection("users")
	users.Insert(zylondb.Document{"name": "Alice", "age": 28, "city": "Chennai"})
	adults, _ := users.Where("age").Gte(18).Sort("age", "desc").Limit(10).Get()
	fmt.Println(adults)
}
```

---

## Benchmarks

Measured with [benchmarks/compare.ts](benchmarks/compare.ts) against the compiled release native addon (`Node v22.19.0`, `win32-x64`, `AMD Ryzen 5 2400G`, `300` records, B-Tree indexed range query):

### Durable Sync (`ZylonDB Always` vs `SQLite WAL + FULL`)

| Operation | ZylonDB | SQLite (`node:sqlite`) |
| :--- | :--- | :--- |
| **Insert** | **830 ops/s** (1.124 ms p50) | 761 ops/s (1.220 ms p50) |
| **Point Lookup (`get`)** | **50,591 ops/s** (0.016 ms p50) | 63,876 ops/s (0.007 ms p50) |
| **Indexed Range (`limit 10`)** | **11,745 ops/s** (0.078 ms p50) | 6,020 ops/s (0.149 ms p50) |

### Buffered / Batch Sync (`ZylonDB Batch` vs `SQLite WAL + NORMAL`)

| Operation | ZylonDB | SQLite (`node:sqlite`) |
| :--- | :--- | :--- |
| **Insert** | **29,914 ops/s** (0.023 ms p50) | 12,299 ops/s (0.048 ms p50) |
| **Point Lookup (`get`)** | **46,043 ops/s** (0.016 ms p50) | 135,820 ops/s (0.007 ms p50) |
| **Indexed Range (`limit 10`)** | **11,470 ops/s** (0.087 ms p50) | 22,459 ops/s (0.044 ms p50) |

Reproduce locally (see [benchmarks/README.md](benchmarks/README.md)):
```powershell
node --no-warnings benchmarks\compare.ts
```

---

## Why ZylonDB?

- **Zero Setup** — Embedded storage with no external database server or Docker container.
- **Multi-Language** — First-class SDKs for **Node.js / TypeScript**, **Python**, **Go**, and **Rust** backed by a single Rust core.
- **Fast Indexed Queries** — B-Tree & Hash secondary indexes, compound indexes, top-K early stopping, batch fetches (`get_many`), bounded hot-read cache, and open sealed-segment handles.
- **Crash-Safe Persistence** — CRC32-checksummed segmented WAL, exclusive file locking, torn-tail recovery, TTL expiration, snapshots, and background compaction.
- **Built-in Developer Tooling** — Includes **ZylonDB Studio** (Windows GUI), **CLI + Interactive REPL** (`zylondb-cli`), and an **MCP Server** (`zylondb-mcp`) for AI agents.

---

## Implemented Features

See [docs/FEATURES.md](docs/FEATURES.md) for the complete checklist and [docs/API.md](docs/API.md) for full API documentation.

- **Storage Engine (`crates/zylon-core`)**:
  - Versioned (`ZYLONDB\0` v1) append-only log with CRC32 checksums, exclusive file locking, and crash recovery.
  - Multi-file segmented WAL (`SegmentedStorageEngine`) with automatic segment rotation, open sealed-segment handles, bounded `ReadCache`, `get_many` batching, and lock-free background compaction.
  - Configurable sync policies (`Always`, `Batch`, `Periodic`, `Never`), atomic `WriteBatch`, key-value TTL / automatic expiration, prefix scans, storage stats, point-in-time `Snapshot`, and backup export.
- **Disk & Document Engine (`crates/zylon-storage`)**:
  - Namespaced `Database` & `Collection` abstractions with JSON `Document` / `Value` serialization, 26-char time-ordered ULID generation, `get_raw` / `get_many_raw`, and optional `Schema` / `SchemaValidator` hooks.
- **Indexing (`crates/zylon-index`)**:
  - B-Tree secondary indexes (exact + `gt`/`gte`/`lt`/`lte` range queries), Hash indexes, compound multi-field indexes (with dot-notation paths), and unique constraint enforcement.
- **Query Engine (`crates/zylon-query`)**:
  - Fluent AST (`And`, `Or`, `Not`, `eq`, `ne`, `gt`, `gte`, `lt`, `lte`, `in_list`, `contains`), multi-field sorting, offset/limit & cursor-based pagination, field projections, aggregations (`count`, `sum`, `avg`, `min`, `max`), and batch-fetched top-K index execution.
- **Language Bindings & Tooling**:
  - **Node.js / TypeScript**: `crates/zylon-node` + `packages/zylondb`
  - **Python**: `crates/zylon-ffi` + `packages/zylondb-py`
  - **Go**: `crates/zylon-ffi` + `packages/zylondb-go`
  - **CLI & REPL**: `packages/zylondb-cli` (`stats`, `collections`, `insert`, `get`, `query`, `delete`, `compact`, `repl`)
  - **Windows GUI (`ZylonDB Studio`)**: `packages/zylondb-gui` (add/browse/open recent databases, configure settings, store/update/query documents, inspect stats, and view app connection steps)
  - **MCP Server**: `packages/zylondb-mcp` (`zylon_stats`, `zylon_get`, `zylon_insert`, `zylon_query`, `zylon_compact`)

---

## Architecture

- **Rust Crates (`crates/`):**
  - `zylon-core` — Single-file & segmented WAL storage engines, crash recovery, TTL, snapshots, compaction
  - `zylon-storage` — `Database`, `Collection`, JSON `Document` model, ULID generator, schema validation
  - `zylon-index` — B-Tree, Hash, compound, and unique secondary indexes
  - `zylon-query` — Query AST, fluent builder, sorting, pagination, projections, aggregations
  - `zylon-node` — Node-API (`cdylib`) native bindings
  - `zylon-ffi` — C-ABI (`cdylib` + `include/zylon.h`) shared library for Python, Go, C/C++, and .NET
- **Packages & Examples (`packages/`, `examples/`):**
  - `packages/zylondb` (Node.js/TypeScript), `packages/zylondb-py` (Python), `packages/zylondb-go` (Go)
  - `packages/zylondb-cli`, `packages/zylondb-mcp`, `packages/zylondb-gui`
  - `examples/cli-sample`, `examples/python-sample`, `examples/go-sample`

---

## Running Tests & Tools Locally

Requires **Rust** (Cargo), **Node.js 22+**, and optionally **Python 3.9+** / **Go 1.24+**.

```powershell
# 1. Run all Rust workspace tests & build release native libraries
cargo test --workspace
cargo build --release -p zylon-node -p zylon-ffi

# 2. Run Node.js SDK, CLI, MCP, and GUI tests
Copy-Item target\release\zylon_node.dll packages\zylondb\native\zylon_node.win32-x64.node -Force
node --test packages\zylondb\test\zylondb.test.ts packages\zylondb-cli\test\cli.test.ts packages\zylondb-mcp\test\mcp.test.ts packages\zylondb-gui\test\gui.test.ts

# 3. Run Python & Go tests
python -m unittest discover -s packages/zylondb-py/tests
Push-Location packages\zylondb-go; go test ./...; Pop-Location

# 4. Launch Windows GUI (ZylonDB Studio)
node packages\zylondb-gui\src\server.ts --open
```

---

## Contributing

Contributions, discussions, bug reports, and architectural feedback are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md) and [docs/FEATURES.md](docs/FEATURES.md) to get started.

## License

ZylonDB is licensed under the MIT License. See [LICENSE](LICENSE) for details.
