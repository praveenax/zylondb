# Changelog

All notable changes to ZylonDB are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Fixed
- Fixed `packages/zylondb/package.json` `main` and `exports` entry points to resolve to compiled `./dist/index.js` instead of `./src/index.ts`, enabling compatibility with Node.js 20+ and standard `node_modules` resolution.
- Rebuilt `packages/zylondb/dist/` so compiled JS/`.d.ts` exports include `patch`, `commitTx`, `checkpointIndexes`, `traverse`, `similarTo`, `searchText`, and `explain`.

### Added
- Complete Node.js issue tracker example (`examples/node-app/`) and AI agent GraphRAG persistence example (`examples/ai-agent-memory/`).
- ZylonDB Studio dark/light mode screenshots (`docs/assets/zylondb-studio-dark.png`, `docs/assets/zylondb-studio-light.png`).
- Transparent database comparison guide (`docs/COMPARISON.md`), `SECURITY.md`, `ROADMAP.md`, `CHANGELOG.md`, and GitHub issue/PR templates.
- Expanded `CONTRIBUTING.md`, `docs/COMPATIBILITY.md`, and `benchmarks/README.md` with platform-specific instructions, durability/concurrency policies, and reproducible benchmark methodology.
- Improved npm package metadata (`keywords`, `repository`, `homepage`, `bugs`, `author`).

## [1.1.0] - 2026-12-13

### Added
- **AI Agent & GraphRAG Capabilities:** `vector` (`cosine`, `dot`, `l2`) and `fulltext` (BM25) secondary indexes, filtered hybrid search (`similarTo` + `searchText`), multi-hop graph `traverse`, and `query().explain()`.
- **Expanded MCP Server (`zylondb-mcp`):** Added `zylon_patch`, `zylon_commit_tx`, `zylon_create_index`, `zylon_recall`, `zylon_remember`, `zylon_link`, `zylon_traverse`, `zylon_explain`, namespace isolation, and read-only bearer token support.
- **Engine Enhancements:** `_version` optimistic concurrency (CAS), atomic `patch` (`$set`, `$unset`, `$inc`, `$push`), multi-collection `commitTx`, LZ77 block compression, ChaCha20-Poly1305 encryption (`encryptionKeyHex`), `RwLock` concurrent reads, `_indexes.json` persistence, and `zylon-server` crate.

## [1.0.0] - 2026-11-17

### Added
- Initial stable release of `zylon-core`, `zylon-storage`, `zylon-index`, `zylon-query`, `zylon-node`, `zylondb` (Node.js/TS), `zylondb-py` (Python), `zylondb-go` (Go), `zylondb-cli`, `zylondb-mcp`, and `zylondb-gui`.
- Segmented CRC32-checksummed WAL (`ZYLONDB\0` v1), exclusive file locking, torn-tail crash recovery, TTL expiration, B-Tree/Hash/Compound/Unique indexes, and background compaction.
