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

test("supports atomic patch, VERSION_CONFLICT, and commitTx", async () => {
  const dir = mkdtempSync(join(tmpdir(), "zylondb-sdk-phase-a-"));
  try {
    const db = await ZylonDB.open(dir, { compression: true, syncPolicy: "batch" });
    const players = db.collection<{ _id?: string; _version?: number; gold: number; items: string[] }>(
      "players"
    );

    const p1 = await players.insert({ _id: "hero", gold: 100, items: ["dagger"] });
    const patched = await players.patch(
      p1._id,
      { $inc: { gold: 50 }, $push: { items: "shield" } },
      { expectedVersion: 1 }
    );
    assert.equal(patched?.gold, 150);
    assert.equal(patched?._version, 2);
    assert.deepEqual(patched?.items, ["dagger", "shield"]);

    await assert.rejects(
      () => players.patch(p1._id, { $inc: { gold: 1 } }, { expectedVersion: 1 }),
      (err: unknown) => err instanceof ZylonError && err.code === "VERSION_CONFLICT"
    );

    await db.commitTx([
      {
        op: "patch",
        collection: "players",
        id: "hero",
        expectedVersion: 2,
        patch: { $inc: { gold: -30 } },
      },
      {
        op: "insert",
        collection: "ledger",
        doc: { playerId: "hero", delta: -30 },
      },
    ]);

    const afterTx = await players.get("hero");
    assert.equal(afterTx?.gold, 120);
    assert.equal(afterTx?._version, 3);
    assert.equal(await db.collection("ledger").count(), 1);

    await db.close();
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
