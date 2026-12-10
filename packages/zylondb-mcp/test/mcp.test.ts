import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { PassThrough } from "node:stream";
import { ZylonDB, ZylonError } from "../../zylondb/src/index.ts";
import {
  OperationQueue,
  ZylonMcpService,
  startHttpMcpServer,
  startStdioProxy,
  type JsonRpcResponse,
} from "../src/server.ts";

function parseToolJson<T>(res: JsonRpcResponse): T {
  assert.ok(res.result, `Expected result, got error: ${JSON.stringify(res.error)}`);
  const text = (res.result as { content: Array<{ text: string }> }).content[0].text;
  return JSON.parse(text) as T;
}

test("OperationQueue serializes concurrent async operations in FIFO order", async () => {
  const queue = new OperationQueue();
  const order: string[] = [];

  const p1 = queue.enqueue("write", async () => {
    order.push("start-1");
    await new Promise((r) => setTimeout(r, 25));
    order.push("end-1");
    return 1;
  });

  const p2 = queue.enqueue("read", async () => {
    order.push("start-2");
    order.push("end-2");
    return 2;
  });

  const p3 = queue.enqueue("write", async () => {
    order.push("start-3");
    throw new Error("boom");
  });

  const p4 = queue.enqueue("read", async () => {
    order.push("start-4");
    return 4;
  });

  assert.equal(await p1, 1);
  assert.equal(await p2, 2);
  await assert.rejects(() => p3, /boom/);
  assert.equal(await p4, 4);

  assert.deepEqual(order, ["start-1", "end-1", "start-2", "end-2", "start-3", "start-4"]);
});

test("ZylonMcpService opens DB once, rejects dbPath args, and enforces _version concurrency rules", async () => {
  const dir = mkdtempSync(join(tmpdir(), "zylondb-mcp-svc-"));

  try {
    const service = await ZylonMcpService.open({ dbPath: dir });

    // Database is held open by the long-lived service, so another open fails with LOCKED.
    await assert.rejects(
      () => ZylonDB.open(dir),
      (err: unknown) => err instanceof ZylonError && err.code === "LOCKED"
    );

    const listRes = await service.handleRequest({
      jsonrpc: "2.0",
      id: 1,
      method: "tools/list",
    });
    const tools = (listRes?.result as { tools: Array<{ name: string; inputSchema: { properties: Record<string, unknown> } }> }).tools;
    for (const tool of tools) {
      assert.equal(tool.inputSchema.properties.dbPath, undefined);
    }

    // Passing dbPath in tool arguments is rejected.
    const rejectedDbPath = await service.handleRequest({
      jsonrpc: "2.0",
      id: 2,
      method: "tools/call",
      params: {
        name: "zylon_stats",
        arguments: { dbPath: dir },
      },
    });
    assert.ok(rejectedDbPath?.error);
    assert.match(rejectedDbPath.error.message, /dbPath is configured on the service/);

    // Insert starts at _version: 1.
    const insertRes = await service.handleRequest({
      jsonrpc: "2.0",
      id: 3,
      method: "tools/call",
      params: {
        name: "zylon_insert",
        arguments: {
          collection: "items",
          document: { _id: "item-1", name: "Widget", price: 10 },
        },
      },
    });
    const inserted = parseToolJson<{ _id: string; _version: number; price: number }>(insertRes!);
    assert.equal(inserted._id, "item-1");
    assert.equal(inserted._version, 1);

    // Duplicate insert with same _id cannot overwrite.
    const dupInsert = await service.handleRequest({
      jsonrpc: "2.0",
      id: 4,
      method: "tools/call",
      params: {
        name: "zylon_insert",
        arguments: {
          collection: "items",
          document: { _id: "item-1", name: "Overwrite", price: 999 },
        },
      },
    });
    assert.ok(dupInsert?.error);

    // Agent A updates with expectedVersion: 1 -> succeeds and bumps _version to 2.
    const updateA = await service.handleRequest({
      jsonrpc: "2.0",
      id: 5,
      method: "tools/call",
      params: {
        name: "zylon_update",
        arguments: {
          collection: "items",
          id: "item-1",
          expectedVersion: 1,
          document: { name: "Widget", price: 25 },
        },
      },
    });
    const updatedA = parseToolJson<{ _version: number; price: number }>(updateA!);
    assert.equal(updatedA._version, 2);
    assert.equal(updatedA.price, 25);

    // Agent B tries to update with stale expectedVersion: 1 -> rejected with CONFLICT.
    const updateB = await service.handleRequest({
      jsonrpc: "2.0",
      id: 6,
      method: "tools/call",
      params: {
        name: "zylon_update",
        arguments: {
          collection: "items",
          id: "item-1",
          expectedVersion: 1,
          document: { name: "Widget", price: 50 },
        },
      },
    });
    assert.equal(updateB?.error?.code, -32001);
    assert.match(updateB?.error?.message ?? "", /CONFLICT/);

    // Verify Agent A's value is intact.
    const getRes = await service.handleRequest({
      jsonrpc: "2.0",
      id: 7,
      method: "tools/call",
      params: {
        name: "zylon_get",
        arguments: { collection: "items", id: "item-1" },
      },
    });
    const fetched = parseToolJson<{ _version: number; price: number }>(getRes!);
    assert.equal(fetched._version, 2);
    assert.equal(fetched.price, 25);

    // Stale guarded delete fails with CONFLICT; matching version succeeds.
    const staleDel = await service.handleRequest({
      jsonrpc: "2.0",
      id: 8,
      method: "tools/call",
      params: {
        name: "zylon_delete",
        arguments: { collection: "items", id: "item-1", expectedVersion: 1 },
      },
    });
    assert.equal(staleDel?.error?.code, -32001);

    const okDel = await service.handleRequest({
      jsonrpc: "2.0",
      id: 9,
      method: "tools/call",
      params: {
        name: "zylon_delete",
        arguments: { collection: "items", id: "item-1", expectedVersion: 2 },
      },
    });
    assert.deepEqual(parseToolJson<{ deleted: boolean }>(okDel!), { deleted: true });

    await service.close();

    // After closing the service, the DB can be opened again.
    const reopened = await ZylonDB.open(dir);
    await reopened.close();
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("Streamable HTTP server enforces auth, supports multi-agent sessions, and queues concurrent writes", async () => {
  const dir = mkdtempSync(join(tmpdir(), "zylondb-mcp-http-"));
  const service = await ZylonMcpService.open({ dbPath: dir });

  // Refuses to bind to non-loopback host without authToken.
  await assert.rejects(
    () => startHttpMcpServer({ service, host: "0.0.0.0", port: 0 }),
    /Refusing to bind to non-loopback host/
  );

  const token = "super-secret-agent-token";
  const http = await startHttpMcpServer({
    service,
    host: "127.0.0.1",
    port: 0,
    authToken: token,
  });

  try {
    // Health endpoint responds 200.
    const healthRes = await fetch(`http://127.0.0.1:${http.port}/health`);
    assert.equal(healthRes.status, 200);
    assert.deepEqual(await healthRes.json(), { ok: true });

    // Unauthenticated /mcp requests are rejected with 401.
    const unauth = await fetch(http.url, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/list" }),
    });
    assert.equal(unauth.status, 401);

    const wrongAuth = await fetch(http.url, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Authorization: "Bearer wrong-token",
      },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/list" }),
    });
    assert.equal(wrongAuth.status, 401);

    // Two agents initialize independent sessions.
    const initA = await fetch(http.url, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Authorization: `Bearer ${token}`,
      },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "initialize" }),
    });
    assert.equal(initA.status, 200);
    const sessionA = initA.headers.get("mcp-session-id");
    assert.ok(sessionA);

    const initB = await fetch(http.url, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Authorization: `Bearer ${token}`,
      },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "initialize" }),
    });
    assert.equal(initB.status, 200);
    const sessionB = initB.headers.get("mcp-session-id");
    assert.ok(sessionB);
    assert.notEqual(sessionA, sessionB);

    // Notification returns 202 Accepted.
    const notif = await fetch(http.url, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Authorization: `Bearer ${token}`,
        "Mcp-Session-Id": sessionA,
      },
      body: JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" }),
    });
    assert.equal(notif.status, 202);

    // Fire concurrent inserts from Agent A and Agent B.
    const writes = Array.from({ length: 6 }, (_, idx) =>
      fetch(http.url, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          Authorization: `Bearer ${token}`,
          "Mcp-Session-Id": idx % 2 === 0 ? sessionA : sessionB,
        },
        body: JSON.stringify({
          jsonrpc: "2.0",
          id: idx + 10,
          method: "tools/call",
          params: {
            name: "zylon_insert",
            arguments: {
              collection: "tasks",
              document: { _id: `t-${idx}`, seq: idx },
            },
          },
        }),
      })
    );
    const writeResults = await Promise.all(writes);
    for (const r of writeResults) {
      assert.equal(r.status, 200);
    }

    // Query back all 6 documents.
    const queryRes = await fetch(http.url, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Authorization: `Bearer ${token}`,
        "Mcp-Session-Id": sessionB,
      },
      body: JSON.stringify({
        jsonrpc: "2.0",
        id: 99,
        method: "tools/call",
        params: {
          name: "zylon_query",
          arguments: { collection: "tasks", sortField: "seq", sortOrder: "asc" },
        },
      }),
    });
    const queryJson = (await queryRes.json()) as JsonRpcResponse;
    const rows = parseToolJson<Array<{ _id: string; seq: number; _version: number }>>(queryJson);
    assert.equal(rows.length, 6);
    assert.deepEqual(
      rows.map((r) => r.seq),
      [0, 1, 2, 3, 4, 5]
    );

    // Delete session A.
    const delSession = await fetch(http.url, {
      method: "DELETE",
      headers: {
        Authorization: `Bearer ${token}`,
        "Mcp-Session-Id": sessionA,
      },
    });
    assert.equal(delSession.status, 204);

    // Using deleted session A returns 404.
    const afterDel = await fetch(http.url, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Authorization: `Bearer ${token}`,
        "Mcp-Session-Id": sessionA,
      },
      body: JSON.stringify({ jsonrpc: "2.0", id: 100, method: "ping" }),
    });
    assert.equal(afterDel.status, 404);
  } finally {
    await http.close();
    await service.close();
    rmSync(dir, { recursive: true, force: true });
  }
});

test("Stdio-to-service proxy forwards NDJSON requests over Streamable HTTP with auth and session tracking", async () => {
  const dir = mkdtempSync(join(tmpdir(), "zylondb-mcp-proxy-"));
  const service = await ZylonMcpService.open({ dbPath: dir });
  const token = "proxy-token";
  const http = await startHttpMcpServer({
    service,
    host: "127.0.0.1",
    port: 0,
    authToken: token,
  });

  try {
    const input = new PassThrough();
    const output = new PassThrough();
    const chunks: string[] = [];
    output.on("data", (chunk: Buffer) => chunks.push(chunk.toString("utf8")));

    const proxy = startStdioProxy({
      url: http.url,
      authToken: token,
      input,
      output,
    });

    input.write(`${JSON.stringify({ jsonrpc: "2.0", id: 1, method: "initialize" })}\n`);
    input.write(`${JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" })}\n`);
    input.write(
      `${JSON.stringify({
        jsonrpc: "2.0",
        id: 2,
        method: "tools/call",
        params: {
          name: "zylon_insert",
          arguments: { collection: "notes", document: { _id: "n1", text: "via proxy" } },
        },
      })}\n`
    );
    input.write(
      `${JSON.stringify({
        jsonrpc: "2.0",
        id: 3,
        method: "tools/call",
        params: {
          name: "zylon_get",
          arguments: { collection: "notes", id: "n1" },
        },
      })}\n`
    );
    input.end();

    await proxy.closed;

    const lines = chunks
      .join("")
      .trim()
      .split(/\r?\n/)
      .map((l) => JSON.parse(l) as JsonRpcResponse);

    // Notification produces no stdout line, so 3 responses total.
    assert.equal(lines.length, 3);
    assert.equal(lines[0].id, 1);
    assert.equal(
      (lines[0].result as { serverInfo: { name: string } }).serverInfo.name,
      "zylondb-mcp"
    );
    assert.equal(lines[1].id, 2);
    assert.equal(parseToolJson<{ _version: number }>(lines[1])._version, 1);
    assert.equal(lines[2].id, 3);
    assert.equal(parseToolJson<{ text: string; _version: number }>(lines[2]).text, "via proxy");
  } finally {
    await http.close();
    await service.close();
    rmSync(dir, { recursive: true, force: true });
  }
});
