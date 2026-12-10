import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ZylonDB, ZylonError } from "../src/index.ts";
import { getPlatformBinaryName } from "../src/native.ts";

interface User {
  _id?: string;
  name: string;
  age: number;
  city: string;
  email: string;
}

test("ZylonDB TypeScript SDK end-to-end CRUD, query, index, and error mapping", async () => {
  const dir = mkdtempSync(join(tmpdir(), "zylondb-ts-"));

  try {
    const db = await ZylonDB.open(dir);
    const users = db.collection<User>("users");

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

    const alice = await users.insert({
      name: "Alice",
      age: 28,
      city: "Chennai",
      email: "alice@example.com",
    });
    assert.equal(alice._id.length, 26);

    await users.insert({
      name: "Bob",
      age: 16,
      city: "Mumbai",
      email: "bob@example.com",
    });
    await users.insert({
      name: "Charlie",
      age: 35,
      city: "Chennai",
      email: "charlie@example.com",
    });

    // Unique violation maps to ZylonError with UNIQUE_VIOLATION code.
    await assert.rejects(
      () =>
        users.insert({
          name: "FakeAlice",
          age: 40,
          city: "Delhi",
          email: "alice@example.com",
        }),
      (err: unknown) =>
        err instanceof ZylonError && err.code === "UNIQUE_VIOLATION"
    );

    // Fluent query API.
    const adults = await users
      .where("age")
      .gte(18)
      .sort("age", "desc")
      .limit(10)
      .get();

    assert.deepEqual(
      adults.map((u) => u.name),
      ["Charlie", "Alice"]
    );

    // Concurrent open maps to LOCKED.
    await assert.rejects(
      () => ZylonDB.open(dir),
      (err: unknown) => err instanceof ZylonError && err.code === "LOCKED"
    );

    assert.equal(await users.count(), 3);
    assert.equal(await users.delete(alice._id), true);
    assert.equal(await users.get(alice._id), null);

    // TTL insert & inspection
    const tempUser = await users.insertWithTtl(
      {
        name: "Temp",
        age: 20,
        city: "Pune",
        email: "temp@example.com",
      },
      60_000
    );
    const remainingTtl = await users.ttl(tempUser._id);
    assert.ok(remainingTtl !== null && remainingTtl > 0);
    assert.equal(await users.delete(tempUser._id), true);

    await db.compact();
    await db.close();

    // Operations after close throw CLOSED.
    await assert.rejects(
      () => users.count(),
      (err: unknown) => err instanceof ZylonError && err.code === "CLOSED"
    );

    // Reopen and verify persistence.
    const reopened = await ZylonDB.open(dir);
    const reopenedUsers = reopened.collection<User>("users");
    assert.equal(await reopenedUsers.count(), 2);
    await reopened.close();
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("resolves platform-specific prebuilt native binary names", () => {
  assert.equal(getPlatformBinaryName("win32", "x64"), "zylon_node.win32-x64.node");
  assert.equal(getPlatformBinaryName("darwin", "arm64"), "zylon_node.darwin-arm64.node");
  assert.equal(getPlatformBinaryName("linux", "x64"), "zylon_node.linux-x64.node");
});
