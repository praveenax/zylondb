# ZylonDB

**Fast by nature. Simple by design.**

An embedded, zero-setup JSON document database for Node.js (**>= 20.0.0**), powered by a Rust core (`N-API`) — with B-Tree, Hash, Compound, Unique, Vector, and Full-Text (BM25) indexes, graph traversal, atomic transactions, TTL expiration, and optional encryption/compression.

## Install

```bash
npm install zylondb
```

## Quickstart

```js
import { ZylonDB } from "zylondb";

const db = await ZylonDB.open("./data");
const users = db.collection("users");

await users.createIndex({ name: "idx_age", fields: ["age"], kind: "btree" });
await users.insert({ name: "Alice", age: 28, city: "Chennai" });

const adults = await users
  .where("age")
  .gte(18)
  .sort("age", "desc")
  .limit(10)
  .get();

console.log(adults);
await db.close();
```

## Documentation

- [Full Repository & Documentation](https://github.com/praveenax/zylondb#readme)
- [API Reference](https://github.com/praveenax/zylondb/blob/main/docs/API.md)
- [Compatibility, Durability & Limitations](https://github.com/praveenax/zylondb/blob/main/docs/COMPATIBILITY.md)
- [Database Comparison Guide](https://github.com/praveenax/zylondb/blob/main/docs/COMPARISON.md)

## License

MIT
