import { createInterface } from "node:readline/promises";
import { stdin as input, stdout as output } from "node:process";
import { fileURLToPath } from "node:url";
import { ZylonDB } from "../../zylondb/src/index.ts";

function parseScalar(raw: string): unknown {
  if (raw === "true") return true;
  if (raw === "false") return false;
  if (raw === "null") return null;
  if (raw !== "" && !Number.isNaN(Number(raw))) return Number(raw);
  return raw;
}

export async function executeReplLine(
  db: ZylonDB,
  line: string
): Promise<{ output: string; exit: boolean }> {
  const trimmed = line.trim();
  if (!trimmed) return { output: "", exit: false };

  const spaceIdx = trimmed.indexOf(" ");
  const cmd = (spaceIdx === -1 ? trimmed : trimmed.slice(0, spaceIdx)).toLowerCase();
  const rest = spaceIdx === -1 ? "" : trimmed.slice(spaceIdx + 1).trim();

  switch (cmd) {
    case "exit":
    case "quit":
      return { output: "Bye.", exit: true };
    case "help":
      return {
        output: [
          "Commands:",
          "  stats",
          "  collections",
          "  insert <collection> <json>",
          "  get <collection> <id>",
          "  query <collection> [field=value]",
          "  delete <collection> <id>",
          "  compact",
          "  exit",
        ].join("\n"),
        exit: false,
      };
    case "stats": {
      const stats = await db.stats();
      const cols = await db.collections();
      return { output: JSON.stringify({ ...stats, collections: cols }, null, 2), exit: false };
    }
    case "collections": {
      const cols = await db.collections();
      return { output: JSON.stringify(cols), exit: false };
    }
    case "compact": {
      const stats = await db.compact();
      return { output: JSON.stringify(stats, null, 2), exit: false };
    }
    case "insert": {
      const idx = rest.indexOf(" ");
      if (idx === -1) throw new Error("Usage: insert <collection> <json>");
      const colName = rest.slice(0, idx).trim();
      const jsonStr = rest.slice(idx + 1).trim();
      const doc = JSON.parse(jsonStr) as Record<string, unknown>;
      const saved = await db.collection(colName).insert(doc);
      return { output: JSON.stringify(saved, null, 2), exit: false };
    }
    case "get": {
      const [colName, id] = rest.split(/\s+/);
      if (!colName || !id) throw new Error("Usage: get <collection> <id>");
      const doc = await db.collection(colName).get(id);
      return { output: JSON.stringify(doc, null, 2), exit: false };
    }
    case "delete": {
      const [colName, id] = rest.split(/\s+/);
      if (!colName || !id) throw new Error("Usage: delete <collection> <id>");
      const deleted = await db.collection(colName).delete(id);
      return { output: JSON.stringify({ deleted }), exit: false };
    }
    case "query": {
      const [colName, ...filters] = rest.split(/\s+/).filter(Boolean);
      if (!colName) throw new Error("Usage: query <collection> [field=value]");
      let q = db.collection(colName).query();
      for (const f of filters) {
        const eqIdx = f.indexOf("=");
        if (eqIdx === -1) throw new Error(`Invalid filter '${f}', expected field=value`);
        const field = f.slice(0, eqIdx);
        const val = parseScalar(f.slice(eqIdx + 1));
        q = q.where(field).eq(val);
      }
      const docs = await q.get();
      return { output: JSON.stringify(docs, null, 2), exit: false };
    }
    default:
      throw new Error(`Unknown command '${cmd}'. Type 'help' for commands.`);
  }
}

export async function runCli(argv: string[]): Promise<string> {
  const [command, dbDir, ...args] = argv;
  if (!command || command === "help" || command === "--help") {
    return [
      "Usage: zylondb <command> <dbDir> [args...]",
      "",
      "Commands:",
      "  stats <dbDir>",
      "  collections <dbDir>",
      "  insert <dbDir> <collection> <json>",
      "  get <dbDir> <collection> <id>",
      "  query <dbDir> <collection> [--where field=val] [--sort field:asc|desc] [--limit N]",
      "  delete <dbDir> <collection> <id>",
      "  compact <dbDir>",
      "  repl <dbDir>",
    ].join("\n");
  }
  if (!dbDir) {
    throw new Error(`Missing <dbDir> for command '${command}'`);
  }

  const db = await ZylonDB.open(dbDir);
  try {
    switch (command) {
      case "stats":
        return (await executeReplLine(db, "stats")).output;
      case "collections":
        return (await executeReplLine(db, "collections")).output;
      case "compact":
        return (await executeReplLine(db, "compact")).output;
      case "insert": {
        const [colName, ...jsonParts] = args;
        return (await executeReplLine(db, `insert ${colName ?? ""} ${jsonParts.join(" ")}`)).output;
      }
      case "get": {
        const [colName, id] = args;
        return (await executeReplLine(db, `get ${colName ?? ""} ${id ?? ""}`)).output;
      }
      case "delete": {
        const [colName, id] = args;
        return (await executeReplLine(db, `delete ${colName ?? ""} ${id ?? ""}`)).output;
      }
      case "query": {
        const [colName, ...flags] = args;
        if (!colName) throw new Error("Usage: zylondb query <dbDir> <collection> [options]");
        let q = db.collection(colName).query();
        for (let i = 0; i < flags.length; i++) {
          if (flags[i] === "--where" && flags[i + 1]) {
            const expr = flags[++i];
            const eqIdx = expr.indexOf("=");
            if (eqIdx === -1) throw new Error(`Invalid --where '${expr}'`);
            q = q.where(expr.slice(0, eqIdx)).eq(parseScalar(expr.slice(eqIdx + 1)));
          } else if (flags[i] === "--sort" && flags[i + 1]) {
            const [field, order] = flags[++i].split(":");
            q = q.sort(field, order === "desc" ? "desc" : "asc");
          } else if (flags[i] === "--limit" && flags[i + 1]) {
            q = q.limit(Number(flags[++i]));
          }
        }
        return JSON.stringify(await q.get(), null, 2);
      }
      case "repl": {
        const rl = createInterface({ input, output });
        try {
          console.log(`ZylonDB REPL (${dbDir}). Type 'help' or 'exit'.`);
          while (true) {
            const line = await rl.question("zylondb> ");
            try {
              const res = await executeReplLine(db, line);
              if (res.output) console.log(res.output);
              if (res.exit) break;
            } catch (err) {
              console.error(`Error: ${(err as Error).message}`);
            }
          }
        } finally {
          rl.close();
        }
        return "";
      }
      default:
        throw new Error(`Unknown command '${command}'`);
    }
  } finally {
    await db.close();
  }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  runCli(process.argv.slice(2))
    .then((out) => {
      if (out) console.log(out);
    })
    .catch((err: unknown) => {
      console.error((err as Error).message);
      process.exitCode = 1;
    });
}
