# ZylonDB Benchmarks

Reproducible benchmark scripts using Node.js 22+ with zero external dependencies.

## 1. ZylonDB Microbenchmark

Measures `insert`, `get` (point lookup), and indexed `range query (limit 10)`:

```powershell
cargo build --release -p zylon-node
Copy-Item target\release\zylon_node.dll target\release\zylon_node.node -Force
$env:ZYLON_NATIVE_PATH = "$PWD\target\release\zylon_node.node"
node benchmarks\benchmark.ts
```

## 2. ZylonDB vs SQLite (`node:sqlite`) Comparison

Compares ZylonDB directly against Node.js's built-in `node:sqlite` (`DatabaseSync` in WAL mode) under both durable sync (`Always` vs `FULL`) and buffered sync (`Batch` vs `NORMAL`):

```powershell
$env:ZYLON_NATIVE_PATH = "$PWD\target\release\zylon_node.node"
node --no-warnings benchmarks\compare.ts
```

Set `BENCH_COUNT` to adjust dataset size (default: `300`):

```powershell
$env:BENCH_COUNT = "1000"
node --no-warnings benchmarks\compare.ts
```

## 3. Recorded Results

See [RESULTS.md](RESULTS.md) for historical benchmark runs and tracked performance changes.
