import { createInterface } from "node:readline";
import { stdin, stdout } from "node:process";
import { fileURLToPath } from "node:url";
import { ZylonDB } from "../../zylondb/src/index.ts";

export interface JsonRpcRequest {
  jsonrpc: "2.0";
  id?: string | number | null;
  method: string;
  params?: Record<string, unknown>;
}

export interface JsonRpcResponse {
  jsonrpc: "2.0";
  id: string | number | null;
  result?: unknown;
  error?: { code: number; message: string };
}

const TOOLS = [
  {
    name: "zylon_stats",
    description: "Inspect ZylonDB storage statistics and collection names.",
    inputSchema: {
      type: "object",
      properties: {
        dbPath: { type: "string", description: "Path to the ZylonDB directory" },
      },
      required: ["dbPath"],
    },
  },
  {
    name: "zylon_get",
    description: "Fetch a single document by collection and _id.",
    inputSchema: {
      type: "object",
      properties: {
        dbPath: { type: "string" },
        collection: { type: "string" },
        id: { type: "string" },
      },
      required: ["dbPath", "collection", "id"],
    },
  },
  {
    name: "zylon_insert",
    description: "Insert a JSON document into a ZylonDB collection.",
    inputSchema: {
      type: "object",
      properties: {
        dbPath: { type: "string" },
        collection: { type: "string" },
        document: { type: "object" },
      },
      required: ["dbPath", "collection", "document"],
    },
  },
  {
    name: "zylon_query",
    description: "Query documents in a collection with optional equality filter, sort, and limit.",
    inputSchema: {
      type: "object",
      properties: {
        dbPath: { type: "string" },
        collection: { type: "string" },
        where: { type: "object" },
        sortField: { type: "string" },
        sortOrder: { type: "string", enum: ["asc", "desc"] },
        limit: { type: "number" },
      },
      required: ["dbPath", "collection"],
    },
  },
  {
    name: "zylon_compact",
    description: "Compact sealed WAL segments to reclaim space.",
    inputSchema: {
      type: "object",
      properties: {
        dbPath: { type: "string" },
      },
      required: ["dbPath"],
    },
  },
];

async function withDb<T>(dbPath: string, fn: (db: ZylonDB) => Promise<T>): Promise<T> {
  const db = await ZylonDB.open(dbPath);
  try {
    return await fn(db);
  } finally {
    await db.close();
  }
}

export async function handleMcpRequest(
  req: JsonRpcRequest
): Promise<JsonRpcResponse | null> {
  if (req.id === undefined) {
    return null; // Notification, no response required.
  }
  const id = req.id;

  try {
    switch (req.method) {
      case "initialize":
        return {
          jsonrpc: "2.0",
          id,
          result: {
            protocolVersion: "2024-11-05",
            capabilities: { tools: {} },
            serverInfo: { name: "zylondb-mcp", version: "0.1.0" },
          },
        };
      case "tools/list":
        return {
          jsonrpc: "2.0",
          id,
          result: { tools: TOOLS },
        };
      case "tools/call": {
        const params = req.params ?? {};
        const name = String(params.name ?? "");
        const args = (params.arguments ?? {}) as Record<string, unknown>;
        const data = await dispatchTool(name, args);
        return {
          jsonrpc: "2.0",
          id,
          result: {
            content: [{ type: "text", text: JSON.stringify(data, null, 2) }],
          },
        };
      }
      default:
        return {
          jsonrpc: "2.0",
          id,
          error: { code: -32601, message: `Method not found: ${req.method}` },
        };
    }
  } catch (err) {
    return {
      jsonrpc: "2.0",
      id,
      error: { code: -32000, message: (err as Error).message },
    };
  }
}

async function dispatchTool(
  name: string,
  args: Record<string, unknown>
): Promise<unknown> {
  const dbPath = String(args.dbPath ?? "");
  if (!dbPath) throw new Error("Missing required argument 'dbPath'");

  switch (name) {
    case "zylon_stats":
      return withDb(dbPath, async (db) => ({
        stats: await db.stats(),
        collections: await db.collections(),
      }));
    case "zylon_get": {
      const col = String(args.collection ?? "");
      const id = String(args.id ?? "");
      return withDb(dbPath, (db) => db.collection(col).get(id));
    }
    case "zylon_insert": {
      const col = String(args.collection ?? "");
      const doc = (args.document ?? {}) as Record<string, unknown>;
      return withDb(dbPath, (db) => db.collection(col).insert(doc));
    }
    case "zylon_query": {
      const col = String(args.collection ?? "");
      const where = (args.where ?? {}) as Record<string, unknown>;
      const sortField = args.sortField ? String(args.sortField) : undefined;
      const sortOrder = args.sortOrder === "desc" ? "desc" : "asc";
      const limit = typeof args.limit === "number" ? args.limit : undefined;

      return withDb(dbPath, async (db) => {
        let q = db.collection(col).query();
        for (const [field, val] of Object.entries(where)) {
          q = q.where(field).eq(val);
        }
        if (sortField) q = q.sort(sortField, sortOrder);
        if (limit !== undefined) q = q.limit(limit);
        return q.get();
      });
    }
    case "zylon_compact":
      return withDb(dbPath, (db) => db.compact());
    default:
      throw new Error(`Unknown tool '${name}'`);
  }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const rl = createInterface({ input: stdin, crlfDelay: Infinity });
  rl.on("line", async (line) => {
    const trimmed = line.trim();
    if (!trimmed) return;
    try {
      const req = JSON.parse(trimmed) as JsonRpcRequest;
      const res = await handleMcpRequest(req);
      if (res) {
        stdout.write(`${JSON.stringify(res)}\n`);
      }
    } catch (err) {
      const errRes: JsonRpcResponse = {
        jsonrpc: "2.0",
        id: null,
        error: { code: -32700, message: `Parse error: ${(err as Error).message}` },
      };
      stdout.write(`${JSON.stringify(errRes)}\n`);
    }
  });
}
