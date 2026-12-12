import { createHash, randomUUID, timingSafeEqual } from "node:crypto";
import {
  createServer,
  type IncomingMessage,
  type Server,
  type ServerResponse,
} from "node:http";
import type { AddressInfo } from "node:net";
import type { JsonRpcRequest, JsonRpcResponse, ZylonMcpService } from "./service.ts";

export interface HttpMcpServerOptions {
  service: ZylonMcpService;
  host?: string;
  port?: number;
  path?: string;
  authToken?: string;
  readOnlyToken?: string;
  maxBodyBytes?: number;
}

export interface HttpMcpServerHandle {
  server: Server;
  url: string;
  host: string;
  port: number;
  close: () => Promise<void>;
}

const DEFAULT_MAX_BODY_BYTES = 10 * 1024 * 1024; // 10 MiB

export function isLoopbackHost(host: string): boolean {
  const normalized = host.trim().toLowerCase();
  return (
    normalized === "127.0.0.1" ||
    normalized === "localhost" ||
    normalized === "::1" ||
    normalized === "[::1]"
  );
}

function constantTimeTokenMatch(provided: string, expected: string): boolean {
  const a = createHash("sha256").update(provided).digest();
  const b = createHash("sha256").update(expected).digest();
  return timingSafeEqual(a, b);
}

function authorize(
  req: IncomingMessage,
  authToken?: string,
  readOnlyToken?: string
): { authorized: boolean; readOnly: boolean } {
  if (!authToken && !readOnlyToken) {
    return { authorized: true, readOnly: false };
  }
  const header = req.headers.authorization;
  if (typeof header !== "string") return { authorized: false, readOnly: false };
  const match = /^Bearer\s+(.+)$/i.exec(header.trim());
  if (!match) return { authorized: false, readOnly: false };
  const provided = match[1];
  if (authToken && constantTimeTokenMatch(provided, authToken)) {
    return { authorized: true, readOnly: false };
  }
  if (readOnlyToken && constantTimeTokenMatch(provided, readOnlyToken)) {
    return { authorized: true, readOnly: true };
  }
  return { authorized: false, readOnly: false };
}

async function readBody(req: IncomingMessage, maxBytes: number): Promise<string> {
  return new Promise((resolve, reject) => {
    let size = 0;
    const chunks: Buffer[] = [];
    req.on("data", (chunk: Buffer) => {
      size += chunk.length;
      if (size > maxBytes) {
        req.destroy();
        reject(new BodyTooLargeError());
        return;
      }
      chunks.push(chunk);
    });
    req.on("end", () => resolve(Buffer.concat(chunks).toString("utf8")));
    req.on("error", reject);
  });
}

class BodyTooLargeError extends Error {
  constructor() {
    super("Request body too large");
    this.name = "BodyTooLargeError";
  }
}

function sendJson(
  res: ServerResponse,
  status: number,
  body: unknown,
  extraHeaders?: Record<string, string>
): void {
  const payload = JSON.stringify(body);
  res.writeHead(status, {
    "Content-Type": "application/json",
    "Content-Length": Buffer.byteLength(payload),
    ...extraHeaders,
  });
  res.end(payload);
}

export async function startHttpMcpServer(
  options: HttpMcpServerOptions
): Promise<HttpMcpServerHandle> {
  const host = options.host ?? "127.0.0.1";
  const port = options.port ?? 3100;
  const mcpPath = options.path ?? "/mcp";
  const authToken = options.authToken?.trim() || undefined;
  const readOnlyToken = options.readOnlyToken?.trim() || undefined;
  const maxBodyBytes = options.maxBodyBytes ?? DEFAULT_MAX_BODY_BYTES;

  if (!isLoopbackHost(host) && !authToken && !readOnlyToken) {
    throw new Error(
      `Refusing to bind to non-loopback host '${host}' without an authToken (--token or ZYLON_MCP_TOKEN)`
    );
  }

  const sessions = new Set<string>();
  const sseClients = new Set<ServerResponse>();
  const unsubscribeMutations = options.service.onMutation((uris) => {
    if (sseClients.size === 0) return;
    for (const uri of uris) {
      const event =
        "event: message\n" +
        `data: ${JSON.stringify({
          jsonrpc: "2.0",
          method: "notifications/resources/updated",
          params: { uri },
        })}\n\n`;
      for (const client of sseClients) {
        if (!client.writableEnded) {
          client.write(event);
        }
      }
    }
  });

  const server = createServer(async (req, res) => {
    const reqUrl = new URL(req.url ?? "/", `http://${req.headers.host ?? "localhost"}`);

    if (reqUrl.pathname === "/health" && req.method === "GET") {
      sendJson(res, 200, { ok: true });
      return;
    }

    if (reqUrl.pathname !== mcpPath) {
      sendJson(res, 404, { error: "Not found" });
      return;
    }

    const auth = authorize(req, authToken, readOnlyToken);
    if (!auth.authorized) {
      sendJson(
        res,
        401,
        { error: "Unauthorized" },
        { "WWW-Authenticate": "Bearer" }
      );
      return;
    }

    const sessionHeader = req.headers["mcp-session-id"];
    const sessionId =
      typeof sessionHeader === "string" && sessionHeader.trim()
        ? sessionHeader.trim()
        : undefined;

    if (req.method === "GET") {
      if (sessionId && !sessions.has(sessionId)) {
        sendJson(res, 404, { error: "Session not found" });
        return;
      }
      res.writeHead(200, {
        "Content-Type": "text/event-stream",
        "Cache-Control": "no-cache",
        Connection: "keep-alive",
      });
      res.write(": connected\n\n");
      sseClients.add(res);
      const keepalive = setInterval(() => {
        if (!res.writableEnded) {
          res.write(": keepalive\n\n");
        }
      }, 25_000);
      keepalive.unref();
      req.on("close", () => {
        clearInterval(keepalive);
        sseClients.delete(res);
      });
      return;
    }

    if (req.method === "DELETE") {
      if (!sessionId || !sessions.has(sessionId)) {
        sendJson(res, 404, { error: "Session not found" });
        return;
      }
      sessions.delete(sessionId);
      res.writeHead(204);
      res.end();
      return;
    }

    if (req.method !== "POST") {
      sendJson(res, 405, { error: "Method not allowed" }, { Allow: "GET, POST, DELETE" });
      return;
    }

    let rawBody: string;
    try {
      rawBody = await readBody(req, maxBodyBytes);
    } catch (err) {
      if (err instanceof BodyTooLargeError) {
        sendJson(res, 413, { error: "Payload too large" });
        return;
      }
      sendJson(res, 400, { error: "Failed to read request body" });
      return;
    }

    let parsed: unknown;
    try {
      parsed = JSON.parse(rawBody);
    } catch (err) {
      sendJson(res, 400, {
        jsonrpc: "2.0",
        id: null,
        error: { code: -32700, message: `Parse error: ${(err as Error).message}` },
      });
      return;
    }

    const isBatch = Array.isArray(parsed);
    const messages: JsonRpcRequest[] = isBatch
      ? (parsed as JsonRpcRequest[])
      : [parsed as JsonRpcRequest];

    if (messages.length === 0) {
      sendJson(res, 400, {
        jsonrpc: "2.0",
        id: null,
        error: { code: -32600, message: "Invalid Request: empty batch" },
      });
      return;
    }

    const isInitialize = messages.some((m) => m && m.method === "initialize");
    let responseSessionId: string | undefined;

    if (isInitialize) {
      responseSessionId = randomUUID();
      sessions.add(responseSessionId);
    } else if (sessionId && !sessions.has(sessionId)) {
      sendJson(res, 404, { error: "Session not found" });
      return;
    }

    const nsHeader = req.headers["x-zylon-namespace"];
    const namespace =
      typeof nsHeader === "string" && /^[a-zA-Z0-9_-]{1,64}$/.test(nsHeader.trim())
        ? nsHeader.trim()
        : undefined;

    const responses: JsonRpcResponse[] = [];
    for (const msg of messages) {
      const response = await options.service.handleRequest(msg, {
        readOnly: auth.readOnly,
        namespace,
      });
      if (response) {
        responses.push(response);
      }
    }

    const headers: Record<string, string> = {};
    if (responseSessionId) {
      headers["Mcp-Session-Id"] = responseSessionId;
    }

    if (responses.length === 0) {
      res.writeHead(202, headers);
      res.end();
      return;
    }

    sendJson(res, 200, isBatch ? responses : responses[0], headers);
  });

  await new Promise<void>((resolve, reject) => {
    server.once("error", reject);
    server.listen(port, host, () => {
      server.removeListener("error", reject);
      resolve();
    });
  });

  const addr = server.address() as AddressInfo;
  const boundHost = addr.address.includes(":") ? `[${addr.address}]` : addr.address;
  const url = `http://${boundHost}:${addr.port}${mcpPath}`;

  return {
    server,
    url,
    host: addr.address,
    port: addr.port,
    close: async () => {
      unsubscribeMutations();
      for (const client of sseClients) {
        client.end();
      }
      sseClients.clear();
      await new Promise<void>((resolve, reject) => {
        server.close((err) => (err ? reject(err) : resolve()));
      });
    },
  };
}
