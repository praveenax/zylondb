import { createInterface } from "node:readline";
import { stdin, stdout, stderr } from "node:process";
import { fileURLToPath } from "node:url";
import { startHttpMcpServer, isLoopbackHost } from "./http.ts";
import { startStdioProxy } from "./proxy.ts";
import { OperationQueue } from "./queue.ts";
import {
  McpServiceError,
  TOOLS,
  ZylonMcpService,
  type JsonRpcRequest,
  type JsonRpcResponse,
} from "./service.ts";

export {
  OperationQueue,
  ZylonMcpService,
  McpServiceError,
  TOOLS,
  startHttpMcpServer,
  startStdioProxy,
  isLoopbackHost,
};
export type { JsonRpcRequest, JsonRpcResponse };

interface CliOptions {
  mode: "http" | "stdio" | "proxy";
  dbPath?: string;
  host: string;
  port: number;
  path: string;
  token?: string;
  readOnlyToken?: string;
  proxyUrl?: string;
  audit?: boolean;
}

function parseCliArgs(argv: string[]): CliOptions {
  let mode: "http" | "stdio" | "proxy" = "http";
  let dbPath = process.env.ZYLON_DB_PATH;
  let host = process.env.ZYLON_MCP_HOST ?? "127.0.0.1";
  let port = Number(process.env.ZYLON_MCP_PORT ?? "3100");
  let path = process.env.ZYLON_MCP_PATH ?? "/mcp";
  let token = process.env.ZYLON_MCP_TOKEN;
  let readOnlyToken = process.env.ZYLON_MCP_READ_ONLY_TOKEN;
  let proxyUrl = process.env.ZYLON_MCP_URL;
  let audit = process.env.ZYLON_MCP_AUDIT === "true";

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--stdio") {
      mode = "stdio";
    } else if (arg === "--audit") {
      audit = true;
    } else if (arg === "--proxy" && argv[i + 1]) {
      mode = "proxy";
      proxyUrl = argv[++i];
    } else if ((arg === "--db" || arg === "-d") && argv[i + 1]) {
      dbPath = argv[++i];
    } else if ((arg === "--host" || arg === "-H") && argv[i + 1]) {
      host = argv[++i];
    } else if ((arg === "--port" || arg === "-p") && argv[i + 1]) {
      port = Number(argv[++i]);
    } else if (arg === "--path" && argv[i + 1]) {
      path = argv[++i];
    } else if ((arg === "--token" || arg === "-t") && argv[i + 1]) {
      token = argv[++i];
    } else if (arg === "--read-only-token" && argv[i + 1]) {
      readOnlyToken = argv[++i];
    }
  }

  return { mode, dbPath, host, port, path, token, readOnlyToken, proxyUrl, audit };
}

async function runStdioService(service: ZylonMcpService): Promise<void> {
  const rl = createInterface({ input: stdin, crlfDelay: Infinity });
  let inFlight = Promise.resolve();

  rl.on("line", (line) => {
    const trimmed = line.trim();
    if (!trimmed) return;
    inFlight = inFlight.then(async () => {
      try {
        const req = JSON.parse(trimmed) as JsonRpcRequest;
        const res = await service.handleRequest(req);
        if (res) {
          stdout.write(`${JSON.stringify(res)}\n`);
        }
      } catch (err) {
        const errRes: JsonRpcResponse = {
          jsonrpc: "2.0",
          id: null,
          error: { code: -32700, message: `Parse error: ${(err as Error).message}` },
        };
        stdout.write(`${JSON.stringify(errRes)}\n`);
      }
    });
  });

  await new Promise<void>((resolve) => {
    rl.once("close", async () => {
      await inFlight;
      await service.close();
      resolve();
    });
  });
}

async function main(): Promise<void> {
  const opts = parseCliArgs(process.argv.slice(2));

  if (opts.mode === "proxy") {
    const url = opts.proxyUrl ?? "http://127.0.0.1:3100/mcp";
    const proxy = startStdioProxy({ url, authToken: opts.token });
    await proxy.closed;
    return;
  }

  if (!opts.dbPath) {
    stderr.write(
      "Usage: zylondb-mcp --db <dbPath> [--host 127.0.0.1] [--port 3100] [--token <secret>] [--stdio]\n" +
        "   or: zylondb-mcp --proxy <http://host:port/mcp> [--token <secret>]\n"
    );
    process.exitCode = 1;
    return;
  }

  const service = await ZylonMcpService.open({ dbPath: opts.dbPath, enableAudit: opts.audit });

  if (opts.mode === "stdio") {
    await runStdioService(service);
    return;
  }

  const httpHandle = await startHttpMcpServer({
    service,
    host: opts.host,
    port: opts.port,
    path: opts.path,
    authToken: opts.token,
    readOnlyToken: opts.readOnlyToken,
  });

  stderr.write(
    `ZylonDB MCP service listening at ${httpHandle.url} (db: ${service.dbPath})\n`
  );

  let shuttingDown = false;
  const shutdown = async () => {
    if (shuttingDown) return;
    shuttingDown = true;
    await httpHandle.close();
    await service.close();
    process.exit(0);
  };

  process.once("SIGINT", () => void shutdown());
  process.once("SIGTERM", () => void shutdown());
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  await main();
}
