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

test("Agent tools (zylon_patch, zylon_commit_tx, zylon_create_index), resources, and read-only token", async () => {
  const dir = mkdtempSync(join(tmpdir(), "zylondb-mcp-agent-"));
  const service = await ZylonMcpService.open({ dbPath: dir });
  const rwToken = "rw-secret";
  const roToken = "ro-secret";
  const http = await startHttpMcpServer({
    service,
    host: "127.0.0.1",
    port: 0,
    authToken: rwToken,
    readOnlyToken: roToken,
  });

  try {
    // Write tool via read-write token: createIndex + insert + patch + commitTx.
    const callRw = async (id: number, method: string, params?: Record<string, unknown>) => {
      const res = await fetch(http.url, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          Authorization: `Bearer ${rwToken}`,
        },
        body: JSON.stringify({ jsonrpc: "2.0", id, method, params }),
      });
      return (await res.json()) as JsonRpcResponse;
    };

    const idxRes = await callRw(1, "tools/call", {
      name: "zylon_create_index",
      arguments: { collection: "memory", name: "idx_topic", fields: ["topic"], kind: "hash" },
    });
    assert.equal(parseToolJson<{ created: boolean }>(idxRes).created, true);

    await callRw(2, "tools/call", {
      name: "zylon_insert",
      arguments: { collection: "memory", document: { _id: "m1", topic: "lore", hits: 1 } },
    });

    const patchRes = await callRw(3, "tools/call", {
      name: "zylon_patch",
      arguments: {
        collection: "memory",
        id: "m1",
        expectedVersion: 1,
        patch: { $inc: { hits: 2 }, $set: { verified: true } },
      },
    });
    const patched = parseToolJson<{ hits: number; verified: boolean; _version: number }>(patchRes);
    assert.equal(patched.hits, 3);
    assert.equal(patched.verified, true);
    assert.equal(patched._version, 2);

    const txRes = await callRw(4, "tools/call", {
      name: "zylon_commit_tx",
      arguments: {
        ops: [
          {
            op: "patch",
            collection: "memory",
            id: "m1",
            expectedVersion: 2,
            patch: { $inc: { hits: 1 } },
          },
          { op: "insert", collection: "audit", doc: { target: "m1", action: "hit" } },
        ],
      },
    });
    assert.equal(parseToolJson<{ results: unknown[] }>(txRes).results.length, 2);

    // Read-only token can list resources, read resources, and call read tools,
    // but cannot invoke write tools or see write tools in tools/list.
    const callRo = async (id: number, method: string, params?: Record<string, unknown>) => {
      const res = await fetch(http.url, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          Authorization: `Bearer ${roToken}`,
        },
        body: JSON.stringify({ jsonrpc: "2.0", id, method, params }),
      });
      return (await res.json()) as JsonRpcResponse;
    };

    const roTools = await callRo(10, "tools/list");
    const toolNames = ((roTools.result as { tools: Array<{ name: string }> }).tools).map(
      (t) => t.name
    );
    assert.deepEqual(toolNames.sort(), [
      "zylon_explain",
      "zylon_get",
      "zylon_query",
      "zylon_recall",
      "zylon_stats",
      "zylon_traverse",
    ]);

    const roWrite = await callRo(11, "tools/call", {
      name: "zylon_insert",
      arguments: { collection: "memory", document: { topic: "hack" } },
    });
    assert.equal(roWrite.error?.code, -32003);

    const resList = await callRo(12, "resources/list");
    const uris = ((resList.result as { resources: Array<{ uri: string }> }).resources).map(
      (r) => r.uri
    );
    assert.ok(uris.includes("zylon://stats"));
    assert.ok(uris.includes("zylon://collections/memory"));

    const resRead = await callRo(13, "resources/read", { uri: "zylon://collections/memory" });
    const contents = (resRead.result as { contents: Array<{ text: string }> }).contents;
    assert.equal(JSON.parse(contents[0].text).count, 1);

    // Hybrid vector + full-text recall via zylon_recall.
    await callRw(14, "tools/call", {
      name: "zylon_create_index",
      arguments: {
        collection: "notes",
        name: "idx_vec",
        fields: ["emb"],
        kind: "vector",
        dimensions: 2,
        metric: "cosine",
      },
    });
    await callRw(15, "tools/call", {
      name: "zylon_create_index",
      arguments: { collection: "notes", name: "idx_txt", fields: ["body"], kind: "fulltext" },
    });
    await callRw(16, "tools/call", {
      name: "zylon_insert",
      arguments: {
        collection: "notes",
        document: { _id: "n1", tag: "keep", body: "obsidian dragon lore", emb: [1, 0] },
      },
    });
    await callRw(17, "tools/call", {
      name: "zylon_insert",
      arguments: {
        collection: "notes",
        document: { _id: "n2", tag: "skip", body: "obsidian dragon lore", emb: [1, 0] },
      },
    });

    const recallRes = await callRo(18, "tools/call", {
      name: "zylon_recall",
      arguments: {
        collection: "notes",
        where: { tag: "keep" },
        similarTo: { field: "emb", vector: [1, 0], metric: "cosine" },
        textSearch: { field: "body", query: "dragon" },
        limit: 5,
      },
    });
    const recalled = parseToolJson<Array<{ _id: string; _score: number }>>(recallRes);
    assert.equal(recalled.length, 1);
    assert.equal(recalled[0]._id, "n1");
    assert.ok(recalled[0]._score > 1);
  } finally {
    await http.close();
    await service.close();
    rmSync(dir, { recursive: true, force: true });
  }
});

test("Agent memory (remember, link, traverse, GraphRAG, explain), namespace isolation, and audit", async () => {
  const dir = mkdtempSync(join(tmpdir(), "zylondb-mcp-phase-cd-"));
  const service = await ZylonMcpService.open({ dbPath: dir, enableAudit: true });
  const token = "agent-token";
  const http = await startHttpMcpServer({
    service,
    host: "127.0.0.1",
    port: 0,
    authToken: token,
  });

  const callAgent = async (
    ns: string | undefined,
    id: number,
    method: string,
    params?: Record<string, unknown>
  ) => {
    const res = await fetch(http.url, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Authorization: `Bearer ${token}`,
        ...(ns ? { "x-zylon-namespace": ns } : {}),
      },
      body: JSON.stringify({ jsonrpc: "2.0", id, method, params }),
    });
    return (await res.json()) as JsonRpcResponse;
  };

  try {
    // Agent A stores two linked memories and supersedes an old fact.
    await callAgent("agentA", 1, "tools/call", {
      name: "zylon_remember",
      arguments: { id: "mem1", content: "Dragon sleeps in northern cave", embedding: [1, 0] },
    });
    await callAgent("agentA", 2, "tools/call", {
      name: "zylon_remember",
      arguments: {
        id: "mem2",
        content: "Dragon moved to obsidian citadel",
        embedding: [0.9, 0.1],
        supersedesId: "mem1",
      },
    });
    await callAgent("agentA", 3, "tools/call", {
      name: "zylon_remember",
      arguments: { id: "mem3", content: "Obsidian citadel weak point is east gate", embedding: [0, 1] },
    });
    await callAgent("agentA", 4, "tools/call", {
      name: "zylon_link",
      arguments: { from: "mem2", to: "mem3", type: "elaborates", weight: 0.95 },
    });

    // Superseded memory has supersededBy set.
    const oldMem = parseToolJson<{ supersededBy?: string }>(
      await callAgent("agentA", 5, "tools/call", {
        name: "zylon_get",
        arguments: { collection: "_memories", id: "mem1" },
      })
    );
    assert.equal(oldMem.supersededBy, "mem2");

    // GraphRAG recall finds mem2 and expands to mem3.
    const graphRecall = parseToolJson<{
      seeds: Array<{ _id: string }>;
      expanded: Array<{ _id: string }>;
      edges: Array<{ _id: string }>;
    }>(
      await callAgent("agentA", 6, "tools/call", {
        name: "zylon_recall",
        arguments: {
          collection: "_memories",
          similarTo: { field: "embedding", vector: [0.9, 0.1], metric: "cosine" },
          limit: 1,
          expandGraph: { maxDepth: 1, direction: "out" },
        },
      })
    );
    assert.equal(graphRecall.seeds[0]._id, "mem2");
    assert.equal(graphRecall.expanded[0]._id, "mem3");
    assert.equal(graphRecall.edges.length, 1);

    // Traverse directly.
    const trav = parseToolJson<{ nodeIds: string[] }>(
      await callAgent("agentA", 7, "tools/call", {
        name: "zylon_traverse",
        arguments: { startId: "mem2", direction: "out", maxDepth: 2 },
      })
    );
    assert.deepEqual(trav.nodeIds, ["mem3"]);

    // Explain query plan.
    const explained = parseToolJson<{ plan: string }>(
      await callAgent("agentA", 8, "tools/call", {
        name: "zylon_explain",
        arguments: { collection: "_memories", where: { _id: "mem2" } },
      })
    );
    assert.equal(explained.plan, "collection_scan");

    // Agent B is isolated in its own namespace and cannot see Agent A's memories.
    const agentBStats = parseToolJson<{ collections: string[] }>(
      await callAgent("agentB", 9, "tools/call", { name: "zylon_stats" })
    );
    assert.equal(agentBStats.collections.length, 0);

    // Audit log recorded Agent A's write operations.
    const auditRows = parseToolJson<Array<{ tool: string; namespace: string }>>(
      await callAgent("agentA", 10, "tools/call", {
        name: "zylon_query",
        arguments: { collection: "_audit" },
      })
    );
    assert.ok(auditRows.length >= 4);
    assert.ok(auditRows.every((r) => r.namespace === "agentA"));
  } finally {
    await http.close();
    await service.close();
    rmSync(dir, { recursive: true, force: true });
  }
});
