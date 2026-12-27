use std::cell::RefCell;
use std::ptr::NonNull;
use std::slice;

use tokenslim_core::bench::run_benchmarks;
use tokenslim_core::budget::estimate_tokens;
use tokenslim_core::detect::detect_mode;
use tokenslim_core::json::JsonValue;
use tokenslim_core::mcp::{complete_exec_call, dispatch_mcp_message, McpOutcome};
use tokenslim_core::{compress, Mode, SlimOptions};

thread_local! {
    static RESULT_BUF: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn store_result(bytes: Vec<u8>) -> usize {
    let len = bytes.len();
    RESULT_BUF.with(|cell| {
        *cell.borrow_mut() = bytes;
    });
    len
}

/// Allocates `len` bytes in WASM linear memory for the host to write UTF-8 input.
#[no_mangle]
pub extern "C" fn ts_alloc(len: usize) -> *mut u8 {
    if len == 0 {
        return NonNull::<u8>::dangling().as_ptr();
    }
    let mut buf = Vec::<u8>::with_capacity(len);
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

/// Frees a buffer previously allocated via [`ts_alloc`].
///
/// # Safety
/// `ptr` and `cap` must match a previous call to `ts_alloc(cap)` that has not yet been freed.
#[no_mangle]
pub unsafe extern "C" fn ts_dealloc(ptr: *mut u8, cap: usize) {
    if !ptr.is_null() && cap > 0 {
        drop(unsafe { Vec::from_raw_parts(ptr, 0, cap) });
    }
}

/// Returns a pointer to the latest result buffer written by a `ts_*` call.
#[no_mangle]
pub extern "C" fn ts_result_ptr() -> *const u8 {
    RESULT_BUF.with(|cell| cell.borrow().as_ptr())
}

/// Returns the byte length of the latest result buffer.
#[no_mangle]
pub extern "C" fn ts_result_len() -> usize {
    RESULT_BUF.with(|cell| cell.borrow().len())
}

/// Compresses UTF-8 input and stores the compressed UTF-8 text in the result buffer.
/// Returns the compressed byte length.
///
/// # Safety
/// `ptr` must be valid for reads of `len` bytes (or `len == 0`).
#[no_mangle]
pub unsafe extern "C" fn ts_compress(
    ptr: *const u8,
    len: usize,
    mode_code: u32,
    max_tokens: u32,
    array_threshold: u32,
    array_keep: u32,
) -> usize {
    let input = unsafe { decode_slice(ptr, len) };
    let opts = build_opts(mode_code, max_tokens, array_threshold, array_keep);
    let res = compress(&input, &opts);
    store_result(res.text.into_bytes())
}

/// Compresses UTF-8 input and stores `{"text": ..., "stats": ...}` JSON in the result buffer.
/// Returns the JSON byte length.
///
/// # Safety
/// `ptr` must be valid for reads of `len` bytes (or `len == 0`).
#[no_mangle]
pub unsafe extern "C" fn ts_compress_json(
    ptr: *const u8,
    len: usize,
    mode_code: u32,
    max_tokens: u32,
    array_threshold: u32,
    array_keep: u32,
) -> usize {
    let input = unsafe { decode_slice(ptr, len) };
    let opts = build_opts(mode_code, max_tokens, array_threshold, array_keep);
    let res = compress(&input, &opts);
    store_result(res.to_json_value().to_json_string().into_bytes())
}

/// Estimates BPE token count for UTF-8 input.
///
/// # Safety
/// `ptr` must be valid for reads of `len` bytes (or `len == 0`).
#[no_mangle]
pub unsafe extern "C" fn ts_estimate_tokens(ptr: *const u8, len: usize) -> usize {
    let input = unsafe { decode_slice(ptr, len) };
    estimate_tokens(&input)
}

/// Auto-detects the domain mode code (`1=build, 2=test, 3=json, 4=log, 5=diff`) for UTF-8 input.
///
/// # Safety
/// `ptr` must be valid for reads of `len` bytes (or `len == 0`).
#[no_mangle]
pub unsafe extern "C" fn ts_detect_mode(ptr: *const u8, len: usize) -> u32 {
    let input = unsafe { decode_slice(ptr, len) };
    detect_mode(&input).to_code()
}

/// Runs the built-in benchmark suite and writes the JSON report to the result buffer.
#[no_mangle]
pub extern "C" fn ts_bench_json() -> usize {
    let report = run_benchmarks();
    store_result(report.to_json_value().to_json_string().into_bytes())
}

/// Dispatches a JSON-RPC 2.0 MCP message and writes either:
/// - `""` (0 bytes) for notifications,
/// - a JSON-RPC response string, or
/// - `{"__tokenslim_needs_exec":true,...}` when `tokenslim_exec` requires host process execution.
///
/// # Safety
/// `ptr` must be valid for reads of `len` bytes (or `len == 0`).
#[no_mangle]
pub unsafe extern "C" fn ts_mcp_dispatch(ptr: *const u8, len: usize) -> usize {
    let input = unsafe { decode_slice(ptr, len) };
    match dispatch_mcp_message(&input) {
        McpOutcome::None => store_result(Vec::new()),
        McpOutcome::Response(resp) => store_result(resp.into_bytes()),
        McpOutcome::NeedsExec {
            request_json,
            command,
            args,
            cwd,
        } => {
            let args_json = JsonValue::Array(args.into_iter().map(JsonValue::String).collect());
            let cwd_json = match cwd {
                Some(c) => JsonValue::String(c),
                None => JsonValue::Null,
            };
            let envelope = JsonValue::Object(vec![
                ("__tokenslim_needs_exec".to_string(), JsonValue::Bool(true)),
                ("request_json".to_string(), JsonValue::String(request_json)),
                ("command".to_string(), JsonValue::String(command)),
                ("args".to_string(), args_json),
                ("cwd".to_string(), cwd_json),
            ]);
            store_result(envelope.to_json_string().into_bytes())
        }
    }
}

/// Completes a `tokenslim_exec` MCP call after the host executes the command.
///
/// # Safety
/// `req_ptr`/`out_ptr`/`err_ptr` must each be valid for reads of their respective lengths.
#[no_mangle]
pub unsafe extern "C" fn ts_mcp_complete_exec(
    req_ptr: *const u8,
    req_len: usize,
    out_ptr: *const u8,
    out_len: usize,
    exit_code: i32,
    err_ptr: *const u8,
    err_len: usize,
) -> usize {
    let req = unsafe { decode_slice(req_ptr, req_len) };
    let out = unsafe { decode_slice(out_ptr, out_len) };
    let spawn_err = if err_len > 0 {
        Some(unsafe { decode_slice(err_ptr, err_len) })
    } else {
        None
    };
    let resp = complete_exec_call(&req, &out, exit_code, spawn_err.as_deref());
    store_result(resp.into_bytes())
}

unsafe fn decode_slice(ptr: *const u8, len: usize) -> std::borrow::Cow<'static, str> {
    if len == 0 || ptr.is_null() {
        return std::borrow::Cow::Borrowed("");
    }
    let bytes = unsafe { slice::from_raw_parts(ptr, len) };
    std::borrow::Cow::Owned(String::from_utf8_lossy(bytes).into_owned())
}

fn build_opts(
    mode_code: u32,
    max_tokens: u32,
    array_threshold: u32,
    array_keep: u32,
) -> SlimOptions {
    SlimOptions {
        mode: Mode::from_code(mode_code),
        max_tokens: if max_tokens > 0 {
            Some(max_tokens as usize)
        } else {
            None
        },
        array_slim_threshold: if array_threshold > 0 {
            array_threshold as usize
        } else {
            6
        },
        array_keep_items: if array_keep > 0 {
            array_keep as usize
        } else {
            2
        },
    }
}
