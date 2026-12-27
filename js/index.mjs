import { readFileSync } from 'node:fs';
import { spawnSync } from 'node:child_process';

const MODE_TO_CODE = {
  auto: 0,
  build: 1,
  compiler: 1,
  test: 2,
  tests: 2,
  json: 3,
  log: 4,
  logs: 4,
  diff: 5,
  'git-diff': 5,
};

const CODE_TO_MODE = {
  0: 'auto',
  1: 'build',
  2: 'test',
  3: 'json',
  4: 'log',
  5: 'diff',
};

const encoder = new TextEncoder();
const decoder = new TextDecoder();

let wasmState = null;

function ensureWasm() {
  if (wasmState) return wasmState;
  const wasmUrl = new URL('../wasm/tokenslim.wasm', import.meta.url);
  const wasmBytes = readFileSync(wasmUrl);
  const wasmModule = new WebAssembly.Module(wasmBytes);
  // Zero-import instantiation: empty imports object `{}`
  const instance = new WebAssembly.Instance(wasmModule, {});
  wasmState = {
    byteLength: wasmBytes.byteLength,
    module: wasmModule,
    exports: instance.exports,
  };
  return wasmState;
}

function allocUtf8(exports, str) {
  const bytes = encoder.encode(str);
  if (bytes.length === 0) {
    return { ptr: 0, len: 0 };
  }
  const ptr = exports.ts_alloc(bytes.length);
  const mem = new Uint8Array(exports.memory.buffer, ptr, bytes.length);
  mem.set(bytes);
  return { ptr, len: bytes.length };
}

function freeBuf(exports, buf) {
  if (buf.len > 0 && buf.ptr !== 0) {
    exports.ts_dealloc(buf.ptr, buf.len);
  }
}

function readResultString(exports) {
  const ptr = exports.ts_result_ptr();
  const len = exports.ts_result_len();
  if (len === 0) return '';
  const view = new Uint8Array(exports.memory.buffer, ptr, len);
  return decoder.decode(view);
}

export function parseModeCode(mode = 'auto') {
  const key = String(mode ?? 'auto').trim().toLowerCase();
  if (Object.prototype.hasOwnProperty.call(MODE_TO_CODE, key)) {
    return MODE_TO_CODE[key];
  }
  throw new Error(
    `Unknown mode '${mode}' (expected: auto, build, test, json, log, diff)`
  );
}

export function getWasmModuleInfo() {
  const { byteLength, module } = ensureWasm();
  return {
    byteLength,
    imports: WebAssembly.Module.imports(module),
    exports: WebAssembly.Module.exports(module),
  };
}

/**
 * Compresses terminal logs, compiler/test outputs, stack traces, diffs, or JSON.
 * @param {string} text
 * @param {{ mode?: string, maxTokens?: number, arraySlimThreshold?: number, arrayKeepItems?: number }} [options]
 * @returns {string}
 */
export function compress(text, options = {}) {
  const input = String(text ?? '');
  if (input.length === 0) return '';
  const { exports } = ensureWasm();
  const modeCode = parseModeCode(options.mode ?? 'auto');
  const maxTokens = options.maxTokens ? Math.max(0, Number(options.maxTokens) | 0) : 0;
  const threshold = options.arraySlimThreshold ? Math.max(1, Number(options.arraySlimThreshold) | 0) : 6;
  const keep = options.arrayKeepItems ? Math.max(1, Number(options.arrayKeepItems) | 0) : 2;

  const buf = allocUtf8(exports, input);
  try {
    exports.ts_compress(buf.ptr, buf.len, modeCode, maxTokens, threshold, keep);
    return readResultString(exports);
  } finally {
    freeBuf(exports, buf);
  }
}

/**
 * Compresses input and returns `{ text, stats }`.
 * @param {string} text
 * @param {{ mode?: string, maxTokens?: number, arraySlimThreshold?: number, arrayKeepItems?: number }} [options]
 * @returns {{ text: string, stats: object }}
 */
export function compressWithStats(text, options = {}) {
  const input = String(text ?? '');
  const { exports } = ensureWasm();
  const modeCode = parseModeCode(options.mode ?? 'auto');
  const maxTokens = options.maxTokens ? Math.max(0, Number(options.maxTokens) | 0) : 0;
  const threshold = options.arraySlimThreshold ? Math.max(1, Number(options.arraySlimThreshold) | 0) : 6;
  const keep = options.arrayKeepItems ? Math.max(1, Number(options.arrayKeepItems) | 0) : 2;

  const buf = allocUtf8(exports, input);
  try {
    exports.ts_compress_json(buf.ptr, buf.len, modeCode, maxTokens, threshold, keep);
    return JSON.parse(readResultString(exports));
  } finally {
    freeBuf(exports, buf);
  }
}

/**
 * Estimates BPE token count for `text`.
 * @param {string} text
 * @returns {number}
 */
export function estimateTokens(text) {
  const input = String(text ?? '');
  if (input.length === 0) return 0;
  const { exports } = ensureWasm();
  const buf = allocUtf8(exports, input);
  try {
    return exports.ts_estimate_tokens(buf.ptr, buf.len) >>> 0;
  } finally {
    freeBuf(exports, buf);
  }
}

/**
 * Auto-detects the domain mode (`build`, `test`, `json`, `log`, or `diff`).
 * @param {string} text
 * @returns {string}
 */
export function detectMode(text) {
  const input = String(text ?? '');
  const { exports } = ensureWasm();
  const buf = allocUtf8(exports, input);
  try {
    const code = exports.ts_detect_mode(buf.ptr, buf.len) >>> 0;
    return CODE_TO_MODE[code] ?? 'log';
  } finally {
    freeBuf(exports, buf);
  }
}

/**
 * Runs the built-in multi-domain benchmark suite inside WASM.
 * @returns {{ cases: Array<object>, totals: object, markdown: string, elapsedMs: number }}
 */
export function runBenchmarks() {
  const { exports } = ensureWasm();
  const t0 = performance.now();
  exports.ts_bench_json();
  const elapsedMs = Number((performance.now() - t0).toFixed(2));
  const report = JSON.parse(readResultString(exports));
  report.elapsedMs = elapsedMs;
  return report;
}

/**
 * Formats a human-readable one-line summary for `stats`.
 * @param {object} stats
 * @returns {string}
 */
export function formatStatsLine(stats) {
  const trunc = stats.budget_truncated ? ' | budget-capped' : '';
  const pct = Number(stats.reduction_pct ?? 0).toFixed(1);
  return `[TokenSlim] mode=${stats.detected_mode} | tokens: ${stats.original_tokens} -> ${stats.slim_tokens} (-${pct}%, saved ${stats.saved_tokens}) | lines: ${stats.original_lines} -> ${stats.slim_lines}${trunc}`;
}

/**
 * Default synchronous process runner used by `exec` and `tokenslim_exec`.
 * @param {{ command: string, args?: string[], cwd?: string | null }} spec
 * @returns {{ output: string, exitCode: number, error: string | null }}
 */
export function defaultExecRunner({ command, args = [], cwd = null }) {
  const spawnOpts = {
    cwd: cwd || undefined,
    encoding: 'utf8',
    windowsHide: true,
    maxBuffer: 32 * 1024 * 1024,
  };

  let res;
  if (Array.isArray(args) && args.length > 0) {
    res = spawnSync(command, args, spawnOpts);
    if (
      res.error &&
      process.platform === 'win32' &&
      (res.error.code === 'ENOENT' || res.error.code === 'EINVAL') &&
      !/\.[a-z0-9]+$/i.test(command)
    ) {
      res = spawnSync(`${command}.cmd`, args, spawnOpts);
    }
  } else {
    res = spawnSync(command, { ...spawnOpts, shell: true });
  }

  if (res.error) {
    return {
      output: '',
      exitCode: -1,
      error: res.error.message || String(res.error),
    };
  }

  const stdout = res.stdout ?? '';
  const stderr = res.stderr ?? '';
  let combined = stdout;
  if (stderr) {
    if (combined && !combined.endsWith('\n')) combined += '\n';
    combined += stderr;
  }

  return {
    output: combined,
    exitCode: typeof res.status === 'number' ? res.status : 1,
    error: null,
  };
}

/**
 * Handles a single JSON-RPC 2.0 MCP message string via the Rust/WASM MCP engine.
 * @param {string} rawJson
 * @param {(spec: { command: string, args: string[], cwd: string | null }) => { output: string, exitCode: number, error: string | null }} [execRunner]
 * @returns {string | null}
 */
export function handleMcpMessage(rawJson, execRunner = defaultExecRunner) {
  const trimmed = String(rawJson ?? '').trim();
  if (!trimmed) return null;

  const { exports } = ensureWasm();
  const reqBuf = allocUtf8(exports, trimmed);
  let dispatched;
  try {
    const outLen = exports.ts_mcp_dispatch(reqBuf.ptr, reqBuf.len);
    if (outLen === 0) return null;
    dispatched = readResultString(exports);
  } finally {
    freeBuf(exports, reqBuf);
  }

  if (!dispatched.startsWith('{"__tokenslim_needs_exec":true')) {
    return dispatched;
  }

  const spec = JSON.parse(dispatched);
  const execRes = execRunner({
    command: spec.command,
    args: spec.args ?? [],
    cwd: spec.cwd ?? null,
  });

  const rBuf = allocUtf8(exports, spec.request_json);
  const oBuf = allocUtf8(exports, execRes.output ?? '');
  const eBuf = allocUtf8(exports, execRes.error ?? '');
  try {
    exports.ts_mcp_complete_exec(
      rBuf.ptr,
      rBuf.len,
      oBuf.ptr,
      oBuf.len,
      execRes.exitCode | 0,
      eBuf.ptr,
      eBuf.len
    );
    return readResultString(exports);
  } finally {
    freeBuf(exports, eBuf);
    freeBuf(exports, oBuf);
    freeBuf(exports, rBuf);
  }
}
