import json
import os
import sys
import tempfile
import shutil
from pathlib import Path
from typing import Any, List, Optional, Tuple

SAMPLE_ROOT = Path(__file__).resolve().parent
REPO_ROOT = SAMPLE_ROOT.parent.parent
PY_SDK_PATH = REPO_ROOT / "packages" / "zylondb-py"
if str(PY_SDK_PATH) not in sys.path:
    sys.path.insert(0, str(PY_SDK_PATH))

# In an external project with `pip install zylondb`, just use:
# from zylondb import ZylonDB
from zylondb import ZylonDB  # noqa: E402


def load_env() -> None:
    for env_file in (SAMPLE_ROOT / ".env", Path.cwd() / ".env"):
        if env_file.is_file():
            for line in env_file.read_text(encoding="utf-8").splitlines():
                line = line.strip()
                if not line or line.startswith("#") or "=" not in line:
                    continue
                key, val = line.split("=", 1)
                os.environ.setdefault(key.strip(), val.strip().strip('"').strip("'"))
            break


def resolve_db_dir(override: Optional[str]) -> Optional[str]:
    raw = override or os.environ.get("ZYLONDB_DIR", "").strip()
    if not raw:
        return None
    p = Path(raw)
    return str(p if p.is_absolute() else (SAMPLE_ROOT / p).resolve())


def parse_scalar(raw: str) -> Any:
    if raw == "true":
        return True
    if raw == "false":
        return False
    if raw == "null":
        return None
    try:
        return int(raw)
    except ValueError:
        pass
    try:
        return float(raw)
    except ValueError:
        return raw


def extract_db_flag(args: List[str]) -> Tuple[Optional[str], List[str]]:
    rest: List[str] = []
    db_override: Optional[str] = None
    i = 0
    while i < len(args):
        if args[i] == "--db" and i + 1 < len(args):
            db_override = args[i + 1]
            i += 2
        else:
            rest.append(args[i])
            i += 1
    return db_override, rest


def print_help() -> None:
    print(
        "\n".join(
            [
                "ZylonDB Sample Python CLI",
                "",
                "Configuration:",
                "  Set ZYLONDB_DIR in examples/python-sample/.env (or pass --db <dir>).",
                "",
                "Usage:",
                "  python examples/python-sample/app.py demo [--db <dir>]",
                "  python examples/python-sample/app.py add <collection> <json> [--db <dir>]",
                "  python examples/python-sample/app.py list <collection> [field=value] [--db <dir>]",
                "  python examples/python-sample/app.py get <collection> <id> [--db <dir>]",
                "  python examples/python-sample/app.py remove <collection> <id> [--db <dir>]",
                "  python examples/python-sample/app.py stats [--db <dir>]",
            ]
        )
    )


def run_demo(db_override: Optional[str]) -> None:
    configured = resolve_db_dir(db_override)
    is_temp = configured is None
    db_dir = configured or tempfile.mkdtemp(prefix="zylondb-py-sample-")
    print(f"Opening ZylonDB at: {db_dir}")

    try:
        with ZylonDB.open(
            db_dir,
            sync_policy="always",
            max_segment_bytes=4 * 1024 * 1024,
            auto_compact_threshold=4,
        ) as db:
            tasks = db.collection("tasks")
            tasks.create_index("idx_priority", ["priority"], kind="btree")

            t1 = tasks.insert(
                {"title": "Initialize ZylonDB", "priority": 1, "done": True}
            )
            tasks.insert(
                {"title": "Build Python sample", "priority": 3, "done": False}
            )
            tasks.insert({"title": "Verify queries", "priority": 2, "done": False})
            print("Inserted 3 sample tasks.")

            open_tasks = (
                tasks.where("done")
                .eq(False)
                .where("priority")
                .gte(2)
                .sort("priority", "desc")
                .limit(10)
                .get()
            )
            print("High-priority open tasks:", json.dumps(open_tasks, indent=2))
            print("Fetched by _id:", json.dumps(tasks.get(t1["_id"]), indent=2))
            print("Database stats:", json.dumps(db.stats(), indent=2))
    finally:
        if is_temp:
            shutil.rmtree(db_dir, ignore_errors=True)


def main() -> int:
    load_env()
    db_override, rest = extract_db_flag(sys.argv[1:])
    command = rest[0] if len(rest) > 0 else ""
    arg1 = rest[1] if len(rest) > 1 else None
    arg2 = rest[2] if len(rest) > 2 else None

    if not command or command in ("help", "--help"):
        print_help()
        return 0

    if command == "demo":
        run_demo(db_override)
        return 0

    db_dir = resolve_db_dir(db_override)
    if not db_dir:
        raise RuntimeError(
            "Missing database directory. Set ZYLONDB_DIR in .env or pass --db <dir>."
        )

    with ZylonDB.open(db_dir) as db:
        if command == "stats":
            print(
                json.dumps(
                    {
                        "dbDir": db_dir,
                        "stats": db.stats(),
                        "collections": db.collections(),
                    },
                    indent=2,
                )
            )
        elif command == "add":
            if not arg1 or not arg2:
                raise RuntimeError("Usage: add <collection> <json> [--db <dir>]")
            saved = db.collection(arg1).insert(json.loads(arg2))
            print(json.dumps(saved, indent=2))
        elif command == "list":
            if not arg1:
                raise RuntimeError("Usage: list <collection> [field=value] [--db <dir>]")
            q = db.collection(arg1).query()
            if arg2:
                if "=" not in arg2:
                    raise RuntimeError("Filter must be field=value")
                field, val = arg2.split("=", 1)
                q = q.where(field).eq(parse_scalar(val))
            print(json.dumps(q.get(), indent=2))
        elif command == "get":
            if not arg1 or not arg2:
                raise RuntimeError("Usage: get <collection> <id> [--db <dir>]")
            print(json.dumps(db.collection(arg1).get(arg2), indent=2))
        elif command == "remove":
            if not arg1 or not arg2:
                raise RuntimeError("Usage: remove <collection> <id> [--db <dir>]")
            print(json.dumps({"deleted": db.collection(arg1).delete(arg2)}))
        else:
            raise RuntimeError(f"Unknown command '{command}'")

    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception as exc:
        print(f"Error: {exc}", file=sys.stderr)
        raise SystemExit(1)
