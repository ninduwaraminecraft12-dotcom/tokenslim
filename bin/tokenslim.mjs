#!/usr/bin/env node
import { readFileSync } from 'node:fs';
import {
  compressWithStats,
  defaultExecRunner,
  formatStatsLine,
  parseModeCode,
  runBenchmarks,
} from '../js/index.mjs';
import { startMcpStdioServer } from './tokenslim-mcp.mjs';

const VERSION = '0.1.0';

function printHelp() {
  process.stdout.write(
    `TokenSlim v${VERSION} — Smart Lossless-Error AI Log, Test & JSON Token Compressor

USAGE:
  <command> 2>&1 | tokenslim [OPTIONS]
  tokenslim [OPTIONS] <FILE>
  tokenslim [OPTIONS] exec -- <CMD> [ARGS...]
  tokenslim bench [--json | --markdown]
  tokenslim mcp

OPTIONS:
  -m, --mode <MODE>        Compression mode: auto, build, test, json, log, diff [default: auto]
  -t, --max-tokens <N>     Enforce strict maximum token budget (prioritizes errors & file:line)
  -s, --stats              Print token reduction summary to stderr
      --json               Emit structured JSON output { "text", "stats" }
  -h, --help               Print help
  -V, --version            Print version
`
  );
}

function emitCompressed(rawText, opts, showStats, jsonOutput) {
  const res = compressWithStats(rawText, opts);
  if (jsonOutput) {
    process.stdout.write(`${JSON.stringify(res)}\n`);
  } else if (res.text.length > 0) {
    process.stdout.write(res.text.endsWith('\n') ? res.text : `${res.text}\n`);
  }
  if (showStats) {
    process.stderr.write(`${formatStatsLine(res.stats)}\n`);
  }
}

function parseMaxTokens(val) {
  const n = Number(val);
  if (!Number.isInteger(n) || n <= 0) {
    throw new Error(`Invalid --max-tokens value '${val}' (expected positive integer)`);
  }
  return n;
}

function main() {
  const args = process.argv.slice(2);
  const opts = { mode: 'auto', maxTokens: undefined };
  let showStats = false;
  let jsonOutput = false;
  let inputFile = null;

  let i = 0;
  while (i < args.length) {
    const arg = args[i];
    if (arg === '-h' || arg === '--help' || arg === 'help') {
      printHelp();
      return;
    }
    if (arg === '-V' || arg === '--version' || arg === 'version') {
      process.stdout.write(`tokenslim ${VERSION}\n`);
      return;
    }
    if (arg === 'mcp') {
      startMcpStdioServer();
      return;
    }
    if (arg === 'bench') {
      const rest = args.slice(i + 1);
      const asJson = jsonOutput || rest.includes('--json');
      const report = runBenchmarks();
      if (asJson) {
        process.stdout.write(`${JSON.stringify(report, null, 2)}\n`);
      } else {
        process.stdout.write(
          `TokenSlim v${VERSION} — Lossless-Error Compression Benchmark (${report.elapsedMs} ms)\n\n${report.markdown}\n`
        );
      }
      if (!report.totals.all_diagnostics_preserved) {
        process.exitCode = 1;
      }
      return;
    }
    if (arg === 'exec') {
      let k = i + 1;
      while (k < args.length) {
        const sub = args[k];
        if (sub === '--') {
          k += 1;
          break;
        }
        if (sub === '--stats' || sub === '-s') {
          showStats = true;
          k += 1;
        } else if (sub === '--json') {
          jsonOutput = true;
          k += 1;
        } else if (sub === '--mode' || sub === '-m') {
          k += 1;
          if (k >= args.length) throw new Error('Missing value after --mode');
          parseModeCode(args[k]);
          opts.mode = args[k];
          k += 1;
        } else if (sub.startsWith('--mode=')) {
          const m = sub.slice('--mode='.length);
          parseModeCode(m);
          opts.mode = m;
          k += 1;
        } else if (sub === '--max-tokens' || sub === '-t') {
          k += 1;
          if (k >= args.length) throw new Error('Missing value after --max-tokens');
          opts.maxTokens = parseMaxTokens(args[k]);
          k += 1;
        } else if (sub.startsWith('--max-tokens=')) {
          opts.maxTokens = parseMaxTokens(sub.slice('--max-tokens='.length));
          k += 1;
        } else if (sub.startsWith('-')) {
          throw new Error(`Unknown exec flag '${sub}' (use '--' before command)`);
        } else {
          break;
        }
      }

      const cmdTokens = args.slice(k);
      if (cmdTokens.length === 0) {
        throw new Error('Missing command for `tokenslim exec -- <cmd> [args...]`');
      }

      const execRes =
        cmdTokens.length === 1 && /\s|[|&<>]/.test(cmdTokens[0])
          ? defaultExecRunner({ command: cmdTokens[0], args: [] })
          : defaultExecRunner({ command: cmdTokens[0], args: cmdTokens.slice(1) });

      if (execRes.error) {
        throw new Error(`Failed to execute '${cmdTokens[0]}': ${execRes.error}`);
      }

      emitCompressed(execRes.output, opts, showStats, jsonOutput);
      process.exitCode = execRes.exitCode;
      return;
    }

    if (arg === '--stats' || arg === '-s') {
      showStats = true;
      i += 1;
    } else if (arg === '--json') {
      jsonOutput = true;
      i += 1;
    } else if (arg === '--mode' || arg === '-m') {
      i += 1;
      if (i >= args.length) throw new Error('Missing value after --mode');
      parseModeCode(args[i]);
      opts.mode = args[i];
      i += 1;
    } else if (arg.startsWith('--mode=')) {
      const m = arg.slice('--mode='.length);
      parseModeCode(m);
      opts.mode = m;
      i += 1;
    } else if (arg === '--max-tokens' || arg === '-t') {
      i += 1;
      if (i >= args.length) throw new Error('Missing value after --max-tokens');
      opts.maxTokens = parseMaxTokens(args[i]);
      i += 1;
    } else if (arg.startsWith('--max-tokens=')) {
      opts.maxTokens = parseMaxTokens(arg.slice('--max-tokens='.length));
      i += 1;
    } else if (arg.startsWith('-')) {
      throw new Error(`Unknown flag '${arg}' (try --help)`);
    } else {
      inputFile = arg;
      i += 1;
    }
  }

  let rawInput;
  if (inputFile) {
    rawInput = readFileSync(inputFile, 'utf8');
  } else if (process.stdin.isTTY) {
    printHelp();
    return;
  } else {
    rawInput = readFileSync(0, 'utf8');
  }

  emitCompressed(rawInput, opts, showStats, jsonOutput);
}

try {
  main();
} catch (err) {
  process.stderr.write(`tokenslim error: ${err.message || err}\n`);
  process.exitCode = 2;
}
