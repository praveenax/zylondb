import { DatabaseSync } from "node:sqlite";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { performance } from "node:perf_hooks";
import { ZylonDB } from "../packages/zylondb/src/index.ts";

type User = { _id: string; name: string; age: number };
type Operation = (index: number) => void | Promise<void>;

function percentile(sorted: number[], p: number): number {
  if (sorted.length === 0) return 0;
  return sorted[Math.min(sorted.length - 1, Math.floor((p / 100) * sorted.length))];
}

async function measure(name: string, count: number, operation: Operation): Promise<void> {
  const latencies: number[] = [];
  const started = performance.now();
  for (let i = 0; i < count; i++) {
    const opStarted = performance.now();
    await operation(i);
    latencies.push(performance.now() - opStarted);
  }
  const elapsed = performance.now() - started;
  const sorted = [...latencies].sort((a, b) => a - b);
  const avg = latencies.reduce((sum, latency) => sum + latency, 0) / count;
  const opsPerSecond = (count / elapsed) * 1000;
  console.log(
    `${name.padEnd(28)} ${opsPerSecond.toFixed(0).padStart(8)} ops/s | avg ${avg.toFixed(3)} ms | p50 ${percentile(sorted, 50).toFixed(3)} ms | p95 ${percentile(sorted, 95).toFixed(3)} ms`
  );
}

async function runZylon(dir: string, users: User[], queryCount: number, hotReadCount: number): Promise<number> {
  const db = await ZylonDB.open(dir, { syncPolicy: "always" });
  const collection = db.collection<User>("users");
  const bulkCollection = db.collection<User>("bulk_users");
  await collection.createIndex({ name: "idx_age", fields: ["age"], kind: "btree" });

  console.log("\nZylonDB (TypeScript SDK + Rust addon; syncPolicy=always)");
  await measure("insert", users.length, async (i) => {
    await collection.insert(users[i]);
  });

  const bulkStarted = performance.now();
  await bulkCollection.insertMany(users);
  reportBulk("insertMany (one batch)", users.length, performance.now() - bulkStarted);

  const ids = users.map((user) => user._id);
  await measure("get (point lookup)", ids.length, async (i) => {
    await collection.get(ids[i]);
  });

  const hotIds = ids.slice(0, Math.min(64, ids.length));
  for (const id of hotIds) await collection.get(id);
  await measure("get (hot set 64)", hotReadCount, async (i) => {
    await collection.get(hotIds[i % hotIds.length]);
  });

  let queryResultCount = 0;
  await measure("indexed range query (limit 10)", queryCount, async () => {
    const rows = await collection.where("age").gte(40).sort("age", "desc").limit(10).get();
    queryResultCount = rows.length;
  });

  const count = await collection.count();
  const bulkCount = await bulkCollection.count();
  await db.close();
  return count + bulkCount + queryResultCount;
}

function runSqlite(path: string, users: User[], queryCount: number, hotReadCount: number): number {
  const db = new DatabaseSync(path);
  db.exec("PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL;");
  db.exec("CREATE TABLE users (id TEXT PRIMARY KEY, doc TEXT NOT NULL);");
  db.exec("CREATE INDEX idx_age ON users(json_extract(doc, '$.age'));");
  db.exec("CREATE TABLE bulk_users (id TEXT PRIMARY KEY, doc TEXT NOT NULL);");

  const insert = db.prepare("INSERT INTO users (id, doc) VALUES (?, ?)");
  const get = db.prepare("SELECT doc FROM users WHERE id = ?");
  const query = db.prepare(
    "SELECT doc FROM users WHERE json_extract(doc, '$.age') >= ? ORDER BY json_extract(doc, '$.age') DESC LIMIT 10"
  );

  console.log(`\nSQLite ${db.prepare("SELECT sqlite_version() AS version").get()?.version} (node:sqlite; WAL + synchronous=FULL)`);

  const insertLatencies: number[] = [];
  let started = performance.now();
  for (const user of users) {
    const opStarted = performance.now();
    insert.run(user._id, JSON.stringify(user));
    insertLatencies.push(performance.now() - opStarted);
  }
  report("insert", insertLatencies, performance.now() - started);

  const bulkInsert = db.prepare("INSERT INTO bulk_users (id, doc) VALUES (?, ?)");
  started = performance.now();
  db.exec("BEGIN;");
  try {
    for (const user of users) bulkInsert.run(user._id, JSON.stringify(user));
    db.exec("COMMIT;");
  } catch (error) {
    db.exec("ROLLBACK;");
    throw error;
  }
  reportBulk("insertMany (one transaction)", users.length, performance.now() - started);

  const getLatencies: number[] = [];
  started = performance.now();
  for (const user of users) {
    const opStarted = performance.now();
    const row = get.get(user._id) as { doc: string } | undefined;
    if (row) JSON.parse(row.doc);
    getLatencies.push(performance.now() - opStarted);
  }
  report("get (point lookup)", getLatencies, performance.now() - started);

  const hotIds = users.slice(0, Math.min(64, users.length)).map((user) => user._id);
  for (const id of hotIds) get.get(id);
  const hotReadLatencies: number[] = [];
  started = performance.now();
  for (let i = 0; i < hotReadCount; i++) {
    const opStarted = performance.now();
    const row = get.get(hotIds[i % hotIds.length]) as { doc: string } | undefined;
    if (row) JSON.parse(row.doc);
    hotReadLatencies.push(performance.now() - opStarted);
  }
  report("get (hot set 64)", hotReadLatencies, performance.now() - started);

  const queryLatencies: number[] = [];
  let queryResultCount = 0;
  started = performance.now();
  for (let i = 0; i < queryCount; i++) {
    const opStarted = performance.now();
    const rows = query.all(40) as { doc: string }[];
    queryResultCount = rows.length;
    for (const row of rows) JSON.parse(row.doc);
    queryLatencies.push(performance.now() - opStarted);
  }
  report("indexed range query (limit 10)", queryLatencies, performance.now() - started);

  const count = Number(db.prepare("SELECT COUNT(*) AS count FROM users").get()?.count ?? 0);
  const bulkCount = Number(db.prepare("SELECT COUNT(*) AS count FROM bulk_users").get()?.count ?? 0);
  db.close();
  return count + bulkCount + queryResultCount;
}

function reportBulk(name: string, count: number, elapsedMs: number): void {
  console.log(
    `${name.padEnd(28)} ${((count / elapsedMs) * 1000).toFixed(0).padStart(8)} docs/s | ${count} docs in ${elapsedMs.toFixed(3)} ms`
  );
}

function report(name: string, latencies: number[], totalMs: number): void {
  const sorted = [...latencies].sort((a, b) => a - b);
  const avg = latencies.reduce((sum, latency) => sum + latency, 0) / latencies.length;
  const opsPerSecond = (latencies.length / totalMs) * 1000;
  console.log(
    `${name.padEnd(28)} ${opsPerSecond.toFixed(0).padStart(8)} ops/s | avg ${avg.toFixed(3)} ms | p50 ${percentile(sorted, 50).toFixed(3)} ms | p95 ${percentile(sorted, 95).toFixed(3)} ms`
  );
}

async function main(): Promise<void> {
  const count = Math.max(100, Number(process.env.BENCH_COUNT ?? 1000));
  const queryCount = Math.min(100, count);
  const hotReadCount = Math.max(20_000, count * 20);
  const users: User[] = Array.from({ length: count }, (_, i) => ({
    _id: `bench-${String(i).padStart(8, "0")}`,
    name: `User-${i}`,
    age: 18 + (i % 50),
  }));
  const dirs = {
    zylon: mkdtempSync(join(tmpdir(), "zylon-sqlite-bench-zylon-")),
    sqlite: mkdtempSync(join(tmpdir(), "zylon-sqlite-bench-sqlite-")),
  };

  try {
    const sqliteFirst = process.env.BENCH_ORDER === "sqlite-first";
    console.log(`Node ${process.version} | ${count} documents | ${queryCount} range queries | ${hotReadCount} repeated reads | ${sqliteFirst ? "SQLite first" : "ZylonDB first"}`);
    let zylonCount: number;
    let sqliteCount: number;
    if (sqliteFirst) {
      sqliteCount = runSqlite(join(dirs.sqlite, "bench.sqlite"), users, queryCount, hotReadCount);
      zylonCount = await runZylon(dirs.zylon, [...users], queryCount, hotReadCount);
    } else {
      zylonCount = await runZylon(dirs.zylon, [...users], queryCount, hotReadCount);
      sqliteCount = runSqlite(join(dirs.sqlite, "bench.sqlite"), users, queryCount, hotReadCount);
    }
    if (zylonCount !== sqliteCount) {
      throw new Error(`Result-count mismatch: ZylonDB=${zylonCount}, SQLite=${sqliteCount}`);
    }
    console.log("\nResult counts matched.");
  } finally {
    for (const dir of Object.values(dirs)) rmSync(dir, { recursive: true, force: true });
  }
}

main();
