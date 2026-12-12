import { nativeDispatch } from "./native.ts";

export type SortOrder = "asc" | "desc";

export type CompareOp =
  | "eq"
  | "ne"
  | "gt"
  | "gte"
  | "lt"
  | "lte"
  | "in"
  | "contains";

export type FilterNode =
  | { type: "field"; field: string; op: CompareOp; value: unknown }
  | { type: "and"; filters: FilterNode[] }
  | { type: "or"; filters: FilterNode[] }
  | { type: "not"; filter: FilterNode };

export interface SortSpec {
  field: string;
  order: SortOrder;
}

export type DistanceMetric = "cosine" | "dot" | "l2";

export interface QuerySpec {
  filter?: FilterNode;
  sorts: SortSpec[];
  offset?: number;
  limit?: number;
  afterCursor?: string;
  select?: string[];
  similarTo?: { field: string; vector: number[]; metric?: DistanceMetric };
  textSearch?: { field: string; query: string };
}

export class FieldFilterBuilder<T extends Record<string, unknown>> {
  private readonly query: QueryBuilder<T>;
  private readonly field: string;
  private readonly combiner: "and" | "or";

  constructor(
    query: QueryBuilder<T>,
    field: string,
    combiner: "and" | "or" = "and"
  ) {
    this.query = query;
    this.field = field;
    this.combiner = combiner;
  }

  private apply(op: CompareOp, value: unknown): QueryBuilder<T> {
    const node: FilterNode = {
      type: "field",
      field: this.field,
      op,
      value,
    };
    return this.combiner === "and"
      ? this.query.andFilter(node)
      : this.query.orFilter(node);
  }

  eq(value: unknown): QueryBuilder<T> {
    return this.apply("eq", value);
  }

  ne(value: unknown): QueryBuilder<T> {
    return this.apply("ne", value);
  }

  gt(value: unknown): QueryBuilder<T> {
    return this.apply("gt", value);
  }

  gte(value: unknown): QueryBuilder<T> {
    return this.apply("gte", value);
  }

  lt(value: unknown): QueryBuilder<T> {
    return this.apply("lt", value);
  }

  lte(value: unknown): QueryBuilder<T> {
    return this.apply("lte", value);
  }

  in(values: unknown[]): QueryBuilder<T> {
    return this.apply("in", values);
  }

  contains(value: unknown): QueryBuilder<T> {
    return this.apply("contains", value);
  }
}

export class QueryBuilder<T extends Record<string, unknown>> {
  private readonly handle: number;
  private readonly collectionName: string;
  private readonly spec: QuerySpec = { sorts: [] };

  constructor(handle: number, collectionName: string) {
    this.handle = handle;
    this.collectionName = collectionName;
  }

  andFilter(node: FilterNode): this {
    if (!this.spec.filter) {
      this.spec.filter = node;
    } else if (this.spec.filter.type === "and") {
      this.spec.filter.filters.push(node);
    } else {
      this.spec.filter = { type: "and", filters: [this.spec.filter, node] };
    }
    return this;
  }

  orFilter(node: FilterNode): this {
    if (!this.spec.filter) {
      this.spec.filter = node;
    } else if (this.spec.filter.type === "or") {
      this.spec.filter.filters.push(node);
    } else {
      this.spec.filter = { type: "or", filters: [this.spec.filter, node] };
    }
    return this;
  }

  where(field: string): FieldFilterBuilder<T> {
    return new FieldFilterBuilder(this, field, "and");
  }

  orWhere(field: string): FieldFilterBuilder<T> {
    return new FieldFilterBuilder(this, field, "or");
  }

  sort(field: string, order: SortOrder = "asc"): this {
    this.spec.sorts.push({ field, order });
    return this;
  }

  offset(offset: number): this {
    this.spec.offset = offset;
    return this;
  }

  limit(limit: number): this {
    this.spec.limit = limit;
    return this;
  }

  afterCursor(cursorId: string): this {
    this.spec.afterCursor = cursorId;
    return this;
  }

  select(fields: string[]): this {
    this.spec.select = fields;
    return this;
  }

  similarTo(field: string, vector: number[], metric: DistanceMetric = "cosine"): this {
    this.spec.similarTo = { field, vector, metric };
    return this;
  }

  searchText(field: string, query: string): this {
    this.spec.textSearch = { field, query };
    return this;
  }

  async get(): Promise<T[]> {
    return nativeDispatch<T[]>(this.handle, "query", {
      collection: this.collectionName,
      spec: this.spec,
    });
  }

  async explain(): Promise<{ plan: string; indexName: string | null; collectionCount: number }> {
    return nativeDispatch<{ plan: string; indexName: string | null; collectionCount: number }>(
      this.handle,
      "explain",
      {
        collection: this.collectionName,
        spec: this.spec,
      }
    );
  }

  async first(): Promise<T | null> {
    const prevLimit = this.spec.limit;
    this.spec.limit = 1;
    const rows = await this.get();
    this.spec.limit = prevLimit;
    return rows[0] ?? null;
  }
}
