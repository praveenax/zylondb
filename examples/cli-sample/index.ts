import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, isAbsolute, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
// In an external project with `npm install zylondb`, use:
// import { ZylonDB } from "zylondb";
import { ZylonDB } from "../../packages/zylondb/src/index.ts";

interface Task {
  _id?: string;
  title: string;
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
      "  node examples/cli-sample/index.ts add <collection> <json> [--db <dir>]",
      "  node examples/cli-sample/index.ts list <collection> [field=value] [--db <dir>]",
      "  node examples/cli-sample/index.ts get <collection> <id> [--db <dir>]",
      "  node examples/cli-sample/index.ts remove <collection> <id> [--db <dir>]",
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
  console.log(`Opening ZylonDB at: ${dbDir}`);

  const db = await ZylonDB.open(dbDir, {
    syncPolicy: "always",
    maxSegmentBytes: 4 * 1024 * 1024,
    autoCompactThreshold: 4,
  });

  try {
    const tasks = db.collection<Task>("tasks");
    await tasks.createIndex({
      name: "idx_priority",
      fields: ["priority"],
      kind: "btree",
    });

    const t1 = await tasks.insert({
      title: "Initialize ZylonDB",
      priority: 1,
      done: true,
    });
    await tasks.insert({
      title: "Build Node.js CLI",
      priority: 3,
      done: false,
    });
    await tasks.insert({
      title: "Run benchmarks",
      priority: 2,
      done: false,
    });

    console.log("Inserted 3 sample tasks.");

    const openTasks = await tasks
      .where("done")
      .eq(false)
      .where("priority")
      .gte(2)
      .sort("priority", "desc")
      .limit(10)
      .get();
    console.log("High-priority open tasks:", openTasks);

    const fetched = await tasks.get(t1._id);
    console.log("Fetched by _id:", fetched);

    const stats = await db.stats();
    console.log("Database stats:", stats);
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
