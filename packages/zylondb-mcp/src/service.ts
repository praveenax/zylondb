import { resolve } from "node:path";
import {
  ZylonDB,
  type OpenOptions,
  type PatchSpec,
  type TxOp,
} from "../../zylondb/src/index.ts";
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
  {
    name: "zylon_patch",
    description:
      "Atomically patch specific fields ($set, $unset, $inc, $push) on a document, optionally enforcing expectedVersion.",
    inputSchema: {
      type: "object",
      properties: {
        collection: { type: "string" },
        id: { type: "string" },
        expectedVersion: { type: "number" },
        patch: {
          type: "object",
          properties: {
            $set: { type: "object" },
            $unset: { type: "array", items: { type: "string" } },
            $inc: { type: "object" },
            $push: { type: "object" },
          },
          additionalProperties: false,
        },
      },
      required: ["collection", "id", "patch"],
      additionalProperties: false,
    },
  },
  {
    name: "zylon_commit_tx",
    description:
      "Execute multiple insert, upsert, patch, or delete operations across collections as a single atomic ACID transaction.",
    inputSchema: {
      type: "object",
      properties: {
        ops: {
          type: "array",
          items: { type: "object" },
        },
      },
      required: ["ops"],
      additionalProperties: false,
    },
  },
  {
    name: "zylon_create_index",
    description: "Create a secondary B-Tree, Hash, Vector, or Full-Text index on a collection.",
    inputSchema: {
      type: "object",
      properties: {
        collection: { type: "string" },
        name: { type: "string" },
        fields: { type: "array", items: { type: "string" } },
        kind: { type: "string", enum: ["btree", "hash", "vector", "fulltext"] },
        unique: { type: "boolean" },
        dimensions: { type: "number" },
        metric: { type: "string", enum: ["cosine", "dot", "l2"] },
      },
      required: ["collection", "name", "fields"],
      additionalProperties: false,
    },
  },
  {
    name: "zylon_recall",
    description:
      "Hybrid semantic + keyword + metadata retrieval combining optional exact where filters, vector similarity (similarTo), and BM25 full-text search (textSearch).",
    inputSchema: {
      type: "object",
      properties: {
        collection: { type: "string" },
        where: { type: "object" },
        similarTo: {
          type: "object",
          properties: {
            field: { type: "string" },
            vector: { type: "array", items: { type: "number" } },
            metric: { type: "string", enum: ["cosine", "dot", "l2"] },
          },
          required: ["field", "vector"],
          additionalProperties: false,
        },
        textSearch: {
          type: "object",
          properties: {
            field: { type: "string" },
            query: { type: "string" },
          },
          required: ["field", "query"],
          additionalProperties: false,
        },
        limit: { type: "number" },
      },
      required: ["collection"],
      additionalProperties: false,
    },
  },
] as const;

const READ_ONLY_TOOLS = new Set(["zylon_stats", "zylon_get", "zylon_query", "zylon_recall"]);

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

export interface RequestContext {
  readOnly?: boolean;
}

/**
 * Long-lived ZylonDB MCP service that opens the configured database once,
 * serializes operations through a per-database queue, and enforces optimistic
 * concurrency (_version) on updates and guarded deletes.
 */
export class ZylonMcpService {
  private readonly db: ZylonDB;
  private readonly queue = new OperationQueue();
  private readonly mutationListeners = new Set<(uris: string[]) => void>();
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

  onMutation(listener: (uris: string[]) => void): () => void {
    this.mutationListeners.add(listener);
    return () => {
      this.mutationListeners.delete(listener);
    };
  }

  private emitMutation(collections: Iterable<string>): void {
    if (this.mutationListeners.size === 0) return;
    const uris = new Set<string>(["zylon://stats"]);
    for (const col of collections) {
      uris.add(`zylon://collections/${col}`);
    }
    const list = Array.from(uris);
    for (const listener of this.mutationListeners) {
      listener(list);
    }
  }

  async close(): Promise<void> {
    if (this.closed) return;
    this.closed = true;
    await this.queue.drain();
    await this.db.close();
  }

  async handleRequest(
    req: JsonRpcRequest,
    context?: RequestContext
  ): Promise<JsonRpcResponse | null> {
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
              capabilities: { tools: {}, resources: { subscribe: true } },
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
            result: {
              tools: context?.readOnly
                ? TOOLS.filter((t) => READ_ONLY_TOOLS.has(t.name))
                : TOOLS,
            },
          };
        case "resources/list": {
          const cols = await this.enqueueOp("read", () => this.db.collections());
          const resources = [
            {
              uri: "zylon://stats",
              name: "Database Statistics",
              mimeType: "application/json",
            },
            ...cols.map((name) => ({
              uri: `zylon://collections/${name}`,
              name: `Collection: ${name}`,
              mimeType: "application/json",
            })),
          ];
          return { jsonrpc: "2.0", id, result: { resources } };
        }
        case "resources/read": {
          const uri = requireNonEmptyString(req.params?.uri, "uri");
          if (uri === "zylon://stats") {
            const data = await this.enqueueOp("read", async () => ({
              stats: await this.db.stats(),
              collections: await this.db.collections(),
            }));
            return {
              jsonrpc: "2.0",
              id,
              result: {
                contents: [
                  { uri, mimeType: "application/json", text: JSON.stringify(data, null, 2) },
                ],
              },
            };
          }
          if (uri.startsWith("zylon://collections/")) {
            const colName = uri.slice("zylon://collections/".length);
            if (!colName) {
              throw new McpServiceError("INVALID_INPUT", "Invalid collection URI", -32602);
            }
            const count = await this.enqueueOp("read", () =>
              this.db.collection(colName).count()
            );
            return {
              jsonrpc: "2.0",
              id,
              result: {
                contents: [
                  {
                    uri,
                    mimeType: "application/json",
                    text: JSON.stringify({ collection: colName, count }, null, 2),
                  },
                ],
              },
            };
          }
          throw new McpServiceError("NOT_FOUND", `Resource not found: ${uri}`, -32002);
        }
        case "tools/call": {
          const params = req.params ?? {};
          const name = String(params.name ?? "");
          if (context?.readOnly && !READ_ONLY_TOOLS.has(name)) {
            throw new McpServiceError(
              "FORBIDDEN",
              `Read-only token cannot invoke write tool '${name}'`,
              -32003
            );
          }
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
        return this.enqueueOp("write", async () => {
          const res = await this.db.collection(col).insert(docToInsert);
          this.emitMutation([col]);
          return res;
        });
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
          const res = await col.upsert(nextDoc);
          this.emitMutation([colName]);
          return res;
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
          if (deleted) {
            this.emitMutation([colName]);
          }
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

      case "zylon_patch": {
        const colName = requireNonEmptyString(args.collection, "collection");
        const id = requireNonEmptyString(args.id, "id");
        if (!isPlainObject(args.patch)) {
          throw new McpServiceError("INVALID_INPUT", "'patch' must be a JSON object", -32602);
        }
        const expectedVersion =
          args.expectedVersion !== undefined
            ? requireVersionNumber(args.expectedVersion, "expectedVersion")
            : undefined;
        const patch = args.patch as PatchSpec;

        return this.enqueueOp("write", async () => {
          const updated = await this.db
            .collection(colName)
            .patch(id, patch, expectedVersion !== undefined ? { expectedVersion } : undefined);
          if (!updated) {
            throw new McpServiceError(
              "NOT_FOUND",
              `Document '${id}' not found in collection '${colName}'`,
              -32002
            );
          }
          this.emitMutation([colName]);
          return updated;
        });
      }

      case "zylon_commit_tx": {
        if (!Array.isArray(args.ops)) {
          throw new McpServiceError("INVALID_INPUT", "'ops' must be an array", -32602);
        }
        const ops = args.ops as TxOp[];
        const touchedCollections = new Set<string>();
        for (const op of ops) {
          if (isPlainObject(op) && typeof op.collection === "string") {
            touchedCollections.add(op.collection);
          }
        }
        return this.enqueueOp("write", async () => {
          const results = await this.db.commitTx(ops);
          this.emitMutation(touchedCollections);
          return { results };
        });
      }

      case "zylon_create_index": {
        const colName = requireNonEmptyString(args.collection, "collection");
        const indexName = requireNonEmptyString(args.name, "name");
        if (!Array.isArray(args.fields) || args.fields.length === 0) {
          throw new McpServiceError("INVALID_INPUT", "'fields' must be a non-empty array", -32602);
        }
        const fields = args.fields.map((f) => requireNonEmptyString(f, "field"));
        const kindRaw = typeof args.kind === "string" ? args.kind : "btree";
        const kind =
          kindRaw === "hash" || kindRaw === "vector" || kindRaw === "fulltext"
            ? kindRaw
            : "btree";
        const unique = args.unique === true;
        const dimensions = typeof args.dimensions === "number" ? args.dimensions : undefined;
        const metric =
          args.metric === "dot" || args.metric === "l2" ? args.metric : "cosine";

        return this.enqueueOp("write", async () => {
          await this.db.collection(colName).createIndex({
            name: indexName,
            fields,
            kind,
            unique,
            ...(dimensions !== undefined ? { dimensions } : {}),
            ...(kind === "vector" ? { metric } : {}),
          });
          this.emitMutation([colName]);
          return { created: true, collection: colName, name: indexName, kind };
        });
      }

      case "zylon_recall": {
        const colName = requireNonEmptyString(args.collection, "collection");
        const where = isPlainObject(args.where) ? args.where : {};
        const limit = typeof args.limit === "number" ? args.limit : 10;

        return this.enqueueOp("read", async () => {
          let q = this.db.collection(colName).query();
          for (const [field, val] of Object.entries(where)) {
            q = q.where(field).eq(val);
          }
          if (isPlainObject(args.similarTo)) {
            const field = requireNonEmptyString(args.similarTo.field, "similarTo.field");
            if (!Array.isArray(args.similarTo.vector)) {
              throw new McpServiceError(
                "INVALID_INPUT",
                "'similarTo.vector' must be a number array",
                -32602
              );
            }
            const vector = args.similarTo.vector.map((n) => Number(n));
            const metric =
              args.similarTo.metric === "dot" || args.similarTo.metric === "l2"
                ? args.similarTo.metric
                : "cosine";
            q = q.similarTo(field, vector, metric);
          }
          if (isPlainObject(args.textSearch)) {
            const field = requireNonEmptyString(args.textSearch.field, "textSearch.field");
            const query = requireNonEmptyString(args.textSearch.query, "textSearch.query");
            q = q.searchText(field, query);
          }
          return q.limit(limit).get();
        });
      }

      default:
        throw new McpServiceError("UNKNOWN_TOOL", `Unknown tool '${name}'`, -32601);
    }
  }
}
