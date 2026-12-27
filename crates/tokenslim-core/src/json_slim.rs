use crate::ansi::strip_ansi_and_progress;
use crate::build_test::compress_build_and_test;
use crate::json::{parse_json, JsonValue};
use crate::log_dedup::deduplicate_logs;
use crate::stacktrace::fold_stack_traces;
use crate::SlimOptions;

/// Smart JSON Array & Schema Compactor.
/// Truncates large homogeneous arrays down to the first `keep` representative items,
/// preserves 100% of items containing error/failure indicators, appends a crisp
/// schema + keys summary string, compacts large embedded multi-line log strings,
/// and serializes valid compact RFC 8259 JSON.
pub fn compress_json_payload(input: &str, opts: &SlimOptions) -> Option<String> {
    let parsed = match parse_json(input.trim()) {
        Ok(v) => v,
        Err(_) => {
            let cleaned = strip_ansi_and_progress(input);
            parse_json(cleaned.text.trim()).ok()?
        }
    };

    let slimmed = slim_value(&parsed, opts, 0);
    Some(slimmed.to_json_string())
}

fn slim_value(val: &JsonValue, opts: &SlimOptions, depth: usize) -> JsonValue {
    if depth > 64 {
        return val.clone();
    }

    match val {
        JsonValue::Object(entries) => {
            let mut out = Vec::with_capacity(entries.len());
            for (k, v) in entries {
                out.push((k.clone(), slim_field_value(k, v, opts, depth + 1)));
            }
            JsonValue::Object(out)
        }
        JsonValue::Array(items) => slim_array(items, opts, depth + 1),
        JsonValue::String(s) => slim_large_string(s, false),
        _ => val.clone(),
    }
}

fn slim_field_value(
    key: &str,
    val: &JsonValue,
    opts: &SlimOptions,
    depth: usize,
) -> JsonValue {
    let is_error_key = is_error_key_name(key);
    if let JsonValue::String(s) = val {
        return slim_large_string(s, is_error_key);
    }
    slim_value(val, opts, depth)
}

fn slim_large_string(s: &str, is_error_field: bool) -> JsonValue {
    if s.len() > 500 && s.contains('\n') {
        let cleaned = strip_ansi_and_progress(s);
        let step1 = compress_build_and_test(&cleaned.text);
        let step2 = fold_stack_traces(&step1);
        let step3 = deduplicate_logs(&step2);
        return JsonValue::String(step3);
    }
    if !is_error_field && s.len() > 800 && !s.to_ascii_lowercase().contains("error") {
        let mut cut = 320;
        while cut > 0 && !s.is_char_boundary(cut) {
            cut -= 1;
        }
        let omitted = s.len() - cut;
        return JsonValue::String(format!("{}... [+{omitted} chars]", &s[..cut]));
    }
    JsonValue::String(s.to_string())
}

fn slim_array(items: &[JsonValue], opts: &SlimOptions, depth: usize) -> JsonValue {
    let threshold = opts.array_slim_threshold.max(4);
    let keep = opts.array_keep_items.max(1);

    if items.len() <= threshold {
        let mapped = items
            .iter()
            .map(|item| slim_value(item, opts, depth))
            .collect();
        return JsonValue::Array(mapped);
    }

    // Case 1: Array of Objects (homogeneous API lists, logs, records, events)
    let obj_count = items.iter().filter(|v| matches!(v, JsonValue::Object(_))).count();
    if obj_count * 4 >= items.len() * 3 {
        let mut result: Vec<JsonValue> = Vec::new();
        // Always keep first `keep` representative items
        let head_count = keep.min(items.len());
        for item in &items[..head_count] {
            result.push(slim_value(item, opts, depth));
        }

        // Scan remaining items: preserve 100% of items containing error / failure states!
        let mut omitted_count = 0usize;
        let mut schema_fields: Vec<(String, &'static str)> = Vec::new();

        for item in &items[head_count..] {
            if is_error_or_failed_item(item, 0) {
                result.push(slim_value(item, opts, depth));
            } else {
                omitted_count += 1;
                if let JsonValue::Object(entries) = item {
                    for (k, v) in entries {
                        if !schema_fields.iter().any(|(ek, _)| ek == k) && schema_fields.len() < 16
                        {
                            schema_fields.push((k.clone(), v.type_name()));
                        }
                    }
                }
            }
        }

        if omitted_count > 0 {
            let keys_list: Vec<&str> = schema_fields.iter().map(|(k, _)| k.as_str()).collect();
            let schema_desc: Vec<String> = schema_fields
                .iter()
                .map(|(k, t)| format!("{k}:{t}"))
                .collect();
            let summary = format!(
                "... ({omitted_count} more items, keys: [{}], schema: {{{}}})",
                keys_list.join(", "),
                schema_desc.join(", ")
            );
            result.push(JsonValue::String(summary));
        }

        return JsonValue::Array(result);
    }

    // Case 2: Large numeric vector (e.g. embeddings or time-series arrays)
    let num_count = items.iter().filter(|v| matches!(v, JsonValue::Number(_))).count();
    if num_count == items.len() && items.len() > 12 {
        let mut min_v = f64::INFINITY;
        let mut max_v = f64::NEG_INFINITY;
        for item in items {
            if let Some(n) = item.as_f64() {
                min_v = min_v.min(n);
                max_v = max_v.max(n);
            }
        }
        let mut result: Vec<JsonValue> = items[..3].to_vec();
        let omitted = items.len() - 3;
        result.push(JsonValue::String(format!(
            "... ({omitted} more numbers, range: [{min_v}..{max_v}])"
        )));
        return JsonValue::Array(result);
    }

    // Case 3: Large string / mixed primitive array
    if items.len() > 12 {
        let mut result: Vec<JsonValue> = items[..3]
            .iter()
            .map(|v| slim_value(v, opts, depth))
            .collect();
        let mut omitted = 0usize;
        for item in &items[3..] {
            if is_error_or_failed_item(item, 0) {
                result.push(slim_value(item, opts, depth));
            } else {
                omitted += 1;
            }
        }
        if omitted > 0 {
            result.push(JsonValue::String(format!("... ({omitted} more items)")));
        }
        return JsonValue::Array(result);
    }

    JsonValue::Array(
        items
            .iter()
            .map(|item| slim_value(item, opts, depth))
            .collect(),
    )
}

fn is_error_key_name(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    lower.contains("error")
        || lower == "err"
        || lower.ends_with("_err")
        || lower.contains("failed")
        || lower.contains("failure")
        || lower.contains("exception")
        || lower.contains("traceback")
        || lower.contains("panic")
        || lower.contains("fatal")
}

/// Returns true if a JSON item carries an active error, failure status, or HTTP 4xx/5xx error code.
/// Carefully ignores benign null/false/empty placeholders like `"error": null` or `"failed": false`!
fn is_error_or_failed_item(val: &JsonValue, depth: usize) -> bool {
    if depth > 4 {
        return false;
    }

    match val {
        JsonValue::String(s) => {
            let lower = s.to_ascii_lowercase();
            lower.contains("error")
                || lower.contains("failed")
                || lower.contains("exception")
                || lower.contains("panic")
                || lower.contains("fatal")
        }
        JsonValue::Object(entries) => {
            for (k, v) in entries {
                let k_low = k.to_ascii_lowercase();

                // 1. Explicit error/failure key with a non-empty, truthy error value
                if is_error_key_name(&k_low) && is_truthy_error_value(v) {
                    return true;
                }

                // 2. Status / level / state / outcome string indicating failure or error
                if matches!(
                    k_low.as_str(),
                    "status" | "state" | "result" | "outcome" | "level" | "severity" | "health"
                ) {
                    if let Some(s) = v.as_str() {
                        let s_low = s.to_ascii_lowercase();
                        if s_low == "error"
                            || s_low == "err"
                            || s_low == "fail"
                            || s_low == "failed"
                            || s_low == "failure"
                            || s_low == "fatal"
                            || s_low == "panic"
                            || s_low == "critical"
                            || s_low == "crashed"
                            || s_low == "timeout"
                            || s_low == "unhealthy"
                            || s_low.contains("error")
                            || s_low.contains("fail")
                        {
                            return true;
                        }
                    }
                }

                // 3. HTTP status code 400..=599 or non-zero exitCode
                if matches!(
                    k_low.as_str(),
                    "status" | "status_code" | "statuscode" | "http_status" | "code"
                ) {
                    if let Some(code) = v.as_i64() {
                        if (400..=599).contains(&code) {
                            return true;
                        }
                    }
                }
                if matches!(k_low.as_str(), "exit_code" | "exitcode") {
                    if let Some(code) = v.as_i64() {
                        if code != 0 {
                            return true;
                        }
                    }
                }

                // 4. Check nested sub-objects / arrays (e.g. `{"result": {"error": "boom"}}`)
                if matches!(v, JsonValue::Object(_) | JsonValue::Array(_))
                    && is_error_or_failed_item(v, depth + 1)
                {
                    return true;
                }
            }
            false
        }
        JsonValue::Array(arr) => arr.iter().any(|item| is_error_or_failed_item(item, depth + 1)),
        _ => false,
    }
}

fn is_truthy_error_value(val: &JsonValue) -> bool {
    match val {
        JsonValue::Null => false,
        JsonValue::Bool(b) => *b,
        JsonValue::Number(n) => n != "0" && n != "0.0",
        JsonValue::String(s) => {
            let t = s.trim();
            !t.is_empty() && !t.eq_ignore_ascii_case("none") && !t.eq_ignore_ascii_case("false")
        }
        JsonValue::Array(a) => !a.is_empty(),
        JsonValue::Object(o) => !o.is_empty(),
    }
}
