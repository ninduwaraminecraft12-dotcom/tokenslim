/// Strips ANSI escape sequences, backspace overstrikes, carriage-return (`\r`)
/// progress bar overwrites, and standalone transient progress bar / spinner lines.
pub struct CleanReport {
    pub text: String,
    pub stripped_ansi: usize,
    pub collapsed_progress: usize,
}

pub fn strip_ansi_and_progress(input: &str) -> CleanReport {
    // Pass 1: Strip ANSI escape codes & BEL/BS control noise while preserving \r and \n
    let (no_ansi, stripped_ansi) = strip_ansi_codes(input);

    // Pass 2: Handle CRLF vs bare \r overwrites and filter transient progress bars
    let mut out = String::with_capacity(no_ansi.len());
    let mut collapsed_progress = 0usize;

    let normalized = no_ansi.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();

    for (idx, raw_line) in lines.iter().enumerate() {
        let resolved = if raw_line.contains('\r') {
            let segments: Vec<&str> = raw_line.split('\r').collect();
            let overwrites = segments.len().saturating_sub(1);
            collapsed_progress += overwrites;
            // Terminal carriage return keeps the last non-empty overwrite segment;
            // if the final segment is empty/spaces after a progress bar, check if cleared.
            let last = segments.last().copied().unwrap_or("");
            if last.trim().is_empty() {
                // Transient line was cleared via `\r   \r` or `\r\x1b[2K`
                if segments.iter().any(|s| is_transient_progress_line(s.trim())) {
                    continue;
                }
                segments
                    .iter()
                    .rev()
                    .find(|s| !s.trim().is_empty())
                    .copied()
                    .unwrap_or("")
            } else {
                last
            }
        } else {
            *raw_line
        };

        let trimmed_end = resolved.trim_end_matches([' ', '\t']);
        if is_transient_progress_line(trimmed_end.trim()) {
            collapsed_progress += 1;
            continue;
        }

        out.push_str(trimmed_end);
        if idx + 1 < lines.len() {
            out.push('\n');
        }
    }

    CleanReport {
        text: out,
        stripped_ansi,
        collapsed_progress,
    }
}

pub fn strip_ansi_codes(input: &str) -> (String, usize) {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut count = 0usize;
    let mut i = 0usize;
    let mut chunk_start = 0usize;

    while i < bytes.len() {
        match bytes[i] {
            0x1B => {
                if chunk_start < i {
                    out.push_str(&input[chunk_start..i]);
                }
                count += 1;
                i += 1;
                if i < bytes.len() {
                    match bytes[i] {
                        b'[' => {
                            // CSI: ESC [ params intermediates final(0x40..=0x7E)
                            i += 1;
                            while i < bytes.len() && (0x20..=0x3F).contains(&bytes[i]) {
                                i += 1;
                            }
                            if i < bytes.len() && (0x40..=0x7E).contains(&bytes[i]) {
                                i += 1;
                            }
                        }
                        b']' => {
                            // OSC: ESC ] ... BEL(0x07) or ST(ESC \)
                            i += 1;
                            while i < bytes.len() {
                                if bytes[i] == 0x07 {
                                    i += 1;
                                    break;
                                }
                                if bytes[i] == 0x1B && i + 1 < bytes.len() && bytes[i + 1] == b'\\'
                                {
                                    i += 2;
                                    break;
                                }
                                i += 1;
                            }
                        }
                        b'(' | b')' | b'*' | b'+' => {
                            i += 1;
                            if i < bytes.len() {
                                i += 1;
                            }
                        }
                        0x40..=0x5F => {
                            i += 1;
                        }
                        _ => {}
                    }
                }
                chunk_start = i;
            }
            0x07 => {
                // BEL
                if chunk_start < i {
                    out.push_str(&input[chunk_start..i]);
                }
                count += 1;
                i += 1;
                chunk_start = i;
            }
            0x08 => {
                // Backspace overstrike
                if chunk_start < i {
                    out.push_str(&input[chunk_start..i]);
                }
                out.pop();
                count += 1;
                i += 1;
                chunk_start = i;
            }
            _ => {
                i += 1;
            }
        }
    }

    if chunk_start < bytes.len() {
        out.push_str(&input[chunk_start..]);
    }

    (out, count)
}

fn is_transient_progress_line(trimmed: &str) -> bool {
    if trimmed.is_empty() {
        return false;
    }

    // Never strip any line mentioning errors, warnings, or failures
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("error")
        || lower.contains("fail")
        || lower.contains("warn")
        || lower.contains("panic")
        || lower.contains("fatal")
        || lower.contains("exception")
    {
        return false;
    }

    // Braille / Unicode CLI spinners (ora, indicatif, npm, cargo, vitest)
    let first_char = trimmed.chars().next().unwrap_or(' ');
    if matches!(
        first_char,
        '⠋' | '⠙' | '⠹' | '⠸' | '⠼' | '⠴' | '⠦' | '⠧' | '⠇' | '⠏' | '⠁' | '⠂' | '⠄' | '◐' | '◓' | '◑' | '◒'
    ) {
        return true;
    }

    // ASCII / Unicode progress bars like `[====>    ] 45%` or `Building [===>  ] 14/88`
    // or `[########........] 50%` or `████░░░░ 62%`
    if contains_ascii_progress_bar(trimmed) || contains_block_progress_bar(trimmed) {
        return true;
    }

    // Git / npm / pip / curl progress percentage updates
    if (lower.starts_with("receiving objects:")
        || lower.starts_with("resolving deltas:")
        || lower.starts_with("compressing objects:")
        || lower.starts_with("counting objects:")
        || lower.starts_with("downloading ")
        || lower.starts_with("extracting "))
        && trimmed.contains('%')
    {
        return true;
    }

    false
}

fn contains_ascii_progress_bar(line: &str) -> bool {
    let Some(open) = line.find('[') else {
        return false;
    };
    let rest = &line[open + 1..];
    let Some(close_rel) = rest.find(']') else {
        return false;
    };
    if !(4..=80).contains(&close_rel) {
        return false;
    }
    let bar = &rest[..close_rel];
    let mut bar_chars = 0usize;
    let mut eq_or_hash = 0usize;
    for ch in bar.chars() {
        match ch {
            '=' | '#' | '>' | '-' | '.' | ' ' => {
                bar_chars += 1;
                if matches!(ch, '=' | '#' | '>') {
                    eq_or_hash += 1;
                }
            }
            _ => return false,
        }
    }
    bar_chars >= 5 && (eq_or_hash >= 1 || rest[close_rel + 1..].contains('%'))
}

fn contains_block_progress_bar(line: &str) -> bool {
    let block_count = line
        .chars()
        .filter(|c| matches!(c, '█' | '▓' | '▒' | '░' | '━' | '─'))
        .count();
    block_count >= 6 && (line.contains('%') || line.contains('/'))
}
