import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
// In an external project after `npm install zylondb`, use:
// import { ZylonDB } from "zylondb";
import { ZylonDB } from "../../packages/zylondb/dist/index.js";

const dbDir = mkdtempSync(join(tmpdir(), "zylondb-agent-mem-"));

// Deterministic toy embeddings (4D) so this example runs offline without an API key.
// In production, replace with embeddings from your model provider (e.g., 384D or 1536D).
function embed(topic) {
  switch (topic) {
    case "auth":
      return [0.95, 0.25, 0.05, 0.1];
    case "database":
      return [0.15, 0.92, 0.3, 0.1];
    case "deployment":
      return [0.1, 0.35, 0.9, 0.2];
    default:
      return [0.25, 0.25, 0.25, 0.25];
  }
}

async function main() {
  const db = await ZylonDB.open(dbDir, { syncPolicy: "always" });

  try {
    const memories = db.collection("memories");
    const edges = db.collection("memory_edges");
    const scratchpad = db.collection("working_memory");

    // 1. Create vector, full-text, and graph adjacency indexes
    await memories.createIndex({
      name: "idx_mem_vec",
      fields: ["embedding"],
      kind: "vector",
      dimensions: 4,
      metric: "cosine",
    });
    await memories.createIndex({
      name: "idx_mem_fts",
      fields: ["content"],
      kind: "fulltext",
    });
    await edges.createIndex({
      name: "idx_edge_from",
      fields: ["from"],
      kind: "hash",
    });

    // 2. Store long-term semantic memories
    const mAuth = await memories.insert({
      agentId: "architect-agent",
      kind: "decision",
      content: "Use short-lived JWT access tokens (15m) with rotating refresh tokens.",
      embedding: embed("auth"),
      confidence: 0.96,
    });

    const mWal = await memories.insert({
      agentId: "architect-agent",
      kind: "decision",
      content: "Configure ZylonDB syncPolicy=always for financial and audit collections.",
      embedding: embed("database"),
      confidence: 0.99,
    });

    const mDeploy = await memories.insert({
      agentId: "ops-agent",
      kind: "runbook",
      content: "Run zylondb compact before snapshot backup on production nodes.",
      embedding: embed("deployment"),
      confidence: 0.92,
    });

    // 3. Link related memories in a knowledge graph
    await edges.insertMany([
      { from: mAuth._id, to: mWal._id, type: "persisted_in", weight: 0.9 },
      { from: mWal._id, to: mDeploy._id, type: "operated_by", weight: 0.85 },
    ]);

    // 4. Store short-term working memory with 30s TTL
    await scratchpad.insertWithTtl(
      { taskId: "task-42", step: "verify-auth-flow", status: "active" },
      30_000
    );

    // 5. Hybrid retrieval: combine vector similarity + full-text BM25 + metadata filter
    const hits = await memories
      .where("agentId")
      .eq("architect-agent")
      .similarTo("embedding", embed("database"), "cosine")
      .searchText("content", "ZylonDB syncPolicy")
      .limit(3)
      .get();

    console.log("Hybrid recall hits:", hits.map((h) => h.content));

    // 6. Multi-hop graph expansion from the top seed
    if (hits.length > 0) {
      const graph = await db.traverse({
        edgeCollection: "memory_edges",
        startId: hits[0]._id,
        direction: "both",
        maxDepth: 2,
        minWeight: 0.5,
      });
      console.log("Graph expansion nodes:", graph.nodeIds.length, "edges:", graph.edges.length);
    }

    // 7. Inspect query execution plan
    const plan = await memories
      .where("agentId")
      .eq("architect-agent")
      .limit(5)
      .explain();
    console.log("Query plan:", plan);
  } finally {
    await db.close();
    rmSync(dbDir, { recursive: true, force: true });
  }
}

main().catch((err) => {
  console.error(err);
  process.exitCode = 1;
});
