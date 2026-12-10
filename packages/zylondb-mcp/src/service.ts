import { resolve } from "node:path";
import { ZylonDB, type OpenOptions } from "../../zylondb/src/index.ts";
import { OperationQueue, type OperationKind } from "./queue.ts";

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
  error?: { code: number; message: string; data?: unknown };
}

export class McpServiceError extends Error {
  readonly code: string;
  readonly rpcCode: number;

  constructor(code: string, message: string, rpcCode = -32000) {
    super(message);
    this.name = "McpServiceError";
    this.code = code;
    this.rpcCode = rpcCode;
  }
}

export const TOOLS = [
  {
    name: "zylon_stats",
    description: "Inspect ZylonDB storage statistics and collection names.",
    inputSchema: {
      type: "object",
      properties: {},
      additionalProperties: false,
    },
  },
  {
    name: "zylon_get",
    description: "Fetch a single document by collection and _id (includes _version).",
    inputSchema: {
      type: "object",
      properties: {
        collection: { type: "string" },
        id: { type: "string" },
      },
      required: ["collection", "id"],
      additionalProperties: false,
    },
  },
  {
    name: "zylon_insert",
    description:
      "Insert a new JSON document into a ZylonDB collection with initial _version 1. Fails if _id already exists.",
    inputSchema: {
      type: "object",
      properties: {
        collection: { type: "string" },
        document: { type: "object" },
      },
      required: ["collection", "document"],
      additionalProperties: false,
    },
  },
  {
    name: "zylon_update",
    description:
      "Update an existing document using optimistic concurrency control. Fails with CONFLICT if expectedVersion does not match the stored _version.",
    inputSchema: {
      type: "object",
      properties: {
        collection: { type: "string" },
        id: { type: "string" },
        expectedVersion: {
          type: "number",
          description: "The _version of the document previously read.",
        },
        document: { type: "object" },
        merge: {
          type: "boolean",
          description: "When true, shallow-merge document fields onto the existing document.",
        },
      },
      required: ["collection", "id", "expectedVersion", "document"],
      additionalProperties: false,
    },
  },
  {
    name: "zylon_delete",
    description:
      "Delete a document by collection and _id, optionally checking expectedVersion to prevent conflicting deletes.",
    inputSchema: {
      type: "object",
      properties: {
        collection: { type: "string" },
        id: { type: "string" },
        expectedVersion: {
          type: "number",
          description: "Optional _version guard; fails with CONFLICT if it does not match.",
        },
      },
      required: ["collection", "id"],
      additionalProperties: false,
    },
  },
  {
    name: "zylon_query",
    description: "Query documents in a collection with optional equality filter, sort, and limit.",
    inputSchema: {
      type: "object",
      properties: {
        collection: { type: "string" },
        where: { type: "object" },
        sortField: { type: "string" },
        sortOrder: { type: "string", enum: ["asc", "desc"] },
        limit: { type: "number" },
      },
      required: ["collection"],
      additionalProperties: false,
    },
  },
  {
    name: "zylon_compact",
    description: "Compact sealed WAL segments to reclaim space.",
    inputSchema: {
      type: "object",
      properties: {},
      additionalProperties: false,
    },
  },
] as const;

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function requireNonEmptyString(value: unknown, field: string): string {
  if (typeof value !== "string" || value.trim().length === 0) {
    throw new McpServiceError("INVALID_INPUT", `Missing or invalid '${field}'`, -32602);
  }
  return value;
}

function requireVersionNumber(value: unknown, field = "expectedVersion"): number {
  if (typeof value !== "number" || !Number.isInteger(value) || value < 0) {
    throw new McpServiceError(
      "INVALID_INPUT",
      `'${field}' must be a non-negative integer`,
      -32602
    );
  }
  return value;
}

export interface ZylonMcpServiceOptions {
  dbPath: string;
  openOptions?: OpenOptions;
}

/**
 * Long-lived ZylonDB MCP service that opens the configured database once,
 * serializes operations through a per-database queue, and enforces optimistic
 * concurrency (_version) on updates and guarded deletes.
 */
export class ZylonMcpService {
  private readonly db: ZylonDB;
  private readonly queue = new OperationQueue();
  readonly dbPath: string;
  private closed = false;

  private constructor(db: ZylonDB, dbPath: string) {
    this.db = db;
    this.dbPath = dbPath;
  }

  static async open(options: ZylonMcpServiceOptions): Promise<ZylonMcpService> {
    if (!options.dbPath || !options.dbPath.trim()) {
      throw new Error("ZylonMcpService requires a non-empty dbPath");
    }
    const resolvedPath = resolve(options.dbPath);
    const db = await ZylonDB.open(resolvedPath, options.openOptions);
    return new ZylonMcpService(db, resolvedPath);
  }

  get pendingOperations(): number {
    return this.queue.pending;
  }

  async close(): Promise<void> {
    if (this.closed) return;
    this.closed = true;
    await this.queue.drain();
    await this.db.close();
  }

  async handleRequest(req: JsonRpcRequest): Promise<JsonRpcResponse | null> {
    if (req.id === undefined) {
      return null; // Notification, no response required.
    }
    const id = req.id;

    try {
      switch (req.method) {
        case "initialize": {
          const requestedVersion =
            typeof req.params?.protocolVersion === "string"
              ? req.params.protocolVersion
              : "2025-03-26";
          const protocolVersion =
            requestedVersion === "2024-11-05" || requestedVersion === "2025-03-26"
              ? requestedVersion
              : "2025-03-26";
          return {
            jsonrpc: "2.0",
            id,
            result: {
              protocolVersion,
              capabilities: { tools: {} },
              serverInfo: { name: "zylondb-mcp", version: "1.1.0" },
            },
          };
        }
        case "ping":
          return { jsonrpc: "2.0", id, result: {} };
        case "tools/list":
          return {
            jsonrpc: "2.0",
            id,
            result: { tools: TOOLS },
          };
        case "tools/call": {
          const params = req.params ?? {};
          const name = String(params.name ?? "");
          const args = isPlainObject(params.arguments) ? params.arguments : {};
          const data = await this.dispatchTool(name, args);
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
      if (err instanceof McpServiceError) {
        return {
          jsonrpc: "2.0",
          id,
          error: {
            code: err.rpcCode,
            message: `${err.code}: ${err.message}`,
            data: { code: err.code },
          },
        };
      }
      const zylonCode = (err as { code?: string }).code;
      return {
        jsonrpc: "2.0",
        id,
        error: {
          code: -32000,
          message: (err as Error).message,
          ...(zylonCode ? { data: { code: zylonCode } } : {}),
        },
      };
    }
  }

  private enqueueOp<T>(kind: OperationKind, fn: () => Promise<T>): Promise<T> {
    if (this.closed) {
      return Promise.reject(new McpServiceError("CLOSED", "Service is closed"));
    }
    return this.queue.enqueue(kind, async () => {
      if (this.closed) {
        throw new McpServiceError("CLOSED", "Service is closed");
      }
      return fn();
    });
  }

  private async dispatchTool(
    name: string,
    args: Record<string, unknown>
  ): Promise<unknown> {
    if (args.dbPath !== undefined) {
      throw new McpServiceError(
        "INVALID_INPUT",
        "dbPath is configured on the service and cannot be specified in tool calls",
        -32602
      );
    }

    switch (name) {
      case "zylon_stats":
        return this.enqueueOp("read", async () => ({
          stats: await this.db.stats(),
          collections: await this.db.collections(),
        }));

      case "zylon_get": {
        const col = requireNonEmptyString(args.collection, "collection");
        const id = requireNonEmptyString(args.id, "id");
        return this.enqueueOp("read", () => this.db.collection(col).get(id));
      }

      case "zylon_insert": {
        const col = requireNonEmptyString(args.collection, "collection");
        if (!isPlainObject(args.document)) {
          throw new McpServiceError("INVALID_INPUT", "'document' must be a JSON object", -32602);
        }
        const rawDoc = args.document;
        if (rawDoc._version !== undefined && rawDoc._version !== 1) {
          throw new McpServiceError(
            "INVALID_INPUT",
            "New documents must start at _version 1",
            -32602
          );
        }
        const docToInsert = { ...rawDoc, _version: 1 };
        return this.enqueueOp("write", () => this.db.collection(col).insert(docToInsert));
      }

      case "zylon_update": {
        const colName = requireNonEmptyString(args.collection, "collection");
        const id = requireNonEmptyString(args.id, "id");
        const expectedVersion = requireVersionNumber(args.expectedVersion, "expectedVersion");
        if (!isPlainObject(args.document)) {
          throw new McpServiceError("INVALID_INPUT", "'document' must be a JSON object", -32602);
        }
        const merge = args.merge === true;
        const incomingDoc = args.document;

        return this.enqueueOp("write", async () => {
          const col = this.db.collection(colName);
          const existing = await col.get(id);
          if (!existing) {
            throw new McpServiceError(
              "NOT_FOUND",
              `Document '${id}' not found in collection '${colName}'`,
              -32002
            );
          }
          const currentVersion =
            typeof existing._version === "number" ? existing._version : 0;
          if (currentVersion !== expectedVersion) {
            throw new McpServiceError(
              "CONFLICT",
              `Version conflict on ${colName}/${id}: expected version ${expectedVersion}, actual version ${currentVersion}`,
              -32001
            );
          }
          const nextDoc = merge
            ? { ...existing, ...incomingDoc, _id: id, _version: currentVersion + 1 }
            : { ...incomingDoc, _id: id, _version: currentVersion + 1 };
          return col.upsert(nextDoc);
        });
      }

      case "zylon_delete": {
        const colName = requireNonEmptyString(args.collection, "collection");
        const id = requireNonEmptyString(args.id, "id");
        const hasExpectedVersion = args.expectedVersion !== undefined;
        const expectedVersion = hasExpectedVersion
          ? requireVersionNumber(args.expectedVersion, "expectedVersion")
          : undefined;

        return this.enqueueOp("write", async () => {
          const col = this.db.collection(colName);
          if (expectedVersion !== undefined) {
            const existing = await col.get(id);
            if (!existing) {
              throw new McpServiceError(
                "NOT_FOUND",
                `Document '${id}' not found in collection '${colName}'`,
                -32002
              );
            }
            const currentVersion =
              typeof existing._version === "number" ? existing._version : 0;
            if (currentVersion !== expectedVersion) {
              throw new McpServiceError(
                "CONFLICT",
                `Version conflict on ${colName}/${id}: expected version ${expectedVersion}, actual version ${currentVersion}`,
                -32001
              );
            }
          }
          const deleted = await col.delete(id);
          return { deleted };
        });
      }

      case "zylon_query": {
        const col = requireNonEmptyString(args.collection, "collection");
        const where = isPlainObject(args.where) ? args.where : {};
        const sortField = args.sortField ? String(args.sortField) : undefined;
        const sortOrder = args.sortOrder === "desc" ? "desc" : "asc";
        const limit = typeof args.limit === "number" ? args.limit : undefined;

        return this.enqueueOp("read", async () => {
          let q = this.db.collection(col).query();
          for (const [field, val] of Object.entries(where)) {
            q = q.where(field).eq(val);
          }
          if (sortField) q = q.sort(sortField, sortOrder);
          if (limit !== undefined) q = q.limit(limit);
          return q.get();
        });
      }

      case "zylon_compact":
        return this.enqueueOp("write", () => this.db.compact());

      default:
        throw new McpServiceError("UNKNOWN_TOOL", `Unknown tool '${name}'`, -32601);
    }
  }
}
