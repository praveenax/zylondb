import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createGuiServer } from "../src/server.ts";

test("Windows GUI server manages databases, settings, documents, and stats", async () => {
  const dbDir = mkdtempSync(join(tmpdir(), "zylondb-gui-"));
  const recentFile = join(dbDir, "..", `recent-${Date.now()}.json`);
  const { server, closeAll } = createGuiServer({
    recentFilePath: recentFile,
    browseDirectory: async () => dbDir,
  });

  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const addr = server.address();
  assert.ok(addr && typeof addr === "object");
  const base = `http://127.0.0.1:${addr.port}`;

  try {
    // 1. Serves the GUI HTML
    const htmlRes = await fetch(`${base}/`);
    assert.equal(htmlRes.status, 200);
    const html = await htmlRes.text();
    assert.match(html, /Zylon<span>DB<\/span> Studio/);
    assert.match(html, /Connect App/);
    assert.match(html, /ZylonDB\.open/);

    // 2. Add / open a new database
    const openRes = await fetch(`${base}/api/databases/open`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ path: dbDir }),
    });
    assert.equal(openRes.status, 200);
    const opened = await openRes.json();
    assert.equal(opened.settings.syncPolicy, "always");

    // 3. Store documents
    const postRes = await fetch(`${base}/api/documents`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        path: dbDir,
        collection: "users",
        document: { _id: "u1", name: "Alice", age: 28 },
      }),
    });
    assert.equal(postRes.status, 201);

    await fetch(`${base}/api/documents`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        path: dbDir,
        collection: "users",
        document: { _id: "u2", name: "Bob", age: 35 },
      }),
    });

    // 4. Update a document
    const putRes = await fetch(`${base}/api/documents`, {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        path: dbDir,
        collection: "users",
        document: { _id: "u1", name: "Alicia", age: 29 },
      }),
    });
    assert.equal(putRes.status, 200);
    const updated = await putRes.json();
    assert.equal(updated.document.name, "Alicia");

    // 5. View & query documents
    const queryRes = await fetch(
      `${base}/api/documents?path=${encodeURIComponent(dbDir)}&collection=users&field=age&op=gte&value=29&sortField=age&sortOrder=desc`
    );
    assert.equal(queryRes.status, 200);
    const queried = await queryRes.json();
    assert.equal(queried.documents.length, 2);
    assert.equal(queried.documents[0].name, "Bob");
    assert.equal(queried.documents[1].name, "Alicia");

    // 6. View database stats
    const statsRes = await fetch(
      `${base}/api/stats?path=${encodeURIComponent(dbDir)}`
    );
    assert.equal(statsRes.status, 200);
    const stats = await statsRes.json();
    assert.equal(stats.liveKeys, 2);
    assert.deepEqual(stats.collections, ["users"]);
    assert.ok(stats.fileSize > 0);
    assert.ok(stats.reclaimableBytes > 0);

    // 7. Update & persist settings
    const settingsRes = await fetch(`${base}/api/settings`, {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        path: dbDir,
        settings: {
          syncPolicy: "batch",
          maxSegmentBytes: 1024 * 1024,
          autoCompactThreshold: 8,
        },
      }),
    });
    assert.equal(settingsRes.status, 200);
    const updatedSettings = await settingsRes.json();
    assert.equal(updatedSettings.settings.syncPolicy, "batch");
    assert.equal(updatedSettings.settings.autoCompactThreshold, 8);

    // 8. Delete & close
    const delRes = await fetch(`${base}/api/documents`, {
      method: "DELETE",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ path: dbDir, collection: "users", id: "u2" }),
    });
    assert.equal((await delRes.json()).deleted, true);

    const closeRes = await fetch(`${base}/api/databases/close`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ path: dbDir }),
    });
    assert.equal((await closeRes.json()).closed, true);

    // 9. Recently opened databases remain listed after closing and can be removed
    const recentRes = await fetch(`${base}/api/databases/recent`);
    assert.equal(recentRes.status, 200);
    const recentData = await recentRes.json();
    assert.equal(recentData.recent.length, 1);
    assert.equal(recentData.recent[0].path, dbDir);
    assert.equal(recentData.recent[0].exists, true);

    const delRecentRes = await fetch(`${base}/api/databases/recent`, {
      method: "DELETE",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ path: dbDir }),
    });
    assert.equal((await delRecentRes.json()).recent.length, 0);

    // 10. File/folder chooser endpoint returns selected path
    const browseRes = await fetch(`${base}/api/databases/browse`, {
      method: "POST",
    });
    assert.equal(browseRes.status, 200);
    const browseData = await browseRes.json();
    assert.equal(browseData.cancelled, false);
    assert.equal(browseData.path, dbDir);
  } finally {
    await closeAll();
    rmSync(recentFile, { force: true });
    rmSync(dbDir, { recursive: true, force: true });
  }
});
