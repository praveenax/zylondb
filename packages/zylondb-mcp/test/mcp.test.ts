import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { handleMcpRequest } from "../src/server.ts";

test("MCP server handles initialize, tools/list, and database tool calls", async () => {
  const dir = mkdtempSync(join(tmpdir(), "zylondb-mcp-"));

  try {
    const init = await handleMcpRequest({
      jsonrpc: "2.0",
      id: 1,
      method: "initialize",
    });
    assert.equal((init?.result as { serverInfo: { name: string } }).serverInfo.name, "zylondb-mcp");

    const list = await handleMcpRequest({
      jsonrpc: "2.0",
      id: 2,
      method: "tools/list",
    });
    const tools = (list?.result as { tools: Array<{ name: string }> }).tools;
    assert.ok(tools.some((t) => t.name === "zylon_query"));
    assert.ok(tools.some((t) => t.name === "zylon_stats"));

    await handleMcpRequest({
      jsonrpc: "2.0",
      id: 3,
      method: "tools/call",
      params: {
        name: "zylon_insert",
        arguments: {
          dbPath: dir,
          collection: "items",
          document: { _id: "i1", name: "Widget", price: 42 },
        },
      },
    });

    const queryRes = await handleMcpRequest({
      jsonrpc: "2.0",
      id: 4,
      method: "tools/call",
      params: {
        name: "zylon_query",
        arguments: {
          dbPath: dir,
          collection: "items",
          where: { name: "Widget" },
        },
      },
    });
    const text = (queryRes?.result as { content: Array<{ text: string }> }).content[0].text;
    const rows = JSON.parse(text);
    assert.equal(rows.length, 1);
    assert.equal(rows[0].price, 42);

    const statsRes = await handleMcpRequest({
      jsonrpc: "2.0",
      id: 5,
      method: "tools/call",
      params: { name: "zylon_stats", arguments: { dbPath: dir } },
    });
    const statsText = (statsRes?.result as { content: Array<{ text: string }> }).content[0].text;
    const statsData = JSON.parse(statsText);
    assert.equal(statsData.stats.liveKeys, 1);
    assert.deepEqual(statsData.collections, ["items"]);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
