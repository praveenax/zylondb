# ZylonDB Compatibility, Durability & Limitations

This document defines ZylonDB's Semantic Versioning (SemVer), on-disk storage format, supported platforms, durability policies, concurrency model, and known limitations starting with **v1.0.0**.

---

## 1. Semantic Versioning (SemVer)

All ZylonDB crates (`zylon-core`, `zylon-storage`, `zylon-index`, `zylon-query`, `zylon-node`, `zylon-ffi`, `zylon-server`) and npm packages (`zylondb`, `zylondb-cli`, `zylondb-mcp`, `zylondb-gui`) follow [Semantic Versioning 2.0.0](https://semver.org/):

- **MAJOR (`1.x` -> `2.0.0`)**: Breaking public API changes, removed methods/error codes, or breaking on-disk format changes without automatic backward read support.
- **MINOR (`1.0.x` -> `1.1.0`)**: Backward-compatible new features, new query operators, new SDK methods, or new optional configuration fields.
- **PATCH (`1.0.0` -> `1.0.1`)**: Bug fixes, performance improvements, and internal refactors with no public API or format breakage.

---

## 2. Supported Platforms & Runtimes

### Prebuilt Native Binaries (`release.yml`)
Release artifacts are built and published for:
- **Windows:** `win32-x64` (`x86_64-pc-windows-msvc`)
- **Linux:** `linux-x64` (`x86_64-unknown-linux-gnu`, `manylinux_2_28_x86_64`)
- **macOS:** `darwin-arm64` (`aarch64-apple-darwin`) and `darwin-x64` (`x86_64-apple-darwin`)

Other architectures (e.g., `linux-arm64`, `win32-arm64`) can be built from source with `cargo build --release -p zylon-node -p zylon-ffi`.

### Language Runtimes
- **Node.js (`zylondb`):** Requires **Node.js >= 20.0.0**. `zylondb` ships compiled JavaScript in `dist/` and targets the stable Node-API C ABI (`napi_register_module_v1`), so prebuilt `.node` binaries work across Node 20, 22, and newer without recompilation.
- **CLI / MCP / Studio (`zylondb-cli`, `zylondb-mcp`, `zylondb-gui`):** Currently execute `.ts` entry points directly and therefore require **Node.js >= 22.18.0** (native TypeScript type-stripping).
- **Python (`zylondb` on PyPI):** Requires **Python >= 3.9** (`ctypes` FFI over `zylon_ffi`).
- **Go (`zylondb-go`):** Tested with **Go 1.24+** (CGo / shared library over `zylon_ffi`).
- **Rust (`zylon-core` et al.):** Stable Rust toolchain (`edition = "2021"` / `"2024"`).

---

## 3. On-Disk Storage Format (`ZYLONDB\0` v1)

- Every single-file log (`StorageEngine`) and WAL segment (`SegmentedStorageEngine`) begins with a 12-byte header:
  - 8-byte magic: `ZYLONDB\0`
  - 4-byte little-endian `u32` format version: `1`
- Supported record operations in `v1`:
  - `OP_PUT = 1`
  - `OP_DELETE = 2`
  - `OP_PUT_TTL = 3` (adds 8-byte `u64` millisecond expiration timestamp)
- **v1.x Guarantee:** All `1.x` releases read and recover any valid `FILE_VERSION = 1` database file or segmented WAL directory created by an earlier `1.x` release.
- **Unknown Versions:** Opening a file with an unsupported `FILE_VERSION` fails with `CORRUPT_DATA` (`InvalidData`) without modifying the file on disk.
- **Encryption & Compression:** Optional ChaCha20-Poly1305 encryption (`encryptionKeyHex`) and LZ77 block compression (`compression: true`) are supported per database configuration.

---

## 4. Durability Policies (`syncPolicy`)

| Policy | Behavior | Crash Safety | Typical Use Case |
| :--- | :--- | :--- | :--- |
| **`always`** *(default)* | Calls `sync_all()` (`fsync`) on every write/batch | **Highest** — committed writes survive power loss | Financial records, audit logs, critical agent state |
| **`batch`** | Buffers writes in OS page cache; flushes on `compact()`, `commitTx()`, or `close()` | **Medium** — recent un-flushed writes may be lost on OS crash | Bulk imports, analytics, reproducible caches |
| **`periodic`** | Flushes asynchronously on `syncIntervalMs` (default `1000ms`) | **Medium** — up to `syncIntervalMs` of writes at risk on crash | High-frequency telemetry, session logs |
| **`never`** | Never calls `fsync` explicitly (OS decides when to flush) | **Lowest** — process-clean only | Ephemeral test databases, benchmarks |

**Crash Recovery:** Every record carries a CRC32 checksum. On reopen after an unclean shutdown, ZylonDB automatically truncates torn/incomplete tail records while preserving all prior checksum-verified records.

---

## 5. Concurrency Model & Limitations

- **Single-Process Exclusive Lock (`LOCK`):** Opening a database directory acquires an exclusive OS file lock. Attempting to open the same directory from a second process fails immediately with `ZylonError` (`code: "LOCKED"`).
- **In-Process Concurrency:** Within a single process, `zylon-core` / `zylon-storage` use `RwLock` synchronization so reads can proceed concurrently while writes serialize cleanly.
- **Multi-Agent / Multi-Process Access:** Do **not** open the same directory from two independent processes. Instead, run **`zylondb-mcp`** (Streamable HTTP + `zylondb-mcp-proxy`) or **`zylon-server`**, which open the database once, serialize writes through a FIFO `OperationQueue`, and enforce optimistic concurrency via `_version` (`VERSION_CONFLICT`).

---

## 6. Known Limitations

1. **In-Memory Index Footprint:** Secondary indexes (B-Tree, Hash, Vector, Full-Text) are held in memory for fast lookups and persisted via `_indexes.json` checkpoints (`checkpointIndexes()`). Extremely large datasets that exceed available RAM are not currently paged from disk for index traversal.
2. **Vector Index Algorithm:** Vector similarity (`similarTo`) currently performs exact/flat distance scoring (`cosine`, `dot`, `l2`), which is fast for thousands to tens of thousands of vectors per collection, rather than approximate HNSW for multi-million-vector datasets.
3. **Single-Host Embedded Scope:** ZylonDB is an embedded engine, not a distributed cluster database (no built-in Raft replication or multi-node sharding).
4. **Windows GUI Studio:** `zylondb-gui` launches a local HTTP server (`127.0.0.1:4789`) and opens Microsoft Edge `--app` mode on Windows; on Linux/macOS it can still be accessed in any browser at `http://127.0.0.1:4789`, though auto-launching `--open` targets Windows.
