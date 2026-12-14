# ZylonDB Benchmark Results

Tracks reproducible benchmark runs across engine changes.

## 2026-12-14 — Verified Release Build

**Environment:** `Node v22.19.0` | `win32-x64` | `AMD Ryzen 5 2400G with Radeon Vega Graphics`

### 1. Microbenchmark (`node benchmarks/benchmark.ts`, `BENCH_COUNT=200`)

| Operation | Throughput | Avg | p50 | p95 | p99 |
| :--- | ---: | ---: | ---: | ---: | ---: |
| `insert` (`Always` sync) | 841 ops/s | 1.186 ms | 1.096 ms | 1.688 ms | 1.855 ms |
| `insertMany` (200 docs) | 37,859 ops/s | — | — | — | — |
| `get` (point lookup) | 29,932 ops/s | 0.030 ms | 0.023 ms | 0.038 ms | 0.247 ms |
| `range query (limit 10)` | 9,393 ops/s | 0.106 ms | 0.085 ms | 0.145 ms | 0.748 ms |
| `patch + CAS` (`Batch`, enc + comp) | 11,687 ops/s | 0.085 ms | 0.079 ms | 0.108 ms | 0.255 ms |
| `commitTx` (2-col, enc) | 679 ops/s | 1.469 ms | 1.476 ms | 1.921 ms | 2.647 ms |
| `get` (`Batch`, enc + comp) | 29,419 ops/s | 0.033 ms | 0.029 ms | 0.045 ms | 0.105 ms |
| `hybrid recall (top 5)` (vector + BM25) | 251 ops/s | 3.984 ms | 3.690 ms | 7.729 ms | 13.768 ms |
| `graph traverse (depth 2)` | 1,896 ops/s | 0.521 ms | 0.391 ms | 1.406 ms | 1.966 ms |
| `query explain` | 853 ops/s | 1.165 ms | 0.925 ms | 2.208 ms | 4.429 ms |

### 2. ZylonDB vs SQLite (`node --no-warnings benchmarks/compare.ts`, `300` records)

#### Durable Sync (`ZylonDB Always` vs `SQLite WAL + FULL`)

| Operation | ZylonDB | SQLite (`node:sqlite`) |
| :--- | :--- | :--- |
| **Insert** | 649 ops/s (1.227 ms p50) | 770 ops/s (1.176 ms p50) |
| **Point Lookup (`get`)** | 49,219 ops/s (0.015 ms p50) | 143,988 ops/s (0.006 ms p50) |
| **Indexed Range (`limit 10`)** | 6,789 ops/s (0.137 ms p50) | 27,672 ops/s (0.031 ms p50) |

#### Buffered / Batch Sync (`ZylonDB Batch` vs `SQLite WAL + NORMAL`)

| Operation | ZylonDB | SQLite (`node:sqlite`) |
| :--- | :--- | :--- |
| **Insert** | **29,346 ops/s** (0.025 ms p50) | 12,362 ops/s (0.050 ms p50) |
| **Point Lookup (`get`)** | 54,784 ops/s (0.012 ms p50) | 104,610 ops/s (0.007 ms p50) |
| **Indexed Range (`limit 10`)** | 7,111 ops/s (0.134 ms p50) | 27,204 ops/s (0.029 ms p50) |

---

## 2026-12-13 — Post Agent-Ready Phases A–D + Game Phases 1–4

**Environment:** `Node v22.19.0` | `win32-x64` | `AMD Ryzen 5 2400G with Radeon Vega Graphics`

- `insert` (`Always`): 816 ops/s (1.147 ms p50) | `insertMany` (200 docs): 48,658 ops/s
- `ZylonDB Batch` Insert vs SQLite: 28,833 ops/s vs 11,527 ops/s
