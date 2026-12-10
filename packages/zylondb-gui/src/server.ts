import { createServer, type IncomingMessage, type ServerResponse } from "node:http";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";
import { ZylonDB, ZylonError, type OpenOptions } from "../../zylondb/src/index.ts";

export interface DbSettings {
  syncPolicy: "always" | "batch" | "periodic" | "never";
  syncIntervalMs: number;
  maxSegmentBytes: number;
  autoCompactThreshold: number | null;
}

const DEFAULT_SETTINGS: DbSettings = {
  syncPolicy: "always",
  syncIntervalMs: 1000,
  maxSegmentBytes: 4 * 1024 * 1024,
  autoCompactThreshold: 4,
};

interface ManagedDb {
  path: string;
  db: ZylonDB;
  settings: DbSettings;
}

const here = dirname(fileURLToPath(import.meta.url));
const htmlPath = resolve(here, "../public/index.html");

function settingsFilePath(dbPath: string): string {
  return join(dbPath, "zylon.settings.json");
}

function loadSettings(dbPath: string): DbSettings {
  const file = settingsFilePath(dbPath);
  if (!existsSync(file)) return { ...DEFAULT_SETTINGS };
  try {
    const parsed = JSON.parse(readFileSync(file, "utf8")) as Partial<DbSettings>;
    return {
      syncPolicy: parsed.syncPolicy ?? DEFAULT_SETTINGS.syncPolicy,
      syncIntervalMs: parsed.syncIntervalMs ?? DEFAULT_SETTINGS.syncIntervalMs,
      maxSegmentBytes: parsed.maxSegmentBytes ?? DEFAULT_SETTINGS.maxSegmentBytes,
      autoCompactThreshold:
        parsed.autoCompactThreshold === undefined
          ? DEFAULT_SETTINGS.autoCompactThreshold
          : parsed.autoCompactThreshold,
    };
  } catch {
    return { ...DEFAULT_SETTINGS };
  }
}

function saveSettings(dbPath: string, settings: DbSettings): void {
  mkdirSync(dbPath, { recursive: true });
  writeFileSync(settingsFilePath(dbPath), JSON.stringify(settings, null, 2));
}

function toOpenOptions(settings: DbSettings): OpenOptions {
  return {
    syncPolicy: settings.syncPolicy,
    syncIntervalMs: settings.syncIntervalMs,
    maxSegmentBytes: settings.maxSegmentBytes,
    autoCompactThreshold: settings.autoCompactThreshold,
  };
}

async function readJsonBody(req: IncomingMessage): Promise<Record<string, unknown>> {
  const chunks: Buffer[] = [];
  for await (const chunk of req) {
    chunks.push(Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk));
  }
  const raw = Buffer.concat(chunks).toString("utf8").trim();
  if (!raw) return {};
  return JSON.parse(raw) as Record<string, unknown>;
}

function sendJson(res: ServerResponse, status: number, payload: unknown): void {
  const body = JSON.stringify(payload);
  res.writeHead(status, {
    "Content-Type": "application/json; charset=utf-8",
    "Content-Length": Buffer.byteLength(body),
  });
  res.end(body);
}

function parseScalar(raw: string): unknown {
  if (raw === "true") return true;
  if (raw === "false") return false;
  if (raw === "null") return null;
  if (raw !== "" && !Number.isNaN(Number(raw))) return Number(raw);
  return raw;
}

export interface RecentDbEntry {
  path: string;
  lastOpenedAt: string;
}

export interface GuiServerOptions {
  recentFilePath?: string;
  browseDirectory?: () => Promise<string | null>;
}

const MAX_RECENT_DBS = 10;

function defaultRecentFilePath(): string {
  return process.env.ZYLON_RECENT_FILE
    ? resolve(process.env.ZYLON_RECENT_FILE)
    : join(homedir(), ".zylondb", "recent-databases.json");
}

function loadRecentList(filePath: string): RecentDbEntry[] {
  if (!existsSync(filePath)) return [];
  try {
    const parsed = JSON.parse(readFileSync(filePath, "utf8"));
    return Array.isArray(parsed) ? (parsed as RecentDbEntry[]) : [];
  } catch {
    return [];
  }
}

function saveRecentList(filePath: string, list: RecentDbEntry[]): void {
  mkdirSync(dirname(filePath), { recursive: true });
  writeFileSync(filePath, JSON.stringify(list, null, 2));
}

function openNativeDirectoryChooser(): Promise<string | null> {
  if (process.platform !== "win32") {
    return Promise.reject(
      new Error("Native folder chooser is only supported on Windows")
    );
  }
  const script = [
    "Add-Type -AssemblyName System.Windows.Forms;",
    "$dlg = New-Object System.Windows.Forms.FolderBrowserDialog;",
    "$dlg.Description = 'Select a ZylonDB database folder';",
    "$dlg.ShowNewFolderButton = $true;",
    "if ($dlg.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { Write-Output $dlg.SelectedPath }",
  ].join(" ");

  return new Promise((resolvePromise, rejectPromise) => {
    const child = spawn(
      "powershell.exe",
      ["-NoProfile", "-STA", "-Command", script],
      { stdio: ["ignore", "pipe", "pipe"] }
    );
    let stdout = "";
    let stderr = "";
    child.stdout.on("data", (chunk) => {
      stdout += chunk.toString();
    });
    child.stderr.on("data", (chunk) => {
      stderr += chunk.toString();
    });
    child.on("error", rejectPromise);
    child.on("close", (code) => {
      if (code !== 0 && stderr.trim()) {
        rejectPromise(new Error(stderr.trim()));
        return;
      }
      const selected = stdout.trim();
      resolvePromise(selected ? selected : null);
    });
  });
}

export function createGuiServer(options: GuiServerOptions = {}) {
  const databases = new Map<string, ManagedDb>();
  const recentFilePath = options.recentFilePath ?? defaultRecentFilePath();
  const browseDirectory = options.browseDirectory ?? openNativeDirectoryChooser;

  function recordRecent(dbPath: string): void {
    const current = loadRecentList(recentFilePath).filter(
      (item) => item.path !== dbPath
    );
    current.unshift({ path: dbPath, lastOpenedAt: new Date().toISOString() });
    saveRecentList(recentFilePath, current.slice(0, MAX_RECENT_DBS));
  }

  function getDb(dbPath: string): ManagedDb {
    const entry = databases.get(dbPath);
    if (!entry) {
      throw new ZylonError("NOT_FOUND", `Database '${dbPath}' is not open`);
    }
    return entry;
  }

  const server = createServer(async (req, res) => {
    try {
      const url = new URL(req.url ?? "/", "http://127.0.0.1");
      const method = req.method ?? "GET";

      if (method === "GET" && url.pathname === "/") {
        const html = readFileSync(htmlPath, "utf8");
        res.writeHead(200, { "Content-Type": "text/html; charset=utf-8" });
        res.end(html);
        return;
      }

      if (method === "GET" && url.pathname === "/api/databases") {
        const list = Array.from(databases.values()).map((d) => ({
          path: d.path,
          settings: d.settings,
        }));
        sendJson(res, 200, { databases: list });
        return;
      }

      if (method === "GET" && url.pathname === "/api/databases/recent") {
        const recent = loadRecentList(recentFilePath).map((entry) => ({
          ...entry,
          exists: existsSync(entry.path),
        }));
        sendJson(res, 200, { recent });
        return;
      }

      if (method === "DELETE" && url.pathname === "/api/databases/recent") {
        const body = await readJsonBody(req);
        const dbPath = resolve(String(body.path ?? ""));
        const filtered = loadRecentList(recentFilePath).filter(
          (entry) => entry.path !== dbPath
        );
        saveRecentList(recentFilePath, filtered);
        sendJson(res, 200, { recent: filtered });
        return;
      }

      if (method === "POST" && url.pathname === "/api/databases/browse") {
        const selected = await browseDirectory();
        if (!selected) {
          sendJson(res, 200, { cancelled: true, path: null });
          return;
        }
        sendJson(res, 200, { cancelled: false, path: selected });
        return;
      }

      if (method === "POST" && url.pathname === "/api/databases/open") {
        const body = await readJsonBody(req);
        const dbPath = resolve(String(body.path ?? "").trim());
        if (!dbPath) {
          sendJson(res, 400, { error: "Database path is required" });
          return;
        }
        const existing = databases.get(dbPath);
        if (existing) {
          recordRecent(existing.path);
          sendJson(res, 200, { path: existing.path, settings: existing.settings });
          return;
        }
        mkdirSync(dbPath, { recursive: true });
        const settings = body.settings
          ? { ...DEFAULT_SETTINGS, ...(body.settings as Partial<DbSettings>) }
          : loadSettings(dbPath);
        saveSettings(dbPath, settings);
        const db = await ZylonDB.open(dbPath, toOpenOptions(settings));
        databases.set(dbPath, { path: dbPath, db, settings });
        recordRecent(dbPath);
        sendJson(res, 200, { path: dbPath, settings });
        return;
      }

      if (method === "POST" && url.pathname === "/api/databases/close") {
        const body = await readJsonBody(req);
        const dbPath = resolve(String(body.path ?? ""));
        const entry = databases.get(dbPath);
        if (entry) {
          await entry.db.close();
          databases.delete(dbPath);
        }
        sendJson(res, 200, { closed: true });
        return;
      }

      if (method === "GET" && url.pathname === "/api/settings") {
        const dbPath = resolve(url.searchParams.get("path") ?? "");
        const entry = getDb(dbPath);
        sendJson(res, 200, { settings: entry.settings });
        return;
      }

      if (method === "PUT" && url.pathname === "/api/settings") {
        const body = await readJsonBody(req);
        const dbPath = resolve(String(body.path ?? ""));
        const entry = getDb(dbPath);
        const nextSettings: DbSettings = {
          ...entry.settings,
          ...(body.settings as Partial<DbSettings>),
        };
        saveSettings(dbPath, nextSettings);
        await entry.db.close();
        const reopened = await ZylonDB.open(dbPath, toOpenOptions(nextSettings));
        databases.set(dbPath, { path: dbPath, db: reopened, settings: nextSettings });
        sendJson(res, 200, { settings: nextSettings });
        return;
      }

      if (method === "GET" && url.pathname === "/api/stats") {
        const dbPath = resolve(url.searchParams.get("path") ?? "");
        const entry = getDb(dbPath);
        const [stats, collections] = await Promise.all([
          entry.db.stats(),
          entry.db.collections(),
        ]);
        sendJson(res, 200, { ...stats, collections });
        return;
      }

      if (method === "POST" && url.pathname === "/api/compact") {
        const body = await readJsonBody(req);
        const dbPath = resolve(String(body.path ?? ""));
        const entry = getDb(dbPath);
        const result = await entry.db.compact();
        sendJson(res, 200, result);
        return;
      }

      if (method === "GET" && url.pathname === "/api/documents") {
        const dbPath = resolve(url.searchParams.get("path") ?? "");
        const collection = url.searchParams.get("collection") ?? "";
        const entry = getDb(dbPath);
        let q = entry.db.collection(collection).query();

        const field = url.searchParams.get("field") ?? "";
        const op = url.searchParams.get("op") ?? "eq";
        const value = url.searchParams.get("value");
        if (field && value !== null && value !== "") {
          const parsedVal = parseScalar(value);
          const cond = q.where(field);
          switch (op) {
            case "ne":
              q = cond.ne(parsedVal);
              break;
            case "gt":
              q = cond.gt(parsedVal);
              break;
            case "gte":
              q = cond.gte(parsedVal);
              break;
            case "lt":
              q = cond.lt(parsedVal);
              break;
            case "lte":
              q = cond.lte(parsedVal);
              break;
            case "contains":
              q = cond.contains(parsedVal);
              break;
            default:
              q = cond.eq(parsedVal);
              break;
          }
        }

        const sortField = url.searchParams.get("sortField") ?? "";
        const sortOrder = url.searchParams.get("sortOrder") === "desc" ? "desc" : "asc";
        if (sortField) {
          q = q.sort(sortField, sortOrder);
        }

        const limitRaw = url.searchParams.get("limit");
        if (limitRaw && Number(limitRaw) > 0) {
          q = q.limit(Number(limitRaw));
        }

        const documents = await q.get();
        sendJson(res, 200, { documents });
        return;
      }

      if (method === "POST" && url.pathname === "/api/documents") {
        const body = await readJsonBody(req);
        const dbPath = resolve(String(body.path ?? ""));
        const collection = String(body.collection ?? "");
        const doc = (body.document ?? {}) as Record<string, unknown>;
        const entry = getDb(dbPath);
        const saved = await entry.db.collection(collection).insert(doc);
        sendJson(res, 201, { document: saved });
        return;
      }

      if (method === "PUT" && url.pathname === "/api/documents") {
        const body = await readJsonBody(req);
        const dbPath = resolve(String(body.path ?? ""));
        const collection = String(body.collection ?? "");
        const doc = (body.document ?? {}) as Record<string, unknown>;
        const entry = getDb(dbPath);
        const saved = await entry.db.collection(collection).upsert(doc);
        sendJson(res, 200, { document: saved });
        return;
      }

      if (method === "DELETE" && url.pathname === "/api/documents") {
        const body = await readJsonBody(req);
        const dbPath = resolve(String(body.path ?? ""));
        const collection = String(body.collection ?? "");
        const id = String(body.id ?? "");
        const entry = getDb(dbPath);
        const deleted = await entry.db.collection(collection).delete(id);
        sendJson(res, 200, { deleted });
        return;
      }

      sendJson(res, 404, { error: "Not found" });
    } catch (err) {
      const status = err instanceof ZylonError && err.code === "NOT_FOUND" ? 404 : 400;
      sendJson(res, status, {
        error: (err as Error).message,
        code: err instanceof ZylonError ? err.code : "ERROR",
      });
    }
  });

  async function closeAll(): Promise<void> {
    for (const entry of databases.values()) {
      await entry.db.close();
    }
    databases.clear();
    await new Promise<void>((resolveClose) => server.close(() => resolveClose()));
  }

  return { server, closeAll };
}

function launchWindowsWindow(url: string): void {
  const edgeCandidates = [
    "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe",
    "C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe",
  ];
  const edgePath = edgeCandidates.find((p) => existsSync(p));
  if (edgePath) {
    spawn(edgePath, [`--app=${url}`, "--window-size=1280,840"], {
      detached: true,
      stdio: "ignore",
    }).unref();
  } else {
    spawn("cmd", ["/c", "start", "", url], {
      detached: true,
      stdio: "ignore",
    }).unref();
  }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const port = Number(process.env.ZYLON_GUI_PORT ?? 4789);
  const { server, closeAll } = createGuiServer();
  server.listen(port, "127.0.0.1", () => {
    const url = `http://127.0.0.1:${port}`;
    console.log(`ZylonDB GUI running at ${url}`);
    if (process.argv.includes("--open")) {
      launchWindowsWindow(url);
    }
  });

  process.on("SIGINT", async () => {
    await closeAll();
    process.exit(0);
  });
}
