# ZylonDB Benchmark Results

Tracks reproducible benchmark runs across engine changes.

## 2026-12-13 — Post Agent-Ready Phases A–D + Game Phases 1–4

**Environment:** `Node v22.19.0` | `win32-x64` | `AMD Ryzen 5 2400G with Radeon Vega Graphics`  
**Changes included:**
- **Game Phases 1–4:** `_version` CAS, `Patch` (`$set`/`$unset`/`$inc`/`$push`), multi-collection `commitTx`, LZ77 block compression, `ReadCollection` + `RwLock` concurrency, `_indexes.json` persistence, binary blobs, ChaCha20-Poly1305 encryption, `zylon-server`.
- **Agent Phases A–D:** `VectorIndex` (cosine/dot/L2) + `FullTextIndex` (BM25), filtered hybrid `similarTo` + `searchText`, `GraphTraversal` (BFS + cycle detection + temporal/weight filters), `Query::explain`, `zylon_remember` / `zylon_recall` (GraphRAG) / `zylon_link` / `zylon_traverse` / `zylon_explain`, namespace isolation, and TTL-backed `_audit`.

### 1. Microbenchmark (`node benchmarks\benchmark.ts`, `BENCH_COUNT=200`)

| Operation | Throughput | Avg | p50 | p95 | p99 |
| :--- | ---: | ---: | ---: | ---: | ---: |
| `insert` (`Always` sync) | 816 ops/s | 1.222 ms | 1.147 ms | 1.760 ms | 2.809 ms |
| `insertMany` (200 docs) | 48,658 ops/s | — | — | — | — |
| `get` (point lookup) | 39,448 ops/s | 0.023 ms | 0.015 ms | 0.032 ms | 0.187 ms |
| `range query (limit 10)` | 8,237 ops/s | 0.121 ms | 0.099 ms | 0.165 ms | 0.777 ms |
| `patch + CAS` (`Batch`, enc + comp) | 17,807 ops/s | 0.056 ms | 0.052 ms | 0.083 ms | 0.137 ms |
| `commitTx` (2-col, `Batch` + WAL sync, enc) | 746 ops/s | 1.338 ms | 1.211 ms | 1.845 ms | 4.496 ms |
| `get` (`Batch`, enc + comp) | 66,000 ops/s | 0.015 ms | 0.013 ms | 0.026 ms | 0.032 ms |
| `hybrid recall (top 5)` (vector + BM25) | 904 ops/s | 1.105 ms | 1.019 ms | 1.816 ms | 2.397 ms |
| `graph traverse (depth 2)` (indexed `from`) | 20,790 ops/s | 0.048 ms | 0.043 ms | 0.063 ms | 0.298 ms |
| `query explain` | 3,936 ops/s | 0.253 ms | 0.188 ms | 0.405 ms | 3.362 ms |

### 2. ZylonDB vs SQLite (`node --no-warnings benchmarks\compare.ts`, `300` records)

#### Durable Sync (`ZylonDB Always` vs `SQLite WAL + FULL`)

| Operation | ZylonDB | SQLite (`node:sqlite`) |
| :--- | :--- | :--- |
| **Insert** | 786 ops/s (1.143 ms p50) | 794 ops/s (1.206 ms p50) |
| **Point Lookup (`get`)** | 41,295 ops/s (0.016 ms p50) | 142,146 ops/s (0.006 ms p50) |
| **Indexed Range (`limit 10`)** | 13,303 ops/s (0.069 ms p50) | 30,586 ops/s (0.029 ms p50) |

#### Buffered / Batch Sync (`ZylonDB Batch` vs `SQLite WAL + NORMAL`)

| Operation | ZylonDB | SQLite (`node:sqlite`) |
| :--- | :--- | :--- |
| **Insert** | **28,833 ops/s** (0.025 ms p50) | 11,527 ops/s (0.052 ms p50) |
| **Point Lookup (`get`)** | 49,482 ops/s (0.015 ms p50) | 151,891 ops/s (0.006 ms p50) |
| **Indexed Range (`limit 10`)** | 12,343 ops/s (0.080 ms p50) | 23,905 ops/s (0.035 ms p50) |

---

## 2026-12-13 — Post Game Phases 1–4 (Baseline before Agent Phases A–D)

- `insertMany` (200 docs): 45,547 ops/s
- `patch + CAS` (`Batch`, enc + comp): 9,575 ops/s (0.092 ms p50)
- `commitTx` (2-col, `Batch`, enc): 730 ops/s (1.323 ms p50)
- `ZylonDB Batch` Insert vs SQLite: 36,577 ops/s vs 12,431 ops/s
