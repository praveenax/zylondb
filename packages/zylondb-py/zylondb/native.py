import ctypes
import json
import os
import sys
from pathlib import Path
from typing import Any, Dict, Optional

from .errors import ZylonError


def get_library_filename() -> str:
    if sys.platform == "win32":
        return "zylon_ffi.dll"
    if sys.platform == "darwin":
        return "libzylon_ffi.dylib"
    return "libzylon_ffi.so"


def _load_library() -> ctypes.CDLL:
    lib_name = get_library_filename()
    here = Path(__file__).resolve().parent
    candidates = []

    env_path = os.environ.get("ZYLON_FFI_PATH")
    if env_path:
        candidates.append(Path(env_path).expanduser().resolve())

    candidates.extend([
        here / "native" / lib_name,
        here.parent.parent.parent / "target" / "release" / lib_name,
        here.parent.parent.parent / "target" / "debug" / lib_name,
    ])

    for candidate in candidates:
        if candidate.is_file():
            lib = ctypes.CDLL(str(candidate))
            _configure_signatures(lib)
            return lib

    raise ZylonError(
        "NATIVE_ERROR",
        f"Could not locate {lib_name}. Checked: {', '.join(str(c) for c in candidates)}",
    )


def _configure_signatures(lib: ctypes.CDLL) -> None:
    lib.zylon_open.argtypes = [ctypes.c_char_p, ctypes.c_char_p]
    lib.zylon_open.restype = ctypes.c_void_p

    lib.zylon_dispatch.argtypes = [ctypes.c_uint64, ctypes.c_char_p, ctypes.c_char_p]
    lib.zylon_dispatch.restype = ctypes.c_void_p

    lib.zylon_close.argtypes = [ctypes.c_uint64]
    lib.zylon_close.restype = ctypes.c_void_p

    lib.zylon_free_string.argtypes = [ctypes.c_void_p]
    lib.zylon_free_string.restype = None


_LIB: Optional[ctypes.CDLL] = None


def _get_lib() -> ctypes.CDLL:
    global _LIB
    if _LIB is None:
        _LIB = _load_library()
    return _LIB


def _consume_c_json(lib: ctypes.CDLL, ptr: int) -> Dict[str, Any]:
    if not ptr:
        raise ZylonError("NATIVE_ERROR", "Native call returned null pointer")
    try:
        raw = ctypes.cast(ptr, ctypes.c_char_p).value
        if raw is None:
            raise ZylonError("NATIVE_ERROR", "Native call returned empty pointer")
        return json.loads(raw.decode("utf-8"))
    finally:
        lib.zylon_free_string(ptr)


def native_open(path: str, config: Optional[Dict[str, Any]] = None) -> int:
    lib = _get_lib()
    cfg_bytes = json.dumps(config).encode("utf-8") if config else None
    ptr = lib.zylon_open(path.encode("utf-8"), cfg_bytes)
    res = _consume_c_json(lib, ptr)
    if not res.get("ok"):
        raise ZylonError(res.get("code", "NATIVE_ERROR"), res.get("message", "Open failed"))
    return int(res["handle"])


def native_close(handle: int) -> None:
    lib = _get_lib()
    ptr = lib.zylon_close(handle)
    res = _consume_c_json(lib, ptr)
    if not res.get("ok"):
        raise ZylonError(res.get("code", "NATIVE_ERROR"), res.get("message", "Close failed"))


def native_dispatch(handle: int, op: str, payload: Dict[str, Any]) -> Any:
    lib = _get_lib()
    ptr = lib.zylon_dispatch(
        handle,
        op.encode("utf-8"),
        json.dumps(payload).encode("utf-8"),
    )
    res = _consume_c_json(lib, ptr)
    if not res.get("ok"):
        raise ZylonError(res.get("code", "NATIVE_ERROR"), res.get("message", "Dispatch failed"))
    return res.get("data")
