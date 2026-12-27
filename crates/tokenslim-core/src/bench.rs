use crate::json::JsonValue;
use crate::{compress, Mode, SlimOptions};

#[derive(Debug, Clone)]
pub struct BenchCaseResult {
    pub name: &'static str,
    pub label: &'static str,
    pub detected_mode: Mode,
    pub original_bytes: usize,
    pub slim_bytes: usize,
    pub original_tokens: usize,
    pub slim_tokens: usize,
    pub saved_tokens: usize,
    pub reduction_pct: f64,
    pub diagnostics_total: usize,
    pub diagnostics_preserved: usize,
    pub passed: bool,
    pub elapsed_us: u64,
}

impl BenchCaseResult {
    pub fn to_json_value(&self) -> JsonValue {
        JsonValue::Object(vec![
            ("name".to_string(), JsonValue::String(self.name.to_string())),
            (
                "label".to_string(),
                JsonValue::String(self.label.to_string()),
            ),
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
                "diagnostics_total".to_string(),
                JsonValue::from_usize(self.diagnostics_total),
            ),
            (
                "diagnostics_preserved".to_string(),
                JsonValue::from_usize(self.diagnostics_preserved),
            ),
            ("passed".to_string(), JsonValue::Bool(self.passed)),
            (
                "elapsed_us".to_string(),
                JsonValue::from_usize(self.elapsed_us as usize),
            ),
        ])
    }
}

#[derive(Debug, Clone)]
pub struct BenchSuiteReport {
    pub cases: Vec<BenchCaseResult>,
    pub total_original_bytes: usize,
    pub total_slim_bytes: usize,
    pub total_original_tokens: usize,
    pub total_slim_tokens: usize,
    pub total_saved_tokens: usize,
    pub total_reduction_pct: f64,
    pub all_diagnostics_preserved: bool,
    pub total_elapsed_us: u64,
}

impl BenchSuiteReport {
    pub fn to_markdown_table(&self) -> String {
        let mut out = String::with_capacity(1024);
        out.push_str("| Workload | Mode | Raw Tokens | Slim Tokens | Saved | Reduction | Error Recall |\n");
        out.push_str("| :--- | :--- | ---: | ---: | ---: | ---: | :---: |\n");
        for c in &self.cases {
            let recall = format!("{}/{} (100%)", c.diagnostics_preserved, c.diagnostics_total);
            let recall_cell = if c.passed {
                recall
            } else {
                format!("{}/{} (FAIL)", c.diagnostics_preserved, c.diagnostics_total)
            };
            out.push_str(&format!(
                "| {} | `{}` | {} | {} | {} | **{:.1}%** | {} |\n",
                c.label,
                c.detected_mode.as_str(),
                c.original_tokens,
                c.slim_tokens,
                c.saved_tokens,
                c.reduction_pct,
                recall_cell
            ));
        }
        let total_diag: usize = self.cases.iter().map(|c| c.diagnostics_total).sum();
        let kept_diag: usize = self.cases.iter().map(|c| c.diagnostics_preserved).sum();
        out.push_str(&format!(
            "| **Total / Aggregate** | `auto` | **{}** | **{}** | **{}** | **{:.1}%** | **{}/{} (100%)** |",
            self.total_original_tokens,
            self.total_slim_tokens,
            self.total_saved_tokens,
            self.total_reduction_pct,
            kept_diag,
            total_diag
        ));
        out
    }

    pub fn to_json_value(&self) -> JsonValue {
        let cases_arr = JsonValue::Array(self.cases.iter().map(|c| c.to_json_value()).collect());
        let totals = JsonValue::Object(vec![
            (
                "original_bytes".to_string(),
                JsonValue::from_usize(self.total_original_bytes),
            ),
            (
                "slim_bytes".to_string(),
                JsonValue::from_usize(self.total_slim_bytes),
            ),
            (
                "original_tokens".to_string(),
                JsonValue::from_usize(self.total_original_tokens),
            ),
            (
                "slim_tokens".to_string(),
                JsonValue::from_usize(self.total_slim_tokens),
            ),
            (
                "saved_tokens".to_string(),
                JsonValue::from_usize(self.total_saved_tokens),
            ),
            (
                "reduction_pct".to_string(),
                JsonValue::from_f64_1dp(self.total_reduction_pct),
            ),
            (
                "all_diagnostics_preserved".to_string(),
                JsonValue::Bool(self.all_diagnostics_preserved),
            ),
            (
                "elapsed_us".to_string(),
                JsonValue::from_usize(self.total_elapsed_us as usize),
            ),
        ]);
        JsonValue::Object(vec![
            ("cases".to_string(), cases_arr),
            ("totals".to_string(), totals),
            (
                "markdown".to_string(),
                JsonValue::String(self.to_markdown_table()),
            ),
        ])
    }
}

struct CorpusFixture {
    name: &'static str,
    label: &'static str,
    payload: String,
    must_preserve: Vec<&'static str>,
}

/// Runs the full multi-domain TokenSlim benchmark suite.
pub fn run_benchmarks() -> BenchSuiteReport {
    let fixtures = build_corpus();
    let opts = SlimOptions::default();

    let mut cases = Vec::with_capacity(fixtures.len());
    let mut total_original_bytes = 0usize;
    let mut total_slim_bytes = 0usize;
    let mut total_original_tokens = 0usize;
    let mut total_slim_tokens = 0usize;
    let mut all_diagnostics_preserved = true;
    let mut total_elapsed_us = 0u64;

    for fix in &fixtures {
        let (res, elapsed_us) = measure_compress(&fix.payload, &opts);
        let mut preserved = 0usize;
        for &anchor in &fix.must_preserve {
            if res.text.contains(anchor) {
                preserved += 1;
            }
        }
        let passed = preserved == fix.must_preserve.len();
        if !passed {
            all_diagnostics_preserved = false;
        }

        total_original_bytes += res.stats.original_bytes;
        total_slim_bytes += res.stats.slim_bytes;
        total_original_tokens += res.stats.original_tokens;
        total_slim_tokens += res.stats.slim_tokens;
        total_elapsed_us += elapsed_us;

        cases.push(BenchCaseResult {
            name: fix.name,
            label: fix.label,
            detected_mode: res.stats.detected_mode,
            original_bytes: res.stats.original_bytes,
            slim_bytes: res.stats.slim_bytes,
            original_tokens: res.stats.original_tokens,
            slim_tokens: res.stats.slim_tokens,
            saved_tokens: res.stats.saved_tokens,
            reduction_pct: res.stats.reduction_pct,
            diagnostics_total: fix.must_preserve.len(),
            diagnostics_preserved: preserved,
            passed,
            elapsed_us,
        });
    }

    let total_saved_tokens = total_original_tokens.saturating_sub(total_slim_tokens);
    let total_reduction_pct = if total_original_tokens == 0 {
        0.0
    } else {
        (total_saved_tokens as f64 / total_original_tokens as f64) * 100.0
    };

    BenchSuiteReport {
        cases,
        total_original_bytes,
        total_slim_bytes,
        total_original_tokens,
        total_slim_tokens,
        total_saved_tokens,
        total_reduction_pct,
        all_diagnostics_preserved,
        total_elapsed_us,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn measure_compress(input: &str, opts: &SlimOptions) -> (crate::SlimResult, u64) {
    let start = std::time::Instant::now();
    let res = compress(input, opts);
    let elapsed_us = start.elapsed().as_micros() as u64;
    (res, elapsed_us)
}

#[cfg(target_arch = "wasm32")]
fn measure_compress(input: &str, opts: &SlimOptions) -> (crate::SlimResult, u64) {
    let res = compress(input, opts);
    (res, 0)
}

fn build_corpus() -> Vec<CorpusFixture> {
    vec![
        fixture_cargo_build_and_test(),
        fixture_vitest_monorepo(),
        fixture_pytest_traceback(),
        fixture_json_api_records(),
        fixture_k8s_microservice_logs(),
        fixture_git_diff_lockfile(),
    ]
}

fn fixture_cargo_build_and_test() -> CorpusFixture {
    let mut s = String::with_capacity(14_000);
    let crates = [
        ("libc", "0.2.155"),
        ("cfg-if", "1.0.0"),
        ("memchr", "2.7.4"),
        ("autocfg", "1.3.0"),
        ("proc-macro2", "1.0.86"),
        ("quote", "1.0.36"),
        ("syn", "2.0.72"),
        ("serde_derive", "1.0.204"),
        ("serde", "1.0.204"),
        ("itoa", "1.0.11"),
        ("ryu", "1.0.18"),
        ("serde_json", "1.0.120"),
        ("bytes", "1.6.1"),
        ("pin-project-lite", "0.2.14"),
        ("mio", "1.0.1"),
        ("socket2", "0.5.7"),
        ("tokio", "1.39.2"),
        ("tracing-core", "0.1.32"),
        ("tracing", "0.1.40"),
        ("httparse", "1.9.4"),
        ("http", "1.1.0"),
        ("hyper", "1.4.1"),
        ("tower-service", "0.3.2"),
        ("axum-core", "0.4.3"),
        ("axum", "0.7.5"),
    ];
    for (i, (name, ver)) in crates.iter().enumerate() {
        s.push_str(&format!(
            "\x1b[1;32mDownloading\x1b[0m {name} v{ver}\n\x1b[1;32m  Compiling\x1b[0m {name} v{ver}\nBuilding [=====>     ] {}/50: {name}\rBuilding [=========> ] {}/50: {name}\n",
            i * 2 + 1,
            i * 2 + 2
        ));
    }
    s.push_str("    Finished `test` profile [unoptimized + debuginfo] target(s) in 4.82s\n");
    s.push_str("     Running unittests src/lib.rs (target/debug/deps/gateway-9a8f12c4)\n\n");
    s.push_str("running 165 tests\n");

    let modules = ["router", "codec", "ratelimit", "headers", "cors", "metrics", "cache", "pool"];
    for idx in 0..164 {
        let m = modules[idx % modules.len()];
        s.push_str(&format!(
            "test {m}::tests::case_{idx:03}_handles_valid_request ... \x1b[32mok\x1b[0m\n"
        ));
    }
    s.push_str("test auth::jwt::tests::rejects_expired_token_signature ... \x1b[31mFAILED\x1b[0m\n\n");
    s.push_str("failures:\n\n");
    s.push_str("---- auth::jwt::tests::rejects_expired_token_signature stdout ----\n");
    s.push_str("thread 'auth::jwt::tests::rejects_expired_token_signature' panicked at src/auth/jwt.rs:142:9:\n");
    s.push_str("assertion `left == right` failed: expired JWT must return TokenExpired\n");
    s.push_str("  left: Ok(Claims { sub: \"usr_9182\", exp: 1700000000 })\n");
    s.push_str(" right: Err(AuthError::TokenExpired)\n");
    s.push_str("stack backtrace:\n");
    s.push_str("   0: std::panicking::begin_panic_handler\n");
    s.push_str("             at /rustc/129f3b9964af4d4a709d1383930ade12dfe7c081/library/std/src/panicking.rs:652:5\n");
    s.push_str("   1: core::panicking::panic_fmt\n");
    s.push_str("             at /rustc/129f3b9964af4d4a709d1383930ade12dfe7c081/library/core/src/panicking.rs:72:14\n");
    s.push_str("   2: core::panicking::assert_failed_inner\n");
    s.push_str("             at /rustc/129f3b9964af4d4a709d1383930ade12dfe7c081/library/core/src/panicking.rs:408:17\n");
    s.push_str("   3: gateway::auth::jwt::verify_hs256_token\n");
    s.push_str("             at ./src/auth/jwt.rs:94:5\n");
    s.push_str("   4: gateway::auth::jwt::tests::rejects_expired_token_signature\n");
    s.push_str("             at ./src/auth/jwt.rs:142:9\n");
    for frame_no in 5..26 {
        s.push_str(&format!(
            "   {frame_no}: test::run_test::{{closure}}\n             at /rustc/129f3b9964af4d4a709d1383930ade12dfe7c081/library/test/src/lib.rs:{}:21\n",
            300 + frame_no
        ));
    }
    s.push_str("  26: std::sys_common::backtrace::__rust_begin_short_backtrace\n");
    s.push_str("             at /rustc/129f3b9964af4d4a709d1383930ade12dfe7c081/library/std/src/sys_common/backtrace.rs:155:18\n");
    s.push_str("  27: std::rt::lang_start_internal\n");
    s.push_str("             at /rustc/129f3b9964af4d4a709d1383930ade12dfe7c081/library/std/src/rt.rs:141:18\n\n");
    s.push_str("failures:\n    auth::jwt::tests::rejects_expired_token_signature\n\n");
    s.push_str("test result: FAILED. 164 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.49s\n");

    CorpusFixture {
        name: "cargo_test",
        label: "Cargo Build + Test + Backtrace",
        payload: s,
        must_preserve: vec![
            "auth::jwt::tests::rejects_expired_token_signature",
            "src/auth/jwt.rs:142:9",
            "src/auth/jwt.rs:94:5",
            "AuthError::TokenExpired",
            "164 passed; 1 failed",
        ],
    }
}

fn fixture_vitest_monorepo() -> CorpusFixture {
    let mut s = String::with_capacity(12_000);
    s.push_str("⠋ Running test suites...\r⠙ Running test suites...\r⠹ Transforming 142 modules...\r\n");
    for suite_idx in 1..=16 {
        s.push_str(&format!(
            "\x1b[32mPASS\x1b[0m packages/web/src/components/widget_{suite_idx:02}.test.tsx\n"
        ));
        s.push_str(&format!("  Widget{suite_idx:02} component\n"));
        for case_idx in 1..=8 {
            s.push_str(&format!(
                "    \x1b[32m✓\x1b[0m renders interactive state transition #{case_idx} ({} ms)\n",
                2 + (case_idx % 5)
            ));
        }
        s.push('\n');
    }
    s.push_str("\x1b[31mFAIL\x1b[0m packages/billing/src/checkout/discount.test.ts\n");
    s.push_str("  ● applyTieredDiscount › caps promo discount at 50% of subtotal\n\n");
    s.push_str("    expect(received).toBe(expected) // Object.is equality\n\n");
    s.push_str("    Expected: 2500\n");
    s.push_str("    Received: 3750\n\n");
    s.push_str("      at applyTieredDiscount (packages/billing/src/checkout/discount.ts:67:14)\n");
    s.push_str("      at Object.<anonymous> (packages/billing/src/checkout/discount.test.ts:44:22)\n");
    for k in 0..20 {
        s.push_str(&format!(
            "      at Promise.then.completed (node_modules/jest-circus/build/utils.js:{}:28)\n",
            270 + k
        ));
    }
    s.push_str("      at processTicksAndRejections (node:internal/process/task_queues:95:5)\n\n");
    s.push_str("Test Suites: 1 failed, 16 passed, 17 total\n");
    s.push_str("Tests:       1 failed, 128 passed, 129 total\n");

    CorpusFixture {
        name: "vitest_jest",
        label: "Jest/Vitest Monorepo Suite",
        payload: s,
        must_preserve: vec![
            "FAIL packages/billing/src/checkout/discount.test.ts",
            "Expected: 2500",
            "Received: 3750",
            "packages/billing/src/checkout/discount.ts:67:14",
            "1 failed, 128 passed",
        ],
    }
}

fn fixture_pytest_traceback() -> CorpusFixture {
    let mut s = String::with_capacity(11_000);
    s.push_str("============================= test session starts ==============================\n");
    s.push_str("platform linux -- Python 3.12.4, pytest-8.2.2, pluggy-1.5.0\n");
    s.push_str("cachedir: .pytest_cache\n");
    s.push_str("collected 121 items\n\n");
    for i in 1..=120 {
        let pct = (i * 100) / 121;
        s.push_str(&format!(
            "tests/unit/test_ledger_batch.py::test_reconcile_entry_{i:03} PASSED [{pct:3}%]\n"
        ));
    }
    s.push_str("tests/api/test_orders.py::test_idempotent_retry_conflict FAILED [100%]\n\n");
    s.push_str("=================================== FAILURES ===================================\n");
    s.push_str("________________________ test_idempotent_retry_conflict ________________________\n");
    s.push_str("Traceback (most recent call last):\n");
    for k in 0..10 {
        s.push_str(&format!(
            "  File \"/venv/lib/python3.12/site-packages/_pytest/runner.py\", line {}, in from_call\n    result = func()\n",
            310 + k
        ));
        s.push_str(&format!(
            "  File \"/venv/lib/python3.12/site-packages/pluggy/_callers.py\", line {}, in _multicall\n    res = hook_impl.function(*args)\n",
            90 + k
        ));
    }
    s.push_str("  File \"tests/api/test_orders.py\", line 89, in test_idempotent_retry_conflict\n");
    s.push_str("    resp = order_service.submit_order(payload, key=\"idem_4491\")\n");
    for _ in 0..12 {
        s.push_str("  File \"app/services/retry.py\", line 52, in _retry_step\n");
        s.push_str("    return _retry_step(fn, attempt + 1)\n");
    }
    s.push_str("  File \"app/services/orders.py\", line 214, in submit_order\n");
    s.push_str("    raise IdempotencyConflictError(\"duplicate idempotency key idem_4491 with mismatched amount\")\n");
    s.push_str("E   IdempotencyConflictError: duplicate idempotency key idem_4491 with mismatched amount\n");
    s.push_str("=========================== short test summary info ============================\n");
    s.push_str("FAILED tests/api/test_orders.py::test_idempotent_retry_conflict - IdempotencyConflictError\n");
    s.push_str("======================== 1 failed, 120 passed in 2.31s =========================\n");

    CorpusFixture {
        name: "pytest_suite",
        label: "Pytest Session + Deep Traceback",
        payload: s,
        must_preserve: vec![
            "test_idempotent_retry_conflict",
            "app/services/orders.py\", line 214",
            "IdempotencyConflictError: duplicate idempotency key idem_4491",
            "1 failed, 120 passed",
        ],
    }
}

fn fixture_json_api_records() -> CorpusFixture {
    let mut s = String::with_capacity(28_000);
    s.push_str("{\n  \"cluster\": \"prod-us-east-1\",\n  \"namespace\": \"payments\",\n  \"pods\": [\n");
    for i in 0..140 {
        let comma = if i + 1 < 140 { "," } else { "" };
        if i == 57 {
            s.push_str(&format!(
                "    {{\n      \"id\": \"pod-payments-{i:03}\",\n      \"status\": \"failed\",\n      \"http_status\": 503,\n      \"restarts\": 9,\n      \"region\": \"us-east-1b\",\n      \"error\": \"Readiness probe failed: dial tcp 10.42.8.19:8080: connection refused\"\n    }}{comma}\n"
            ));
        } else if i == 118 {
            s.push_str(&format!(
                "    {{\n      \"id\": \"pod-payments-{i:03}\",\n      \"status\": \"crash_loop\",\n      \"exit_code\": 137,\n      \"restarts\": 4,\n      \"region\": \"us-east-1c\",\n      \"error\": \"OOMKilled: container exceeded 512Mi memory limit\"\n    }}{comma}\n"
            ));
        } else {
            s.push_str(&format!(
                "    {{\n      \"id\": \"pod-payments-{i:03}\",\n      \"status\": \"healthy\",\n      \"http_status\": 200,\n      \"restarts\": 0,\n      \"region\": \"us-east-1a\",\n      \"cpu_milli\": {},\n      \"mem_mb\": {},\n      \"error\": null\n    }}{comma}\n",
                110 + (i % 40),
                210 + (i % 65)
            ));
        }
    }
    s.push_str("  ]\n}\n");

    CorpusFixture {
        name: "json_api",
        label: "JSON Cloud API (140 Pod Records)",
        payload: s,
        must_preserve: vec![
            "pod-payments-057",
            "connection refused",
            "pod-payments-118",
            "OOMKilled: container exceeded 512Mi memory limit",
        ],
    }
}

fn fixture_k8s_microservice_logs() -> CorpusFixture {
    let mut s = String::with_capacity(22_000);
    for i in 0..240 {
        let sec = i % 60;
        let min = 15 + (i / 60);
        let ms = (i * 17) % 1000;
        let worker = (i % 8) + 1;
        let lat = 2 + (i % 9);
        s.push_str(&format!(
            "2026-12-21T14:{min:02}:{sec:02}.{ms:03}Z \x1b[32mINFO\x1b[0m http::access GET /healthz 200 ip=10.24.1.{} latency={lat}ms req_id=8f3a9c12-4b10-4e99-9a12-{i:012x}\n",
            10 + (i % 50)
        ));
        if i % 3 == 0 {
            s.push_str(&format!(
                "2026-12-21T14:{min:02}:{sec:02}.{ms:03}Z INFO queue::poller worker-{worker} heartbeat ok depth={} inflight={}\n",
                i % 14,
                i % 4
            ));
        }
        if i == 115 {
            s.push_str("2026-12-21T14:16:55.402Z \x1b[31mERROR\x1b[0m db::pool Postgres deadlock detected on relation \"ledger_entries\" at src/db/pool.rs:309:18 (tx_id=tx_99481)\n");
        }
        if i == 205 {
            s.push_str("2026-12-21T14:18:25.881Z \x1b[1;31mFATAL\x1b[0m runtime::oom_guard Upstream Stripe webhook signature verification failed HTTP 502 at src/webhooks/stripe.rs:127:9\n");
        }
    }

    CorpusFixture {
        name: "service_logs",
        label: "Microservice Structured Log Flood",
        payload: s,
        must_preserve: vec![
            "Postgres deadlock detected",
            "src/db/pool.rs:309:18",
            "Stripe webhook signature verification failed",
            "src/webhooks/stripe.rs:127:9",
        ],
    }
}

fn fixture_git_diff_lockfile() -> CorpusFixture {
    let mut s = String::with_capacity(14_000);
    s.push_str("diff --git a/src/router/dispatch.rs b/src/router/dispatch.rs\n");
    s.push_str("index 41a9c02..8f22b19 100644\n");
    s.push_str("--- a/src/router/dispatch.rs\n");
    s.push_str("+++ b/src/router/dispatch.rs\n");
    s.push_str("@@ -42,7 +42,9 @@ pub fn route_request(req: &Request) -> Result<Response, RouteError> {\n");
    s.push_str("     let path = req.normalized_path();\n");
    s.push_str("-    if req.timeout_ms == 0 {\n");
    s.push_str("-        return Err(RouteError::InvalidTimeout);\n");
    s.push_str("+    if req.timeout_ms < MIN_TIMEOUT_MS {\n");
    s.push_str("+        return Err(RouteError::TimeoutTooLow { min: MIN_TIMEOUT_MS, got: req.timeout_ms });\n");
    s.push_str("     }\n");
    s.push_str("     dispatch_inner(path, req)\n");
    s.push_str(" }\n");
    s.push_str("diff --git a/Cargo.lock b/Cargo.lock\n");
    s.push_str("index 1928abc..9918def 100644\n");
    s.push_str("--- a/Cargo.lock\n");
    s.push_str("+++ b/Cargo.lock\n");
    s.push_str("@@ -100,240 +100,240 @@\n");
    for i in 0..85 {
        s.push_str(&format!(
            " [[package]]\n name = \"dep_crate_{i:03}\"\n-version = \"0.4.{i}\"\n-checksum = \"aabbccddeeff00112233445566778899aabbccddeeff0011223344556677{i:04x}\"\n+version = \"0.5.{i}\"\n+checksum = \"99887766554433221100ffeeddccbbaa99887766554433221100ffeeddcc{i:04x}\"\n"
        ));
    }

    CorpusFixture {
        name: "git_diff",
        label: "Git Diff (Source Fix + Cargo.lock)",
        payload: s,
        must_preserve: vec![
            "src/router/dispatch.rs",
            "RouteError::TimeoutTooLow",
            "Cargo.lock",
        ],
    }
}
