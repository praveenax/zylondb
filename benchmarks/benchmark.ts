import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { performance } from "node:perf_hooks";
import { ZylonDB } from "../packages/zylondb/src/index.ts";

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
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

main();
