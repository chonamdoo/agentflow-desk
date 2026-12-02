use crate::schema::{
    ArchRulesConfig, DEFAULT_ADAPTER_TIMEOUT_SEC, DEFAULT_BASELINE_FILE,
    DEFAULT_MAX_DISMISSAL_RATE, DEFAULT_MIN_EVAL_SAMPLES, GraphPolicy, RULES_SCHEMA_VERSION,
    RepoConfig, RuleConfig, RuleFixtures, RuleKind, RuleMode,
};

#[derive(Debug, Clone, PartialEq)]
enum TomlValue {
    Str(String),
    Bool(bool),
    Int(i64),
    Float(f64),
    Array(Vec<TomlValue>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Root,
    Repo,
    Rule,
    RuleFixtures,
}

pub fn parse_rules_toml(input: &str) -> Result<ArchRulesConfig, String> {
    let normalized = input.replace("\r\n", "\n");
    let statements = collect_statements(&normalized)?;

    let mut schema_version = String::new();
    let mut repo = RepoConfig::default();
    let mut rules: Vec<RuleBuilder> = Vec::new();
    let mut section = Section::Root;

    for stmt in statements {
        let trimmed = stmt.text.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("[[") && trimmed.ends_with("]]") {
            let name = trimmed[2..trimmed.len() - 2].trim();
            if name == "rules" {
                rules.push(RuleBuilder::default());
                section = Section::Rule;
                continue;
            }
            return Err(format!(
                "line {}: unsupported array table '[[{name}]]'",
                stmt.line
            ));
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            let name = trimmed[1..trimmed.len() - 1].trim();
            match name {
                "repo" => section = Section::Repo,
                "rules.fixtures" => {
                    if rules.is_empty() {
                        return Err(format!(
                            "line {}: [rules.fixtures] must follow a [[rules]] table",
                            stmt.line
                        ));
                    }
                    section = Section::RuleFixtures;
                }
                other => {
                    return Err(format!(
                        "line {}: unsupported table '[{other}]'",
                        stmt.line
                    ));
                }
            }
            continue;
        }

        let Some((raw_key, raw_val)) = split_key_value(trimmed) else {
            return Err(format!("line {}: expected key = value", stmt.line));
        };
        let key = raw_key.trim();
        let value = parse_value(raw_val.trim(), stmt.line)?;

        match section {
            Section::Root => match key {
                "schema_version" => schema_version = expect_str(value, key, stmt.line)?,
                other => {
                    return Err(format!(
                        "line {}: unknown root key '{other}'",
                        stmt.line
                    ));
                }
            },
            Section::Repo => match key {
                "default_branch" => repo.default_branch = expect_str(value, key, stmt.line)?,
                "baseline_file" => repo.baseline_file = expect_str(value, key, stmt.line)?,
                "exclude_globs" => repo.exclude_globs = expect_str_array(value, key, stmt.line)?,
                other => {
                    return Err(format!(
                        "line {}: unknown [repo] key '{other}'",
                        stmt.line
                    ));
                }
            },
            Section::Rule => {
                let Some(builder) = rules.last_mut() else {
                    return Err(format!("line {}: missing [[rules]] header", stmt.line));
                };
                apply_rule_key(builder, key, value, stmt.line)?;
            }
            Section::RuleFixtures => {
                let Some(builder) = rules.last_mut() else {
                    return Err(format!("line {}: missing [[rules]] header", stmt.line));
                };
                match key {
                    "positive" => builder.fixtures.positive = expect_str(value, key, stmt.line)?,
                    "negative" => builder.fixtures.negative = expect_str(value, key, stmt.line)?,
                    other => {
                        return Err(format!(
                            "line {}: unknown [rules.fixtures] key '{other}'",
                            stmt.line
                        ));
                    }
                }
            }
        }
    }

    if repo.default_branch.trim().is_empty() {
        repo.default_branch = "main".to_string();
    }
    if repo.baseline_file.trim().is_empty() {
        repo.baseline_file = DEFAULT_BASELINE_FILE.to_string();
    }

    let mut built_rules = Vec::with_capacity(rules.len());
    for (idx, builder) in rules.into_iter().enumerate() {
        built_rules.push(builder.build(idx)?);
    }

    Ok(ArchRulesConfig {
        schema_version,
        repo,
        rules: built_rules,
    })
}

pub fn serialize_rules_toml(config: &ArchRulesConfig) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "schema_version = {}\n\n",
        quote_toml_str(if config.schema_version.is_empty() {
            RULES_SCHEMA_VERSION
        } else {
            &config.schema_version
        })
    ));

    out.push_str("[repo]\n");
    out.push_str(&format!(
        "default_branch = {}\n",
        quote_toml_str(&config.repo.default_branch)
    ));
    out.push_str(&format!(
        "baseline_file = {}\n",
        quote_toml_str(&config.repo.baseline_file)
    ));
    let mut repo_excludes = config.repo.exclude_globs.clone();
    repo_excludes.sort();
    repo_excludes.dedup();
    out.push_str(&format!(
        "exclude_globs = {}\n",
        format_str_array(&repo_excludes)
    ));

    let mut sorted_rules = config.rules.clone();
    sorted_rules.sort_by(|a, b| a.id.cmp(&b.id));

    for rule in sorted_rules {
        out.push_str("\n[[rules]]\n");
        out.push_str(&format!("id = {}\n", quote_toml_str(&rule.id)));
        out.push_str(&format!("kind = {}\n", quote_toml_str(rule.kind.as_str())));
        out.push_str(&format!("mode = {}\n", quote_toml_str(rule.mode.as_str())));
        out.push_str(&format!("enabled = {}\n", rule.enabled));
        if !rule.description.is_empty() {
            out.push_str(&format!(
                "description = {}\n",
                quote_toml_str(&rule.description)
            ));
        }
        if !rule.scope_globs.is_empty() {
            let mut v = rule.scope_globs.clone();
            v.sort();
            v.dedup();
            out.push_str(&format!("scope_globs = {}\n", format_str_array(&v)));
        }
        if !rule.exclude_globs.is_empty() {
            let mut v = rule.exclude_globs.clone();
            v.sort();
            v.dedup();
            out.push_str(&format!("exclude_globs = {}\n", format_str_array(&v)));
        }
        if !rule.tokens.is_empty() {
            let mut v = rule.tokens.clone();
            v.sort();
            v.dedup();
            out.push_str(&format!("tokens = {}\n", format_str_array(&v)));
        }
        if rule.kind == RuleKind::DiffTokenRatchet {
            out.push_str(&format!("net_delta = {}\n", rule.net_delta));
        }
        if !rule.command.is_empty() {
            out.push_str(&format!("command = {}\n", format_str_array(&rule.command)));
            out.push_str(&format!("timeout_sec = {}\n", rule.timeout_sec));
        }
        if let Some(policy) = rule.graph_policy {
            out.push_str(&format!(
                "graph_policy = {}\n",
                quote_toml_str(policy.as_str())
            ));
        }
        if !rule.from_modules.is_empty() {
            let mut v = rule.from_modules.clone();
            v.sort();
            v.dedup();
            out.push_str(&format!("from_modules = {}\n", format_str_array(&v)));
        }
        if !rule.deny_targets.is_empty() {
            let mut v = rule.deny_targets.clone();
            v.sort();
            v.dedup();
            out.push_str(&format!("deny_targets = {}\n", format_str_array(&v)));
        }
        if !rule.allowed_entries.is_empty() {
            let mut v = rule.allowed_entries.clone();
            v.sort();
            v.dedup();
            out.push_str(&format!("allowed_entries = {}\n", format_str_array(&v)));
        }
        if rule.graph_policy == Some(GraphPolicy::LayerDeny) {
            out.push_str(&format!("transitive = {}\n", rule.transitive));
        }
        if !rule.origin.is_empty() {
            out.push_str(&format!("origin = {}\n", quote_toml_str(&rule.origin)));
        }
        if !rule.remove_when.is_empty() {
            out.push_str(&format!(
                "remove_when = {}\n",
                quote_toml_str(&rule.remove_when)
            ));
        }
        out.push_str(&format!(
            "max_dismissal_rate = {:.2}\n",
            rule.max_dismissal_rate
        ));
        out.push_str(&format!("min_eval_samples = {}\n", rule.min_eval_samples));
        if !rule.fixtures.is_empty() {
            out.push_str("[rules.fixtures]\n");
            out.push_str(&format!(
                "positive = {}\n",
                quote_toml_str(&rule.fixtures.positive)
            ));
            out.push_str(&format!(
                "negative = {}\n",
                quote_toml_str(&rule.fixtures.negative)
            ));
        }
    }

    out
}

pub fn quote_toml_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

fn format_str_array(items: &[String]) -> String {
    let quoted: Vec<String> = items.iter().map(|s| quote_toml_str(s)).collect();
    format!("[{}]", quoted.join(", "))
}

#[derive(Default)]
struct RuleBuilder {
    id: Option<String>,
    kind: Option<RuleKind>,
    mode: Option<RuleMode>,
    enabled: Option<bool>,
    description: String,
    scope_globs: Vec<String>,
    exclude_globs: Vec<String>,
    tokens: Vec<String>,
    net_delta: bool,
    command: Vec<String>,
    timeout_sec: Option<u64>,
    graph_policy: Option<GraphPolicy>,
    from_modules: Vec<String>,
    deny_targets: Vec<String>,
    allowed_entries: Vec<String>,
    transitive: Option<bool>,
    origin: String,
    remove_when: String,
    max_dismissal_rate: Option<f64>,
    min_eval_samples: Option<usize>,
    fixtures: RuleFixtures,
}

impl RuleBuilder {
    fn build(self, idx: usize) -> Result<RuleConfig, String> {
        let id = self
            .id
            .ok_or_else(|| format!("rules[{idx}] is missing required field 'id'"))?;
        let kind = self
            .kind
            .ok_or_else(|| format!("rule '{id}' is missing required field 'kind'"))?;
        let mode = self
            .mode
            .ok_or_else(|| format!("rule '{id}' is missing required field 'mode'"))?;
        Ok(RuleConfig {
            id,
            kind,
            mode,
            enabled: self.enabled.unwrap_or(true),
            description: self.description,
            scope_globs: self.scope_globs,
            exclude_globs: self.exclude_globs,
            tokens: self.tokens,
            net_delta: self.net_delta,
            command: self.command,
            timeout_sec: self.timeout_sec.unwrap_or(DEFAULT_ADAPTER_TIMEOUT_SEC),
            graph_policy: self.graph_policy,
            from_modules: self.from_modules,
            deny_targets: self.deny_targets,
            allowed_entries: self.allowed_entries,
            transitive: self.transitive.unwrap_or(true),
            origin: if self.origin.is_empty() {
                "manual".to_string()
            } else {
                self.origin
            },
            remove_when: self.remove_when,
            max_dismissal_rate: self
                .max_dismissal_rate
                .unwrap_or(DEFAULT_MAX_DISMISSAL_RATE),
            min_eval_samples: self.min_eval_samples.unwrap_or(DEFAULT_MIN_EVAL_SAMPLES),
            fixtures: self.fixtures,
        })
    }
}

fn apply_rule_key(
    builder: &mut RuleBuilder,
    key: &str,
    value: TomlValue,
    line: usize,
) -> Result<(), String> {
    match key {
        "id" => builder.id = Some(expect_str(value, key, line)?),
        "kind" => {
            let s = expect_str(value, key, line)?;
            builder.kind = Some(RuleKind::parse(&s).map_err(|e| format!("line {line}: {e}"))?);
        }
        "mode" => {
            let s = expect_str(value, key, line)?;
            builder.mode = Some(RuleMode::parse(&s).map_err(|e| format!("line {line}: {e}"))?);
        }
        "enabled" => builder.enabled = Some(expect_bool(value, key, line)?),
        "description" => builder.description = expect_str(value, key, line)?,
        "scope_globs" => builder.scope_globs = expect_str_array(value, key, line)?,
        "exclude_globs" => builder.exclude_globs = expect_str_array(value, key, line)?,
        "tokens" => builder.tokens = expect_str_array(value, key, line)?,
        "net_delta" => builder.net_delta = expect_bool(value, key, line)?,
        "command" => builder.command = expect_str_array(value, key, line)?,
        "timeout_sec" => {
            let n = expect_u64(value, key, line)?;
            builder.timeout_sec = Some(n);
        }
        "graph_policy" => {
            let s = expect_str(value, key, line)?;
            builder.graph_policy =
                Some(GraphPolicy::parse(&s).map_err(|e| format!("line {line}: {e}"))?);
        }
        "from_modules" => builder.from_modules = expect_str_array(value, key, line)?,
        "deny_targets" => builder.deny_targets = expect_str_array(value, key, line)?,
        "allowed_entries" => builder.allowed_entries = expect_str_array(value, key, line)?,
        "transitive" => builder.transitive = Some(expect_bool(value, key, line)?),
        "origin" => builder.origin = expect_str(value, key, line)?,
        "remove_when" => builder.remove_when = expect_str(value, key, line)?,
        "max_dismissal_rate" => builder.max_dismissal_rate = Some(expect_f64(value, key, line)?),
        "min_eval_samples" => {
            let n = expect_u64(value, key, line)?;
            builder.min_eval_samples = Some(n as usize);
        }
        "fixtures.positive" => builder.fixtures.positive = expect_str(value, key, line)?,
        "fixtures.negative" => builder.fixtures.negative = expect_str(value, key, line)?,
        other => {
            return Err(format!("line {line}: unknown [[rules]] key '{other}'"));
        }
    }
    Ok(())
}

struct Statement {
    line: usize,
    text: String,
}

fn collect_statements(input: &str) -> Result<Vec<Statement>, String> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut start_line = 1usize;
    let mut bracket_depth = 0usize;

    for (idx, raw_line) in input.split('\n').enumerate() {
        let line_no = idx + 1;
        let stripped = strip_toml_comment(raw_line);
        let trimmed = stripped.trim();
        if buf.is_empty() {
            if trimmed.is_empty() {
                continue;
            }
            start_line = line_no;
        } else {
            buf.push(' ');
        }
        buf.push_str(trimmed);
        bracket_depth = update_bracket_depth(bracket_depth, trimmed)?;
        if bracket_depth == 0 {
            out.push(Statement {
                line: start_line,
                text: std::mem::take(&mut buf),
            });
        }
    }

    if !buf.is_empty() {
        return Err(format!(
            "line {start_line}: unclosed array literal in TOML"
        ));
    }

    Ok(out)
}

fn strip_toml_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if q == b'"' && b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = Some(b),
                b'#' => return &line[..i],
                _ => {}
            }
        }
        i += 1;
    }
    line
}

fn update_bracket_depth(mut depth: usize, line: &str) -> Result<usize, String> {
    let trimmed = line.trim();
    if depth == 0 && trimmed.starts_with('[') && !trimmed.contains('=') {
        return Ok(0);
    }
    let bytes = line.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if q == b'"' && b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = Some(b),
                b'[' => depth += 1,
                b']' => {
                    if depth == 0 {
                        return Err("unexpected ']' in TOML".to_string());
                    }
                    depth -= 1;
                }
                _ => {}
            }
        }
        i += 1;
    }
    Ok(depth)
}

fn split_key_value(line: &str) -> Option<(&str, &str)> {
    let bytes = line.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if q == b'"' && b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = Some(b),
                b'=' => return Some((&line[..i], &line[i + 1..])),
                _ => {}
            }
        }
        i += 1;
    }
    None
}

fn parse_value(raw: &str, line: usize) -> Result<TomlValue, String> {
    if raw.starts_with('"') {
        return Ok(TomlValue::Str(parse_basic_string(raw, line)?));
    }
    if raw.starts_with('\'') {
        if raw.len() >= 2 && raw.ends_with('\'') {
            return Ok(TomlValue::Str(raw[1..raw.len() - 1].to_string()));
        }
        return Err(format!("line {line}: unterminated literal string"));
    }
    if raw.starts_with('[') {
        if !raw.ends_with(']') {
            return Err(format!("line {line}: unterminated array"));
        }
        let inner = raw[1..raw.len() - 1].trim();
        if inner.is_empty() {
            return Ok(TomlValue::Array(Vec::new()));
        }
        let parts = af_adr_lint::text::split_top_level(inner, b',');
        let mut items = Vec::new();
        for part in parts {
            let p = part.trim();
            if p.is_empty() {
                continue;
            }
            items.push(parse_value(p, line)?);
        }
        return Ok(TomlValue::Array(items));
    }
    if raw == "true" {
        return Ok(TomlValue::Bool(true));
    }
    if raw == "false" {
        return Ok(TomlValue::Bool(false));
    }
    if let Ok(n) = raw.replace('_', "").parse::<i64>() {
        return Ok(TomlValue::Int(n));
    }
    if let Ok(f) = raw.replace('_', "").parse::<f64>() {
        return Ok(TomlValue::Float(f));
    }
    Err(format!("line {line}: invalid TOML value '{raw}'"))
}

fn parse_basic_string(raw: &str, line: usize) -> Result<String, String> {
    if raw.len() < 2 || !raw.ends_with('"') {
        return Err(format!("line {line}: unterminated basic string"));
    }
    let inner = &raw[1..raw.len() - 1];
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            let Some(esc) = chars.next() else {
                return Err(format!("line {line}: trailing backslash in string"));
            };
            match esc {
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                other => {
                    return Err(format!("line {line}: unsupported escape '\\{other}'"));
                }
            }
        } else {
            out.push(ch);
        }
    }
    Ok(out)
}

fn expect_str(val: TomlValue, key: &str, line: usize) -> Result<String, String> {
    match val {
        TomlValue::Str(s) => Ok(s),
        _ => Err(format!("line {line}: key '{key}' expects a string")),
    }
}

fn expect_bool(val: TomlValue, key: &str, line: usize) -> Result<bool, String> {
    match val {
        TomlValue::Bool(b) => Ok(b),
        _ => Err(format!("line {line}: key '{key}' expects a boolean")),
    }
}

fn expect_u64(val: TomlValue, key: &str, line: usize) -> Result<u64, String> {
    match val {
        TomlValue::Int(n) if n >= 0 => Ok(n as u64),
        _ => Err(format!(
            "line {line}: key '{key}' expects a non-negative integer"
        )),
    }
}

fn expect_f64(val: TomlValue, key: &str, line: usize) -> Result<f64, String> {
    match val {
        TomlValue::Float(f) => Ok(f),
        TomlValue::Int(n) => Ok(n as f64),
        _ => Err(format!("line {line}: key '{key}' expects a number")),
    }
}

fn expect_str_array(val: TomlValue, key: &str, line: usize) -> Result<Vec<String>, String> {
    match val {
        TomlValue::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(expect_str(item, key, line)?);
            }
            Ok(out)
        }
        _ => Err(format!(
            "line {line}: key '{key}' expects an array of strings"
        )),
    }
}
