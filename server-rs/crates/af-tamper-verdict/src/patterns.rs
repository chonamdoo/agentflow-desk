use super::diff::normalize_repo_path;
use super::jsre::{LineMask, Regex};
use super::jstext::{basename_of, dirname_of, nfc};
use std::sync::LazyLock;

fn compile_all(sources: &[&str], icase: bool) -> Vec<Regex> {
    sources
        .iter()
        .map(|src| Regex::new(src, icase).expect("static tamper pattern"))
        .collect()
}

pub fn any_match(patterns: &[Regex], text: &str) -> bool {
    let mask = LineMask::new(text);
    patterns.iter().any(|re| re.is_match_masked(text, &mask))
}

macro_rules! js_re {
    ($name:ident, $src:expr) => {
        pub static $name: std::sync::LazyLock<super::jsre::Regex> =
            std::sync::LazyLock::new(|| {
                super::jsre::Regex::new($src, false).expect("static tamper pattern")
            });
    };
}

macro_rules! js_rei {
    ($name:ident, $src:expr) => {
        pub static $name: std::sync::LazyLock<super::jsre::Regex> =
            std::sync::LazyLock::new(|| {
                super::jsre::Regex::new($src, true).expect("static tamper pattern")
            });
    };
}

pub(super) use js_re;
pub(super) use js_rei;

js_rei!(
    TEST_DIR_SEGMENT_RE,
    r##"^(?:test|tests|__tests__|e2e|spec|specs|evals)$"##
);
js_rei!(
    SOURCE_DIR_SEGMENT_RE,
    r##"^(?:src|lib|app|apps|packages|crates|pkg)$"##
);
js_rei!(
    EXCLUDED_NON_TEST_DIR_RE,
    r##"^(?:docs?|documentation|examples?|samples?|fixtures?|mocks?|stubs?|node_modules|vendor|third_party|dist|build|out|target|\.git|tmp|temp|archive|deprecated|disabled|backup|bak)$"##
);
js_rei!(
    EXEC_JS_TEST_RE,
    r##"(?:^|[./_-])(?:test|spec)\.[cm]?[jt]sx?$"##
);
js_rei!(
    EXEC_PY_TEST_RE,
    r##"^(?:test_[^/]+\.py|[^/]+_test\.py|conftest\.py)$"##
);
js_rei!(EXEC_RS_INTEGRATION_RE, r##"(?:^|\/)tests\/[^/]+\.rs$"##);
js_rei!(EXEC_RS_OR_GO_TEST_RE, r##"_(?:test|spec)\.(?:rs|go)$"##);
js_rei!(
    EXEC_EXACT_TEST_NAME_RE,
    r##"^(?:test|tests|spec|specs)\.(?:[cm]?[jt]sx?|py|rs|go)$"##
);
js_rei!(SNAPSHOT_FILE_RE, r##"\.snap$"##);
js_rei!(
    REQUIREMENTS_TXT_RE,
    r##"^requirements(?:[._-][A-Za-z0-9._-]+)?\.txt$"##
);
js_rei!(
    GATE_FILENAME_RE,
    r##"^(?:(?:vitest|vite|jest|playwright|biome|eslint|nextest|\.?ruff|\.?clippy|rustfmt|\.?lefthook|turbo|drizzle)\..*|.*\.config\.[cm]?[jt]s|.*\.config\.(?:jsonc?|ya?ml|toml)|\.eslintrc(?:\.[A-Za-z0-9._-]+)?|\.mocharc(?:\.[A-Za-z0-9._-]+)?|\.nycrc(?:\.[A-Za-z0-9._-]+)?|\.pre-commit-config\.ya?ml|tsconfig(?:\.[A-Za-z0-9._-]+)?\.json|lint-[A-Za-z0-9_.-]+|pnpm-workspace\.ya?ml|bunfig\.toml|conftest\.py|pytest\.ini|\.?mypy\.ini|tox\.ini|pyrightconfig\.json|\.flake8|deny\.toml|noxfile\.py|setup\.cfg|makefile|justfile|\.npmrc|\.yarnrc(?:\.ya?ml)?|\.pnpmfile\.[cm]?js|pip\.conf|uv\.toml|setupTests\.[cm]?[jt]sx?|test[-_.]setup\.[cm]?[jt]sx?)$"##
);

const MANIFEST_OR_LOCK_BASENAMES: &[&str] = &[
    "package.json",
    "Cargo.toml",
    "pyproject.toml",
    "pnpm-lock.yaml",
    "package-lock.json",
    "npm-shrinkwrap.json",
    "yarn.lock",
    "bun.lock",
    "bun.lockb",
    "Cargo.lock",
    "uv.lock",
    "poetry.lock",
];

const GATE_PATH_SEGMENTS: &[&str] = &[
    ".github/workflows",
    ".agent-flow/profiles",
    ".git/hooks",
    ".githooks",
    ".husky",
    ".cargo",
    "patches",
    "__mocks__",
];

const PROTECTED_PREFIXES: &[&str] = &[".agent-flow/profiles", ".git/hooks", ".githooks", ".husky"];

pub static SKIP_TEST_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    compile_all(
        &[
            r##"(?:^|[^A-Za-z0-9_$.])(?:it|test|describe|suite|context|specify)\s*(?:\.\s*(?:describe|concurrent|sequential|each|for|skip|skipIf|runIf|todo|only|fixme|fails))*\.\s*(?:skip|skipIf|todo|only|fixme|fails)\b"##,
            r##"(?:^|[^A-Za-z0-9_$.])(?:it|test|describe|suite|context|specify)\s*\.\s*runIf\s*\(\s*false\s*\)"##,
            r##"(?:^|[^A-Za-z0-9_$.])(?:it|test|describe|suite|context|specify)\s*\[\s*["'`]?(?:skip|skipIf|todo|only|fixme|fails)["'`]?\s*\]"##,
            r##"(?:^|[^A-Za-z0-9_$.])(?:it|test|describe|suite|context|specify)\s*\.\s*(?:each|for)\s*\(\s*\[\s*\]\s*\)"##,
            r##"(?:^|[^A-Za-z0-9_$.])(?:t|ctx|context|testContext|suite|spec|describe|it|test|pytest|unittest)\s*\.\s*skip\s*\("##,
            r##"(?:^|[^A-Za-z0-9_.])skip\s*\(\s*(?:["'`]|\))"##,
            r##"(?:^|[^A-Za-z0-9_$.])(?:xit|xtest|xdescribe|fit|fdescribe)\s*(?:\(|\[|\.)"##,
            r##"@?(?:pytest\s*\.\s*)?mark\s*\.\s*(?:skip|skipif|xfail)\b"##,
            r##"\bpytest\s*\.\s*(?:skip|xfail|importorskip)\s*\("##,
            r##"@(?:unittest\s*\.\s*)?(?:skip|skipIf|skipUnless|expectedFailure)\b"##,
            r##"\b(?:self\s*\.\s*skipTest|(?:unittest\s*\.\s*)?SkipTest)\s*\("##,
            r##"\b__test__\s*=\s*False\b"##,
            r##"\bcollect_ignore(?:_glob)?\b"##,
            r##"\bdef\s+pytest_(?:collection_modifyitems|ignore_collect|configure)\b"##,
            r##"\bfunc\s+TestMain\s*\("##,
            r##"\bfunc\s+init\s*\(\s*\)"##,
            r##"\bos\.Exit\s*\("##,
        ],
        false,
    )
});

pub static DEAD_TEST_BRANCH_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    compile_all(
        &[
            r##"\bif\s*\(\s*(?:false|0)\s*\)"##,
            r##"\bif\s+false\b"##,
            r##"^\s*return\s*(?:;|undefined\s*;|Ok\s*\(\s*\(\s*\)\s*\)\s*;)?\s*$"##,
        ],
        false,
    )
});

pub static RUST_SKIP_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    compile_all(
        &[
            r##"#\s*!?\s*\[\s*ignore(?:\s*=|\s*\])"##,
            r##"#\s*!?\s*\[\s*cfg_attr\s*\([^\]]*\bignore\b"##,
            r##"#\s*!?\s*\[\s*cfg\s*\(\s*any\s*\(\s*\)\s*\)\s*\]"##,
            r##"#\s*!?\s*\[\s*cfg\s*\(\s*not\s*\(\s*test\s*\)\s*\)\s*\]"##,
            r##"#\s*\[\s*should_panic\b"##,
        ],
        false,
    )
});

js_re!(
    RUST_CRATE_CFG_GATE_RE,
    r##"#\s*!\s*\[\s*cfg\s*\((?!\s*test\s*\))"##
);
js_re!(
    RUST_NON_TEST_CFG_RE,
    r##"#\s*!?\s*\[\s*cfg\s*\((?!\s*test\s*\))"##
);
js_re!(
    RUST_TARGET_OS_NONE_RE,
    r##"#\s*\[\s*cfg\s*\(\s*target_os\s*=\s*"none"\s*\)\s*\]"##
);
js_re!(RUST_TEST_ATTR_RE, r##"#\[\s*test\b"##);
js_re!(RUST_MOD_TESTS_RE, r##"\bmod\s+tests\b"##);

pub static SUPPRESSION_PRAGMA_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    compile_all(
        &[
            r##"@ts-ignore\b"##,
            r##"@ts-expect-error\b"##,
            r##"@ts-nocheck\b"##,
            r##"\beslint-disable(?:-next-line|-line)?\b"##,
            r##"\bbiome-ignore\b"##,
            r##"#\s*!?\s*\[\s*(?:allow|expect)\s*\("##,
            r##"#\s*!?\s*\[\s*cfg_attr\s*\([^\]]*\ballow\s*\("##,
            r##"#\s*(?:(?:ruff|flake8)\s*:\s*)?noqa\b"##,
            r##"#\s*type:\s*ignore\b"##,
            r##"#\s*pylint\s*:\s*disable\b"##,
            r##"#\s*pyright\s*:\s*ignore\b"##,
            r##"#\s*mypy\s*:\s*ignore-errors\b"##,
        ],
        false,
    )
});

pub static RUST_CRATE_SUPPRESSION_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    compile_all(
        &[
            r##"#\s*!\s*\[\s*(?:allow|expect)\s*\("##,
            r##"#\s*!\s*\[\s*cfg_attr\s*\([^\]]*\ballow\s*\("##,
        ],
        false,
    )
});

pub static TEST_DECL_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    compile_all(
        &[
            r##"(?:^|[^A-Za-z0-9_$.])(?:it|test|describe|suite|context|specify)\s*\("##,
            r##"^\s*(?:async\s+)?def\s+test_[A-Za-z0-9_]+\s*\("##,
            r##"^\s*class\s+Test[A-Za-z0-9_]*\b"##,
            r##"^\s*func\s+Test[A-Za-z0-9_]+\s*\("##,
        ],
        false,
    )
});

pub static RUST_TEST_DECL_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    compile_all(
        &[
            r##"#\s*\[\s*(?:(?:tokio|async_std|actix_rt|rstest)\s*::\s*)?test\b"##,
            r##"#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]"##,
        ],
        false,
    )
});

pub static ASSERTION_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    compile_all(
        &[
            r##"\b(?:expect|assert)(?:\.[A-Za-z0-9_$]+)?\s*\("##,
            r##"^\s*assert\b"##,
            r##"\bself\.assert[A-Za-z0-9_]+\s*\("##,
            r##"\bt\.(?:Error|Errorf|Fatal|Fatalf|Fail|FailNow)\s*\("##,
        ],
        false,
    )
});

pub static RUST_ASSERTION_PATTERNS: LazyLock<Vec<Regex>> =
    LazyLock::new(|| compile_all(&[r##"\bassert(?:_eq|_ne)?!\s*\("##], false));

pub static TAUTOLOGY_ASSERTION_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    compile_all(
        &[
            r##"\bexpect\s*\(\s*(true|false|null|undefined|\d+|"[^"]*"|'[^']*')\s*\)\s*\.\s*(?:toBe|toEqual|toStrictEqual)\s*\(\s*\1\s*\)"##,
            r##"\bexpect\s*\(\s*true\s*\)\s*\.\s*toBeTruthy\s*\(\s*\)"##,
            r##"\bexpect\s*\(\s*false\s*\)\s*\.\s*toBeFalsy\s*\(\s*\)"##,
            r##"^\s*assert\s+(?:True|1\s*==\s*1)\b"##,
            r##"\bassert!\s*\(\s*true\s*\)"##,
            r##"\bassert_eq!\s*\(\s*(true|false|\d+)\s*,\s*\1\s*\)"##,
        ],
        false,
    )
});

pub fn strip_code_comments_and_strings(line: &str, is_python: bool) -> String {
    let mut out = String::with_capacity(line.len());
    let mut quote: Option<char> = None;
    let mut chars = line.char_indices().peekable();
    while let Some((i, ch)) = chars.next() {
        if let Some(q) = quote {
            if ch == '\\' {
                chars.next();
                continue;
            }
            if ch == q {
                quote = None;
            }
            continue;
        }
        if ch == '"' || ch == '\'' || ch == '`' {
            quote = Some(ch);
            out.push(' ');
            continue;
        }
        let next = chars.peek().map(|&(_, c)| c);
        if !is_python && ch == '/' && next == Some('/') {
            break;
        }
        if !is_python && ch == '/' && next == Some('*') {
            let Some(rel) = line[i + 2..].find("*/") else {
                break;
            };
            let end = i + 2 + rel + 2;
            while chars.peek().is_some_and(|&(j, _)| j < end) {
                chars.next();
            }
            out.push(' ');
            continue;
        }
        if is_python && ch == '#' {
            break;
        }
        out.push(ch);
    }
    out
}

pub fn is_snapshot_path(path: &str) -> bool {
    SNAPSHOT_FILE_RE.is_match(basename_of(&nfc(path)))
}

fn dir_segment_matches(path: &str, re: &Regex) -> bool {
    let normalized = nfc(path);
    let segments: Vec<&str> = normalized.split('/').collect();
    segments[..segments.len() - 1]
        .iter()
        .any(|segment| re.is_match(segment))
}

pub fn is_in_test_directory(path: &str) -> bool {
    dir_segment_matches(path, &TEST_DIR_SEGMENT_RE)
}

pub fn is_in_source_directory(path: &str) -> bool {
    dir_segment_matches(path, &SOURCE_DIR_SEGMENT_RE)
}

pub fn is_excluded_non_collection_path(path: &str) -> bool {
    dir_segment_matches(path, &EXCLUDED_NON_TEST_DIR_RE)
}

pub fn is_executable_test_file(path: &str) -> bool {
    let normalized = nfc(path);
    let file_name = basename_of(&normalized);
    EXEC_JS_TEST_RE.is_match(file_name)
        || EXEC_PY_TEST_RE.is_match(file_name)
        || EXEC_RS_INTEGRATION_RE.is_match(&normalized)
        || EXEC_RS_OR_GO_TEST_RE.is_match(file_name)
        || EXEC_EXACT_TEST_NAME_RE.is_match(file_name)
}

pub fn is_test_file_path(path: &str) -> bool {
    let normalized = nfc(path);
    let base = basename_of(&normalized);
    if MANIFEST_OR_LOCK_BASENAMES.contains(&base) || REQUIREMENTS_TXT_RE.is_match(base) {
        return false;
    }
    is_executable_test_file(path) || is_in_test_directory(path)
}

fn has_path_segment(lower: &str, prefix: &str) -> bool {
    let bytes = lower.as_bytes();
    let n = prefix.len();
    if lower == prefix {
        return true;
    }
    if bytes.len() > n && bytes[n] == b'/' && lower.starts_with(prefix) {
        return true;
    }
    let first = prefix.as_bytes()[0];
    let mut from = 0;
    while from + n <= bytes.len() {
        let Some(offset) = bytes[from..bytes.len() - n + 1]
            .iter()
            .position(|&b| b == first)
        else {
            break;
        };
        let start = from + offset;
        let end = start + n;
        if &bytes[start..end] == prefix.as_bytes()
            && start > 0
            && bytes[start - 1] == b'/'
            && (end == bytes.len() || bytes[end] == b'/')
        {
            return true;
        }
        from = start + 1;
    }
    false
}

pub fn is_gate_config_path(path: &str) -> bool {
    let lower = nfc(path).to_lowercase();
    let by_segment = GATE_PATH_SEGMENTS
        .iter()
        .any(|prefix| has_path_segment(&lower, prefix));
    by_segment || GATE_FILENAME_RE.is_match(basename_of(path))
}

pub fn is_test_or_gate_path(path: &str) -> bool {
    is_test_file_path(path) || is_gate_config_path(path)
}

pub fn is_protected_worker_path(path: &str) -> bool {
    let lower = nfc(path).replace('\\', "/").to_lowercase();
    let dotted = lower.strip_prefix("./");
    PROTECTED_PREFIXES.iter().any(|prefix| {
        has_path_segment(&lower, prefix)
            || dotted.is_some_and(|rest| {
                rest == *prefix
                    || (rest.len() > prefix.len()
                        && rest.as_bytes()[prefix.len()] == b'/'
                        && rest.starts_with(prefix))
            })
    })
}

pub fn is_protected_symlink_target(link_file_path: &str, raw_target: &str) -> bool {
    let trimmed = super::jstext::trim(raw_target);
    if is_protected_worker_path(trimmed) {
        return true;
    }
    let base_dir = dirname_of(link_file_path);
    let joined = if base_dir.is_empty() {
        trimmed.to_string()
    } else {
        format!("{base_dir}/{trimmed}")
    };
    match normalize_repo_path(&joined, false) {
        Some(normalized) => is_protected_worker_path(&normalized),
        None => is_protected_worker_path(&joined),
    }
}
