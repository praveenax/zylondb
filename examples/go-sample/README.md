# ZylonDB Go Sample Project

A standalone Go CLI sample project using ZylonDB via `packages/zylondb-go` and `zylon_ffi`.

## Prerequisites

- **Go 1.24+**
- Built `zylon-ffi` shared library (`cargo build -p zylon-ffi`)

## Configuration

Copy `.env.example` to `.env` and set `ZYLONDB_DIR`:

```env
ZYLONDB_DIR=./data
```

## Usage

Run from `examples/go-sample`:

```powershell
cd examples\go-sample
go run . demo
```

Or manage documents in the configured database (pass `--db <dir>` to override `.env`):

```powershell
go run . add tasks '{"title":"Test Go SDK","priority":1,"done":false}'
go run . list tasks done=false
go run . stats
```
