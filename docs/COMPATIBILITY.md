# ZylonDB Compatibility & Versioning Policy

This document defines ZylonDB's Semantic Versioning (SemVer), on-disk storage format, and runtime compatibility guarantees starting with **v1.0.0**.

## 1. Semantic Versioning (SemVer)

All ZylonDB crates (`zylon-core`, `zylon-storage`, `zylon-index`, `zylon-query`, `zylon-node`) and npm packages (`zylondb`, `zylondb-cli`, `zylondb-mcp`, `zylondb-gui`) follow [Semantic Versioning 2.0.0](https://semver.org/):

- **MAJOR (`1.x` -> `2.0.0`)**: Breaking public API changes, removed methods/error codes, or breaking on-disk format changes without automatic backward read support.
- **MINOR (`1.0.x` -> `1.1.0`)**: Backward-compatible new features, new query operators, new SDK methods, or new optional configuration fields.
- **PATCH (`1.0.0` -> `1.0.1`)**: Bug fixes, performance improvements, and internal refactors with no public API or format breakage.

## 2. On-Disk Storage Format (`ZYLONDB\0` v1)

- Every single-file log (`StorageEngine`) and WAL segment (`SegmentedStorageEngine`) begins with a 12-byte header:
  - 8-byte magic: `ZYLONDB\0`
  - 4-byte little-endian `u32` format version: `1`
- Supported record operations in `v1`:
  - `OP_PUT = 1`
  - `OP_DELETE = 2`
  - `OP_PUT_TTL = 3` (adds 8-byte `u64` millisecond expiration timestamp)
- **v1.x Guarantee**: All `1.x` releases will read and recover any valid `FILE_VERSION = 1` database file or segmented WAL directory created by an earlier `1.x` release.
- **Unknown Versions**: Opening a file with an unsupported `FILE_VERSION` (e.g., `v2` opened by a `v1` binary) fails with `ErrorKind::InvalidData` (`CORRUPT_DATA`) without modifying the file on disk.
- **Future Format Changes**: Any future `v2` on-disk format will only be introduced in a major release (or with an explicit migration/dual-read path).

## 3. Native ABI & Runtime Support

- **Node.js**: Requires **Node.js >= 20.0.0** (Node.js 22+ recommended for native TypeScript execution).
- **Node-API Stability**: `zylon-node` targets the stable Node-API C ABI (`napi_register_module_v1`), ensuring prebuilt `.node` binaries work across Node.js major versions without recompilation.
- **Rust**: Targets the **stable** Rust toolchain (`edition = "2021"` / `"2024"`).
- **Supported Prebuilt Platforms**:
  - Windows (`win32-x64`)
  - Linux (`linux-x64`)
  - macOS (`darwin-arm64`, `darwin-x64`)
