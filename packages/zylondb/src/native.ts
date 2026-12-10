import { existsSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { ZylonError, type ZylonErrorCode } from "./errors.ts";

interface NativeAddon {
  openDatabase(path: string, configJson?: string): number;
  closeDatabase(handle: number): void;
  dispatch(handle: number, op: string, payloadJson: string): string;
}

type DispatchResponse<T> =
  | { ok: true; data: T }
  | { ok: false; code: ZylonErrorCode; message: string };

const require = createRequire(import.meta.url);
const here = dirname(fileURLToPath(import.meta.url));

function loadNativeAddon(): NativeAddon {
  const candidates = [
    ...(process.env.ZYLON_NATIVE_PATH ? [resolve(process.env.ZYLON_NATIVE_PATH)] : []),
    resolve(here, "../native/zylon_node.node"),
    resolve(here, "../../../target/release/zylon_node.dll"),
    resolve(here, "../../../target/debug/zylon_node.dll"),
    resolve(here, "../../../target/release/libzylon_node.so"),
    resolve(here, "../../../target/debug/libzylon_node.so"),
    resolve(here, "../../../target/release/libzylon_node.dylib"),
    resolve(here, "../../../target/debug/libzylon_node.dylib"),
  ];

  for (const candidate of candidates) {
    if (existsSync(candidate)) {
      return require(candidate) as NativeAddon;
    }
  }

  throw new ZylonError(
    "NATIVE_ERROR",
    `Could not locate native zylon_node addon. Checked: ${candidates.join(", ")}`
  );
}

const addon = loadNativeAddon();

export function nativeOpen(path: string, config?: Record<string, unknown>): number {
  try {
    return config
      ? addon.openDatabase(path, JSON.stringify(config))
      : addon.openDatabase(path);
  } catch (err) {
    const e = err as { code?: ZylonErrorCode; message?: string };
    throw new ZylonError(e.code ?? "NATIVE_ERROR", e.message ?? String(err));
  }
}

export function nativeClose(handle: number): void {
  try {
    addon.closeDatabase(handle);
  } catch (err) {
    const e = err as { code?: ZylonErrorCode; message?: string };
    throw new ZylonError(e.code ?? "NATIVE_ERROR", e.message ?? String(err));
  }
}

export function nativeDispatch<T>(
  handle: number,
  op: string,
  payload: Record<string, unknown>
): T {
  const raw = addon.dispatch(handle, op, JSON.stringify(payload));
  const parsed = JSON.parse(raw) as DispatchResponse<T>;
  if (!parsed.ok) {
    throw new ZylonError(parsed.code, parsed.message);
  }
  return parsed.data;
}
