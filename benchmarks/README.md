# ZylonDB Benchmarks

Reproducible benchmark scripts using Node.js 22+ with zero external npm dependencies.

## 1. Prerequisites & Setup

Build the release native addon and point `ZYLON_NATIVE_PATH` to it (or copy it into `packages/zylondb/native/`):

### Windows (PowerShell)
```powershell
cargo build --release -p zylon-node
Copy-Item target\release\zylon_node.dll packages\zylondb\native\zylon_node.win32-x64.node -Force
$env:ZYLON_NATIVE_PATH = "$PWD\packages\zylondb\native\zylon_node.win32-x64.node"
```

### Linux (`x64`)
```bash
cargo build --release -p zylon-node
cp target/release/libzylon_node.so packages/zylondb/native/zylon_node.linux-x64.node
export ZYLON_NATIVE_PATH="$PWD/packages/zylondb/native/zylon_node.linux-x64.node"
```

### macOS (`arm64` / `x64`)
```bash
cargo build --release -p zylon-node
ARCH=$(node -p "process.arch")
cp target/release/libzylon_node.dylib "packages/zylondb/native/zylon_node.darwin-${ARCH}.node"
export ZYLON_NATIVE_PATH="$PWD/packages/zylondb/native/zylon_node.darwin-${ARCH}.node"
```

---

## 2. Running the Benchmarks

### ZylonDB Microbenchmark (`benchmarks/benchmark.ts`)
Measures single-record `insert`, `insertMany`, `get`, `range query (limit 10)`, `patch + CAS` (encrypted + compressed), `commitTx` (2-collection atomic tx), `hybrid recall` (vector + BM25), `graph traverse (depth 2)`, and `query explain`:

```bash
node benchmarks/benchmark.ts
```

Adjust dataset size with `BENCH_COUNT` (default: `200`):

```bash
BENCH_COUNT=1000 node benchmarks/benchmark.ts
```

### ZylonDB vs SQLite (`benchmarks/compare.ts`)
Compares ZylonDB against Node.js's built-in `node:sqlite` (`DatabaseSync` in WAL mode). `--no-warnings` suppresses Node 22's `ExperimentalWarning` for `node:sqlite`:

```bash
node --no-warnings benchmarks/compare.ts
```

Adjust dataset size with `BENCH_COUNT` (default: `300`):

```bash
BENCH_COUNT=1000 node --no-warnings benchmarks/compare.ts
```

---

## 3. Methodology & Fairness Notes

- **Isolation:** Each benchmark run creates a fresh temporary directory via `os.tmpdir()` and deletes it on completion.
- **Warmup:** Point lookups (`get`) perform 20 warmup reads and indexed range queries perform 10 warmup queries before timing begins.
- **Timing & Percentiles:** Each operation is timed individually with `performance.now()`. Throughput (`ops/s`) is computed from total wall-clock elapsed time; `avg`, `p50`, `p95`, and `p99` are computed from sorted per-operation latencies.
- **Durability Equivalence:**
  - **Durable Sync:** `ZylonDB (syncPolicy: "always")` flushes every write with `sync_all` (`fsync`), compared against `SQLite (PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL)`.
  - **Buffered Sync:** `ZylonDB (syncPolicy: "batch")` buffers writes and flushes on batch/close, compared against `SQLite (PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL)`.
- **Interpreting Results:**
  - ZylonDB's append-only WAL excels at **buffered/batch writes** (`~2.4x` faster than SQLite `WAL + NORMAL` in our runs).
  - `node:sqlite` uses prepared statements with positional SQL columns directly in-process, whereas ZylonDB serializes JSON documents across the Node-API (`N-API`) boundary. As a result, SQLite has lower per-call overhead on **in-process point lookups** and **simple range scans**, while ZylonDB provides native schema-less JSON, vector/BM25 hybrid search, and graph traversal in the same engine.
- **Variance:** Disk I/O (`syncPolicy: "always"` and `SQLite FULL`) depends heavily on NVMe/SSD vs HDD, OS filesystem caching, and background antivirus/indexer activity. Always compare runs on the same machine and storage volume.

## 4. Recorded Results

See [RESULTS.md](RESULTS.md) for historical and current benchmark runs.
