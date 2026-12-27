use crate::budget::is_critical_diagnostic_line;

/// Repetitive Log Pattern Deduplicator.
/// Fingerprints non-error log lines by masking dynamic timestamps, UUIDs, hex IDs,
/// IPv4 addresses, and latencies/numbers (while keeping HTTP 4xx/5xx error statuses distinct).
/// Never folds ERROR, FATAL, PANIC, FAIL, or file:line diagnostic lines!
pub fn deduplicate_logs(input: &str) -> String {
    let lines: Vec<&str> = input.lines().collect();
    if lines.len() < 3 {
        return input.to_string();
    }

    // Pass 1: Collapse consecutive lines sharing the exact same template fingerprint
    let mut pass1: Vec<String> = Vec::with_capacity(lines.len());
    let mut idx = 0usize;

    while idx < lines.len() {
        let line = lines[idx];
        if !can_deduplicate_line(line) {
            pass1.push(line.to_string());
            idx += 1;
            continue;
        }

        let fp = fingerprint_log_line(line);
        let mut run = 1usize;
        while idx + run < lines.len() {
            let next_line = lines[idx + run];
            if can_deduplicate_line(next_line) && fingerprint_log_line(next_line) == fp {
                run += 1;
            } else {
                break;
            }
        }

        if run >= 2 {
            pass1.push(format!("[repeated {run}x] {}", strip_redundant_ts_for_summary(line)));
        } else {
            pass1.push(line.to_string());
        }
        idx += run;
    }

    // Pass 2: Collapse interleaved repetitive structured log floods (e.g. alternating
    // healthcheck + worker heartbeat lines) between error/diagnostic milestones!
    let mut out: Vec<String> = Vec::with_capacity(pass1.len());
    let mut window: Vec<(String, String, usize)> = Vec::new(); // (fingerprint, sample_line, count)

    for line in pass1 {
        let ( existing_mult, raw_sample ) = parse_existing_repeat(&line);
        if existing_mult == 1 && !is_structured_routine_log(raw_sample) {
            flush_log_window(&mut window, &mut out);
            out.push(line);
            continue;
        }

        if !can_deduplicate_line(raw_sample) {
            flush_log_window(&mut window, &mut out);
            out.push(line);
            continue;
        }

        let fp = fingerprint_log_line(raw_sample);
        if let Some(entry) = window.iter_mut().find(|(k, _, _)| *k == fp) {
            entry.2 += existing_mult;
        } else {
            window.push((fp, raw_sample.to_string(), existing_mult));
            if window.len() > 16 {
                // Keep chronological clarity if many distinct log templates appear
                let ( _, sample, count ) = window.remove(0);
                emit_window_entry(&sample, count, &mut out);
            }
        }
    }
    flush_log_window(&mut window, &mut out);

    // Pass 3: Normalize excessive blank lines (max 1 consecutive blank line)
    let mut final_out = String::with_capacity(input.len().min(out.len() * 64 + 16));
    let mut prev_blank = false;
    for (i, line) in out.iter().enumerate() {
        let blank = line.trim().is_empty();
        if blank && prev_blank {
            continue;
        }
        if i > 0 {
            final_out.push('\n');
        }
        final_out.push_str(line);
        prev_blank = blank;
    }

    final_out
}

fn flush_log_window(window: &mut Vec<(String, String, usize)>, out: &mut Vec<String>) {
    for (_, sample, count) in window.drain(..) {
        emit_window_entry(&sample, count, out);
    }
}

fn emit_window_entry(sample: &str, count: usize, out: &mut Vec<String>) {
    if count >= 2 {
        out.push(format!(
            "[repeated {count}x] {}",
            strip_redundant_ts_for_summary(sample)
        ));
    } else {
        out.push(sample.to_string());
    }
}

fn parse_existing_repeat(line: &str) -> (usize, &str) {
    if let Some(rest) = line.strip_prefix("[repeated ") {
        if let Some(end) = rest.find("x] ") {
            if let Ok(n) = rest[..end].parse::<usize>() {
                return (n, &rest[end + 3..]);
            }
        }
    }
    (1, line)
}

fn can_deduplicate_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.len() < 8 {
        return false;
    }
    if trimmed.starts_with("[TokenSlim:")
        || trimmed.starts_with("... [")
        || trimmed.starts_with("at ")
        || trimmed.starts_with("File \"")
        || trimmed.starts_with('|')
        || trimmed.starts_with("===")
        || trimmed.starts_with("---")
        || trimmed.starts_with("+++")
        || trimmed.starts_with("@@ ")
    {
        return false;
    }

    // Never deduplicate errors, warnings with diagnostics, HTTP 5xx, panics, or file:line spans
    if is_critical_diagnostic_line(trimmed) {
        return false;
    }

    let upper = trimmed.to_ascii_uppercase();
    !(upper.contains("ERROR")
        || upper.contains("FATAL")
        || upper.contains("PANIC")
        || upper.contains("CRITICAL")
        || upper.contains("WARN")
        || upper.contains(" 500 ")
        || upper.contains(" 502 ")
        || upper.contains(" 503 ")
        || upper.contains(" 504 ")
        || upper.contains("STATUS=5"))
}

fn is_structured_routine_log(line: &str) -> bool {
    let t = line.trim_start();
    if !can_deduplicate_line(t) {
        return false;
    }
    // Check if it starts with an ISO date/time, bracketed timestamp/level, or routine log level
    let starts_with_ts = t.len() >= 10
        && t.as_bytes()[0].is_ascii_digit()
        && t.as_bytes()[1].is_ascii_digit()
        && (t.as_bytes()[2] == b':' || (t.as_bytes()[4] == b'-' || t.as_bytes()[4] == b'/'));

    starts_with_ts
        || t.starts_with("INFO ")
        || t.starts_with("INFO\t")
        || t.starts_with("[INFO]")
        || t.starts_with("DEBUG ")
        || t.starts_with("[DEBUG]")
        || t.starts_with("TRACE ")
        || t.starts_with("[TRACE]")
        || t.starts_with("GET /")
        || t.starts_with("POST /")
}

fn strip_redundant_ts_for_summary(line: &str) -> &str {
    let t = line.trim();
    // Strip leading ISO-8601 timestamp like `2026-12-21T17:20:01.412Z ` when summarizing repeats
    if t.len() > 22
        && t.as_bytes()[4] == b'-'
        && t.as_bytes()[7] == b'-'
        && (t.as_bytes()[10] == b'T' || t.as_bytes()[10] == b' ')
    {
        if let Some(space_idx) = t[19..].find(' ') {
            let after = t[19 + space_idx..].trim_start();
            if !after.is_empty() {
                return after;
            }
        }
    }
    t
}

/// Masks timestamps, UUIDs, hex hashes, IP addresses, and variable numbers into canonical placeholders.
pub fn fingerprint_log_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let bytes = line.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_alphanumeric() {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric()
                    || matches!(bytes[i], b'-' | b':' | b'.' | b'_'))
            {
                i += 1;
            }
            let token = &line[start..i];
            normalize_token(token, &mut out);
        } else if b.is_ascii_whitespace() {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            out.push(' ');
        } else {
            let ch = line[i..].chars().next().unwrap_or(' ');
            out.push(ch);
            i += ch.len_utf8();
        }
    }

    out
}

fn normalize_token(token: &str, out: &mut String) {
    // 1. UUID (8-4-4-4-12) or prefixed UUID like `req-8f3a9c12-...`
    if contains_uuid_like(token) {
        out.push_str("<UUID>");
        return;
    }

    // 2. Timestamp (`2026-12-21T17:20:01.412Z` or `17:20:01.412`)
    if looks_like_timestamp(token) {
        out.push_str("<TS>");
        return;
    }

    // 3. IPv4 (`10.0.1.24` or `10.0.1.24:8080`)
    if looks_like_ipv4(token) {
        out.push_str("<IP>");
        return;
    }

    // 4. Preserve HTTP 4xx/5xx status codes distinct so errors never merge with 200 OK
    if token.len() == 3 && token.bytes().all(|b| b.is_ascii_digit()) {
        if let Ok(code) = token.parse::<u16>() {
            if (100..=599).contains(&code) {
                out.push_str(token);
                return;
            }
        }
    }

    // 5. Pure number or number + unit (`1.4ms`, `240KB`, `42`, `99.1%`)
    if looks_like_number_or_metric(token) {
        out.push_str("<N>");
        return;
    }

    // 6. Long hex string (>= 8 hex chars, or `0x...`)
    if token.starts_with("0x") && token.len() > 4 && token[2..].bytes().all(|b| b.is_ascii_hexdigit())
        || (token.len() >= 8 && token.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        out.push_str("<HEX>");
        return;
    }

    // 7. Key=Value or prefix-id like `worker-14`, `req_99812`
    if let Some(pos) = token.rfind(['-', '_', '=']) {
        let suffix = &token[pos + 1..];
        if !suffix.is_empty()
            && (looks_like_number_or_metric(suffix)
                || (suffix.len() >= 6 && suffix.bytes().all(|b| b.is_ascii_hexdigit())))
        {
            out.push_str(&token[..=pos]);
            out.push_str("<ID>");
            return;
        }
    }

    out.push_str(token);
}

fn contains_uuid_like(token: &str) -> bool {
    let parts: Vec<&str> = token.split('-').collect();
    if parts.len() >= 5 {
        for win in parts.windows(5) {
            if win[0].len() == 8
                && win[1].len() == 4
                && win[2].len() == 4
                && win[3].len() == 4
                && win[4].len() >= 12
                && win
                    .iter()
                    .all(|p| p.bytes().take(12).all(|b| b.is_ascii_hexdigit()))
            {
                return true;
            }
        }
    }
    false
}

fn looks_like_timestamp(token: &str) -> bool {
    let digits = token.bytes().filter(|b| b.is_ascii_digit()).count();
    let colons = token.bytes().filter(|&b| b == b':').count();
    let dashes = token.bytes().filter(|&b| b == b'-').count();
    (colons >= 2 && digits >= 6) || (dashes >= 2 && digits >= 8 && token.len() >= 10)
}

fn looks_like_ipv4(token: &str) -> bool {
    let host = token.split(':').next().unwrap_or(token);
    let octets: Vec<&str> = host.split('.').collect();
    octets.len() == 4
        && octets
            .iter()
            .all(|o| !o.is_empty() && o.len() <= 3 && o.bytes().all(|b| b.is_ascii_digit()))
}

fn looks_like_number_or_metric(token: &str) -> bool {
    let bytes = token.as_bytes();
    if bytes.is_empty() || !bytes[0].is_ascii_digit() {
        return false;
    }
    let mut i = 0usize;
    while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
        i += 1;
    }
    let unit = &token[i..];
    unit.is_empty()
        || matches!(
            unit,
            "ms" | "s" | "us" | "ns" | "m" | "h" | "B" | "KB" | "MB" | "GB" | "kB" | "MiB"
        )
}
