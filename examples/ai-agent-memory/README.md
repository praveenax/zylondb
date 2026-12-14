# ZylonDB AI Agent Persistence & GraphRAG Example

Demonstrates how to use ZylonDB as an embedded external memory store for AI agents:

- **Semantic & Episodic Memory**: JSON documents with `vector` (cosine/dot/L2) and `fulltext` (BM25) indexes
- **Working Memory**: TTL-backed ephemeral state (`insertWithTtl`)
- **Knowledge Graph**: Typed, weighted edges in a collection with multi-hop `db.traverse`
- **Hybrid Retrieval**: Combining `where`, `similarTo`, and `searchText` in one query
- **Query Explain**: Inspecting execution plans with `.explain()`

## Run

```bash
node examples/ai-agent-memory/agent-memory.mjs
```

## Multi-Agent Access via MCP (`zylondb-mcp`)

To share this same database across multiple AI agents or IDE assistants (Claude Desktop, Cursor, Windsurf) without file-lock conflicts, start the `zylondb-mcp` HTTP server once:

```bash
node packages/zylondb-mcp/src/server.ts --db ./agent-memory-db --host 127.0.0.1 --port 3100 --token your-secret-token
```

Or connect stdio-only MCP clients via `zylondb-mcp-proxy`:

```json
{
  "mcpServers": {
    "zylondb": {
      "command": "node",
      "args": [
        "packages/zylondb-mcp/src/proxy.ts",
        "--url",
        "http://127.0.0.1:3100/mcp",
        "--token",
        "your-secret-token"
      ]
    }
  }
}
```
