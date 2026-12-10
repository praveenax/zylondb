# ZylonDB Sample Node.js CLI

A lightweight sample CLI tool to test ZylonDB databases from Node.js (22+).

## Configuration

Copy `.env.example` to `.env` and set `ZYLONDB_DIR` to your database directory:

```env
ZYLONDB_DIR=./data
```

## Usage

Run the automated demo against `ZYLONDB_DIR`:

```powershell
node examples\cli-sample\index.ts demo
```

Or manage documents in the configured database (use `--db <dir>` to override `.env`):

```powershell
node examples\cli-sample\index.ts add tasks '{"title":"Test DB","priority":1,"done":false}'
node examples\cli-sample\index.ts list tasks done=false
node examples\cli-sample\index.ts stats
```
