/// Unified / Git Diff Compressor.
/// Collapses noisy lockfiles (`Cargo.lock`, `package-lock.json`, `pnpm-lock.yaml`, `yarn.lock`),
/// minified bundles/maps, and huge repetitive generated hunks into concise summaries while
/// preserving real source code changes and hunk headers (`@@ ... @@`).
pub fn compress_diff(input: &str) -> String {
    let lines: Vec<&str> = input.lines().collect();
    if lines.is_empty() {
        return String::new();
    }

    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut i = 0usize;

    while i < lines.len() {
        let line = lines[i];
        if let Some(file_path) = extract_diff_target_path(line) {
            let section_start = i;
            i += 1;
            while i < lines.len() && extract_diff_target_path(lines[i]).is_none() {
                i += 1;
            }
            let section = &lines[section_start..i];

            if is_generated_or_lock_file(file_path) && section.len() > 8 {
                let added = section
                    .iter()
                    .filter(|l| l.starts_with('+') && !l.starts_with("+++"))
                    .count();
                let removed = section
                    .iter()
                    .filter(|l| l.starts_with('-') && !l.starts_with("---"))
                    .count();
                out.push(section[0].to_string());
                out.push(format!(
                    "[TokenSlim: collapsed generated/lockfile diff for {file_path} (+{added}/-{removed} lines)]"
                ));
            } else {
                for &sec_line in section {
                    // Truncate ultra-long minified single-line diff hunks (> 500 chars)
                    if sec_line.len() > 500 && (sec_line.starts_with('+') || sec_line.starts_with('-')) {
                        let mut end = 240;
                        while end > 0 && !sec_line.is_char_boundary(end) {
                            end -= 1;
                        }
                        let omitted = sec_line.len() - end;
                        out.push(format!("{} ... [+{omitted} chars]", &sec_line[..end]));
                    } else {
                        out.push(sec_line.to_string());
                    }
                }
            }
        } else {
            out.push(line.to_string());
            i += 1;
        }
    }

    out.join("\n")
}

fn extract_diff_target_path(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("diff --git ")?;
    if let Some(b_idx) = rest.rfind(" b/") {
        Some(&rest[b_idx + 3..])
    } else {
        rest.split_whitespace().last()
    }
}

fn is_generated_or_lock_file(path: &str) -> bool {
    let file_name = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path);
    matches!(
        file_name,
        "Cargo.lock"
            | "package-lock.json"
            | "pnpm-lock.yaml"
            | "yarn.lock"
            | "bun.lock"
            | "bun.lockb"
            | "poetry.lock"
            | "uv.lock"
            | "go.sum"
            | "composer.lock"
            | "Gemfile.lock"
    ) || file_name.ends_with(".min.js")
        || file_name.ends_with(".min.css")
        || file_name.ends_with(".js.map")
        || file_name.ends_with(".css.map")
}
