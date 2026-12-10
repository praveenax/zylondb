import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, isAbsolute, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
// In an external project with `npm install zylondb`, use:
// import { ZylonDB, ZylonError } from "zylondb";
import { ZylonDB, ZylonError } from "../../packages/zylondb/src/index.ts";

interface User {
  _id?: string;
  name: string;
  age: number;
  city: string;
  email: string;
  tags: string[];
}

interface Task {
  _id?: string;
  title: string;
  assigneeId: string;
  priority: number;
  done: boolean;
}

const sampleRoot = dirname(fileURLToPath(import.meta.url));

function loadEnv(): void {
  const localEnv = join(sampleRoot, ".env");
  const cwdEnv = resolve(".env");
  if (existsSync(localEnv)) {
    process.loadEnvFile(localEnv);
  } else if (existsSync(cwdEnv)) {
    process.loadEnvFile(cwdEnv);
  }
}

function resolveDbDir(overrideDir?: string): string | undefined {
  const raw = overrideDir ?? process.env.ZYLONDB_DIR;
  if (!raw || !raw.trim()) return undefined;
  return isAbsolute(raw) ? raw : resolve(sampleRoot, raw);
}

function parseScalar(raw: string): unknown {
  if (raw === "true") return true;
  if (raw === "false") return false;
  if (raw === "null") return null;
  if (raw !== "" && !Number.isNaN(Number(raw))) return Number(raw);
  return raw;
}

function printHelp(): void {
  console.log(
    [
      "ZylonDB Sample Node.js CLI",
      "",
      "Configuration:",
      "  Set ZYLONDB_DIR in examples/cli-sample/.env (or pass --db <dir>).",
      "",
      "Usage:",
      "  node examples/cli-sample/index.ts demo [--db <dir>]",
      "  node examples/cli-sample/index.ts collections [--db <dir>]",
      "  node examples/cli-sample/index.ts add <collection> <json> [--db <dir>]",
      "  node examples/cli-sample/index.ts list <collection> [field=value] [--db <dir>]",
      "  node examples/cli-sample/index.ts get <collection> <id> [--db <dir>]",
      "  node examples/cli-sample/index.ts remove <collection> <id> [--db <dir>]",
      "  node examples/cli-sample/index.ts compact [--db <dir>]",
      "  node examples/cli-sample/index.ts stats [--db <dir>]",
    ].join("\n")
  );
}

function extractDbFlag(args: string[]): { dbOverride?: string; rest: string[] } {
  const rest: string[] = [];
  let dbOverride: string | undefined;
  for (let i = 0; i < args.length; i++) {
    if (args[i] === "--db" && args[i + 1]) {
      dbOverride = args[++i];
    } else {
      rest.push(args[i]);
    }
  }
  return { dbOverride, rest };
}

async function runDemo(dbOverride?: string): Promise<void> {
  const configured = resolveDbDir(dbOverride);
  const isTemp = !configured;
  const dbDir = configured ?? mkdtempSync(join(tmpdir(), "zylondb-sample-"));
  console.log(`Opening ZylonDB at: ${dbDir}\n`);

  const db = await ZylonDB.open(dbDir, {
    syncPolicy: "always",
    maxSegmentBytes: 4 * 1024 * 1024,
    autoCompactThreshold: 4,
  });

  try {
    // 1. Multiple collections + secondary & unique indexes
    const users = db.collection<User>("users");
    const tasks = db.collection<Task>("tasks");
    const sessions = db.collection<{ _id?: string; userId: string; token: string }>(
      "sessions"
    );

    await users.createIndex({
      name: "idx_email",
      fields: ["email"],
      kind: "hash",
      unique: true,
    });
    await users.createIndex({
      name: "idx_age",
      fields: ["age"],
      kind: "btree",
    });
    await tasks.createIndex({
      name: "idx_priority",
      fields: ["priority"],
      kind: "btree",
    });

    // 2. Insert documents into 'users' (use upsert here so re-running demo on the same dir is idempotent)
    const alice = await users.upsert({
      _id: "u-alice",
      name: "Alice",
      age: 28,
      city: "Chennai",
      email: "alice@example.com",
      tags: ["rust", "db"],
    });
    await users.upsert({
      _id: "u-bob",
      name: "Bob",
      age: 22,
      city: "Bengaluru",
      email: "bob@example.com",
      tags: ["typescript", "node"],
    });
    await users.upsert({
      _id: "u-charlie",
      name: "Charlie",
      age: 35,
      city: "Chennai",
      email: "charlie@example.com",
      tags: ["rust", "cli"],
    });
    await users.upsert({
      _id: "u-diana",
      name: "Diana",
      age: 31,
      city: "Mumbai",
      email: "diana@example.com",
      tags: ["go", "systems"],
    });

    // Demonstrate unique constraint enforcement
    try {
      await users.insert({
        name: "Duplicate",
        age: 40,
        city: "Delhi",
        email: "alice@example.com",
        tags: [],
      });
    } catch (err) {
      if (err instanceof ZylonError) {
        console.log(`Caught expected unique error: [${err.code}] ${err.message}`);
      }
    }

    // 3. Insert documents into 'tasks'
    await tasks.upsert({
      _id: "t-1",
      title: "Initialize ZylonDB",
      assigneeId: alice._id,
      priority: 1,
      done: true,
    });
    await tasks.upsert({
      _id: "t-2",
      title: "Build Node.js CLI",
      assigneeId: alice._id,
      priority: 3,
      done: false,
    });
    await tasks.upsert({
      _id: "t-3",
      title: "Run benchmarks",
      assigneeId: "u-bob",
      priority: 2,
      done: false,
    });

    // 4. TTL document in 'sessions'
    const session = await sessions.upsert({
      _id: "sess-1",
      userId: alice._id,
      token: "tok_demo_123",
    });
    const tempSession = await sessions.insertWithTtl(
      { userId: "u-bob", token: "tok_ephemeral" },
      60_000
    );
    console.log(
      `Session TTL remaining: ${await sessions.ttl(tempSession._id)} ms`
    );
    await sessions.delete(tempSession._id);

    // 5. Querying examples
    console.log("\n--- Query 1: Range + Sort + Limit (age >= 25, desc) ---");
    const olderUsers = await users
      .where("age")
      .gte(25)
      .sort("age", "desc")
      .limit(2)
      .get();
    console.log(olderUsers.map((u) => `${u.name} (${u.age})`));

    console.log("\n--- Query 2: OR + Projection (Chennai or Bengaluru, name & city only) ---");
    const southUsers = await users
      .where("city")
      .eq("Chennai")
      .orWhere("city")
      .eq("Bengaluru")
      .select(["name", "city"])
      .sort("name", "asc")
      .get();
    console.log(southUsers);

    console.log("\n--- Query 3: Array contains + IN + first() ---");
    const rustUser = await users
      .where("tags")
      .contains("rust")
      .where("city")
      .in(["Chennai", "Mumbai"])
      .sort("age", "asc")
      .first();
    console.log("Youngest matching Rust user:", rustUser?.name);

    console.log("\n--- Query 4: Offset pagination on tasks ---");
    const page2Tasks = await tasks
      .query()
      .sort("priority", "desc")
      .offset(1)
      .limit(2)
      .get();
    console.log(page2Tasks.map((t) => `${t.title} (p${t.priority})`));

    // 6. Collections & Database Stats
    console.log("\n--- Collections & Stats ---");
    console.log("Collections:", await db.collections());
    console.log("Users count:", await users.count());
    console.log("Tasks count:", await tasks.count());
    console.log("Sessions count:", await sessions.count(), "(active:", session._id + ")");
    console.log("Database stats:", await db.stats());
  } finally {
    await db.close();
    if (isTemp) {
      rmSync(dbDir, { recursive: true, force: true });
    }
  }
}

async function main(): Promise<void> {
  loadEnv();
  const { dbOverride, rest } = extractDbFlag(process.argv.slice(2));
  const [command, arg1, arg2] = rest;

  if (!command || command === "help" || command === "--help") {
    printHelp();
    return;
  }

  if (command === "demo") {
    await runDemo(dbOverride);
    return;
  }

  const dbDir = resolveDbDir(dbOverride);
  if (!dbDir) {
    throw new Error(
      "Missing database directory. Set ZYLONDB_DIR in .env or pass --db <dir>."
    );
  }

  const db = await ZylonDB.open(dbDir);
  try {
    switch (command) {
      case "collections": {
        console.log(JSON.stringify(await db.collections(), null, 2));
        break;
      }
      case "stats": {
        console.log(
          JSON.stringify(
            {
              dbDir,
              stats: await db.stats(),
              collections: await db.collections(),
            },
            null,
            2
          )
        );
        break;
      }
      case "compact": {
        console.log(JSON.stringify(await db.compact(), null, 2));
        break;
      }
      case "add": {
        if (!arg1 || !arg2) {
          throw new Error("Usage: add <collection> <json> [--db <dir>]");
        }
        const doc = JSON.parse(arg2) as Record<string, unknown>;
        const saved = await db.collection(arg1).insert(doc);
        console.log(JSON.stringify(saved, null, 2));
        break;
      }
      case "list": {
        if (!arg1) {
          throw new Error("Usage: list <collection> [field=value] [--db <dir>]");
        }
        let q = db.collection(arg1).query();
        if (arg2) {
          const eqIdx = arg2.indexOf("=");
          if (eqIdx === -1) throw new Error("Filter must be field=value");
          q = q
            .where(arg2.slice(0, eqIdx))
            .eq(parseScalar(arg2.slice(eqIdx + 1)));
        }
        console.log(JSON.stringify(await q.get(), null, 2));
        break;
      }
      case "get": {
        if (!arg1 || !arg2) {
          throw new Error("Usage: get <collection> <id> [--db <dir>]");
        }
        console.log(JSON.stringify(await db.collection(arg1).get(arg2), null, 2));
        break;
      }
      case "remove": {
        if (!arg1 || !arg2) {
          throw new Error("Usage: remove <collection> <id> [--db <dir>]");
        }
        console.log(JSON.stringify({ deleted: await db.collection(arg1).delete(arg2) }));
        break;
      }
      default:
        throw new Error(`Unknown command '${command}'`);
    }
  } finally {
    await db.close();
  }
}

main().catch((err: unknown) => {
  console.error("Error:", (err as Error).message);
  process.exitCode = 1;
});
