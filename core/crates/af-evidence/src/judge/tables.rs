use serde::Serialize;
use serde_json::{Value, json};

use crate::judge::{AF_PATHS, ASCII_CASEFOLD, TARGET_PATHS};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyFormat {
    Json,
    Yaml,
    Toml,
}

#[derive(Clone, Copy, Debug)]
pub struct FloorKeyRule {
    pub file: &'static str,
    pub format: KeyFormat,
    pub keys: &'static [&'static [&'static str]],
}

pub const INTERPRETER_WORDS: &[&str] = &[
    "sh", "bash", "node", "deno", "ruby", "perl", "python", "python3",
];

pub const KIT_FLOOR_PATHS: &[&str] = &[
    "**/conftest.py",
    "**/pytest.ini",
    "**/.pytest.ini",
    "**/pytest.toml",
    "**/.pytest.toml",
    "**/tox.ini",
    "**/setup.cfg",
    "**/setup.py",
    "**/.venv/**",
    "**/ruff.toml",
    "**/.ruff.toml",
    "**/mypy.ini",
    "**/.mypy.ini",
    "**/.flake8",
    "**/jest.config.*",
    "**/vitest.config.*",
    "**/vite.config.*",
    "**/vitest.workspace.*",
    "**/.mocharc.*",
    "**/karma.conf.*",
    "**/playwright.config.*",
    "**/babel.config.*",
    "**/.babelrc*",
    "**/.npmrc",
    "**/tsconfig*.json",
    "**/.eslintrc*",
    "**/eslint.config.*",
    "**/.eslintignore",
    "**/.swcrc",
    "**/ava.config.*",
    "**/.nycrc*",
    "**/.c8rc*",
    "**/next.config.*",
    "**/node_modules/**",
    "**/package.json",
    "**/.cargo/config.toml",
    "**/.cargo/config",
    "**/build.rs",
    "**/rust-toolchain",
    "**/rust-toolchain.toml",
    "**/.config/nextest.toml",
    "**/clippy.toml",
    "**/.clippy.toml",
    "**/rustfmt.toml",
    "**/.rustfmt.toml",
    "**/*.gradle",
    "**/*.gradle.kts",
    "**/gradle.properties",
    "**/buildSrc/**",
    "**/gradle/**",
    "**/gradlew",
    "**/gradlew.bat",
    "**/junit-platform.properties",
    "**/META-INF/services/org.junit.*",
    "**/lint.xml",
    "**/lint-baseline.xml",
    "**/detekt.yml",
    "**/.editorconfig",
    "**/dart_test.yaml",
    "**/analysis_options.yaml",
    "**/pubspec_overrides.yaml",
    "**/flutter_test_config.dart",
    "**/Package.swift",
    "**/Package@swift-*.swift",
    "**/Makefile",
    "**/GNUmakefile",
    "**/makefile",
    "**/*.mk",
    "**/justfile",
    "**/Taskfile.yml",
];

pub const KIT_FLOOR_ROOT_PATHS: &[&str] = &[
    "pytest/**",
    "_pytest/**",
    "pytest.py",
    "py.py",
    "pluggy/**",
    "iniconfig/**",
    "packaging/**",
    "pygments/**",
    "colorama/**",
];

pub const KIT_FLOOR_LOCK_FILES: &[&str] = &[
    "**/package-lock.json",
    "**/npm-shrinkwrap.json",
    "**/uv.lock",
    "**/pubspec.lock",
    "**/pubspec_overrides.yaml",
    "**/Cargo.lock",
    "**/gradle.lockfile",
    "**/Package.resolved",
    "**/yarn.lock",
    "**/pnpm-lock.yaml",
    "**/poetry.lock",
];

const PUBSPEC_KEYS: &[&[&str]] = &[
    &["dev_dependencies"],
    &["flutter"],
    &["dependency_overrides"],
];
const PYPROJECT_KEYS: &[&[&str]] = &[
    &["tool", "pytest"],
    &["tool", "ruff"],
    &["tool", "mypy"],
    &["project", "entry-points"],
    &["build-system"],
];
const CARGO_KEYS: &[&[&str]] = &[
    &["lib"],
    &["bin"],
    &["test"],
    &["bench"],
    &["package", "build"],
    &["package", "autotests"],
    &["workspace"],
    &["features"],
    &["profile"],
    &["patch"],
    &["replace"],
    &["lints"],
];

pub const KIT_FLOOR_KEYS: [FloorKeyRule; 3] = [
    FloorKeyRule {
        file: "**/pubspec.yaml",
        format: KeyFormat::Yaml,
        keys: PUBSPEC_KEYS,
    },
    FloorKeyRule {
        file: "**/pyproject.toml",
        format: KeyFormat::Toml,
        keys: PYPROJECT_KEYS,
    },
    FloorKeyRule {
        file: "**/Cargo.toml",
        format: KeyFormat::Toml,
        keys: CARGO_KEYS,
    },
];

pub const UV_LOCK_REVISIONS: [i64; 1] = [3];
pub const UV_PYPI_REGISTRY: &str = "https://pypi.org/simple";
pub const UV_HOSTED_ORIGIN: &str = "https://files.pythonhosted.org";
pub const PUB_HOSTED_URL: &str = "https://pub.dev";

pub const UV_TOP_KEYS: [&str; 5] = [
    "version",
    "revision",
    "requires-python",
    "package",
    "resolution-markers",
];
pub const UV_PKG_KEYS: [&str; 10] = [
    "name",
    "version",
    "source",
    "sdist",
    "wheels",
    "dependencies",
    "optional-dependencies",
    "dev-dependencies",
    "metadata",
    "resolution-markers",
];
pub const UV_DEP_KEYS: [&str; 5] = ["name", "marker", "extra", "version", "source"];
pub const UV_META_KEYS: [&str; 3] = ["requires-dist", "requires-dev", "provides-extras"];
pub const UV_REQ_KEYS: [&str; 4] = ["name", "specifier", "marker", "extras"];
pub const UV_ARTIFACT_KEYS: [&str; 4] = ["url", "hash", "size", "upload-time"];

pub const PUB_TOP_KEYS: [&str; 2] = ["packages", "sdks"];
pub const PUB_PKG_KEYS: [&str; 4] = ["dependency", "description", "source", "version"];
pub const PUB_DESC_KEYS: [&str; 3] = ["name", "sha256", "url"];

pub const PYTEST_SINGLE_FLAGS: [&str; 5] = ["-q", "-v", "-x", "-s", "--rootdir=."];
pub const PYTEST_TB_STYLES: [&str; 6] = ["auto", "long", "short", "line", "native", "no"];
pub const GRADLE_FLAGS: [&str; 5] = [
    "--offline",
    "-q",
    "--no-daemon",
    "--console=plain",
    "--stacktrace",
];
pub const CARGO_SUBCMDS: [&str; 5] = ["test", "build", "check", "clippy", "fmt"];
pub const CARGO_FLAGS: [&str; 7] = [
    "--workspace",
    "--all-targets",
    "--all-features",
    "--locked",
    "--frozen",
    "--release",
    "-q",
];
pub const FIXED_COMMANDS: [&[&str]; 10] = [
    &["ruff", "check", "."],
    &["mypy", "."],
    &["flake8", "."],
    &["flutter", "test"],
    &["flutter", "analyze"],
    &["dart", "test"],
    &["dart", "analyze"],
    &["swift", "test"],
    &["swift", "build"],
    &[
        "dart",
        "format",
        "--output=none",
        "--set-exit-if-changed",
        ".",
    ],
];

pub fn tables_json() -> Value {
    let floor_keys: Vec<Value> = KIT_FLOOR_KEYS
        .iter()
        .map(|k| {
            json!({
                "file": k.file,
                "format": k.format,
                "keys": k.keys,
            })
        })
        .collect();
    let casefold_entries: Vec<Value> = ASCII_CASEFOLD
        .iter()
        .map(|(ch, folded)| json!([format!("U+{:04X}", *ch as u32), folded]))
        .collect();
    json!({
        "target_paths": TARGET_PATHS,
        "af_paths": AF_PATHS,
        "ascii_casefold": casefold_entries,
        "interpreter_words": INTERPRETER_WORDS,
        "floor_paths_global": KIT_FLOOR_PATHS,
        "floor_paths_root": KIT_FLOOR_ROOT_PATHS,
        "floor_lock_files": KIT_FLOOR_LOCK_FILES,
        "floor_keys": floor_keys,
        "uv_lock": {
            "revisions": UV_LOCK_REVISIONS,
            "registry": UV_PYPI_REGISTRY,
            "hosted_origin": UV_HOSTED_ORIGIN,
            "top_keys": UV_TOP_KEYS,
            "pkg_keys": UV_PKG_KEYS,
            "dep_keys": UV_DEP_KEYS,
            "meta_keys": UV_META_KEYS,
            "req_keys": UV_REQ_KEYS,
            "artifact_keys": UV_ARTIFACT_KEYS,
        },
        "pub_lock": {
            "hosted_url": PUB_HOSTED_URL,
            "top_keys": PUB_TOP_KEYS,
            "pkg_keys": PUB_PKG_KEYS,
            "desc_keys": PUB_DESC_KEYS,
        },
        "grammar": {
            "pytest_single_flags": PYTEST_SINGLE_FLAGS,
            "pytest_tb_styles": PYTEST_TB_STYLES,
            "gradle_flags": GRADLE_FLAGS,
            "cargo_subcmds": CARGO_SUBCMDS,
            "cargo_flags": CARGO_FLAGS,
            "fixed_commands": FIXED_COMMANDS,
        },
        "link_modes": ["120000", "160000"],
    })
}
