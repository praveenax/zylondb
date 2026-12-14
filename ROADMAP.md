# ZylonDB Roadmap

This roadmap outlines completed milestones and upcoming priorities. For a granular feature-by-feature checklist, see [docs/FEATURES.md](docs/FEATURES.md).

## Completed (`v1.0.0` – `v1.1.0`)

- **Core Storage Engine (`zylon-core`):** CRC32-checksummed segmented WAL (`ZYLONDB\0` v1), exclusive file locking, torn-tail crash recovery, TTL expiration, LZ77 compression, ChaCha20-Poly1305 encryption, snapshots, and background compaction.
- **Document & Query Engine (`zylon-storage`, `zylon-index`, `zylon-query`):** ULID IDs, B-Tree / Hash / Compound / Unique indexes, `_version` CAS optimistic concurrency, `$set`/`$unset`/`$inc`/`$push` partial patches, multi-collection `commitTx`, and query `explain()`.
- **AI Agent & GraphRAG Engine:** Vector similarity (`cosine`, `dot`, `l2`), Full-Text BM25 (`searchText`), filtered hybrid retrieval, multi-hop graph `traverse`, and `_indexes.json` persistence.
- **Tooling & Bindings:** Node.js/TypeScript (`zylondb`), Python (`zylondb`), Go (`zylondb-go`), CLI/REPL (`zylondb-cli`), ZylonDB Studio (`zylondb-gui`), and MCP Server (`zylondb-mcp` with 15 tools + HTTP/stdio proxy).

## Near-Term (`v1.2.x`)

- **Compiled npm Binaries for CLI / MCP / Studio:** Ship compiled `dist/` JavaScript for `zylondb-cli`, `zylondb-mcp`, and `zylondb-gui` so they run seamlessly on Node.js 20+ as well as Node 22+.
- **Cross-Platform Studio Launcher:** Support `zylondb studio` across Linux, macOS, and Windows.
- **MCP Live Notifications:** SSE `notifications/resources/updated` backed by collection change watchers.
- **GroupBy Aggregations:** Native `groupBy` analytics queries in `zylon-query` and TypeScript/Python/Go SDKs.

## Medium-Term (`v1.3.x`+)

- **Approximate Nearest Neighbor (HNSW):** Disk-friendly HNSW vector index option alongside exact flat search for larger embedding collections.
- **Backup Scheduling & PITR:** Automated snapshot scheduling and point-in-time WAL restore.
- **Native TLS / mTLS for `zylondb-mcp`:** Built-in TLS termination for multi-host MCP deployments.
- **ARM64 Prebuilt Binaries:** Official `linux-arm64` and `win32-arm64` release artifacts.
