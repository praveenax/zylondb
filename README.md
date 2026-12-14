<div align="center">

<img src="docs/assets/zylondb-icon.png" alt="ZylonDB Icon" width="110" height="110" />

# ZylonDB

**Fast by nature. Simple by design.**

An embedded, zero-setup JSON document database powered by Rust — combining **ACID transactions**, **B-Tree/Hash/Vector/Full-Text indexes**, **Graph traversal**, and an **MCP Server for AI agents** in one lightweight engine.

Native bindings for **Node.js / TypeScript**, **Python**, **Go**, and **Rust**, plus **ZylonDB Studio** (GUI) and **CLI/REPL**.

[![CI](https://github.com/praveenax/zylondb/actions/workflows/ci.yml/badge.svg)](https://github.com/praveenax/zylondb/actions/workflows/ci.yml)
[![npm](https://img.shields.io/npm/v/zylondb?color=cb3837&logo=npm)](https://www.npmjs.com/package/zylondb)
[![crates.io](https://img.shields.io/crates/v/zylon-core?color=fc8d62&logo=rust)](https://crates.io/crates/zylon-core)
[![PyPI](https://img.shields.io/pypi/v/zylondb?color=3775a9&logo=python)](https://pypi.org/project/zylondb/)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

[Quickstart](#quickstart) • [AI Agents & MCP](#ai-agent-storage--mcp-server) • [ZylonDB Studio](#zylondb-studio) • [Benchmarks](#benchmarks) • [Comparison](docs/COMPARISON.md) • [API Docs](docs/API.md)

</div>

---

## Why ZylonDB?

- **Zero Infrastructure** — Embedded segmented WAL (`ZYLONDB\0` v1) with CRC32 checksums, exclusive file locking, and torn-tail crash recovery. No daemon or Docker container required.
- **Multi-Model in One Engine** — Schema-less JSON documents, B-Tree/Hash/Compound/Unique indexes, **Vector similarity** (`cosine`, `dot`, `l2`), **Full-Text BM25** (`searchText`), and **Graph traversal** (`traverse`) with cycle detection.
- **Safe Mutations** — Atomic partial patches (`$set`, `$unset`, `$inc`, `$push`), `_version` optimistic concurrency (CAS), multi-collection `commitTx`, TTL expiration, and optional LZ77 compression + ChaCha20-Poly1305 encryption.
- **Built for AI Agents** — Ships with **`zylondb-mcp`** (15 MCP tools including GraphRAG `zylon_recall`, `zylon_remember`, `zylon_link`, and `zylon_traverse`), Streamable HTTP + stdio proxy, and per-DB operation queuing.
- **Multi-Language Core** — One Rust core (`zylon-core`) powering **Node.js 20+ / TypeScript**, **Python 3.9+**, **Go 1.24+**, and **Rust**.

---

## Quickstart

### Node.js / TypeScript (`Node.js >= 20`)

```bash
npm install zylondb
```

```js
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

<details>
<summary><strong>Python & Go Quickstarts</strong></summary>

#### Python (`pip install zylondb`)
```python
from zylondb import ZylonDB

with ZylonDB.open("./data") as db:
    users = db.collection("users")
    users.insert({"name": "Alice", "age": 28, "city": "Chennai"})
    adults = users.where("age").gte(18).sort("age", "desc").limit(10).get()
    print(adults)
```

#### Go (`github.com/zylondb/zylondb-go`)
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

</details>

**Full Runnable Examples:**
- [examples/node-app](examples/node-app/README.md) — Complete Node.js issue tracker (indexes, `$inc`/`$push` patch, `commitTx`, TTL, stats).
- [examples/ai-agent-memory](examples/ai-agent-memory/README.md) — AI agent episodic/semantic memory, hybrid vector + BM25 search, and multi-hop graph traversal.

---

## AI Agent Storage & MCP Server

ZylonDB is designed to act as a **persistent, queryable external memory** for AI agents and IDE assistants without requiring a separate vector DB, graph DB, or SQL server:

- **Hybrid Retrieval:** Combine metadata filters (`where`), vector similarity (`similarTo`), and BM25 full-text search (`searchText`) in a single query.
- **Knowledge Graph & Working Memory:** Store weighted, typed edges and traverse multi-hop relationships (`db.traverse`), alongside TTL-expiring scratchpad documents (`insertWithTtl`).
- **Multi-Agent Concurrency via `zylondb-mcp`:** Opens the database once, serializes writes through a FIFO `OperationQueue`, and enforces `_version` CAS (`VERSION_CONFLICT`) across concurrent agents—with bearer auth and read-only token support.

**15 Built-in MCP Tools:**
`zylon_stats` • `zylon_get` • `zylon_insert` • `zylon_update` • `zylon_patch` • `zylon_delete` • `zylon_query` • `zylon_commit_tx` • `zylon_create_index` • `zylon_compact` • `zylon_remember` • `zylon_recall` • `zylon_link` • `zylon_traverse` • `zylon_explain`

```bash
# Start Streamable HTTP MCP server (loopback + bearer token)
node packages/zylondb-mcp/src/server.ts --db ./agent-db --host 127.0.0.1 --port 3100 --token <secret>

# Or bridge stdio-only MCP clients (Claude Desktop, Cursor, Windsurf) via proxy
node packages/zylondb-mcp/src/proxy.ts --url http://127.0.0.1:3100/mcp --token <secret>
```

---

## ZylonDB Studio

Inspect collections, run filtered queries, store/edit documents, monitor storage & reclaimable bytes, and trigger compaction with the built-in **ZylonDB Studio** (`packages/zylondb-gui`):

```bash
node packages/zylondb-gui/src/server.ts --open
```

<p align="center">
  <img src="docs/assets/zylondb-studio-dark.png" alt="ZylonDB Studio Dark Mode" width="49%" />
  <img src="docs/assets/zylondb-studio-light.png" alt="ZylonDB Studio Light Mode" width="49%" />
</p>

---

## Benchmarks

Measured with [benchmarks/compare.ts](benchmarks/compare.ts) and [benchmarks/benchmark.ts](benchmarks/benchmark.ts) against the release native addon (`Node v22.19.0`, `win32-x64`, `AMD Ryzen 5 2400G`, `300` records):

### ZylonDB vs. SQLite (`node:sqlite` WAL)

| Mode | Operation | ZylonDB | SQLite (`node:sqlite`) |
| :--- | :--- | :--- | :--- |
| **Durable** (`Always` vs `FULL`) | **Insert** | 649 ops/s (1.227 ms p50) | 770 ops/s (1.176 ms p50) |
| **Durable** (`Always` vs `FULL`) | **Point Lookup (`get`)** | 49,219 ops/s (0.015 ms p50) | 143,988 ops/s (0.006 ms p50) |
| **Durable** (`Always` vs `FULL`) | **Indexed Range (`limit 10`)** | 6,789 ops/s (0.137 ms p50) | 27,672 ops/s (0.031 ms p50) |
| **Buffered** (`Batch` vs `NORMAL`) | **Insert** | **29,346 ops/s** (0.025 ms p50) | 12,362 ops/s (0.050 ms p50) |
| **Buffered** (`Batch` vs `NORMAL`) | **Point Lookup (`get`)** | 54,784 ops/s (0.012 ms p50) | 104,610 ops/s (0.007 ms p50) |
| **Buffered** (`Batch` vs `NORMAL`) | **Indexed Range (`limit 10`)** | 7,111 ops/s (0.134 ms p50) | 27,204 ops/s (0.029 ms p50) |

See [benchmarks/README.md](benchmarks/README.md) for methodology, fairness notes, and reproduction steps, and [benchmarks/RESULTS.md](benchmarks/RESULTS.md) for full microbenchmark metrics (`insertMany`, `patch + CAS`, `commitTx`, `hybrid recall`, `graph traverse`).

---

## Choosing ZylonDB (Comparison & Limitations)

- **Transparent Comparison:** Read [docs/COMPARISON.md](docs/COMPARISON.md) for an honest breakdown of **ZylonDB vs. SQLite, LowDB, RocksDB/LevelDB, and LanceDB/Chroma**.
- **Compatibility, Durability & Concurrency:** Read [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md) for supported prebuilt platforms (`win32-x64`, `linux-x64`, `darwin-arm64`, `darwin-x64`), `syncPolicy` guarantees (`always`, `batch`, `periodic`, `never`), single-writer `LOCK` behavior, and known limitations.

---

## Architecture

| Layer | Crates / Packages | Responsibility |
| :--- | :--- | :--- |
| **Storage Engine** | `crates/zylon-core` | Segmented CRC32 WAL (`ZYLONDB\0` v1), file locking, crash recovery, TTL, LZ77, ChaCha20-Poly1305, snapshots, compaction |
| **Document & Query** | `crates/zylon-storage`, `zylon-index`, `zylon-query` | Collections, ULIDs, `_version` CAS, `patch`, `commitTx`, B-Tree/Hash/Vector/BM25 indexes, graph `traverse`, `explain` |
| **Native Bindings** | `crates/zylon-node`, `crates/zylon-ffi`, `crates/zylon-server` | Node-API (`cdylib`), C-ABI (`zylon.h`), standalone server crate |
| **SDKs & Tooling** | `packages/zylondb`, `zylondb-py`, `zylondb-go`, `zylondb-cli`, `zylondb-mcp`, `zylondb-gui` | Language SDKs, CLI/REPL, MCP server + stdio proxy, ZylonDB Studio |

---

## Contributing & Community

- **Contributing:** See [CONTRIBUTING.md](CONTRIBUTING.md) for Windows, Linux, and macOS build & test instructions.
- **Security:** See [SECURITY.md](SECURITY.md) for vulnerability reporting.
- **Roadmap & Changelog:** See [ROADMAP.md](ROADMAP.md) and [CHANGELOG.md](CHANGELOG.md).
- **License:** MIT — see [LICENSE](LICENSE).
