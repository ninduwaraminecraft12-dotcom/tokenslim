# TokenSlim

[![CI](https://github.com/ninduwaraminecraft12-dotcom/tokenslim/actions/workflows/ci.yml/badge.svg)](https://github.com/ninduwaraminecraft12-dotcom/tokenslim/actions/workflows/ci.yml) [![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE) ![Zero Dependencies](https://img.shields.io/badge/dependencies-zero%20(std%20only)-brightgreen.svg)

**A high-speed, zero-dependency pure-Rust AI output, terminal log, stack-trace, and JSON token compressor proxy for Claude Code, Antigravity (AGY), Cursor, Codex, and LLM pipelines — CLI, MCP server, and zero-import WebAssembly.**

AI coding agents burn 60%–80% of their context window on noisy `cargo test` / `jest` / `pytest` passing lines, ANSI spinner floods, deep framework stack frames, `Cargo.lock` diffs, and repetitive JSON arrays. **TokenSlim** shrinks raw tool outputs by **89%–97%** while guaranteeing **100% lossless retention of compiler diagnostics, failed assertions, error records, and `file:line:col` spans**.

---

## Measured Benchmark (`tokenslim bench`)

| Workload | Mode | Raw Tokens | Slim Tokens | Saved | Reduction | Error Recall |
| :--- | :--- | ---: | ---: | ---: | ---: | :---: |
| Cargo Build + Test + Backtrace | `test` | 7,015 | 389 | 6,626 | **94.5%** | 5/5 (100%) |
| Jest/Vitest Monorepo Suite | `test` | 4,441 | 206 | 4,235 | **95.4%** | 5/5 (100%) |
| Pytest Session + Deep Traceback | `test` | 4,673 | 500 | 4,173 | **89.3%** | 4/4 (100%) |
| JSON Cloud API (140 Pod Records) | `json` | 11,664 | 369 | 11,295 | **96.8%** | 4/4 (100%) |
| Microservice Structured Log Flood | `log` | 16,111 | 413 | 15,698 | **97.4%** | 4/4 (100%) |
| Git Diff (Source Fix + Cargo.lock) | `diff` | 7,401 | 249 | 7,152 | **96.6%** | 3/3 (100%) |
| **Total / Aggregate** | `auto` | **51,305** | **2,126** | **49,179** | **95.9%** | **25/25 (100%)** |

---

## Key Capabilities

- **100% Pure Rust (`std` Only) + ~186 KB Zero-Import WASM:** Zero C/C++ FFI, zero third-party crates, zero WASI imports — runs natively or inside Node.js, Cloudflare Workers, Deno, Bun, and browsers.
- **6 Domain-Aware Compression Pipelines (`--mode auto|test|build|json|log|diff`):**
  - **ANSI & Spinner Stripper:** Removes ANSI color escapes, `\r` carriage-return progress overwrites, and download bars.
  - **Compiler & Test Output Filter:** Collapses hundreds of `Compiling ...` and `test ... ok` lines into a 1-line summary while keeping every `error[E...]`, failed test block, and `file:line:col` span verbatim.
  - **Stack-Trace Folder:** Preserves user application frames and root causes while collapsing deep runtime frames (`node:internal/...`, `std::rt::...`) and recursive frame loops.
  - **Template Log Deduplicator:** Fingerprints timestamps, UUIDs, and numbers to fold log floods (`[repeated 312x]`) while never folding `ERROR` / `FATAL` / `PANIC` lines.
  - **Error-Aware JSON Array Compactor:** Truncates large homogeneous JSON arrays to representative samples + key schemas while preserving every object containing error/failure fields as valid JSON.
  - **Lockfile-Aware Git Diff Slimmer:** Folds generated lockfiles (`Cargo.lock`, `package-lock.json`, `pnpm-lock.yaml`) while keeping real source hunks intact.
- **Strict Token Window Cap (`--max-tokens <N>`):** Enforces hard token budgets while prioritizing high-severity diagnostic lines.

---

## Quickstart

### Pipe Any Command Through TokenSlim

```bash
cargo test 2>&1 | node bin/tokenslim.mjs --stats
pytest 2>&1 | node bin/tokenslim.mjs --max-tokens 800
curl -s https://api.example.com/pods | node bin/tokenslim.mjs --mode json --stats
```

### Wrap Commands Directly (`exec` preserves exit code)

```bash
node bin/tokenslim.mjs exec --stats -- npm test
```

### Run the Built-In Benchmark Corpus

```bash
node bin/tokenslim.mjs bench
```

### Build Native Rust + WebAssembly From Source

```bash
cargo build --release
cargo build --target wasm32-unknown-unknown --profile wasm-release -p tokenslim-wasm
cp target/wasm32-unknown-unknown/wasm-release/tokenslim_wasm.wasm wasm/tokenslim.wasm
npm test
```

---

## MCP Server Setup (Claude Code, Antigravity, Cursor, Codex)

TokenSlim includes a built-in `stdio` JSON-RPC 2.0 MCP server exposing `tokenslim_compress`, `tokenslim_exec`, and `tokenslim_bench`:

```json
{
  "mcpServers": {
    "tokenslim": {
      "command": "node",
      "args": ["/absolute/path/to/tokenslim/bin/tokenslim-mcp.mjs"]
    }
  }
}
```

*(Or use native `/absolute/path/to/tokenslim/target/release/tokenslim` with `"args": ["mcp"]`.)*

---

## JavaScript / WASM SDK

```js
import { loadTokenSlim } from "./js/index.mjs";

const slim = await loadTokenSlim();
const res = slim.compress(hugeLogText, { mode: "auto", maxTokens: 600, stats: true });
console.log(res.output);
console.log(`Saved ${res.saved_tokens} tokens (${res.reduction_pct.toFixed(1)}%)`);
```

## License

MIT
