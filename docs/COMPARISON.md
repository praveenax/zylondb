# ZylonDB Database Comparison Guide

Choosing an embedded database involves real trade-offs. This guide compares ZylonDB transparently against common alternatives so you can pick the right tool for your workload.

## At a Glance

| Capability | ZylonDB | SQLite (`node:sqlite` / `better-sqlite3`) | LowDB | RocksDB / LevelDB | LanceDB / Chroma (embedded) |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Data Model** | Schema-less JSON documents + Graph edges | Relational tables (+ JSON1) | Single JSON file in memory | Raw key-value (`byte[] -> byte[]`) | Vector tables + metadata |
| **Storage Engine** | Segmented WAL (`CRC32` + optional LZ77 + ChaCha20-Poly1305) | B-Tree pages + WAL | Full-file JSON rewrite | LSM-Tree | Lance / Parquet / SQLite+HNSW |
| **Secondary Indexes** | B-Tree, Hash, Compound, Unique, Vector, Full-Text (BM25) | B-Tree, Unique, FTS5 (extension) | None (linear scan) | None natively (manual prefix keys) | ANN vector + metadata filters |
| **Graph Traversal** | Built-in BFS (`traverse` with cycle detection, weights, temporal filters) | Recursive CTEs | Manual | Manual | None |
| **AI Agent / MCP** | Native `zylondb-mcp` server (15 tools, GraphRAG recall, `_version` CAS) | External wrappers | None | None | Python/JS SDKs, external MCP |
| **Built-in GUI** | ZylonDB Studio (`zylondb-gui`) | External tools (DB Browser) | None | None | External |
| **Multi-Language** | Rust, Node.js, Python, Go | C, Node.js, Python, Go, Rust, etc. | JS/TS only | C++, Rust, Go, Node.js, Python | Python, JS/TS, Rust |

---

## Detailed Comparisons

### ZylonDB vs. SQLite
- **Where SQLite wins:**
  - Decades of battle-tested production maturity and tooling ecosystem.
  - Faster in-process point lookups (`~104k–144k ops/s` vs `~49k–55k ops/s`) and simple indexed range scans because `node:sqlite` avoids JSON serialization across an N-API boundary.
  - Rich SQL joins, window functions, and relational integrity (foreign keys).
- **Where ZylonDB wins:**
  - **Buffered/batch write throughput:** `~29.3k ops/s` vs `~12.4k ops/s` (`SQLite WAL + NORMAL`) thanks to its append-only segmented WAL.
  - **Native JSON + Vector + BM25 + Graph in one embedded package:** No need to compile or load separate `sqlite-vec` / `fts5` extensions or write recursive CTEs for graph hops.
  - **Built-in AI agent tooling:** `zylondb-mcp` provides serialized multi-agent access, optimistic concurrency (`_version` CAS), and GraphRAG tools out of the box.

### ZylonDB vs. LowDB
- **Where LowDB wins:** Zero native binaries (pure JS), tiny footprint, human-readable single `.json` file for trivial config/CLI state.
- **Where ZylonDB wins:** LowDB rewrites the entire JSON file on every write and loads everything into memory without indexes. ZylonDB gives you crash-safe CRC32-checksummed WAL segments, secondary indexes, TTL expiration, compaction, and atomic transactions.

### ZylonDB vs. RocksDB / LevelDB
- **Where RocksDB/LevelDB wins:** Massive write-heavy key-value workloads (terabytes of data, LSM compaction tuning, bloom filters).
- **Where ZylonDB wins:** RocksDB/LevelDB only store raw `bytes -> bytes`. Building JSON documents, secondary indexes, query planners, vector search, and MCP tooling on top of raw KV requires thousands of lines of application code. ZylonDB provides those abstractions natively.

### ZylonDB vs. Dedicated Vector Stores (LanceDB, Chroma, Qdrant)
- **Where dedicated vector stores win:** Multi-million/billion-scale ANN indexing (IVF-PQ, disk-backed HNSW), distributed sharding, and GPU-accelerated indexing.
- **Where ZylonDB wins:** When your application or AI agent needs **structured documents + transactions + full-text BM25 + knowledge graph traversal + vector similarity** in a single embedded directory without running a separate vector server.

---

## When to Choose ZylonDB

- **Choose ZylonDB** if you are building local-first desktop/CLI apps, Node.js/Python/Go services, or **AI agents** that need persistent JSON memory, hybrid vector+BM25 search, graph links, TTL working memory, and MCP server integration with zero external infrastructure.
- **Choose SQLite / PostgreSQL** if you need complex relational SQL joins, strict tabular schemas, or decades-old ecosystem integrations (ORMs like Prisma/Drizzle).
- **Choose a dedicated vector DB (Qdrant/Milvus/Pinecone)** if you are indexing tens of millions of high-dimensional embeddings across distributed nodes.
