use std::str::FromStr;

use crate::bench::run_benchmarks;
use crate::json::{parse_json, JsonValue};
use crate::{compress, Mode, SlimOptions};

const DEFAULT_PROTOCOL_VERSION: &str = "2024-11-05";
const SERVER_NAME: &str = "tokenslim";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Result of dispatching an incoming JSON-RPC 2.0 MCP message.
pub enum McpOutcome {
    /// Notification — no response should be emitted.
    None,
    /// Immediate JSON-RPC response line ready to write.
    Response(String),
    /// `tokenslim_exec` tool call requiring host process execution.
    NeedsExec {
        request_json: String,
        command: String,
        args: Vec<String>,
        cwd: Option<String>,
    },
}

/// Pure, platform-agnostic MCP JSON-RPC 2.0 dispatcher.
pub fn dispatch_mcp_message(raw_json: &str) -> McpOutcome {
    let trimmed = raw_json.trim();
    if trimmed.is_empty() {
        return McpOutcome::None;
    }

    let req = match parse_json(trimmed) {
        Ok(v) => v,
        Err(err) => {
            return McpOutcome::Response(jsonrpc_error(
                JsonValue::Null,
                -32700,
                &format!("Parse error: {err}"),
            ));
        }
    };

    let id_opt = req.get("id").cloned();
    let Some(method) = req.get("method").and_then(|v| v.as_str()) else {
        return match id_opt {
            Some(id) => McpOutcome::Response(jsonrpc_error(
                id,
                -32600,
                "Invalid Request: missing 'method'",
            )),
            None => McpOutcome::None,
        };
    };

    // Notifications do not carry an `id` and expect no reply
    let Some(id) = id_opt else {
        return McpOutcome::None;
    };

    let params = req.get("params");

    match method {
        "initialize" => {
            let client_ver = params
                .and_then(|p| p.get("protocolVersion"))
                .and_then(|v| v.as_str())
                .unwrap_or(DEFAULT_PROTOCOL_VERSION);
            let negotiated = match client_ver {
                "2024-11-05" | "2025-03-26" | "2025-06-18" => client_ver,
                _ => DEFAULT_PROTOCOL_VERSION,
            };

            let result = JsonValue::Object(vec![
                (
                    "protocolVersion".to_string(),
                    JsonValue::String(negotiated.to_string()),
                ),
                (
                    "capabilities".to_string(),
                    JsonValue::Object(vec![("tools".to_string(), JsonValue::Object(vec![]))]),
                ),
                (
                    "serverInfo".to_string(),
                    JsonValue::Object(vec![
                        ("name".to_string(), JsonValue::String(SERVER_NAME.to_string())),
                        (
                            "version".to_string(),
                            JsonValue::String(SERVER_VERSION.to_string()),
                        ),
                    ]),
                ),
            ]);
            McpOutcome::Response(jsonrpc_ok(id, result))
        }
        "ping" => McpOutcome::Response(jsonrpc_ok(id, JsonValue::Object(vec![]))),
        "tools/list" => {
            let result = JsonValue::Object(vec![("tools".to_string(), build_tools_schema())]);
            McpOutcome::Response(jsonrpc_ok(id, result))
        }
        "tools/call" => handle_tool_call(trimmed, id, params),
        other => McpOutcome::Response(jsonrpc_error(
            id,
            -32601,
            &format!("Method not found: {other}"),
        )),
    }
}

fn handle_tool_call(raw_request: &str, id: JsonValue, params: Option<&JsonValue>) -> McpOutcome {
    let Some(params_obj) = params else {
        return McpOutcome::Response(jsonrpc_error(id, -32602, "Missing 'params' for tools/call"));
    };
    let Some(tool_name) = params_obj.get("name").and_then(|v| v.as_str()) else {
        return McpOutcome::Response(jsonrpc_error(id, -32602, "Missing tool 'name'"));
    };
    let args = params_obj.get("arguments");

    match tool_name {
        "tokenslim_compress" => {
            let Some(text) = args.and_then(|a| a.get("text")).and_then(|v| v.as_str()) else {
                return McpOutcome::Response(tool_result_response(
                    id,
                    "Missing required string parameter 'text'",
                    true,
                ));
            };

            let opts = extract_slim_options(args);
            let include_stats = args
                .and_then(|a| a.get("stats"))
                .and_then(|v| v.as_bool())
                .unwrap_or(true);

            let res = compress(text, &opts);
            let rendered = if include_stats {
                format!("{}\n\n{}", res.text, res.stats.format_summary_line())
            } else {
                res.text
            };
            McpOutcome::Response(tool_result_response(id, &rendered, false))
        }
        "tokenslim_exec" => {
            let Some(command) = args
                .and_then(|a| a.get("command"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return McpOutcome::Response(tool_result_response(
                    id,
                    "Missing required non-empty 'command' parameter",
                    true,
                ));
            };

            let mut argv = Vec::new();
            if let Some(arr) = args.and_then(|a| a.get("args")).and_then(|v| v.as_array()) {
                for item in arr {
                    if let Some(s) = item.as_str() {
                        argv.push(s.to_string());
                    }
                }
            }
            let cwd = args
                .and_then(|a| a.get("cwd"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());

            McpOutcome::NeedsExec {
                request_json: raw_request.to_string(),
                command: command.to_string(),
                args: argv,
                cwd,
            }
        }
        "tokenslim_bench" => {
            let format = args
                .and_then(|a| a.get("format"))
                .and_then(|v| v.as_str())
                .unwrap_or("markdown");
            let report = run_benchmarks();
            let text = if format.eq_ignore_ascii_case("json") {
                report.to_json_value().to_json_pretty()
            } else {
                report.to_markdown_table()
            };
            McpOutcome::Response(tool_result_response(id, &text, false))
        }
        unknown => McpOutcome::Response(jsonrpc_error(
            id,
            -32602,
            &format!("Unknown tool: {unknown}"),
        )),
    }
}

/// Finalizes a `tokenslim_exec` MCP response once the host has captured stdout/stderr.
pub fn complete_exec_call(
    request_json: &str,
    raw_output: &str,
    exit_code: i32,
    spawn_error: Option<&str>,
) -> String {
    let parsed = parse_json(request_json).unwrap_or(JsonValue::Null);
    let id = parsed.get("id").cloned().unwrap_or(JsonValue::Null);
    let args = parsed.get("params").and_then(|p| p.get("arguments"));

    if let Some(err_msg) = spawn_error {
        return tool_result_response(
            id,
            &format!("Failed to execute command: {err_msg}"),
            true,
        );
    }

    let opts = extract_slim_options(args);
    let res = compress(raw_output, &opts);

    let mut body = String::with_capacity(res.text.len() + 128);
    if !res.text.is_empty() {
        body.push_str(&res.text);
        body.push_str("\n\n");
    }
    body.push_str(&format!(
        "[exit_code={exit_code}] {}",
        res.stats.format_summary_line()
    ));

    tool_result_response(id, &body, false)
}

fn extract_slim_options(args: Option<&JsonValue>) -> SlimOptions {
    let mut opts = SlimOptions::default();
    if let Some(a) = args {
        if let Some(m_str) = a.get("mode").and_then(|v| v.as_str()) {
            if let Ok(m) = Mode::from_str(m_str) {
                opts.mode = m;
            }
        }
        if let Some(max_tok) = a.get("max_tokens").and_then(|v| v.as_usize()) {
            if max_tok > 0 {
                opts.max_tokens = Some(max_tok);
            }
        }
    }
    opts
}

fn tool_result_response(id: JsonValue, text: &str, is_error: bool) -> String {
    let content = JsonValue::Array(vec![JsonValue::Object(vec![
        ("type".to_string(), JsonValue::String("text".to_string())),
        ("text".to_string(), JsonValue::String(text.to_string())),
    ])]);
    let result = JsonValue::Object(vec![
        ("content".to_string(), content),
        ("isError".to_string(), JsonValue::Bool(is_error)),
    ]);
    jsonrpc_ok(id, result)
}

fn jsonrpc_ok(id: JsonValue, result: JsonValue) -> String {
    JsonValue::Object(vec![
        ("jsonrpc".to_string(), JsonValue::String("2.0".to_string())),
        ("id".to_string(), id),
        ("result".to_string(), result),
    ])
    .to_json_string()
}

fn jsonrpc_error(id: JsonValue, code: i64, message: &str) -> String {
    JsonValue::Object(vec![
        ("jsonrpc".to_string(), JsonValue::String("2.0".to_string())),
        ("id".to_string(), id),
        (
            "error".to_string(),
            JsonValue::Object(vec![
                ("code".to_string(), JsonValue::from_i64(code)),
                ("message".to_string(), JsonValue::String(message.to_string())),
            ]),
        ),
    ])
    .to_json_string()
}

fn build_tools_schema() -> JsonValue {
    let mode_prop = JsonValue::Object(vec![
        ("type".to_string(), JsonValue::String("string".to_string())),
        (
            "description".to_string(),
            JsonValue::String(
                "Compression domain mode (auto-detected if omitted)".to_string(),
            ),
        ),
        (
            "enum".to_string(),
            JsonValue::Array(vec![
                JsonValue::String("auto".to_string()),
                JsonValue::String("build".to_string()),
                JsonValue::String("test".to_string()),
                JsonValue::String("json".to_string()),
                JsonValue::String("log".to_string()),
                JsonValue::String("diff".to_string()),
            ]),
        ),
    ]);

    let max_tokens_prop = JsonValue::Object(vec![
        ("type".to_string(), JsonValue::String("integer".to_string())),
        (
            "description".to_string(),
            JsonValue::String(
                "Optional hard token cap; prioritizes critical errors and file:line diagnostics"
                    .to_string(),
            ),
        ),
    ]);

    let compress_tool = JsonValue::Object(vec![
        (
            "name".to_string(),
            JsonValue::String("tokenslim_compress".to_string()),
        ),
        (
            "description".to_string(),
            JsonValue::String(
                "Compress noisy terminal logs, compiler/test outputs, stack traces, git diffs, or JSON payloads by 75-95% while preserving 100% of error diagnostics."
                    .to_string(),
            ),
        ),
        (
            "inputSchema".to_string(),
            JsonValue::Object(vec![
                ("type".to_string(), JsonValue::String("object".to_string())),
                (
                    "properties".to_string(),
                    JsonValue::Object(vec![
                        (
                            "text".to_string(),
                            JsonValue::Object(vec![
                                ("type".to_string(), JsonValue::String("string".to_string())),
                                (
                                    "description".to_string(),
                                    JsonValue::String(
                                        "Raw terminal output, test log, stack trace, diff, or JSON payload"
                                            .to_string(),
                                    ),
                                ),
                            ]),
                        ),
                        ("mode".to_string(), mode_prop.clone()),
                        ("max_tokens".to_string(), max_tokens_prop.clone()),
                        (
                            "stats".to_string(),
                            JsonValue::Object(vec![
                                ("type".to_string(), JsonValue::String("boolean".to_string())),
                                (
                                    "description".to_string(),
                                    JsonValue::String(
                                        "Include token savings summary footer (default: true)"
                                            .to_string(),
                                    ),
                                ),
                            ]),
                        ),
                    ]),
                ),
                (
                    "required".to_string(),
                    JsonValue::Array(vec![JsonValue::String("text".to_string())]),
                ),
            ]),
        ),
    ]);

    let exec_tool = JsonValue::Object(vec![
        (
            "name".to_string(),
            JsonValue::String("tokenslim_exec".to_string()),
        ),
        (
            "description".to_string(),
            JsonValue::String(
                "Execute a build, test, git, or CLI command and return its token-compressed stdout/stderr with 100% of errors preserved."
                    .to_string(),
            ),
        ),
        (
            "inputSchema".to_string(),
            JsonValue::Object(vec![
                ("type".to_string(), JsonValue::String("object".to_string())),
                (
                    "properties".to_string(),
                    JsonValue::Object(vec![
                        (
                            "command".to_string(),
                            JsonValue::Object(vec![
                                ("type".to_string(), JsonValue::String("string".to_string())),
                                (
                                    "description".to_string(),
                                    JsonValue::String(
                                        "Command string (or executable name when 'args' is supplied)"
                                            .to_string(),
                                    ),
                                ),
                            ]),
                        ),
                        (
                            "args".to_string(),
                            JsonValue::Object(vec![
                                ("type".to_string(), JsonValue::String("array".to_string())),
                                (
                                    "items".to_string(),
                                    JsonValue::Object(vec![(
                                        "type".to_string(),
                                        JsonValue::String("string".to_string()),
                                    )]),
                                ),
                                (
                                    "description".to_string(),
                                    JsonValue::String(
                                        "Optional explicit argument array (bypasses shell when non-empty)"
                                            .to_string(),
                                    ),
                                ),
                            ]),
                        ),
                        (
                            "cwd".to_string(),
                            JsonValue::Object(vec![
                                ("type".to_string(), JsonValue::String("string".to_string())),
                                (
                                    "description".to_string(),
                                    JsonValue::String("Optional working directory".to_string()),
                                ),
                            ]),
                        ),
                        ("mode".to_string(), mode_prop),
                        ("max_tokens".to_string(), max_tokens_prop),
                    ]),
                ),
                (
                    "required".to_string(),
                    JsonValue::Array(vec![JsonValue::String("command".to_string())]),
                ),
            ]),
        ),
    ]);

    let bench_tool = JsonValue::Object(vec![
        (
            "name".to_string(),
            JsonValue::String("tokenslim_bench".to_string()),
        ),
        (
            "description".to_string(),
            JsonValue::String(
                "Run TokenSlim's built-in multi-domain benchmark corpus and report token reduction percentages and error-diagnostic preservation."
                    .to_string(),
            ),
        ),
        (
            "inputSchema".to_string(),
            JsonValue::Object(vec![
                ("type".to_string(), JsonValue::String("object".to_string())),
                (
                    "properties".to_string(),
                    JsonValue::Object(vec![(
                        "format".to_string(),
                        JsonValue::Object(vec![
                            ("type".to_string(), JsonValue::String("string".to_string())),
                            (
                                "enum".to_string(),
                                JsonValue::Array(vec![
                                    JsonValue::String("markdown".to_string()),
                                    JsonValue::String("json".to_string()),
                                ]),
                            ),
                        ]),
                    )]),
                ),
            ]),
        ),
    ]);

    JsonValue::Array(vec![compress_tool, exec_tool, bench_tool])
}

#[cfg(not(target_arch = "wasm32"))]
pub fn handle_mcp_message_native(raw_json: &str) -> Option<String> {
    match dispatch_mcp_message(raw_json) {
        McpOutcome::None => None,
        McpOutcome::Response(resp) => Some(resp),
        McpOutcome::NeedsExec {
            request_json,
            command,
            args,
            cwd,
        } => {
            let mut cmd = if args.is_empty() {
                if cfg!(windows) {
                    let mut c = std::process::Command::new("cmd");
                    c.args(["/C", &command]);
                    c
                } else {
                    let mut c = std::process::Command::new("sh");
                    c.args(["-c", &command]);
                    c
                }
            } else {
                let mut c = std::process::Command::new(&command);
                c.args(&args);
                c
            };

            if let Some(dir) = cwd {
                cmd.current_dir(dir);
            }

            match cmd.output() {
                Ok(output) => {
                    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
                    let err_str = String::from_utf8_lossy(&output.stderr);
                    if !err_str.is_empty() {
                        if !combined.is_empty() && !combined.ends_with('\n') {
                            combined.push('\n');
                        }
                        combined.push_str(&err_str);
                    }
                    let code = output.status.code().unwrap_or(1);
                    Some(complete_exec_call(&request_json, &combined, code, None))
                }
                Err(err) => Some(complete_exec_call(
                    &request_json,
                    "",
                    -1,
                    Some(&err.to_string()),
                )),
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn run_stdio_server() -> std::io::Result<()> {
    use std::io::{self, BufRead, Read, Write};

    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    let mut line_buf = String::new();

    loop {
        line_buf.clear();
        let n = reader.read_line(&mut line_buf)?;
        if n == 0 {
            break;
        }
        let trimmed = line_buf.trim();
        if trimmed.is_empty() {
            continue;
        }

        // Support both standard MCP newline-delimited JSON-RPC and Content-Length framing
        if let Some(len_str) = trimmed
            .strip_prefix("Content-Length:")
            .or_else(|| trimmed.strip_prefix("content-length:"))
        {
            let content_len: usize = len_str.trim().parse().unwrap_or(0);
            // Consume remaining headers until blank line
            loop {
                line_buf.clear();
                let hn = reader.read_line(&mut line_buf)?;
                if hn == 0 || line_buf.trim().is_empty() {
                    break;
                }
            }
            if content_len > 0 {
                let mut body = vec![0u8; content_len];
                reader.read_exact(&mut body)?;
                let msg = String::from_utf8_lossy(&body);
                if let Some(resp) = handle_mcp_message_native(&msg) {
                    write!(writer, "Content-Length: {}\r\n\r\n{}", resp.len(), resp)?;
                    writer.flush()?;
                }
            }
        } else if let Some(resp) = handle_mcp_message_native(trimmed) {
            writeln!(writer, "{resp}")?;
            writer.flush()?;
        }
    }

    Ok(())
}
