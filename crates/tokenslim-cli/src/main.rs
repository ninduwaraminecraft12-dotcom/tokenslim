use std::env;
use std::fs;
use std::io::{self, IsTerminal, Read, Write};
use std::process::{self, Command};
use std::str::FromStr;

use tokenslim_core::bench::run_benchmarks;
use tokenslim_core::mcp::run_stdio_server;
use tokenslim_core::{compress, Mode, SlimOptions};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    match run(args) {
        Ok(code) => process::exit(code),
        Err(err) => {
            eprintln!("tokenslim error: {err}");
            process::exit(2);
        }
    }
}

fn run(args: Vec<String>) -> Result<i32, String> {
    let mut opts = SlimOptions::default();
    let mut show_stats = false;
    let mut json_output = false;
    let mut input_file: Option<String> = None;

    let mut i = 0usize;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "-h" | "--help" | "help" => {
                print_help();
                return Ok(0);
            }
            "-V" | "--version" | "version" => {
                println!("tokenslim {}", env!("CARGO_PKG_VERSION"));
                return Ok(0);
            }
            "mcp" => {
                run_stdio_server().map_err(|e| format!("MCP stdio error: {e}"))?;
                return Ok(0);
            }
            "bench" => {
                return run_bench_cmd(&args[i + 1..], json_output);
            }
            "exec" => {
                return run_exec_cmd(&args[i + 1..], &mut opts, &mut show_stats, &mut json_output);
            }
            "--stats" | "-s" => {
                show_stats = true;
                i += 1;
            }
            "--json" => {
                json_output = true;
                i += 1;
            }
            "--mode" | "-m" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or_else(|| "missing value after --mode".to_string())?;
                opts.mode = Mode::from_str(val)?;
                i += 1;
            }
            _ if arg.starts_with("--mode=") => {
                opts.mode = Mode::from_str(&arg["--mode=".len()..])?;
                i += 1;
            }
            "--max-tokens" | "-t" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or_else(|| "missing value after --max-tokens".to_string())?;
                let parsed: usize = val
                    .parse()
                    .map_err(|_| format!("invalid --max-tokens integer '{val}'"))?;
                opts.max_tokens = Some(parsed);
                i += 1;
            }
            _ if arg.starts_with("--max-tokens=") => {
                let val = &arg["--max-tokens=".len()..];
                let parsed: usize = val
                    .parse()
                    .map_err(|_| format!("invalid --max-tokens integer '{val}'"))?;
                opts.max_tokens = Some(parsed);
                i += 1;
            }
            _ if arg.starts_with('-') => {
                return Err(format!("unknown flag '{arg}' (try --help)"));
            }
            path => {
                input_file = Some(path.to_string());
                i += 1;
            }
        }
    }

    let raw = if let Some(path) = input_file {
        fs::read_to_string(&path).map_err(|e| format!("failed to read '{path}': {e}"))?
    } else {
        let stdin = io::stdin();
        if stdin.is_terminal() {
            print_help();
            return Ok(0);
        }
        let mut buf = String::new();
        stdin
            .lock()
            .read_to_string(&mut buf)
            .map_err(|e| format!("failed reading stdin: {e}"))?;
        buf
    };

    emit_result(&raw, &opts, show_stats, json_output)?;
    Ok(0)
}

fn run_bench_cmd(rest: &[String], inherited_json: bool) -> Result<i32, String> {
    let mut as_json = inherited_json;
    for arg in rest {
        match arg.as_str() {
            "--json" => as_json = true,
            "--markdown" | "--md" => {}
            "-h" | "--help" => {
                println!("Usage: tokenslim bench [--json | --markdown]");
                return Ok(0);
            }
            other => return Err(format!("unknown bench flag '{other}'")),
        }
    }

    let report = run_benchmarks();
    if as_json {
        println!("{}", report.to_json_value().to_json_pretty());
    } else {
        println!("TokenSlim v{} — Lossless-Error Compression Benchmark\n", env!("CARGO_PKG_VERSION"));
        println!("{}\n", report.to_markdown_table());
    }

    if report.all_diagnostics_preserved {
        Ok(0)
    } else {
        Err("benchmark diagnostic recall check failed".to_string())
    }
}

fn run_exec_cmd(
    rest: &[String],
    opts: &mut SlimOptions,
    show_stats: &mut bool,
    json_output: &mut bool,
) -> Result<i32, String> {
    let mut idx = 0usize;
    while idx < rest.len() {
        let arg = rest[idx].as_str();
        match arg {
            "--" => {
                idx += 1;
                break;
            }
            "--stats" | "-s" => {
                *show_stats = true;
                idx += 1;
            }
            "--json" => {
                *json_output = true;
                idx += 1;
            }
            "--mode" | "-m" => {
                idx += 1;
                let val = rest
                    .get(idx)
                    .ok_or_else(|| "missing value after --mode".to_string())?;
                opts.mode = Mode::from_str(val)?;
                idx += 1;
            }
            _ if arg.starts_with("--mode=") => {
                opts.mode = Mode::from_str(&arg["--mode=".len()..])?;
                idx += 1;
            }
            "--max-tokens" | "-t" => {
                idx += 1;
                let val = rest
                    .get(idx)
                    .ok_or_else(|| "missing value after --max-tokens".to_string())?;
                opts.max_tokens = Some(
                    val.parse()
                        .map_err(|_| format!("invalid --max-tokens '{val}'"))?,
                );
                idx += 1;
            }
            _ if arg.starts_with("--max-tokens=") => {
                let val = &arg["--max-tokens=".len()..];
                opts.max_tokens = Some(
                    val.parse()
                        .map_err(|_| format!("invalid --max-tokens '{val}'"))?,
                );
                idx += 1;
            }
            _ if arg.starts_with('-') => {
                return Err(format!("unknown exec flag '{arg}' (use `--` before command)"));
            }
            _ => break,
        }
    }

    let cmd_tokens = &rest[idx..];
    if cmd_tokens.is_empty() {
        return Err("missing command for `tokenslim exec -- <cmd> [args...]`".to_string());
    }

    let output = if cmd_tokens.len() == 1 && cmd_tokens[0].contains(' ') {
        if cfg!(windows) {
            Command::new("cmd")
                .args(["/C", &cmd_tokens[0]])
                .output()
        } else {
            Command::new("sh")
                .args(["-c", &cmd_tokens[0]])
                .output()
        }
    } else {
        Command::new(&cmd_tokens[0])
            .args(&cmd_tokens[1..])
            .output()
    }
    .map_err(|e| format!("failed to execute '{}': {e}", cmd_tokens[0]))?;

    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr_text = String::from_utf8_lossy(&output.stderr);
    if !stderr_text.is_empty() {
        if !combined.is_empty() && !combined.ends_with('\n') {
            combined.push('\n');
        }
        combined.push_str(&stderr_text);
    }

    emit_result(&combined, opts, *show_stats, *json_output)?;
    Ok(output.status.code().unwrap_or(1))
}

fn emit_result(
    raw: &str,
    opts: &SlimOptions,
    show_stats: bool,
    json_output: bool,
) -> Result<(), String> {
    let res = compress(raw, opts);
    let mut stdout = io::stdout().lock();

    if json_output {
        writeln!(stdout, "{}", res.to_json_value().to_json_string())
            .map_err(|e| e.to_string())?;
    } else if !res.text.is_empty() {
        if res.text.ends_with('\n') {
            write!(stdout, "{}", res.text).map_err(|e| e.to_string())?;
        } else {
            writeln!(stdout, "{}", res.text).map_err(|e| e.to_string())?;
        }
    }
    stdout.flush().map_err(|e| e.to_string())?;

    if show_stats {
        eprintln!("{}", res.stats.format_summary_line());
    }
    Ok(())
}

fn print_help() {
    println!(
        "\
TokenSlim v{} — Smart Lossless-Error AI Log, Test & JSON Token Compressor

USAGE:
  <command> 2>&1 | tokenslim [OPTIONS]
  tokenslim [OPTIONS] <FILE>
  tokenslim [OPTIONS] exec -- <CMD> [ARGS...]
  tokenslim bench [--json]
  tokenslim mcp

OPTIONS:
  -m, --mode <MODE>        Compression mode: auto, build, test, json, log, diff [default: auto]
  -t, --max-tokens <N>     Enforce strict maximum token budget (prioritizes errors & file:line)
  -s, --stats              Print token reduction summary to stderr
      --json               Emit structured JSON output {{ \"text\", \"stats\" }}
  -h, --help               Print help
  -V, --version            Print version",
        env!("CARGO_PKG_VERSION")
    );
}
