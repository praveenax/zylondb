# Contributing to ZylonDB

Thank you for your interest in contributing to ZylonDB! Issues, pull requests, benchmarks, documentation improvements, and architectural feedback are welcome.

---

## 1. Prerequisites

- **Rust:** Stable toolchain (`rustup toolchain install stable`)
- **Node.js:** **v20.0.0+** for `zylondb` SDK usage; **v22.18+** for running `.ts` test suites, CLI, MCP, and Studio directly
- **Optional (for language bindings):**
  - **Python:** 3.9+
  - **Go:** 1.24+

---

## 2. Platform-Specific Setup & Testing

### Windows (PowerShell)

```powershell
# 1. Run all Rust workspace tests
cargo test --workspace

# 2. Build release native addons (Node-API & C-FFI)
cargo build --release -p zylon-node -p zylon-ffi

# 3. Stage native binaries for Node.js & Python
New-Item -ItemType Directory -Force packages\zylondb\native | Out-Null
Copy-Item target\release\zylon_node.dll packages\zylondb\native\zylon_node.win32-x64.node -Force
Copy-Item target\release\zylon_ffi.dll packages\zylondb-py\zylondb\native\zylon_ffi.dll -Force

# 4. Build TypeScript SDK & run Node.js test suites
Push-Location packages\zylondb; npm.cmd run build; Pop-Location
node --test packages\zylondb\test\zylondb.test.ts packages\zylondb-cli\test\cli.test.ts packages\zylondb-mcp\test\mcp.test.ts packages\zylondb-gui\test\gui.test.ts

# 5. Run Python & Go tests
python -m unittest discover -s packages/zylondb-py/tests
Push-Location packages\zylondb-go; go test ./...; Pop-Location
```

### Linux (`x64`)

```bash
# 1. Run Rust tests & build native libraries
cargo test --workspace
cargo build --release -p zylon-node -p zylon-ffi

# 2. Stage native binaries
mkdir -p packages/zylondb/native packages/zylondb-py/zylondb/native
cp target/release/libzylon_node.so packages/zylondb/native/zylon_node.linux-x64.node
cp target/release/libzylon_ffi.so packages/zylondb-py/zylondb/native/libzylon_ffi.so

# 3. Build TypeScript SDK & run Node.js tests
(cd packages/zylondb && npm run build)
node --test packages/zylondb/test/zylondb.test.ts packages/zylondb-cli/test/cli.test.ts packages/zylondb-mcp/test/mcp.test.ts packages/zylondb-gui/test/gui.test.ts

# 4. Run Python & Go tests
python3 -m unittest discover -s packages/zylondb-py/tests
(cd packages/zylondb-go && go test ./...)
```

### macOS (`arm64` / `x64`)

```bash
# 1. Run Rust tests & build native libraries
cargo test --workspace
cargo build --release -p zylon-node -p zylon-ffi

# 2. Stage native binaries
ARCH=$(node -p "process.arch")
mkdir -p packages/zylondb/native packages/zylondb-py/zylondb/native
cp target/release/libzylon_node.dylib "packages/zylondb/native/zylon_node.darwin-${ARCH}.node"
cp target/release/libzylon_ffi.dylib packages/zylondb-py/zylondb/native/libzylon_ffi.dylib

# 3. Build TypeScript SDK & run Node.js tests
(cd packages/zylondb && npm run build)
node --test packages/zylondb/test/zylondb.test.ts packages/zylondb-cli/test/cli.test.ts packages/zylondb-mcp/test/mcp.test.ts packages/zylondb-gui/test/gui.test.ts

# 4. Run Python & Go tests
python3 -m unittest discover -s packages/zylondb-py/tests
(cd packages/zylondb-go && go test ./...)
```

---

## 3. Running Examples & Benchmarks

```bash
# Node.js issue tracker & AI agent memory examples
node examples/node-app/index.mjs
node examples/ai-agent-memory/agent-memory.mjs

# Microbenchmark & SQLite comparison (see benchmarks/README.md)
node benchmarks/benchmark.ts
node --no-warnings benchmarks/compare.ts
```

---

## 4. Pull Request Guidelines

1. Keep changes focused and well-tested; add unit/integration tests for new engine, SDK, or MCP behavior.
2. Run `cargo test --workspace` and the relevant language test suites before opening a PR.
3. Update `docs/API.md`, `docs/FEATURES.md`, or `CHANGELOG.md` if you add or modify public APIs.
4. Preserve existing on-disk `ZYLONDB\0` v1 compatibility guarantees (see [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md)).

## License

By contributing, you agree that your contributions will be licensed under the [MIT License](LICENSE).
