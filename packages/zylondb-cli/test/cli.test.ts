import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ZylonDB } from "../../zylondb/src/index.ts";
import { executeReplLine, runCli } from "../src/cli.ts";

test("CLI commands and REPL lines manage, query, and compact database", async () => {
  const dir = mkdtempSync(join(tmpdir(), "zylondb-cli-"));

  try {
    const inserted = JSON.parse(
      await runCli([
        "insert",
        dir,
        "users",
        '{"_id":"u1","name":"Alice","age":28}',
      ])
    );
    assert.equal(inserted.name, "Alice");

    await runCli([
      "insert",
      dir,
      "users",
      '{"_id":"u2","name":"Bob","age":35}',
    ]);

    const queried = JSON.parse(
      await runCli([
        "query",
        dir,
        "users",
        "--where",
        "name=Alice",
        "--sort",
        "age:desc",
        "--limit",
        "5",
      ])
    );
    assert.equal(queried.length, 1);
    assert.equal(queried[0]._id, "u1");

    const stats = JSON.parse(await runCli(["stats", dir]));
    assert.equal(stats.liveKeys, 2);
    assert.deepEqual(stats.collections, ["users"]);

    const compacted = JSON.parse(await runCli(["compact", dir]));
    assert.equal(typeof compacted.recordsKept, "number");
    assert.ok(compacted.bytesAfter <= compacted.bytesBefore);

    // Test REPL line execution directly.
    const db = await ZylonDB.open(dir);
    try {
      const help = await executeReplLine(db, "help");
      assert.match(help.output, /Commands:/);

      const replQuery = await executeReplLine(db, "query users age=35");
      const rows = JSON.parse(replQuery.output);
      assert.equal(rows.length, 1);
      assert.equal(rows[0].name, "Bob");

      const exit = await executeReplLine(db, "exit");
      assert.equal(exit.exit, true);
    } finally {
      await db.close();
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
