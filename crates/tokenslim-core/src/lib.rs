pub mod ansi;
pub mod bench;
pub mod budget;
pub mod build_test;
pub mod detect;
pub mod diff_slim;
pub mod json;
pub mod json_slim;
pub mod log_dedup;
pub mod mcp;
pub mod stacktrace;

use std::fmt;
use std::str::FromStr;

use crate::json::JsonValue;

/// Domain mode for compression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Auto,
    Build,
    Test,
    Json,
    Log,
    Diff,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Build => "build",
            Self::Test => "test",
            Self::Json => "json",
            Self::Log => "log",
            Self::Diff => "diff",
        }
    }

    pub fn to_code(self) -> u32 {
        match self {
            Self::Auto => 0,
            Self::Build => 1,
            Self::Test => 2,
            Self::Json => 3,
            Self::Log => 4,
            Self::Diff => 5,
        }
    }

    pub fn from_code(code: u32) -> Self {
        match code {
            1 => Self::Build,
            2 => Self::Test,
            3 => Self::Json,
            4 => Self::Log,
            5 => Self::Diff,
            _ => Self::Auto,
        }
    }
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Mode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" | "" => Ok(Self::Auto),
            "build" | "compiler" => Ok(Self::Build),
            "test" | "tests" => Ok(Self::Test),
            "json" => Ok(Self::Json),
            "log" | "logs" => Ok(Self::Log),
            "diff" | "git-diff" => Ok(Self::Diff),
            other => Err(format!(
                "unknown mode '{other}' (expected: auto, build, test, json, log, diff)"
            )),
        }
    }
}

/// Configuration options for [`compress`].
#[derive(Debug, Clone)]
pub struct SlimOptions {
    pub mode: Mode,
    pub max_tokens: Option<usize>,
    pub array_slim_threshold: usize,
    pub array_keep_items: usize,
}

impl Default for SlimOptions {
    fn default() -> Self {
        Self {
            mode: Mode::Auto,
            max_tokens: None,
            array_slim_threshold: 6,
            array_keep_items: 2,
        }
    }
}

/// Token and byte reduction telemetry for a compression run.
#[derive(Debug, Clone)]
pub struct SlimStats {
    pub detected_mode: Mode,
    pub original_bytes: usize,
    pub slim_bytes: usize,
    pub original_lines: usize,
    pub slim_lines: usize,
    pub original_tokens: usize,
    pub slim_tokens: usize,
    pub saved_tokens: usize,
    pub reduction_pct: f64,
    pub stripped_ansi: usize,
    pub collapsed_progress: usize,
    pub budget_truncated: bool,
}

impl SlimStats {
    pub fn to_json_value(&self) -> JsonValue {
        JsonValue::Object(vec![
            (
                "detected_mode".to_string(),
                JsonValue::String(self.detected_mode.as_str().to_string()),
            ),
            (
                "original_bytes".to_string(),
                JsonValue::from_usize(self.original_bytes),
            ),
            (
                "slim_bytes".to_string(),
                JsonValue::from_usize(self.slim_bytes),
            ),
            (
                "original_lines".to_string(),
                JsonValue::from_usize(self.original_lines),
            ),
            (
                "slim_lines".to_string(),
                JsonValue::from_usize(self.slim_lines),
            ),
            (
                "original_tokens".to_string(),
                JsonValue::from_usize(self.original_tokens),
            ),
            (
                "slim_tokens".to_string(),
                JsonValue::from_usize(self.slim_tokens),
            ),
            (
                "saved_tokens".to_string(),
                JsonValue::from_usize(self.saved_tokens),
            ),
            (
                "reduction_pct".to_string(),
                JsonValue::from_f64_1dp(self.reduction_pct),
            ),
            (
                "stripped_ansi".to_string(),
                JsonValue::from_usize(self.stripped_ansi),
            ),
            (
                "collapsed_progress".to_string(),
                JsonValue::from_usize(self.collapsed_progress),
            ),
            (
                "budget_truncated".to_string(),
                JsonValue::Bool(self.budget_truncated),
            ),
        ])
    }

    pub fn format_summary_line(&self) -> String {
        let trunc_note = if self.budget_truncated {
            " | budget-capped"
        } else {
            ""
        };
        format!(
            "[TokenSlim] mode={} | tokens: {} -> {} (-{:.1}%, saved {}) | lines: {} -> {}{}",
            self.detected_mode.as_str(),
            self.original_tokens,
            self.slim_tokens,
            self.reduction_pct,
            self.saved_tokens,
            self.original_lines,
            self.slim_lines,
            trunc_note
        )
    }
}

/// Output and statistics returned by [`compress`].
#[derive(Debug, Clone)]
pub struct SlimResult {
    pub text: String,
    pub stats: SlimStats,
}

impl SlimResult {
    pub fn to_json_value(&self) -> JsonValue {
        JsonValue::Object(vec![
            ("text".to_string(), JsonValue::String(self.text.clone())),
            ("stats".to_string(), self.stats.to_json_value()),
        ])
    }
}

/// Runs TokenSlim's lossless-error multi-stage compression pipeline.
pub fn compress(input: &str, opts: &SlimOptions) -> SlimResult {
    if input.is_empty() {
        let detected_mode = if opts.mode == Mode::Auto {
            Mode::Log
        } else {
            opts.mode
        };
        return SlimResult {
            text: String::new(),
            stats: SlimStats {
                detected_mode,
                original_bytes: 0,
                slim_bytes: 0,
                original_lines: 0,
                slim_lines: 0,
                original_tokens: 0,
                slim_tokens: 0,
                saved_tokens: 0,
                reduction_pct: 0.0,
                stripped_ansi: 0,
                collapsed_progress: 0,
                budget_truncated: false,
            },
        };
    }

    let original_bytes = input.len();
    let original_lines = count_lines(input);
    let original_tokens = budget::estimate_tokens(input);

    // Stage 1: Clean ANSI escape codes, carriage-return overwrites, and spinner progress noise
    let clean = ansi::strip_ansi_and_progress(input);

    // Stage 2: Detect or honor domain mode
    let detected_mode = match opts.mode {
        Mode::Auto => detect::detect_mode(&clean.text),
        explicit => explicit,
    };

    // Stage 3: Domain-specific lossless-error compression
    let mut stage_out = match detected_mode {
        Mode::Json => json_slim::compress_json_payload(input, opts)
            .or_else(|| json_slim::compress_json_payload(&clean.text, opts))
            .unwrap_or_else(|| run_text_pipeline(&clean.text)),
        Mode::Diff => {
            let slim_diff = diff_slim::compress_diff(&clean.text);
            log_dedup::deduplicate_logs(&slim_diff)
        }
        Mode::Build | Mode::Test | Mode::Log | Mode::Auto => run_text_pipeline(&clean.text),
    };

    // Non-inflation guard: never increase token count relative to cleaned text
    let clean_tokens = budget::estimate_tokens(&clean.text);
    if budget::estimate_tokens(&stage_out) > clean_tokens {
        stage_out = clean.text;
    }

    // Stage 4: Optional strict `--max-tokens` budget enforcement
    let (final_text, budget_truncated) = match opts.max_tokens {
        Some(limit) => budget::enforce_token_budget(&stage_out, limit),
        None => (stage_out, false),
    };

    let slim_bytes = final_text.len();
    let slim_lines = count_lines(&final_text);
    let slim_tokens = budget::estimate_tokens(&final_text);
    let saved_tokens = original_tokens.saturating_sub(slim_tokens);
    let reduction_pct = if original_tokens == 0 {
        0.0
    } else {
        (saved_tokens as f64 / original_tokens as f64) * 100.0
    };

    SlimResult {
        text: final_text,
        stats: SlimStats {
            detected_mode,
            original_bytes,
            slim_bytes,
            original_lines,
            slim_lines,
            original_tokens,
            slim_tokens,
            saved_tokens,
            reduction_pct,
            stripped_ansi: clean.stripped_ansi,
            collapsed_progress: clean.collapsed_progress,
            budget_truncated,
        },
    }
}

fn run_text_pipeline(cleaned: &str) -> String {
    let after_build_test = build_test::compress_build_and_test(cleaned);
    let after_stack = stacktrace::fold_stack_traces(&after_build_test);
    log_dedup::deduplicate_logs(&after_stack)
}

fn count_lines(s: &str) -> usize {
    if s.is_empty() {
        0
    } else {
        s.lines().count()
    }
}
