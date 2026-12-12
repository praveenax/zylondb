# ZylonDB Benchmark Results

Tracks reproducible benchmark runs across engine changes.

## 2026-12-13 — Post Phase 1–4 (Game-Ready Engine)

**Environment:** `Node v22.19.0` | `win32-x64` | `AMD Ryzen 5 2400G with Radeon Vega Graphics`  
**Changes included:**
- **Phase 1:** `_version` tracking + optimistic CAS, atomic `$set`/`$unset`/`$inc`/`$push` `Patch` operators, multi-collection ACID `Transaction` (`commitTx`).
- **Phase 2:** Zero-dependency LZ77 block compression (`compression: true`), `ReadCollection` + `RwLock` concurrent FFI/server reads, on-disk `_indexes.json` persistence.
- **Phase 3:** Raw binary blobs (`put_blob`/`get_blob`) + binary FFI, RFC 8439 ChaCha20-Poly1305 AEAD encryption at rest (`encryptionKeyHex`).
- **Phase 4:** Multi-client TCP/NDJSON server daemon (`zylon-server`).

### 1. Microbenchmark (`node benchmarks\benchmark.ts`, `BENCH_COUNT=200`)

| Operation | Throughput | Avg | p50 | p95 | p99 |
| :--- | ---: | ---: | ---: | ---: | ---: |
| `insert` (`Always` sync) | 826 ops/s | 1.206 ms | 1.131 ms | 1.606 ms | 2.324 ms |
| `insertMany` (200 docs) | 45,547 ops/s | — | — | — | — |
| `get` (point lookup) | 47,410 ops/s | 0.021 ms | 0.013 ms | 0.023 ms | 0.287 ms |
| `range query (limit 10)` | 3,189 ops/s | 0.312 ms | 0.269 ms | 0.498 ms | 1.025 ms |
| `patch + CAS` (`Batch`, enc + comp) | 9,575 ops/s | 0.104 ms | 0.092 ms | 0.178 ms | 0.358 ms |
| `commitTx` (2-col, `Batch` + WAL sync, enc) | 730 ops/s | 1.366 ms | 1.323 ms | 1.907 ms | 2.226 ms |
| `get` (`Batch`, enc + comp) | 30,516 ops/s | 0.032 ms | 0.029 ms | 0.048 ms | 0.062 ms |

### 2. ZylonDB vs SQLite (`node --no-warnings benchmarks\compare.ts`, `300` records)

#### Durable Sync (`ZylonDB Always` vs `SQLite WAL + FULL`)

| Operation | ZylonDB | SQLite (`node:sqlite`) |
| :--- | :--- | :--- |
| **Insert** | 749 ops/s (1.133 ms p50) | 771 ops/s (1.218 ms p50) |
| **Point Lookup (`get`)** | 62,313 ops/s (0.012 ms p50) | 113,456 ops/s (0.008 ms p50) |
| **Indexed Range (`limit 10`)** | 11,741 ops/s (0.080 ms p50) | 26,144 ops/s (0.036 ms p50) |

#### Buffered / Batch Sync (`ZylonDB Batch` vs `SQLite WAL + NORMAL`)

| Operation | ZylonDB | SQLite (`node:sqlite`) | Baseline (Pre-Phase 1–4) |
| :--- | :--- | :--- | :--- |
| **Insert** | **36,577 ops/s** (0.019 ms p50) | 12,431 ops/s (0.050 ms p50) | 29,914 ops/s (0.023 ms p50) |
| **Point Lookup (`get`)** | **69,860 ops/s** (0.012 ms p50) | 123,952 ops/s (0.008 ms p50) | 46,043 ops/s (0.016 ms p50) |
| **Indexed Range (`limit 10`)** | **14,735 ops/s** (0.067 ms p50) | 26,703 ops/s (0.029 ms p50) | 11,470 ops/s (0.087 ms p50) |
