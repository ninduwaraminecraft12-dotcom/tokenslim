use crate::json::parse_json;
use crate::Mode;

/// Auto-detects the primary domain format of cleaned text.
pub fn detect_mode(text: &str) -> Mode {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Mode::Log;
    }

    // 1. Complete JSON payload
    if ((trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']')))
        && parse_json(trimmed).is_ok()
    {
        return Mode::Json;
    }

    // 2. Unified / Git Diff
    if trimmed.starts_with("diff --git ")
        || (text.contains("\ndiff --git ") && text.contains("\n@@ "))
        || (text.contains("--- a/") && text.contains("+++ b/") && text.contains("@@ -"))
    {
        return Mode::Diff;
    }

    // Scan sample lines for test vs build vs log signatures
    let mut test_score = 0usize;
    let mut build_score = 0usize;

    for line in text.lines().take(350) {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }

        // Test runner markers (cargo test, pytest, jest/vitest, go test)
        if (t.starts_with("running ") && t.ends_with(" tests"))
            || (t.starts_with("test ") && (t.ends_with(" ... ok") || t.ends_with(" ... FAILED") || t.ends_with(" ... ignored")))
            || t.starts_with("test result: ")
            || (t.starts_with("===") && (t.contains("test session starts") || t.contains("FAILURES") || t.contains("short test summary info")))
            || (t.starts_with("collected ") && t.ends_with(" items"))
            || (t.contains("::test_") && (t.contains(" PASSED") || t.contains(" FAILED")))
            || t.starts_with("PASS ")
            || t.starts_with("FAIL ")
            || t.starts_with("Test Suites:")
            || t.starts_with("Test Files ")
            || t.starts_with("✓ ")
            || t.starts_with("√ ")
            || t.starts_with("✔ ")
            || t.starts_with("✕ ")
            || t.starts_with("=== RUN   Test")
            || t.starts_with("--- PASS: Test")
            || t.starts_with("--- FAIL: Test")
        {
            test_score += 2;
        }

        // Compiler / bundler / package manager build markers
        if t.starts_with("Compiling ")
            || t.starts_with("Checking ")
            || t.starts_with("Downloading ")
            || t.starts_with("Downloaded ")
            || t.starts_with("Finished `")
            || t.starts_with("Finished ")
            || t.starts_with("error[E")
            || t.contains(": error TS")
            || t.contains(") error TS")
            || (t.starts_with('[') && t.contains("%] Building "))
            || t.starts_with("transforming (")
        {
            build_score += 2;
        }
    }

    if test_score >= 4 && test_score >= build_score / 2 {
        return Mode::Test;
    }
    if build_score >= 4 {
        return Mode::Build;
    }
    if test_score >= 2 {
        return Mode::Test;
    }
    if build_score >= 2 {
        return Mode::Build;
    }

    Mode::Log
}
