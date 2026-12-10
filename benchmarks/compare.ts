import { mkdtempSync, rmSync } from "node:fs";
import { cpus, platform, arch, tmpdir } from "node:os";
import { join } from "node:path";
import { performance } from "node:perf_hooks";
import { DatabaseSync } from "node:sqlite";
import { ZylonDB } from "../packages/zylondb/src/index.ts";

interface BenchMetrics {
  opsSec: number;
  avgMs: number;
  p50Ms: number;
  p95Ms: number;
  p99Ms: number;
}

function percentile(sorted: number[], p: number): number {
  if (sorted.length === 0) return 0;
  const idx = Math.min(
    sorted.length - 1,
    Math.floor((p / 100) * sorted.length)
  );
  return sorted[idx];
}

function summarize(latenciesMs: number[], totalMs: number): BenchMetrics {
  const sorted = [...latenciesMs].sort((a, b) => a - b);
  return {
    opsSec: (latenciesMs.length / totalMs) * 1000,
    avgMs: latenciesMs.reduce((a, b) => a + b, 0) / latenciesMs.length,
    p50Ms: percentile(sorted, 50),
    p95Ms: percentile(sorted, 95),
    p99Ms: percentile(sorted, 99),
  };
}

function printComparison(
  label: string,
  zylon: BenchMetrics,
  sqlite: BenchMetrics
): void {
  console.log(
    `| ${label.padEnd(28)} | ${zylon.opsSec.toFixed(0).padStart(7)} ops/s (${zylon.p50Ms.toFixed(3)}ms p50) | ${sqlite.opsSec.toFixed(0).padStart(7)} ops/s (${sqlite.p50Ms.toFixed(3)}ms p50) |`
  );
}

async function benchZylon(
  count: number,
  syncPolicy: "always" | "batch"
): Promise<{
  insert: BenchMetrics;
  get: BenchMetrics;
  rangeQuery: BenchMetrics;
}> {
  const dir = mkdtempSync(join(tmpdir(), "zylondb-cmp-"));
  try {
    const db = await ZylonDB.open(dir, { syncPolicy });
    const users = db.collection<{ _id?: string; name: string; age: number }>(
      "users"
    );
    await users.createIndex({
      name: "idx_age",
      fields: ["age"],
      kind: "btree",
    });

    const insertLat: number[] = [];
    const ids: string[] = [];
    const insertStart = performance.now();
    for (let i = 0; i < count; i++) {
      const t0 = performance.now();
      const doc = await users.insert({ name: `User-${i}`, age: 18 + (i % 50) });
      insertLat.push(performance.now() - t0);
      ids.push(doc._id);
    }
    const insert = summarize(insertLat, performance.now() - insertStart);

    // Warmup
    for (let i = 0; i < Math.min(20, ids.length); i++) {
      await users.get(ids[i]);
    }

    const getLat: number[] = [];
    const getStart = performance.now();
    for (const id of ids) {
      const t0 = performance.now();
      await users.get(id);
      getLat.push(performance.now() - t0);
    }
    const get = summarize(getLat, performance.now() - getStart);

    // Warmup
    for (let i = 0; i < 10; i++) {
      await users.where("age").gte(40).sort("age", "desc").limit(10).get();
    }

    const queryLat: number[] = [];
    const queryIters = Math.min(100, count);
    const queryStart = performance.now();
    for (let i = 0; i < queryIters; i++) {
      const t0 = performance.now();
      await users.where("age").gte(40).sort("age", "desc").limit(10).get();
      queryLat.push(performance.now() - t0);
    }
    const rangeQuery = summarize(queryLat, performance.now() - queryStart);

    await db.close();
    return { insert, get, rangeQuery };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

function benchSqlite(
  count: number,
  synchronousMode: "FULL" | "NORMAL"
): {
  insert: BenchMetrics;
  get: BenchMetrics;
  rangeQuery: BenchMetrics;
} {
  const dir = mkdtempSync(join(tmpdir(), "sqlite-cmp-"));
  const dbPath = join(dir, "bench.sqlite");
  try {
    const db = new DatabaseSync(dbPath);
    db.exec("PRAGMA journal_mode = WAL;");
    db.exec(`PRAGMA synchronous = ${synchronousMode};`);
    db.exec(`
      CREATE TABLE users (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        age INTEGER NOT NULL
      );
      CREATE INDEX idx_users_age ON users(age);
    `);

    const insertStmt = db.prepare(
      "INSERT INTO users (id, name, age) VALUES (?, ?, ?)"
    );
    const insertLat: number[] = [];
    const ids: string[] = [];
    const insertStart = performance.now();
    for (let i = 0; i < count; i++) {
      const id = `u-${i.toString().padStart(8, "0")}`;
      const t0 = performance.now();
      insertStmt.run(id, `User-${i}`, 18 + (i % 50));
      insertLat.push(performance.now() - t0);
      ids.push(id);
    }
    const insert = summarize(insertLat, performance.now() - insertStart);

    const getStmt = db.prepare("SELECT id, name, age FROM users WHERE id = ?");
    for (let i = 0; i < Math.min(20, ids.length); i++) {
      getStmt.get(ids[i]);
    }
    const getLat: number[] = [];
    const getStart = performance.now();
    for (const id of ids) {
      const t0 = performance.now();
      getStmt.get(id);
      getLat.push(performance.now() - t0);
    }
    const get = summarize(getLat, performance.now() - getStart);

    const queryStmt = db.prepare(
      "SELECT id, name, age FROM users WHERE age >= ? ORDER BY age DESC LIMIT ?"
    );
    for (let i = 0; i < 10; i++) {
      queryStmt.all(40, 10);
    }
    const queryLat: number[] = [];
    const queryIters = Math.min(100, count);
    const queryStart = performance.now();
    for (let i = 0; i < queryIters; i++) {
      const t0 = performance.now();
      queryStmt.all(40, 10);
      queryLat.push(performance.now() - t0);
    }
    const rangeQuery = summarize(queryLat, performance.now() - queryStart);

    db.close();
    return { insert, get, rangeQuery };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

async function main(): Promise<void> {
  const count = Number(process.env.BENCH_COUNT ?? 300);
  const cpuModel = cpus()[0]?.model ?? "unknown CPU";

  console.log(`Environment: Node ${process.version} | ${platform()}-${arch()} | ${cpuModel}`);
  console.log(`Records: ${count}\n`);

  const zylonAlways = await benchZylon(count, "always");
  const sqliteFull = benchSqlite(count, "FULL");

  const zylonBatch = await benchZylon(count, "batch");
  const sqliteNormal = benchSqlite(count, "NORMAL");

  console.log("### Durable Sync (`ZylonDB Always` vs `SQLite WAL + FULL`)\n");
  console.log("| Operation | ZylonDB | SQLite (`node:sqlite`) |");
  console.log("| :--- | :--- | :--- |");
  printComparison("Insert", zylonAlways.insert, sqliteFull.insert);
  printComparison("Point Lookup (`get`)", zylonAlways.get, sqliteFull.get);
  printComparison("Indexed Range (`limit 10`)", zylonAlways.rangeQuery, sqliteFull.rangeQuery);

  console.log("\n### Buffered / Batch Sync (`ZylonDB Batch` vs `SQLite WAL + NORMAL`)\n");
  console.log("| Operation | ZylonDB | SQLite (`node:sqlite`) |");
  console.log("| :--- | :--- | :--- |");
  printComparison("Insert", zylonBatch.insert, sqliteNormal.insert);
  printComparison("Point Lookup (`get`)", zylonBatch.get, sqliteNormal.get);
  printComparison("Indexed Range (`limit 10`)", zylonBatch.rangeQuery, sqliteNormal.rangeQuery);
}

main();
