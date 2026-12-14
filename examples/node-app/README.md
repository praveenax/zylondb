# ZylonDB Node.js Issue Tracker Example

A complete Node.js 20+ (plain `.mjs`, zero external dependencies) application demonstrating:

- Opening a WAL-backed database with `ZylonDB.open`
- Creating unique Hash and B-Tree secondary indexes
- Batch inserts (`insertMany`) and unique constraint handling (`ZylonError` with `UNIQUE_VIOLATION`)
- Atomic partial updates (`patch` with `$set`, `$inc`, `$push`) and `_version` optimistic concurrency
- Multi-collection atomic transactions (`db.commitTx`)
- Fluent range/filter queries (`where`, `sort`, `limit`)
- Ephemeral TTL documents (`insertWithTtl`, `ttl`)

## Run

From the repository root (after building the native addon and `packages/zylondb`):

```bash
node examples/node-app/index.mjs
```
