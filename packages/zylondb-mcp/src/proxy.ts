import { createInterface } from "node:readline";
import { stdin, stdout } from "node:process";
import { fileURLToPath } from "node:url";
import type { JsonRpcRequest, JsonRpcResponse } from "./service.ts";

export interface StdioProxyOptions {
  url: string;
  authToken?: string;
  input?: NodeJS.ReadableStream;
  output?: NodeJS.WritableStream;
  fetchImpl?: typeof fetch;
}

export interface StdioProxyHandle {
  closed: Promise<void>;
  close: () => Promise<void>;
}

function writeJsonLine(output: NodeJS.WritableStream, payload: unknown): void {
  output.write(`${JSON.stringify(payload)}\n`);
}

function parseSseDataEvents(body: string): unknown[] {
  const events: unknown[] = [];
  let dataLines: string[] = [];

  for (const rawLine of body.split(/\r?\n/)) {
    if (rawLine === "") {
      if (dataLines.length > 0) {
        const joined = dataLines.join("\n").trim();
        if (joined) {
          events.push(JSON.parse(joined));
        }
        dataLines = [];
      }
      continue;
    }
    if (rawLine.startsWith("data:")) {
      dataLines.push(rawLine.slice(5).trimStart());
    }
  }

  if (dataLines.length > 0) {
    const joined = dataLines.join("\n").trim();
    if (joined) {
      events.push(JSON.parse(joined));
    }
  }

  return events;
}

export function startStdioProxy(options: StdioProxyOptions): StdioProxyHandle {
  const input = options.input ?? stdin;
  const output = options.output ?? stdout;
  const fetchFn = options.fetchImpl ?? globalThis.fetch;
  const authToken = options.authToken?.trim() || undefined;

  let sessionId: string | undefined;
  let inFlight = Promise.resolve();
  let stopped = false;

  const rl = createInterface({ input, crlfDelay: Infinity });

  async function forwardLine(trimmed: string): Promise<void> {
    let parsed: JsonRpcRequest | JsonRpcRequest[];
    try {
      parsed = JSON.parse(trimmed) as JsonRpcRequest | JsonRpcRequest[];
    } catch (err) {
      const errRes: JsonRpcResponse = {
        jsonrpc: "2.0",
        id: null,
        error: { code: -32700, message: `Parse error: ${(err as Error).message}` },
      };
      writeJsonLine(output, errRes);
      return;
    }

    const headers: Record<string, string> = {
      "Content-Type": "application/json",
      Accept: "application/json, text/event-stream",
    };
    if (authToken) {
      headers.Authorization = `Bearer ${authToken}`;
    }
    if (sessionId) {
      headers["Mcp-Session-Id"] = sessionId;
    }

    const res = await fetchFn(options.url, {
      method: "POST",
      headers,
      body: JSON.stringify(parsed),
    });

    const nextSession = res.headers.get("mcp-session-id");
    if (nextSession) {
      sessionId = nextSession;
    }

    if (res.status === 202) {
      return;
    }

    if (!res.ok) {
      const text = await res.text().catch(() => "");
      const reqId = !Array.isArray(parsed) ? parsed.id : null;
      if (reqId !== undefined) {
        writeJsonLine(output, {
          jsonrpc: "2.0",
          id: reqId,
          error: {
            code: -32000,
            message: `HTTP ${res.status} from MCP service${text ? `: ${text}` : ""}`,
          },
        } satisfies JsonRpcResponse);
      }
      return;
    }

    const contentType = res.headers.get("content-type") ?? "";
    const body = await res.text();
    if (!body.trim()) return;

    if (contentType.includes("text/event-stream")) {
      for (const evt of parseSseDataEvents(body)) {
        writeJsonLine(output, evt);
      }
      return;
    }

    writeJsonLine(output, JSON.parse(body));
  }

  rl.on("line", (line) => {
    const trimmed = line.trim();
    if (!trimmed) return;
    inFlight = inFlight.then(
      () => forwardLine(trimmed),
      () => forwardLine(trimmed)
    );
  });

  async function terminateSession(): Promise<void> {
    if (!sessionId) return;
    const headers: Record<string, string> = { "Mcp-Session-Id": sessionId };
    if (authToken) {
      headers.Authorization = `Bearer ${authToken}`;
    }
    try {
      await fetchFn(options.url, { method: "DELETE", headers });
    } catch {
      // Best-effort session cleanup on exit.
    } finally {
      sessionId = undefined;
    }
  }

  const closed = new Promise<void>((resolve) => {
    rl.once("close", async () => {
      await inFlight;
      if (!stopped) {
        stopped = true;
        await terminateSession();
      }
      resolve();
    });
  });

  return {
    closed,
    close: async () => {
      rl.close();
      await closed;
    },
  };
}

function parseProxyArgs(argv: string[]): { url: string; token?: string } {
  let url = process.env.ZYLON_MCP_URL ?? "http://127.0.0.1:3100/mcp";
  let token = process.env.ZYLON_MCP_TOKEN;

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if ((arg === "--url" || arg === "-u") && argv[i + 1]) {
      url = argv[++i];
    } else if ((arg === "--token" || arg === "-t") && argv[i + 1]) {
      token = argv[++i];
    }
  }
  return { url, token };
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const { url, token } = parseProxyArgs(process.argv.slice(2));
  const proxy = startStdioProxy({ url, authToken: token });
  await proxy.closed;
}
