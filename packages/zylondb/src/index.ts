import { ZylonError, type ZylonErrorCode } from "./errors.ts";
import { nativeClose, nativeDispatch, nativeOpen } from "./native.ts";
import { FieldFilterBuilder, QueryBuilder, type SortOrder } from "./query.ts";

export { ZylonError, QueryBuilder, FieldFilterBuilder };
export type { ZylonErrorCode, SortOrder };

export type DocumentRecord = Record<string, unknown> & { _id?: string };

export interface IndexOptions {
  name: string;
  fields: string[];
  kind?: "btree" | "hash" | "vector" | "fulltext";
  unique?: boolean;
  dimensions?: number;
  metric?: "cosine" | "dot" | "l2";
}

export interface CompactionStats {
  recordsKept: number;
  bytesBefore: number;
  bytesAfter: number;
}

export interface OpenOptions {
  syncPolicy?: "always" | "batch" | "periodic" | "never";
  syncIntervalMs?: number;
  maxSegmentBytes?: number;
  autoCompactThreshold?: number | null;
  compression?: boolean;
  encryptionKeyHex?: string;
}

export interface PatchSpec {
  $set?: Record<string, unknown>;
  $unset?: string[] | Record<string, unknown>;
  $inc?: Record<string, number>;
  $push?: Record<string, unknown>;
}

export type TxOp =
  | { op: "insert"; collection: string; doc: DocumentRecord }
  | { op: "upsert"; collection: string; doc: DocumentRecord }
  | {
      op: "patch";
      collection: string;
      id: string;
      patch: PatchSpec;
      expectedVersion?: number;
    }
  | {
      op: "delete";
      collection: string;
      id: string;
      expectedVersion?: number;
    };

export interface StorageStats {
  liveKeys: number;
  fileSize: number;
  liveBytes: number;
  reclaimableBytes: number;
}

export class Collection<T extends DocumentRecord = DocumentRecord> {
  private readonly handle: number;
  readonly name: string;

  constructor(handle: number, name: string) {
    this.handle = handle;
    this.name = name;
  }

  async insert(doc: T): Promise<T & { _id: string }> {
    return nativeDispatch<T & { _id: string }>(this.handle, "insert", {
      collection: this.name,
      doc,
    });
  }

  /** Insert many documents in one storage batch (one durability sync). */
  async insertMany(docs: T[]): Promise<Array<T & { _id: string }>> {
    return nativeDispatch<Array<T & { _id: string }>>(this.handle, "insertMany", {
      collection: this.name,
      docs,
    });
  }

  async insertWithTtl(doc: T, ttlMs: number): Promise<T & { _id: string }> {
    return nativeDispatch<T & { _id: string }>(this.handle, "insertWithTtl", {
      collection: this.name,
      doc,
      ttlMs,
    });
  }

  async upsert(doc: T): Promise<T & { _id: string }> {
    return nativeDispatch<T & { _id: string }>(this.handle, "upsert", {
      collection: this.name,
      doc,
    });
  }

  async get(id: string): Promise<(T & { _id: string }) | null> {
    return nativeDispatch<(T & { _id: string }) | null>(this.handle, "get", {
      collection: this.name,
      id,
    });
  }

  async ttl(id: string): Promise<number | null> {
    return nativeDispatch<number | null>(this.handle, "ttl", {
      collection: this.name,
      id,
    });
  }

  async delete(id: string, expectedVersion?: number): Promise<boolean> {
    return nativeDispatch<boolean>(this.handle, "delete", {
      collection: this.name,
      id,
      ...(expectedVersion !== undefined ? { expectedVersion } : {}),
    });
  }

  async patch(
    id: string,
    patch: PatchSpec,
    options?: { expectedVersion?: number }
  ): Promise<(T & { _id: string; _version?: number }) | null> {
    return nativeDispatch<(T & { _id: string; _version?: number }) | null>(
      this.handle,
      "patch",
      {
        collection: this.name,
        id,
        patch,
        ...(options?.expectedVersion !== undefined
          ? { expectedVersion: options.expectedVersion }
          : {}),
      }
    );
  }

  async count(): Promise<number> {
    return nativeDispatch<number>(this.handle, "count", {
      collection: this.name,
    });
  }

  async createIndex(options: IndexOptions): Promise<void> {
    nativeDispatch<boolean>(this.handle, "createIndex", {
      collection: this.name,
      name: options.name,
      fields: options.fields,
      kind: options.kind ?? "btree",
      unique: options.unique ?? false,
      ...(options.dimensions !== undefined ? { dimensions: options.dimensions } : {}),
      ...(options.metric !== undefined ? { metric: options.metric } : {}),
    });
  }

  where(field: string): FieldFilterBuilder<T & { _id: string }> {
    return new QueryBuilder<T & { _id: string }>(this.handle, this.name).where(
      field
    );
  }

  query(): QueryBuilder<T & { _id: string }> {
    return new QueryBuilder<T & { _id: string }>(this.handle, this.name);
  }
}

export class ZylonDB {
  private readonly handle: number;
  private closed = false;

  private constructor(handle: number) {
    this.handle = handle;
  }

  static async open(path: string, options?: OpenOptions): Promise<ZylonDB> {
    const handle = nativeOpen(
      path,
      options as Record<string, unknown> | undefined
    );
    return new ZylonDB(handle);
  }

  collection<T extends DocumentRecord = DocumentRecord>(
    name: string
  ): Collection<T> {
    if (this.closed) {
      throw new ZylonError("CLOSED", "Database is closed");
    }
    return new Collection<T>(this.handle, name);
  }

  async compact(): Promise<CompactionStats> {
    return nativeDispatch<CompactionStats>(this.handle, "compact", {});
  }

  async stats(): Promise<StorageStats> {
    return nativeDispatch<StorageStats>(this.handle, "stats", {});
  }

  async collections(): Promise<string[]> {
    return nativeDispatch<string[]>(this.handle, "collections", {});
  }

  async commitTx(ops: TxOp[]): Promise<unknown[]> {
    return nativeDispatch<unknown[]>(this.handle, "commitTx", { ops });
  }

  async checkpointIndexes(): Promise<void> {
    nativeDispatch<boolean>(this.handle, "checkpointIndexes", {});
  }

  async traverse(options: {
    edgeCollection: string;
    startId: string;
    direction?: "out" | "in" | "both";
    edgeTypes?: string[];
    maxDepth?: number;
    minWeight?: number;
    activeAtMs?: number;
  }): Promise<{
    startId: string;
    nodeIds: string[];
    edges: Array<DocumentRecord & { _id: string }>;
  }> {
    return nativeDispatch(this.handle, "traverse", options);
  }

  async close(): Promise<void> {
    if (!this.closed) {
      nativeClose(this.handle);
      this.closed = true;
    }
  }
}
