import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { performance } from "node:perf_hooks";
import { ZylonDB } from "../packages/zylondb/src/index.ts";
import { nativeClose, nativeDispatch, nativeOpen } from "../packages/zylondb/src/native.ts";

function percentile(sorted: number[], p: number): number {
  if (sorted.length === 0) return 0;
  const idx = Math.min(
    sorted.length - 1,
    Math.floor((p / 100) * sorted.length)
  );
  return sorted[idx];
}

function report(name: string, latenciesMs: number[], totalMs: number): void {
  const sorted = [...latenciesMs].sort((a, b) => a - b);
  const opsSec = (latenciesMs.length / totalMs) * 1000;
  const avg = latenciesMs.reduce((a, b) => a + b, 0) / latenciesMs.length;
  console.log(
    `${name.padEnd(24)} | ${opsSec.toFixed(0).padStart(7)} ops/s | avg ${avg.toFixed(3)}ms | p50 ${percentile(sorted, 50).toFixed(3)}ms | p95 ${percentile(sorted, 95).toFixed(3)}ms | p99 ${percentile(sorted, 99).toFixed(3)}ms`
  );
}

async function main(): Promise<void> {
  const count = Number(process.env.BENCH_COUNT ?? 200);
  const dir = mkdtempSync(join(tmpdir(), "zylondb-bench-"));

  try {
    const db = await ZylonDB.open(dir);
    const users = db.collection<{ _id?: string; name: string; age: number }>("users");
    await users.createIndex({ name: "idx_age", fields: ["age"], kind: "btree" });

    // 1. Sequential inserts
    const insertLatencies: number[] = [];
    const insertStart = performance.now();
    const ids: string[] = [];
    for (let i = 0; i < count; i++) {
      const t0 = performance.now();
      const doc = await users.insert({ name: `User-${i}`, age: 18 + (i % 50) });
      insertLatencies.push(performance.now() - t0);
      ids.push(doc._id);
    }
    report("insert", insertLatencies, performance.now() - insertStart);

    // Compare the same record count using the bulk-write path. One insertMany
    // call encodes the records together and syncs the batch once.
    const bulkUsers = db.collection<{ _id?: string; name: string; age: number }>("bulk-users");
    const bulkDocs = Array.from({ length: count }, (_, i) => ({
      name: `Bulk-User-${i}`,
      age: 18 + (i % 50),
    }));
    const bulkStart = performance.now();
    const bulkCallStart = performance.now();
    await bulkUsers.insertMany(bulkDocs);
    const bulkCallMs = performance.now() - bulkCallStart;
    const bulkTotalMs = performance.now() - bulkStart;
    console.log(
      `${"insertMany".padEnd(24)} | ${((count / bulkTotalMs) * 1000).toFixed(0).padStart(7)} ops/s | ${count} docs in ${bulkTotalMs.toFixed(3)}ms | call ${bulkCallMs.toFixed(3)}ms`
    );

    // 2. Point lookups
    const getLatencies: number[] = [];
    const getStart = performance.now();
    for (const id of ids) {
      const t0 = performance.now();
      await users.get(id);
      getLatencies.push(performance.now() - t0);
    }
    report("get (point lookup)", getLatencies, performance.now() - getStart);

    // 3. Indexed range queries
    const queryLatencies: number[] = [];
    const queryIterations = Math.min(50, count);
    const queryStart = performance.now();
    for (let i = 0; i < queryIterations; i++) {
      const t0 = performance.now();
      await users.where("age").gte(40).sort("age", "desc").limit(10).get();
      queryLatencies.push(performance.now() - t0);
    }
    report("range query (limit 10)", queryLatencies, performance.now() - queryStart);

    await db.close();

    // 4. Phase 1-3 Game Features (Batch sync: patch, commitTx, compression + encryption)
    const gameDir = mkdtempSync(join(tmpdir(), "zylondb-game-bench-"));
    try {
      const hexKey = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
      const handle = nativeOpen(gameDir, {
        syncPolicy: "batch",
        compression: true,
        encryptionKeyHex: hexKey,
      });

      const playerIds: string[] = [];
      for (let i = 0; i < count; i++) {
        const doc = nativeDispatch<{ _id: string }>(handle, "insert", {
          collection: "players",
          doc: { _id: `p-${i}`, gold: 100, xp: 0, bio: "player_profile_".repeat(12) },
        });
        playerIds.push(doc._id);
      }

      const patchLatencies: number[] = [];
      const patchStart = performance.now();
      for (let i = 0; i < count; i++) {
        const t0 = performance.now();
        nativeDispatch(handle, "patch", {
          collection: "players",
          id: playerIds[i],
          expectedVersion: 1,
          patch: { $inc: { gold: -10, xp: 50 } },
        });
        patchLatencies.push(performance.now() - t0);
      }
      report("patch + CAS (enc+comp)", patchLatencies, performance.now() - patchStart);

      const txLatencies: number[] = [];
      const txIterations = Math.min(100, count);
      const txStart = performance.now();
      for (let i = 0; i < txIterations; i++) {
        const t0 = performance.now();
        nativeDispatch(handle, "commitTx", {
          ops: [
            {
              op: "patch",
              collection: "players",
              id: playerIds[i],
              expectedVersion: 2,
              patch: { $inc: { gold: -5 } },
            },
            {
              op: "insert",
              collection: "inventory",
              doc: { owner: playerIds[i], item: "potion" },
            },
          ],
        });
        txLatencies.push(performance.now() - t0);
      }
      report("commitTx (2-col, enc)", txLatencies, performance.now() - txStart);

      const encGetLatencies: number[] = [];
      const encGetStart = performance.now();
      for (const id of playerIds) {
        const t0 = performance.now();
        nativeDispatch(handle, "get", { collection: "players", id });
        encGetLatencies.push(performance.now() - t0);
      }
      report("get (enc+comp)", encGetLatencies, performance.now() - encGetStart);

      nativeClose(handle);
    } finally {
      rmSync(gameDir, { recursive: true, force: true });
    }

    // 5. Phase B-D Agent Features (Vector + Full-Text Recall, Graph Traversal, Explain)
    const agentDir = mkdtempSync(join(tmpdir(), "zylondb-agent-bench-"));
    try {
      const agentDb = await ZylonDB.open(agentDir, { syncPolicy: "batch" });
      const memories = agentDb.collection<{
        _id?: string;
        body: string;
        emb: number[];
      }>("_memories");
      await memories.createIndex({
        name: "idx_vec",
        fields: ["emb"],
        kind: "vector",
        dimensions: 8,
        metric: "cosine",
      });
      await memories.createIndex({
        name: "idx_txt",
        fields: ["body"],
        kind: "fulltext",
      });

      const memDocs = Array.from({ length: count }, (_, i) => ({
        _id: `m-${i}`,
        body: `obsidian dragon lore entry ${i % 10} northern citadel`,
        emb: [Math.cos(i * 0.1), Math.sin(i * 0.1), 0.1, 0.2, 0.3, 0.4, 0.5, 0.6],
      }));
      await memories.insertMany(memDocs);

      const edges = agentDb.collection<{ from: string; to: string; type: string; weight: number }>(
        "_edges"
      );
      await edges.createIndex({ name: "idx_from", fields: ["from"], kind: "hash" });
      await edges.insertMany(
        Array.from({ length: count - 1 }, (_, i) => ({
          from: `m-${i}`,
          to: `m-${i + 1}`,
          type: "relates_to",
          weight: 0.9,
        }))
      );

      const recallIters = Math.min(100, count);
      const recallLatencies: number[] = [];
      const recallStart = performance.now();
      for (let i = 0; i < recallIters; i++) {
        const t0 = performance.now();
        await memories
          .query()
          .similarTo("emb", [1, 0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6], "cosine")
          .searchText("body", "dragon citadel")
          .limit(5)
          .get();
        recallLatencies.push(performance.now() - t0);
      }
      report("hybrid recall (top 5)", recallLatencies, performance.now() - recallStart);

      const travLatencies: number[] = [];
      const travStart = performance.now();
      for (let i = 0; i < recallIters; i++) {
        const t0 = performance.now();
        await agentDb.traverse({
          edgeCollection: "_edges",
          startId: `m-${i % Math.max(1, count - 3)}`,
          direction: "out",
          maxDepth: 2,
        });
        travLatencies.push(performance.now() - t0);
      }
      report("graph traverse (depth 2)", travLatencies, performance.now() - travStart);

      const explainLatencies: number[] = [];
      const explainStart = performance.now();
      for (let i = 0; i < recallIters; i++) {
        const t0 = performance.now();
        await memories
          .query()
          .similarTo("emb", [1, 0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6], "cosine")
          .explain();
        explainLatencies.push(performance.now() - t0);
      }
      report("query explain", explainLatencies, performance.now() - explainStart);

      await agentDb.close();
    } finally {
      rmSync(agentDir, { recursive: true, force: true });
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

main();
