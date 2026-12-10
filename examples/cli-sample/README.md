# ZylonDB Sample Node.js CLI

A lightweight sample CLI tool to test ZylonDB databases from Node.js (22+).

## Configuration

Copy `.env.example` to `.env` and set `ZYLONDB_DIR`:

```env
ZYLONDB_DIR=./data
```

## Usage

Run the automated demo (showcasing multiple collections, unique/B-Tree indexes, TTL records, range/OR/contains/IN queries, projections, pagination, and stats):

```powershell
node examples\cli-sample\index.ts demo
```

Or manage documents in the configured database (use `--db <dir>` to override `.env`):

```powershell
node examples\cli-sample\index.ts collections
node examples\cli-sample\index.ts add tasks '{"title":"Test DB","priority":1,"done":false}'
node examples\cli-sample\index.ts list tasks done=false
node examples\cli-sample\index.ts stats
node examples\cli-sample\index.ts compact
```
