//! Lossless-error compiler & test runner output compressor.
//! Supports Cargo/rustc, TypeScript (`tsc`), Jest/Vitest, Pytest, Go test, CMake/Make, npm/pip.

pub fn compress_build_and_test(input: &str) -> String {
    let lines: Vec<&str> = input.lines().collect();
    if lines.is_empty() {
        return String::new();
    }

    let mut body_lines: Vec<&str> = Vec::with_capacity(lines.len() / 2 + 8);
    let mut passing_tests = 0usize;
    let mut passing_suites = 0usize;
    let mut compile_lines = 0usize;

    let mut in_jest_pass_suite = false;
    let mut i = 0usize;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        // 1. Go test lookahead: `=== RUN   TestX` immediately followed by `--- PASS: TestX`
        if trimmed.starts_with("=== RUN   ")
            && i + 1 < lines.len()
            && lines[i + 1].trim().starts_with("--- PASS: ")
        {
            passing_tests += 1;
            i += 2;
            continue;
        }

        // 2. Cargo empty 0-test harness block lookahead:
        //    Running unittests ... / Doc-tests ...
        //    running 0 tests
        //    test result: ok. 0 passed; 0 failed; ...
        if (trimmed.starts_with("Running unittests ")
            || trimmed.starts_with("Running tests/")
            || trimmed.starts_with("Doc-tests "))
            && has_zero_test_block(&lines, i)
        {
            compile_lines += 1;
            // Advance past `test result: ok. 0 passed; 0 failed`
            i += 1;
            while i < lines.len() {
                let t = lines[i].trim();
                i += 1;
                if t.starts_with("test result: ok. 0 passed; 0 failed") {
                    break;
                }
            }
            continue;
        }

        // 3. Jest / Vitest PASS suite tracking
        if trimmed.starts_with("PASS ") && looks_like_test_suite_header(trimmed) {
            passing_suites += 1;
            in_jest_pass_suite = true;
            i += 1;
            continue;
        }

        if in_jest_pass_suite {
            if trimmed.is_empty() {
                i += 1;
                continue;
            }
            let is_indented = line.starts_with("  ") || line.starts_with('\t');
            if is_indented && !has_failure_marker(trimmed) {
                if is_checkmark_pass_line(trimmed) {
                    passing_tests += 1;
                }
                // Indented `describe` group titles inside an all-PASS suite collapse with it
                i += 1;
                continue;
            } else {
                in_jest_pass_suite = false;
            }
        }

        // 4. Individual passing test lines across runners
        if is_cargo_passing_test(trimmed) {
            passing_tests += 1;
            i += 1;
            continue;
        }

        if is_checkmark_pass_line(trimmed) && !has_failure_marker(trimmed) {
            passing_tests += 1;
            i += 1;
            continue;
        }

        if let Some(dots) = pytest_pure_pass_count(trimmed) {
            passing_tests += dots;
            i += 1;
            continue;
        }

        if is_go_pass_line(trimmed) {
            if trimmed.starts_with("ok  ") || trimmed.starts_with("ok\t") {
                passing_suites += 1;
            } else if trimmed.starts_with("--- PASS:") {
                passing_tests += 1;
            }
            i += 1;
            continue;
        }

        // 5. Compiler / package / bundler progress boilerplate (never touches errors/warnings!)
        if is_compile_progress_line(trimmed) {
            compile_lines += 1;
            i += 1;
            continue;
        }

        body_lines.push(line);
        i += 1;
    }

    if passing_tests == 0 && passing_suites == 0 && compile_lines == 0 {
        return input.to_string();
    }

    let banner = format_collapse_banner(passing_tests, passing_suites, compile_lines);
    let mut out = String::with_capacity(banner.len() + body_lines.len() * 48 + 4);
    out.push_str(&banner);

    for line in body_lines {
        if out.ends_with("\n\n") && line.trim().is_empty() {
            continue;
        }
        out.push('\n');
        out.push_str(line);
    }

    out
}

fn format_collapse_banner(
    passing_tests: usize,
    passing_suites: usize,
    compile_lines: usize,
) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(3);
    if passing_tests > 0 {
        if passing_suites > 0 {
            parts.push(format!(
                "{passing_tests} passing tests ({passing_suites} passing suites)"
            ));
        } else {
            parts.push(format!("{passing_tests} passing tests"));
        }
    } else if passing_suites > 0 {
        parts.push(format!("{passing_suites} passing test suites"));
    }

    if compile_lines > 0 {
        parts.push(format!("{compile_lines} compile progress lines"));
    }

    format!("[TokenSlim: collapsed {}]", parts.join(" & "))
}

fn has_zero_test_block(lines: &[&str], start: usize) -> bool {
    let end = (start + 5).min(lines.len());
    let mut saw_zero_running = false;
    for line in &lines[start + 1..end] {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if t == "running 0 tests" {
            saw_zero_running = true;
        } else {
            return saw_zero_running && t.starts_with("test result: ok. 0 passed; 0 failed");
        }
    }
    false
}

fn looks_like_test_suite_header(trimmed: &str) -> bool {
    let rest = trimmed.strip_prefix("PASS ").unwrap_or("");
    rest.contains('/')
        || rest.contains('\\')
        || rest.contains(".test.")
        || rest.contains(".spec.")
        || rest.ends_with(".ts")
        || rest.ends_with(".tsx")
        || rest.ends_with(".js")
        || rest.ends_with(".jsx")
        || rest.ends_with(".mjs")
}

fn has_failure_marker(trimmed: &str) -> bool {
    trimmed.starts_with("FAIL")
        || trimmed.starts_with("✕ ")
        || trimmed.starts_with("× ")
        || trimmed.starts_with("● ")
        || trimmed.contains("FAILED")
        || trimmed.contains("Error")
        || trimmed.contains("error")
        || trimmed.starts_with("Expected:")
        || trimmed.starts_with("Received:")
}

fn is_cargo_passing_test(trimmed: &str) -> bool {
    trimmed.starts_with("test ")
        && (trimmed.ends_with(" ... ok") || trimmed.ends_with(" ... ignored"))
        && !trimmed.contains("FAILED")
}

fn is_checkmark_pass_line(trimmed: &str) -> bool {
    trimmed.starts_with("✓ ")
        || trimmed.starts_with("√ ")
        || trimmed.starts_with("✔ ")
        || (trimmed.starts_with("PASS ") && looks_like_test_suite_header(trimmed))
}

fn pytest_pure_pass_count(trimmed: &str) -> Option<usize> {
    // Format A: verbose `tests/test_foo.py::test_bar PASSED` or `... PASSED [ 12%]`
    if trimmed.contains(".py::") && !trimmed.contains("FAILED") && !trimmed.contains("ERROR") {
        if trimmed.ends_with(" PASSED") {
            return Some(1);
        }
        if let Some(bracket_idx) = trimmed.rfind(" [") {
            if trimmed[..bracket_idx].trim_end().ends_with(" PASSED")
                && trimmed.ends_with("%]")
            {
                return Some(1);
            }
        }
    }
    if trimmed.starts_with("PASSED ") && trimmed.contains(".py::") {
        return Some(1);
    }

    // Format B: compact dot progress `tests/test_foo.py ............ [ 25%]`
    let py_idx = trimmed.find(".py ")?;
    let mut rest = trimmed[py_idx + 4..].trim();
    if let Some(bracket_idx) = rest.rfind('[') {
        if rest.ends_with("%]") {
            rest = rest[..bracket_idx].trim();
        }
    }
    if rest.is_empty() {
        return None;
    }
    let mut dots = 0usize;
    for ch in rest.chars() {
        match ch {
            '.' => dots += 1,
            's' | 'x' => {}
            _ => return None,
        }
    }
    if dots > 0 {
        Some(dots)
    } else {
        None
    }
}

fn is_go_pass_line(trimmed: &str) -> bool {
    if trimmed.starts_with("--- PASS: ") || trimmed == "PASS" {
        return true;
    }
    if (trimmed.starts_with("ok  \t") || trimmed.starts_with("ok  ") || trimmed.starts_with("ok\t"))
        && (trimmed.ends_with('s') || trimmed.ends_with("(cached)"))
        && !trimmed.contains("FAIL")
    {
        return true;
    }
    false
}

fn is_compile_progress_line(trimmed: &str) -> bool {
    if trimmed.is_empty() {
        return false;
    }

    // Safety guard: never collapse any line with error/warning/failure/span cues
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("error")
        || lower.contains("warning")
        || lower.contains("failed")
        || lower.contains("fail ")
        || lower.contains("panic")
        || lower.contains("fatal")
        || trimmed.starts_with("-->")
    {
        return false;
    }

    // Cargo / rustc build progress
    if (trimmed.starts_with("Compiling ")
        || trimmed.starts_with("Checking ")
        || trimmed.starts_with("Downloading ")
        || trimmed.starts_with("Downloaded ")
        || trimmed.starts_with("Fresh ")
        || trimmed.starts_with("Locking ")
        || trimmed.starts_with("Updating crates.io")
        || trimmed.starts_with("Unpacking ")
        || trimmed.starts_with("Blocking waiting for file lock"))
        && (trimmed.contains(" v0.")
            || trimmed.contains(" v1.")
            || trimmed.contains(" v2.")
            || trimmed.contains(" v3.")
            || trimmed.contains(" v4.")
            || trimmed.contains(" v5.")
            || trimmed.contains(" v")
            || trimmed.contains("crates")
            || trimmed.contains("packages")
            || trimmed.contains("file lock"))
    {
        return true;
    }

    // CMake / Ninja / Make object progress: `[ 12%] Building CXX object ...` or `[14/220] Compiling ...`
    if trimmed.starts_with('[') {
        if let Some(close) = trimmed.find(']') {
            let inside = trimmed[1..close].trim();
            let after = trimmed[close + 1..].trim_start();
            let is_pct = inside.ends_with('%')
                && inside[..inside.len() - 1]
                    .trim()
                    .bytes()
                    .all(|b| b.is_ascii_digit());
            let is_ratio = inside.contains('/')
                && inside
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b == b'/' || b == b' ');
            if (is_pct || is_ratio)
                && (after.starts_with("Building ")
                    || after.starts_with("Compiling ")
                    || after.starts_with("Linking ")
                    || after.starts_with("Scanning dependencies"))
            {
                return true;
            }
        }
    }

    // npm / pip / vite verbose progress
    trimmed.starts_with("npm timing ")
        || trimmed.starts_with("npm http fetch GET 200 ")
        || trimmed.starts_with("Using cached ")
        || trimmed.starts_with("transforming (")
        || (trimmed.starts_with("platform ")
            && trimmed.contains(" -- Python ")
            && trimmed.contains("pytest"))
        || trimmed.starts_with("cachedir: ")
        || trimmed.starts_with("collecting ... ")
}
