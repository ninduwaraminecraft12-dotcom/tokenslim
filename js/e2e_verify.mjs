import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import {
  compress,
  compressWithStats,
  detectMode,
  estimateTokens,
  getWasmModuleInfo,
  runBenchmarks,
} from './index.mjs';

const __dirname = dirname(fileURLToPath(import.meta.url));
const ROOT_DIR = join(__dirname, '..');
const CLI_BIN = join(ROOT_DIR, 'bin', 'tokenslim.mjs');
const MCP_BIN = join(ROOT_DIR, 'bin', 'tokenslim-mcp.mjs');

let passed = 0;
async function test(name, fn) {
  await fn();
  passed += 1;
  console.log(`  PASS  ${name}`);
}

console.log('TokenSlim End-to-End Verification Suite\n');

// 1. Zero-import WASM binary verification
await test('WASM module has ZERO imports and exports full ABI', () => {
  const info = getWasmModuleInfo();
  assert.equal(
    info.imports.length,
    0,
    `Expected 0 WASM imports, got ${JSON.stringify(info.imports)}`
  );
  assert.ok(info.byteLength > 1024, 'WASM binary should be non-empty');
  const exportNames = new Set(info.exports.map((e) => e.name));
  for (const sym of [
    'memory',
    'ts_alloc',
    'ts_dealloc',
    'ts_result_ptr',
    'ts_result_len',
    'ts_compress',
    'ts_compress_json',
    'ts_estimate_tokens',
    'ts_detect_mode',
    'ts_bench_json',
    'ts_mcp_dispatch',
    'ts_mcp_complete_exec',
  ]) {
    assert.ok(exportNames.has(sym), `Missing WASM export: ${sym}`);
  }
});

// 2. ANSI, backspace, carriage-return & progress-bar stripping
await test('Strips ANSI codes, CR overwrites, and progress spinners without losing errors', () => {
  const noisy = [
    '⠋ Fetching registry index...\r⠙ Resolving packages...\r⠹ Building tree...\r',
    'Downloading [=========>          ] 48%',
    '████████████░░░░░░░░ 62%',
    'he\x08ello \x1b[1;32mworld\x1b[0m\x07',
    '\x1b[31merror[E0425]\x1b[0m: cannot find value `missing_var` in this scope',
    '  --> src/handler.rs:51:13',
  ].join('\n');

  const res = compressWithStats(noisy);
  assert.ok(!res.text.includes('\x1b'), 'ANSI escape codes must be stripped');
  assert.ok(!res.text.includes('\x07'), 'BEL control characters must be stripped');
  assert.ok(!res.text.includes('48%'), 'ASCII progress bar must be stripped');
  assert.ok(!res.text.includes('62%'), 'Block progress bar must be stripped');
  assert.ok(res.text.includes('hello world'), 'Backspace overstrike must resolve cleanly');
  assert.ok(res.text.includes('error[E0425]: cannot find value `missing_var`'));
  assert.ok(res.text.includes('src/handler.rs:51:13'));
  assert.ok(res.stats.stripped_ansi >= 4);
  assert.ok(res.stats.collapsed_progress >= 3);
});

// 3. Compiler & test log compression (>75% reduction + 100% error recall)
await test('Compresses Cargo build + test failure by >75% while preserving 100% of diagnostics', () => {
  const lines = [];
  for (let i = 1; i <= 45; i++) {
    lines.push(`\x1b[32m   Compiling\x1b[0m dep_crate_${i} v0.${i}.0`);
  }
  lines.push('running 140 tests');
  for (let i = 1; i <= 139; i++) {
    lines.push(`test engine::tests::test_scenario_${i} ... \x1b[32mok\x1b[0m`);
  }
  lines.push('test engine::tests::test_signature_check ... \x1b[31mFAILED\x1b[0m');
  lines.push('');
  lines.push('failures:');
  lines.push('---- engine::tests::test_signature_check stdout ----');
  lines.push("thread 'engine::tests::test_signature_check' panicked at src/engine/sig.rs:88:5:");
  lines.push('assertion `left == right` failed: HMAC mismatch');
  lines.push('  left: "deadbeef"');
  lines.push(' right: "cafebabe"');
  lines.push('test result: FAILED. 139 passed; 1 failed; 0 ignored');

  const raw = lines.join('\n');
  assert.equal(detectMode(raw), 'test');

  const res = compressWithStats(raw);
  assert.ok(
    res.stats.reduction_pct > 75,
    `Expected >75% reduction, got ${res.stats.reduction_pct}%`
  );
  for (const diag of [
    'test_signature_check',
    'src/engine/sig.rs:88:5',
    'HMAC mismatch',
    '"deadbeef"',
    '"cafebabe"',
    '139 passed; 1 failed',
  ]) {
    assert.ok(res.text.includes(diag), `Missing diagnostic '${diag}' in:\n${res.text}`);
  }
});

// 4. JSON array compaction preserving 100% of error records
await test('Compacts large JSON arrays (>75% reduction) while preserving all error items and valid JSON', () => {
  const items = [];
  for (let i = 0; i < 120; i++) {
    if (i === 49) {
      items.push({
        id: `job-${i}`,
        status: 'failed',
        http_status: 503,
        duration_ms: 5002,
        error: 'Upstream database connection timed out after 5000ms',
      });
    } else if (i === 97) {
      items.push({
        id: `job-${i}`,
        status: 'crashed',
        exit_code: 137,
        duration_ms: 812,
        error: 'Worker killed by OOM killer',
      });
    } else {
      items.push({
        id: `job-${i}`,
        status: 'ok',
        http_status: 200,
        duration_ms: 14 + (i % 7),
        error: null,
        failed: false,
      });
    }
  }
  const rawJson = JSON.stringify({ service: 'batch-worker', jobs: items }, null, 2);
  assert.equal(detectMode(rawJson), 'json');

  const res = compressWithStats(rawJson);
  assert.ok(
    res.stats.reduction_pct > 75,
    `Expected >75% JSON token reduction, got ${res.stats.reduction_pct}%`
  );

  const parsed = JSON.parse(res.text);
  assert.equal(parsed.service, 'batch-worker');
  assert.ok(Array.isArray(parsed.jobs));
  // First 2 representative items + 2 error items + 1 schema summary string = 5 entries
  assert.equal(parsed.jobs.length, 5);

  const jobIds = parsed.jobs.filter((x) => typeof x === 'object').map((x) => x.id);
  assert.deepEqual(jobIds, ['job-0', 'job-1', 'job-49', 'job-97']);

  const summary = parsed.jobs[parsed.jobs.length - 1];
  assert.equal(typeof summary, 'string');
  assert.ok(summary.includes('116 more items'));
  assert.ok(summary.includes('schema:'));
});

// 5. Stacktrace folding (internal runtime frames + recursive loops)
await test('Folds deep runtime internal frames and recursive stack loops while keeping user frames', () => {
  const trace = [
    'Error: Invalid invoice currency conversion rate',
    '    at convertCurrency (src/finance/fx.ts:119:11)',
    ...Array.from({ length: 15 }, () => '    at retryStep (src/finance/retry.ts:34:9)'),
    '    at processInvoice (src/finance/invoice.ts:203:5)',
    ...Array.from(
      { length: 14 },
      (_, i) => `    at runTest (node_modules/@vitest/runner/dist/index.js:${400 + i}:12)`
    ),
    '    at processTicksAndRejections (node:internal/process/task_queues:95:5)',
  ].join('\n');

  const slim = compress(trace);
  assert.ok(slim.includes('Error: Invalid invoice currency conversion rate'));
  assert.ok(slim.includes('src/finance/fx.ts:119:11'));
  assert.ok(slim.includes('src/finance/invoice.ts:203:5'));
  assert.ok(slim.includes('repeated 13x'), `Expected recursion fold marker in:\n${slim}`);
  assert.ok(
    slim.includes('folded 15 internal runtime frames'),
    `Expected internal frame fold marker in:\n${slim}`
  );
});

// 6. Strict `--max-tokens` cap preserving highest-priority error diagnostics
await test('Enforces strict --max-tokens budget while retaining critical error lines', () => {
  const lines = [];
  for (let i = 0; i < 180; i++) {
    lines.push(`Step ${i}: verifying schema migration table_${i} checksum_${i * 9973}`);
  }
  lines.push('error[E0308]: mismatched types in migration validator');
  lines.push('  --> src/migrations/validator.rs:241:17');
  lines.push('   | expected `Result<Uuid, DbError>`, found `Option<Uuid>`');
  for (let i = 180; i < 260; i++) {
    lines.push(`Post-check ${i}: releasing advisory lock shard_${i}`);
  }

  const raw = lines.join('\n');
  const cap = 95;
  const res = compressWithStats(raw, { maxTokens: cap });

  assert.equal(res.stats.budget_truncated, true);
  assert.ok(
    res.stats.slim_tokens <= cap,
    `Expected slim_tokens <= ${cap}, got ${res.stats.slim_tokens}`
  );
  assert.ok(estimateTokens(res.text) <= cap);
  assert.ok(res.text.includes('error[E0308]'), `Expected error[E0308] in:\n${res.text}`);
  assert.ok(
    res.text.includes('src/migrations/validator.rs:241:17'),
    `Expected file:line span in:\n${res.text}`
  );
});

// 7. Built-in multi-domain benchmark corpus verification
await test('Built-in benchmark corpus achieves >75% reduction across all workloads with 100% recall', () => {
  const report = runBenchmarks();
  assert.equal(report.totals.all_diagnostics_preserved, true);
  assert.ok(
    report.totals.reduction_pct > 80,
    `Expected >80% aggregate reduction, got ${report.totals.reduction_pct}%`
  );
  for (const c of report.cases) {
    assert.equal(c.passed, true, `Benchmark case ${c.name} missed diagnostics`);
    assert.ok(
      c.reduction_pct > 75,
      `Expected case ${c.name} >75% reduction, got ${c.reduction_pct}%`
    );
  }
});

// 8. CLI stdin pipe filter & `exec -- <cmd>` verification
await test('CLI bin/tokenslim.mjs supports stdin pipe, --stats, --max-tokens, and exec exit codes', () => {
  const noisyInput = Array.from(
    { length: 60 },
    (_, i) => `2026-12-21T10:00:${String(i).padStart(2, '0')}.100Z INFO healthcheck GET /ready 200 2ms`
  )
    .concat(['2026-12-21T10:01:00.500Z ERROR auth::db Connection refused at src/db.rs:77:9'])
    .join('\n');

  const piped = spawnSync(process.execPath, [CLI_BIN, '--stats', '--mode', 'log'], {
    input: noisyInput,
    encoding: 'utf8',
  });
  assert.equal(piped.status, 0, `CLI pipe failed: ${piped.stderr}`);
  assert.ok(piped.stdout.includes('repeated 60x'));
  assert.ok(piped.stdout.includes('src/db.rs:77:9'));
  assert.ok(piped.stderr.includes('[TokenSlim] mode=log'));

  const childScript =
    'for(let i=1;i<=40;i++)console.log("test case_"+i+" ... ok");console.error("error: assertion failed at src/app.rs:19:5");process.exit(3);';
  const execRun = spawnSync(
    process.execPath,
    [CLI_BIN, 'exec', '--stats', '--', process.execPath, '-e', childScript],
    { encoding: 'utf8' }
  );
  assert.equal(execRun.status, 3, 'CLI exec must preserve non-zero child exit code');
  assert.ok(execRun.stdout.includes('[TokenSlim: collapsed 40 passing tests]'));
  assert.ok(execRun.stdout.includes('src/app.rs:19:5'));
});

// 9. Stdio MCP server E2E test (`initialize`, `tools/list`, `tokenslim_compress`, `tokenslim_exec`, `tokenslim_bench`)
await test('Stdio MCP server handles initialize, tools/list, and all 3 tool calls over stdio', async () => {
  const child = spawn(process.execPath, [MCP_BIN], {
    stdio: ['pipe', 'pipe', 'pipe'],
  });

  const responses = new Map();
  let stdoutBuf = '';
  let waiterResolve = null;

  child.stdout.setEncoding('utf8');
  child.stdout.on('data', (chunk) => {
    stdoutBuf += chunk;
    let nl;
    while ((nl = stdoutBuf.indexOf('\n')) !== -1) {
      const line = stdoutBuf.slice(0, nl).trim();
      stdoutBuf = stdoutBuf.slice(nl + 1);
      if (line) {
        const msg = JSON.parse(line);
        if (msg.id !== undefined) {
          responses.set(msg.id, msg);
          if (waiterResolve) waiterResolve();
        }
      }
    }
  });

  async function rpc(id, method, params = {}) {
    child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id, method, params })}\n`);
    const deadline = Date.now() + 8000;
    while (!responses.has(id)) {
      if (Date.now() > deadline) {
        throw new Error(`Timed out waiting for MCP response id=${id} (${method})`);
      }
      await new Promise((resolve) => {
        waiterResolve = resolve;
        setTimeout(resolve, 50);
      });
    }
    return responses.get(id);
  }

  try {
    const initResp = await rpc(1, 'initialize', {
      protocolVersion: '2024-11-05',
      capabilities: {},
      clientInfo: { name: 'e2e-test', version: '1.0.0' },
    });
    assert.equal(initResp.result.serverInfo.name, 'tokenslim');

    // Send initialized notification (no response expected)
    child.stdin.write(
      `${JSON.stringify({ jsonrpc: '2.0', method: 'notifications/initialized' })}\n`
    );

    const listResp = await rpc(2, 'tools/list');
    const toolNames = listResp.result.tools.map((t) => t.name).sort();
    assert.deepEqual(toolNames, ['tokenslim_bench', 'tokenslim_compress', 'tokenslim_exec']);

    const sampleLog = Array.from({ length: 35 }, (_, i) => `test mod::t_${i} ... ok`)
      .concat(['test mod::t_fail ... FAILED', 'error: panic at src/core.rs:12:4'])
      .join('\n');
    const compressResp = await rpc(3, 'tools/call', {
      name: 'tokenslim_compress',
      arguments: { text: sampleLog, mode: 'test', stats: true },
    });
    assert.equal(compressResp.result.isError, false);
    const compressedText = compressResp.result.content[0].text;
    assert.ok(compressedText.includes('collapsed 35 passing tests'));
    assert.ok(compressedText.includes('src/core.rs:12:4'));

    const execResp = await rpc(4, 'tools/call', {
      name: 'tokenslim_exec',
      arguments: {
        command: process.execPath,
        args: [
          '-e',
          'for(let i=0;i<25;i++)console.log("✓ suite case "+i);console.error("FAIL src/api.test.ts:44:7");',
        ],
      },
    });
    assert.equal(execResp.result.isError, false);
    const execText = execResp.result.content[0].text;
    assert.ok(execText.includes('collapsed 25 passing tests'));
    assert.ok(execText.includes('FAIL src/api.test.ts:44:7'));
    assert.ok(execText.includes('[exit_code=0]'));

    const benchResp = await rpc(5, 'tools/call', {
      name: 'tokenslim_bench',
      arguments: { format: 'markdown' },
    });
    assert.equal(benchResp.result.isError, false);
    assert.ok(benchResp.result.content[0].text.includes('| **Total / Aggregate** |'));
  } finally {
    child.stdin.end();
    child.kill();
  }
});

console.log(`\nAll ${passed} E2E verification suites passed!`);
