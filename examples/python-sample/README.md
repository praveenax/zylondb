# ZylonDB Python Sample Project

A standalone Python CLI sample project using ZylonDB via `packages/zylondb-py` and `zylon_ffi`.

## Prerequisites

- **Python 3.9+**
- Built `zylon-ffi` shared library (`cargo build --release -p zylon-ffi`)

## Configuration

Copy `.env.example` to `.env` and set `ZYLONDB_DIR`:

```env
ZYLONDB_DIR=./data
```

## Usage

Run the automated demo against `ZYLONDB_DIR`:

```powershell
python examples\python-sample\app.py demo
```

Or manage documents in the configured database (pass `--db <dir>` to override `.env`):

```powershell
python examples\python-sample\app.py add tasks '{"title":"Test Python SDK","priority":1,"done":false}'
python examples\python-sample\app.py list tasks done=false
python examples\python-sample\app.py stats
```
