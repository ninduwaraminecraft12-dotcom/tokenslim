//! BPE-calibrated token estimator & strict `--max-tokens` budget enforcer.

pub fn estimate_tokens(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }

    let bytes = text.as_bytes();
    let mut tokens = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];

        // Leading single space often merges into the next word/symbol in BPE tokenizers
        if b == b' ' && i + 1 < bytes.len() && bytes[i + 1] != b' ' && bytes[i + 1] != b'\n' {
            i += 1;
            continue;
        }

        if b.is_ascii_whitespace() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            let ws_len = i - start;
            tokens += ws_len.div_ceil(4);
        } else if b.is_ascii_alphanumeric() || b == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word_len = i - start;
            tokens += word_len.div_ceil(4);
        } else if b < 0x80 {
            let start = i;
            while i < bytes.len()
                && bytes[i] < 0x80
                && !bytes[i].is_ascii_whitespace()
                && !bytes[i].is_ascii_alphanumeric()
                && bytes[i] != b'_'
            {
                i += 1;
            }
            let punct_len = i - start;
            tokens += punct_len.div_ceil(2);
        } else {
            // Multi-byte UTF-8 run
            let start = i;
            while i < bytes.len() && bytes[i] >= 0x80 {
                i += 1;
            }
            let utf8_bytes = i - start;
            tokens += utf8_bytes.div_ceil(2);
        }
    }

    tokens.max(1)
}

/// Enforces a hard token budget while prioritizing error blocks, file:line locations,
/// summary headers, and head/tail context.
pub fn enforce_token_budget(text: &str, max_tokens: usize) -> (String, bool) {
    if max_tokens == 0 {
        return (String::new(), !text.is_empty());
    }

    let current = estimate_tokens(text);
    if current <= max_tokens {
        return (text.to_string(), false);
    }

    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= 1 {
        return (truncate_single_blob(text, max_tokens), true);
    }

    // Score every line by diagnostic importance:
    // 4 = critical error / failed assertion / file:line diagnostic span
    // 3 = +/- 2 neighbor context lines around a priority-4 error line
    // 2 = [TokenSlim: ...] summary lines & final exit/result tail lines
    // 1 = opening head lines (first 3) & closing tail lines (last 4)
    // 0 = remaining body lines
    let n = lines.len();
    let mut scores = vec![0u8; n];

    for (idx, line) in lines.iter().enumerate() {
        if is_critical_diagnostic_line(line) {
            scores[idx] = 4;
        } else if line.trim_start().starts_with("[TokenSlim:") {
            scores[idx] = 2;
        }
    }

    for idx in 0..n {
        if scores[idx] == 4 {
            let start = idx.saturating_sub(1);
            let end = (idx + 3).min(n);
            for neighbor in &mut scores[start..end] {
                if *neighbor < 3 {
                    *neighbor = 3;
                }
            }
        }
    }

    for score in scores.iter_mut().take(3.min(n)) {
        if *score < 1 {
            *score = 1;
        }
    }
    for (offset, score) in scores.iter_mut().rev().take(4.min(n)).enumerate() {
        let tier = if offset < 2 { 2 } else { 1 };
        if *score < tier {
            *score = tier;
        }
    }

    // Order candidate line indices by priority tier descending, preserving reading order within tiers
    let mut candidates: Vec<usize> = (0..n).collect();
    candidates.sort_by(|&a, &b| scores[b].cmp(&scores[a]).then_with(|| a.cmp(&b)));

    let line_tokens: Vec<usize> = lines.iter().map(|l| estimate_tokens(l) + 1).collect();
    let marker_overhead = 14usize;
    let target_budget = max_tokens.saturating_sub(marker_overhead).max(1);

    let mut selected = vec![false; n];
    let mut used_tokens = 0usize;

    for idx in candidates {
        let cost = line_tokens[idx];
        if used_tokens + cost <= target_budget {
            selected[idx] = true;
            used_tokens += cost;
        }
    }

    // Ensure at least the single highest-priority line is represented (sliced if huge)
    if !selected.iter().any(|&s| s) {
        let best_idx = (0..n).max_by_key(|&i| scores[i]).unwrap_or(0);
        return (truncate_single_blob(lines[best_idx], max_tokens), true);
    }

    // Assemble selected lines with omission markers for skipped spans
    let mut assembled = build_selected_output(&lines, &selected);

    // Final strict verification loop: drop lowest-priority selected lines if gap markers pushed us slightly over
    while estimate_tokens(&assembled) > max_tokens {
        // Find lowest-priority selected line (prefer dropping from middle/end of lowest tier)
        let drop_candidate = (0..n)
            .filter(|&i| selected[i])
            .min_by(|&a, &b| scores[a].cmp(&scores[b]).then_with(|| b.cmp(&a)));

        match drop_candidate {
            Some(idx) if selected.iter().filter(|&&s| s).count() > 1 => {
                selected[idx] = false;
                assembled = build_selected_output(&lines, &selected);
            }
            _ => {
                assembled = truncate_single_blob(&assembled, max_tokens);
                break;
            }
        }
    }

    (assembled, true)
}

fn build_selected_output(lines: &[&str], selected: &[bool]) -> String {
    let mut out = String::new();
    let mut i = 0usize;
    while i < lines.len() {
        if selected[i] {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(lines[i]);
            i += 1;
        } else {
            let gap_start = i;
            while i < lines.len() && !selected[i] {
                i += 1;
            }
            let omitted = i - gap_start;
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&format!("... [TokenSlim: +{omitted} lines omitted for budget] ..."));
        }
    }
    out
}

fn truncate_single_blob(text: &str, max_tokens: usize) -> String {
    if estimate_tokens(text) <= max_tokens {
        return text.to_string();
    }

    let marker = " ... [truncated] ... ";
    let marker_tokens = estimate_tokens(marker);
    if max_tokens <= marker_tokens + 2 {
        // Ultra-small budget: keep clean prefix chars fitting max_tokens
        let mut end = (max_tokens * 4).min(text.len());
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        while end > 0 && estimate_tokens(&text[..end]) > max_tokens {
            end -= 1;
            while end > 0 && !text.is_char_boundary(end) {
                end -= 1;
            }
        }
        return text[..end].to_string();
    }

    // Check if there is an error locus in the blob so we include it!
    let lower = text.to_ascii_lowercase();
    let error_pos = lower
        .find("\"error\"")
        .or_else(|| lower.find("error"))
        .or_else(|| lower.find("failed"))
        .or_else(|| lower.find("panic"));

    let approx_chars = max_tokens.saturating_sub(marker_tokens) * 3;

    if let Some(pos) = error_pos {
        // Keep a small head + error window
        let head_budget = (approx_chars / 3).max(12).min(text.len());
        let mut head_end = head_budget;
        while head_end > 0 && !text.is_char_boundary(head_end) {
            head_end -= 1;
        }

        if pos >= head_end {
            let mut win_start = pos.saturating_sub(24).max(head_end);
            while win_start < text.len() && !text.is_char_boundary(win_start) {
                win_start += 1;
            }
            let mut win_end = (win_start + (approx_chars * 2 / 3).max(24)).min(text.len());
            while win_end > win_start && !text.is_char_boundary(win_end) {
                win_end -= 1;
            }

            let mut candidate = format!("{}{}{}", &text[..head_end], marker, &text[win_start..win_end]);
            while estimate_tokens(&candidate) > max_tokens && win_end > win_start + 8 {
                win_end = win_end.saturating_sub(12);
                while win_end > win_start && !text.is_char_boundary(win_end) {
                    win_end -= 1;
                }
                if head_end > 16 {
                    head_end = head_end.saturating_sub(8);
                    while head_end > 0 && !text.is_char_boundary(head_end) {
                        head_end -= 1;
                    }
                }
                candidate = format!("{}{}{}", &text[..head_end], marker, &text[win_start..win_end]);
            }
            if estimate_tokens(&candidate) <= max_tokens {
                return candidate;
            }
        }
    }

    // Standard head + tail char slice with exact budget shrink
    let mut head_end = ((approx_chars * 7) / 10).min(text.len());
    while head_end > 0 && !text.is_char_boundary(head_end) {
        head_end -= 1;
    }
    let tail_chars = (approx_chars * 3) / 10;
    let mut tail_start = text.len().saturating_sub(tail_chars).max(head_end);
    while tail_start < text.len() && !text.is_char_boundary(tail_start) {
        tail_start += 1;
    }

    let mut candidate = format!("{}{}{}", &text[..head_end], marker, &text[tail_start..]);
    while estimate_tokens(&candidate) > max_tokens && head_end > 4 {
        head_end = (head_end * 4) / 5;
        while head_end > 0 && !text.is_char_boundary(head_end) {
            head_end -= 1;
        }
        let new_tail_len = (text.len() - tail_start) * 4 / 5;
        tail_start = text.len().saturating_sub(new_tail_len).max(head_end);
        while tail_start < text.len() && !text.is_char_boundary(tail_start) {
            tail_start += 1;
        }
        candidate = format!("{}{}{}", &text[..head_end], marker, &text[tail_start..]);
    }
    candidate
}

pub fn is_critical_diagnostic_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return false;
    }

    if trimmed.starts_with("--> ")
        || trimmed.starts_with("error[")
        || trimmed.starts_with("error:")
        || trimmed.starts_with("Error:")
        || trimmed.starts_with("E   ")
        || trimmed.starts_with("FAIL ")
        || trimmed.starts_with("FAILED ")
        || trimmed.starts_with("--- FAIL:")
        || trimmed.starts_with("● ")
        || trimmed.starts_with("✕ ")
        || trimmed.starts_with("× ")
        || trimmed.starts_with("Expected:")
        || trimmed.starts_with("Received:")
        || trimmed.starts_with("Caused by:")
        || trimmed.starts_with("Traceback (most recent call last):")
    {
        return true;
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("error")
        || lower.contains("failed")
        || lower.contains("panic")
        || lower.contains("fatal")
        || lower.contains("assertion")
        || lower.contains("exception")
    {
        return true;
    }

    contains_file_line_span(trimmed)
}

pub fn contains_file_line_span(line: &str) -> bool {
    const EXTS: [&str; 14] = [
        ".rs:", ".ts:", ".tsx:", ".js:", ".jsx:", ".mjs:", ".cjs:", ".py:", ".go:", ".java:",
        ".kt:", ".c:", ".cpp:", ".h:",
    ];
    for ext in EXTS {
        if let Some(pos) = line.find(ext) {
            let after = &line[pos + ext.len()..];
            if after.bytes().next().is_some_and(|b| b.is_ascii_digit()) {
                return true;
            }
        }
    }
    // Python style: File "foo.py", line 42
    line.contains("File \"") && line.contains("\", line ")
}
