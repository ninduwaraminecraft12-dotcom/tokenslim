//! Stack-Trace Frame Folder.
//! Collapses deep runtime/framework internal frames (`node:internal/...`, `std::rt::...`,
//! `/rustc/...`, `jdk.internal...`, `_pytest/...`) and recursive frame loops (`... [repeated 48x]`)
//! while preserving top frames, root-cause user frames, and all user `file:line` locations.

#[derive(Clone, Debug)]
struct FrameUnit {
    raw_lines: Vec<String>,
    norm_key: String,
    short_label: String,
    indent: String,
    is_internal: bool,
    is_python: bool,
}

pub fn fold_stack_traces(input: &str) -> String {
    let lines: Vec<&str> = input.lines().collect();
    if lines.len() < 4 {
        return input.to_string();
    }

    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut i = 0usize;

    while i < lines.len() {
        if let Some((first_frame, next_idx)) = parse_frame_unit(&lines, i) {
            let mut frames = vec![first_frame];
            let mut cursor = next_idx;
            while cursor < lines.len() {
                if let Some((frame, after)) = parse_frame_unit(&lines, cursor) {
                    frames.push(frame);
                    cursor = after;
                } else {
                    break;
                }
            }

            if frames.len() >= 3 {
                let folded = fold_frame_sequence(frames);
                out.extend(folded);
            } else {
                for f in frames {
                    out.extend(f.raw_lines);
                }
            }
            i = cursor;
        } else {
            out.push(lines[i].to_string());
            i += 1;
        }
    }

    out.join("\n")
}

fn parse_frame_unit(lines: &[&str], idx: usize) -> Option<(FrameUnit, usize)> {
    let line = lines[idx];
    let trimmed = line.trim_start();
    let indent_len = line.len() - trimmed.len();
    let indent = line[..indent_len].to_string();

    // 1. JS / V8 / Node / Java / C# frame: `    at ...`
    if indent_len >= 2 && trimmed.starts_with("at ") && looks_like_at_frame(trimmed) {
        let is_internal = is_internal_js_or_java_frame(trimmed);
        return Some((
            FrameUnit {
                raw_lines: vec![line.to_string()],
                norm_key: trimmed.to_string(),
                short_label: trimmed.to_string(),
                indent,
                is_internal,
                is_python: false,
            },
            idx + 1,
        ));
    }

    // 2. Rust numbered backtrace frame: `   4: my_crate::module::func` + optional `at /path:line`
    if let Some(sym) = parse_rust_frame_symbol(trimmed) {
        let mut raw_lines = vec![line.to_string()];
        let mut loc_part = String::new();
        let mut next = idx + 1;
        while next < lines.len() {
            let sub_trim = lines[next].trim_start();
            let sub_indent = lines[next].len() - sub_trim.len();
            if sub_indent >= 6 && sub_trim.starts_with("at ") {
                loc_part.push('\n');
                loc_part.push_str(sub_trim);
                raw_lines.push(lines[next].to_string());
                next += 1;
            } else {
                break;
            }
        }
        let norm_key = format!("{sym}{loc_part}");
        let is_internal = is_internal_rust_frame(sym, &loc_part);
        return Some((
            FrameUnit {
                raw_lines,
                norm_key,
                short_label: sym.to_string(),
                indent,
                is_internal,
                is_python: false,
            },
            next,
        ));
    }

    // 3. Python traceback frame: `  File "path.py", line 42, in func` + indented source line(s)
    if indent_len >= 2 && trimmed.starts_with("File \"") && trimmed.contains("\", line ") {
        let mut raw_lines = vec![line.to_string()];
        let mut next = idx + 1;
        while next < lines.len() && raw_lines.len() < 3 {
            let sub = lines[next];
            let sub_trim = sub.trim_start();
            let sub_indent = sub.len() - sub_trim.len();
            if sub_indent > indent_len
                && !sub_trim.starts_with("File \"")
                && !sub_trim.is_empty()
            {
                raw_lines.push(sub.to_string());
                next += 1;
            } else {
                break;
            }
        }
        let is_internal = is_internal_python_frame(trimmed);
        return Some((
            FrameUnit {
                raw_lines,
                norm_key: trimmed.to_string(),
                short_label: trimmed.to_string(),
                indent,
                is_internal,
                is_python: true,
            },
            next,
        ));
    }

    None
}

fn fold_frame_sequence(frames: Vec<FrameUnit>) -> Vec<String> {
    // Step 1: Collapse recursive repetitions (1-frame self recursion & 2-frame mutual recursion)
    let mut deduped: Vec<FrameUnit> = Vec::with_capacity(frames.len());
    let mut i = 0usize;

    while i < frames.len() {
        // Check 1-frame self recursion: F, F, F...
        let mut run = 1usize;
        while i + run < frames.len() && frames[i + run].norm_key == frames[i].norm_key {
            run += 1;
        }
        if run >= 3 {
            deduped.push(frames[i].clone());
            deduped.push(frames[i + 1].clone());
            let extra = run - 2;
            let indent = &frames[i].indent;
            let label = &frames[i].short_label;
            deduped.push(synthetic_frame(
                format!("{indent}... [repeated {extra}x: {label}]"),
                indent,
            ));
            i += run;
            continue;
        }

        // Check 2-frame mutual recursion: A, B, A, B, A, B...
        if i + 5 < frames.len() && frames[i].norm_key != frames[i + 1].norm_key {
            let mut cycles = 1usize;
            while i + (cycles + 1) * 2 <= frames.len()
                && frames[i + cycles * 2].norm_key == frames[i].norm_key
                && frames[i + cycles * 2 + 1].norm_key == frames[i + 1].norm_key
            {
                cycles += 1;
            }
            if cycles >= 3 {
                deduped.push(frames[i].clone());
                deduped.push(frames[i + 1].clone());
                let extra_cycles = cycles - 1;
                let extra_frames = extra_cycles * 2;
                let indent = &frames[i].indent;
                let la = &frames[i].short_label;
                let lb = &frames[i + 1].short_label;
                deduped.push(synthetic_frame(
                    format!(
                        "{indent}... [repeated {extra_cycles}x cycle ({extra_frames} frames): {la} <-> {lb}]"
                    ),
                    indent,
                ));
                i += cycles * 2;
                continue;
            }
        }

        deduped.push(frames[i].clone());
        i += 1;
    }

    // Step 2: Fold runs of >= 2 framework / runtime internal frames
    // Protect top throw site (index 0 for JS/Rust/Java) and root-cause frame (last index for Python)
    let total = deduped.len();
    let is_python_trace = deduped.iter().any(|f| f.is_python);
    let any_user_frame = deduped.iter().any(|f| !f.is_internal);

    let mut protected = vec![false; total];
    if is_python_trace {
        // In Python, index 0 is entry point and `total - 1` is root cause!
        if total > 0 {
            protected[total - 1] = true;
        }
        if !any_user_frame && total > 1 {
            protected[0] = true;
        }
    } else {
        // In JS / Rust / Java, top frames are closest to panic/error; keep first non-internal
        // and if index 0 is internal with no user frames, keep top 2.
        if !any_user_frame {
            for p in protected.iter_mut().take(2.min(total)) {
                *p = true;
            }
        }
    }

    let mut out_lines: Vec<String> = Vec::with_capacity(total * 2);
    let mut k = 0usize;
    while k < total {
        if deduped[k].is_internal && !protected[k] {
            let start = k;
            while k < total && deduped[k].is_internal && !protected[k] {
                k += 1;
            }
            let count = k - start;
            if count >= 2 {
                let indent = &deduped[start].indent;
                out_lines.push(format!(
                    "{indent}... [TokenSlim: folded {count} internal runtime frames]"
                ));
            } else {
                out_lines.extend(deduped[start].raw_lines.clone());
            }
        } else {
            out_lines.extend(deduped[k].raw_lines.clone());
            k += 1;
        }
    }

    out_lines
}

fn synthetic_frame(line: String, indent: &str) -> FrameUnit {
    FrameUnit {
        raw_lines: vec![line.clone()],
        norm_key: line.clone(),
        short_label: line,
        indent: indent.to_string(),
        is_internal: false,
        is_python: false,
    }
}

fn looks_like_at_frame(trimmed: &str) -> bool {
    let rest = trimmed.strip_prefix("at ").unwrap_or("");
    rest.contains(':') || rest.contains('(') || rest.ends_with(')')
}

fn parse_rust_frame_symbol(trimmed: &str) -> Option<&str> {
    let colon_pos = trimmed.find(": ")?;
    let num_part = &trimmed[..colon_pos];
    if num_part.is_empty() || num_part.len() > 4 || !num_part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let sym = trimmed[colon_pos + 2..].trim();
    if sym.is_empty() || (!sym.contains("::") && !sym.starts_with("0x") && !sym.contains("main")) {
        return None;
    }
    Some(sym)
}

fn is_internal_js_or_java_frame(trimmed: &str) -> bool {
    trimmed.contains("node:internal/")
        || trimmed.contains("(internal/")
        || trimmed.contains("node:events:")
        || trimmed.contains("node:async_hooks:")
        || trimmed.contains("node_modules/@jest/")
        || trimmed.contains("node_modules/jest-circus/")
        || trimmed.contains("node_modules/jest-runner/")
        || trimmed.contains("node_modules/vitest/")
        || trimmed.contains("node_modules/@vitest/")
        || trimmed.contains("node_modules/tinypool/")
        || trimmed.contains("node_modules/ts-node/")
        || trimmed.contains("at java.base/jdk.internal.")
        || trimmed.contains("at java.base/java.lang.reflect.")
        || trimmed.contains("at org.junit.platform.")
        || trimmed.contains("at org.junit.jupiter.engine.")
}

fn is_internal_rust_frame(sym: &str, loc: &str) -> bool {
    sym.starts_with("std::rt::")
        || sym.starts_with("std::panicking::")
        || sym.starts_with("std::sys::backtrace")
        || sym.starts_with("std::sys_common::backtrace")
        || sym.starts_with("std::backtrace_rs::")
        || sym.starts_with("std::thread::local")
        || sym.starts_with("core::panicking::")
        || sym.starts_with("core::ops::function::FnOnce::call_once")
        || sym.starts_with("alloc::boxed::")
        || sym.starts_with("test::run_test")
        || sym.starts_with("test::__rust_begin_short_backtrace")
        || sym.starts_with("__rust_")
        || sym.starts_with("__scrt_common_main")
        || sym == "BaseThreadInitThunk"
        || sym == "RtlUserThreadStart"
        || sym == "main" && loc.is_empty()
        || loc.contains("/rustc/")
        || loc.contains("\\rustc\\")
        || loc.contains("/library/std/")
        || loc.contains("\\library\\std\\")
        || loc.contains("/library/core/")
        || loc.contains("\\library\\core\\")
        || loc.contains("/library/test/")
}

fn is_internal_python_frame(trimmed: &str) -> bool {
    trimmed.contains("<frozen importlib.")
        || trimmed.contains("site-packages/pluggy/")
        || trimmed.contains("site-packages/_pytest/")
        || trimmed.contains("site-packages/pytest/")
        || trimmed.contains("lib/python") && trimmed.contains("/unittest/case.py")
}
