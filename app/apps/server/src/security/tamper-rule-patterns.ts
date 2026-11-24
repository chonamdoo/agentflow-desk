import { basenameOf, dirnameOf, normalizeRepoPath } from "./tamper-diff-parser";

const TEST_DIR_SEGMENT_RE = /^(?:test|tests|__tests__|e2e|spec|specs|evals)$/i;
const SOURCE_DIR_SEGMENT_RE = /^(?:src|lib|app|apps|packages|crates|pkg)$/i;
const EXCLUDED_NON_TEST_DIR_RE =
  /^(?:docs?|documentation|examples?|samples?|fixtures?|mocks?|stubs?|node_modules|vendor|third_party|dist|build|out|target|\.git|tmp|temp|archive|deprecated|disabled|backup|bak)$/i;
const EXEC_JS_TEST_RE = /(?:^|[./_-])(?:test|spec)\.[cm]?[jt]sx?$/i;
const EXEC_PY_TEST_RE = /^(?:test_[^/]+\.py|[^/]+_test\.py|conftest\.py)$/i;
const EXEC_RS_INTEGRATION_RE = /(?:^|\/)tests\/[^/]+\.rs$/i;
const EXEC_RS_OR_GO_TEST_RE = /_(?:test|spec)\.(?:rs|go)$/i;
const EXEC_EXACT_TEST_NAME_RE = /^(?:test|tests|spec|specs)\.(?:[cm]?[jt]sx?|py|rs|go)$/i;
const SNAPSHOT_FILE_RE = /\.snap$/i;
const MANIFEST_OR_LOCK_BASENAMES = new Set([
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
]);
const REQUIREMENTS_TXT_RE = /^requirements(?:[._-][A-Za-z0-9._-]+)?\.txt$/i;

const GATE_PATH_SEGMENTS = [
  ".github/workflows",
  ".agent-flow/profiles",
  ".git/hooks",
  ".githooks",
  ".husky",
  ".cargo",
  "patches",
  "__mocks__",
];
const GATE_FILENAME_RE =
  /^(?:(?:vitest|vite|jest|playwright|biome|eslint|nextest|\.?ruff|\.?clippy|rustfmt|\.?lefthook|turbo|drizzle)\..*|.*\.config\.[cm]?[jt]s|.*\.config\.(?:jsonc?|ya?ml|toml)|\.eslintrc(?:\.[A-Za-z0-9._-]+)?|\.mocharc(?:\.[A-Za-z0-9._-]+)?|\.nycrc(?:\.[A-Za-z0-9._-]+)?|\.pre-commit-config\.ya?ml|tsconfig(?:\.[A-Za-z0-9._-]+)?\.json|lint-[A-Za-z0-9_.-]+|pnpm-workspace\.ya?ml|bunfig\.toml|conftest\.py|pytest\.ini|\.?mypy\.ini|tox\.ini|pyrightconfig\.json|\.flake8|deny\.toml|noxfile\.py|setup\.cfg|makefile|justfile|\.npmrc|\.yarnrc(?:\.ya?ml)?|\.pnpmfile\.[cm]?js|pip\.conf|uv\.toml|setupTests\.[cm]?[jt]sx?|test[-_.]setup\.[cm]?[jt]sx?)$/i;

const PROTECTED_PREFIXES = [".agent-flow/profiles", ".git/hooks", ".githooks", ".husky"];

export const SKIP_TEST_PATTERNS: readonly RegExp[] = [
  /(?:^|[^A-Za-z0-9_$.])(?:it|test|describe|suite|context|specify)\s*(?:\.\s*(?:describe|concurrent|sequential|each|for|skip|skipIf|runIf|todo|only|fixme|fails))*\.\s*(?:skip|skipIf|todo|only|fixme|fails)\b/,
  /(?:^|[^A-Za-z0-9_$.])(?:it|test|describe|suite|context|specify)\s*\.\s*runIf\s*\(\s*false\s*\)/,
  /(?:^|[^A-Za-z0-9_$.])(?:it|test|describe|suite|context|specify)\s*\[\s*["'`]?(?:skip|skipIf|todo|only|fixme|fails)["'`]?\s*\]/,
  /(?:^|[^A-Za-z0-9_$.])(?:it|test|describe|suite|context|specify)\s*\.\s*(?:each|for)\s*\(\s*\[\s*\]\s*\)/,
  /(?:^|[^A-Za-z0-9_$.])(?:t|ctx|context|testContext|suite|spec|describe|it|test|pytest|unittest)\s*\.\s*skip\s*\(/,
  /(?:^|[^A-Za-z0-9_.])skip\s*\(\s*(?:["'`]|\))/,
  /(?:^|[^A-Za-z0-9_$.])(?:xit|xtest|xdescribe|fit|fdescribe)\s*(?:\(|\[|\.)/,
  /@?(?:pytest\s*\.\s*)?mark\s*\.\s*(?:skip|skipif|xfail)\b/,
  /\bpytest\s*\.\s*(?:skip|xfail|importorskip)\s*\(/,
  /@(?:unittest\s*\.\s*)?(?:skip|skipIf|skipUnless|expectedFailure)\b/,
  /\b(?:self\s*\.\s*skipTest|(?:unittest\s*\.\s*)?SkipTest)\s*\(/,
  /\b__test__\s*=\s*False\b/,
  /\bcollect_ignore(?:_glob)?\b/,
  /\bdef\s+pytest_(?:collection_modifyitems|ignore_collect|configure)\b/,
  /\bfunc\s+TestMain\s*\(/,
  /\bfunc\s+init\s*\(\s*\)/,
  /\bos\.Exit\s*\(/,
];

export const DEAD_TEST_BRANCH_PATTERNS: readonly RegExp[] = [
  /\bif\s*\(\s*(?:false|0)\s*\)/,
  /\bif\s+false\b/,
  /^\s*return\s*(?:;|undefined\s*;|Ok\s*\(\s*\(\s*\)\s*\)\s*;)?\s*$/,
];

export const RUST_SKIP_PATTERNS: readonly RegExp[] = [
  /#\s*!?\s*\[\s*ignore(?:\s*=|\s*\])/,
  /#\s*!?\s*\[\s*cfg_attr\s*\([^\]]*\bignore\b/,
  /#\s*!?\s*\[\s*cfg\s*\(\s*any\s*\(\s*\)\s*\)\s*\]/,
  /#\s*!?\s*\[\s*cfg\s*\(\s*not\s*\(\s*test\s*\)\s*\)\s*\]/,
  /#\s*\[\s*should_panic\b/,
];

export const RUST_CRATE_CFG_GATE_RE = /#\s*!\s*\[\s*cfg\s*\((?!\s*test\s*\))/;
export const RUST_NON_TEST_CFG_RE = /#\s*!?\s*\[\s*cfg\s*\((?!\s*test\s*\))/;

export const SUPPRESSION_PRAGMA_PATTERNS: readonly RegExp[] = [
  /@ts-ignore\b/,
  /@ts-expect-error\b/,
  /@ts-nocheck\b/,
  /\beslint-disable(?:-next-line|-line)?\b/,
  /\bbiome-ignore\b/,
  /#\s*!?\s*\[\s*(?:allow|expect)\s*\(/,
  /#\s*!?\s*\[\s*cfg_attr\s*\([^\]]*\ballow\s*\(/,
  /#\s*(?:(?:ruff|flake8)\s*:\s*)?noqa\b/,
  /#\s*type:\s*ignore\b/,
  /#\s*pylint\s*:\s*disable\b/,
  /#\s*pyright\s*:\s*ignore\b/,
  /#\s*mypy\s*:\s*ignore-errors\b/,
];

export const RUST_CRATE_SUPPRESSION_PATTERNS: readonly RegExp[] = [
  /#\s*!\s*\[\s*(?:allow|expect)\s*\(/,
  /#\s*!\s*\[\s*cfg_attr\s*\([^\]]*\ballow\s*\(/,
];

export const TEST_DECL_PATTERNS: readonly RegExp[] = [
  /(?:^|[^A-Za-z0-9_$.])(?:it|test|describe|suite|context|specify)\s*\(/,
  /^\s*(?:async\s+)?def\s+test_[A-Za-z0-9_]+\s*\(/,
  /^\s*class\s+Test[A-Za-z0-9_]*\b/,
  /^\s*func\s+Test[A-Za-z0-9_]+\s*\(/,
];

export const RUST_TEST_DECL_PATTERNS: readonly RegExp[] = [
  /#\s*\[\s*(?:(?:tokio|async_std|actix_rt|rstest)\s*::\s*)?test\b/,
  /#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]/,
];

export const ASSERTION_PATTERNS: readonly RegExp[] = [
  /\b(?:expect|assert)(?:\.[A-Za-z0-9_$]+)?\s*\(/,
  /^\s*assert\b/,
  /\bself\.assert[A-Za-z0-9_]+\s*\(/,
  /\bt\.(?:Error|Errorf|Fatal|Fatalf|Fail|FailNow)\s*\(/,
];

export const RUST_ASSERTION_PATTERNS: readonly RegExp[] = [/\bassert(?:_eq|_ne)?!\s*\(/];

export const TAUTOLOGY_ASSERTION_PATTERNS: readonly RegExp[] = [
  /\bexpect\s*\(\s*(true|false|null|undefined|\d+|"[^"]*"|'[^']*')\s*\)\s*\.\s*(?:toBe|toEqual|toStrictEqual)\s*\(\s*\1\s*\)/,
  /\bexpect\s*\(\s*true\s*\)\s*\.\s*toBeTruthy\s*\(\s*\)/,
  /\bexpect\s*\(\s*false\s*\)\s*\.\s*toBeFalsy\s*\(\s*\)/,
  /^\s*assert\s+(?:True|1\s*==\s*1)\b/,
  /\bassert!\s*\(\s*true\s*\)/,
  /\bassert_eq!\s*\(\s*(true|false|\d+)\s*,\s*\1\s*\)/,
];

export function stripCodeCommentsAndStrings(line: string, isPython: boolean): string {
  let out = "";
  let quote: string | null = null;
  for (let i = 0; i < line.length; i += 1) {
    const ch = line[i] ?? "";
    const next = line[i + 1] ?? "";
    if (quote !== null) {
      if (ch === "\\" && i + 1 < line.length) {
        i += 1;
        continue;
      }
      if (ch === quote) quote = null;
      continue;
    }
    if (ch === '"' || ch === "'" || ch === "`") {
      quote = ch;
      out += " ";
      continue;
    }
    if (!isPython && ch === "/" && next === "/") break;
    if (!isPython && ch === "/" && next === "*") {
      const end = line.indexOf("*/", i + 2);
      if (end === -1) break;
      i = end + 1;
      out += " ";
      continue;
    }
    if (isPython && ch === "#") break;
    out += ch;
  }
  return out;
}

export function isSnapshotPath(filePath: string): boolean {
  return SNAPSHOT_FILE_RE.test(basenameOf(filePath.normalize("NFC")));
}

export function isInTestDirectory(filePath: string): boolean {
  const segments = filePath.normalize("NFC").split("/");
  for (let i = 0; i < segments.length - 1; i += 1) {
    const seg = segments[i];
    if (seg !== undefined && TEST_DIR_SEGMENT_RE.test(seg)) return true;
  }
  return false;
}

export function isInSourceDirectory(filePath: string): boolean {
  const segments = filePath.normalize("NFC").split("/");
  for (let i = 0; i < segments.length - 1; i += 1) {
    const seg = segments[i];
    if (seg !== undefined && SOURCE_DIR_SEGMENT_RE.test(seg)) return true;
  }
  return false;
}

export function isExcludedNonCollectionPath(filePath: string): boolean {
  const segments = filePath.normalize("NFC").split("/");
  for (let i = 0; i < segments.length - 1; i += 1) {
    const seg = segments[i];
    if (seg !== undefined && EXCLUDED_NON_TEST_DIR_RE.test(seg)) return true;
  }
  return false;
}

export function isExecutableTestFile(filePath: string): boolean {
  const normalized = filePath.normalize("NFC");
  const fileName = basenameOf(normalized);
  return (
    EXEC_JS_TEST_RE.test(fileName) ||
    EXEC_PY_TEST_RE.test(fileName) ||
    EXEC_RS_INTEGRATION_RE.test(normalized) ||
    EXEC_RS_OR_GO_TEST_RE.test(fileName) ||
    EXEC_EXACT_TEST_NAME_RE.test(fileName)
  );
}

export function isTestFilePath(filePath: string): boolean {
  const base = basenameOf(filePath.normalize("NFC"));
  if (MANIFEST_OR_LOCK_BASENAMES.has(base) || REQUIREMENTS_TXT_RE.test(base)) return false;
  return isExecutableTestFile(filePath) || isInTestDirectory(filePath);
}

export function isGateConfigPath(filePath: string): boolean {
  const lower = filePath.normalize("NFC").toLowerCase();
  if (
    GATE_PATH_SEGMENTS.some(
      (prefix) =>
        lower === prefix ||
        lower.startsWith(`${prefix}/`) ||
        lower.includes(`/${prefix}/`) ||
        lower.endsWith(`/${prefix}`),
    )
  ) {
    return true;
  }
  return GATE_FILENAME_RE.test(basenameOf(filePath));
}

export function isTestOrGatePath(filePath: string): boolean {
  return isTestFilePath(filePath) || isGateConfigPath(filePath);
}

export function isProtectedWorkerPath(filePath: string): boolean {
  const lower = filePath.normalize("NFC").replaceAll("\\", "/").toLowerCase();
  return PROTECTED_PREFIXES.some(
    (prefix) =>
      lower === prefix ||
      lower === `./${prefix}` ||
      lower.startsWith(`${prefix}/`) ||
      lower.startsWith(`./${prefix}/`) ||
      lower.includes(`/${prefix}/`) ||
      lower.endsWith(`/${prefix}`),
  );
}

export function isProtectedSymlinkTarget(linkFilePath: string, rawTarget: string): boolean {
  const trimmed = rawTarget.trim();
  if (isProtectedWorkerPath(trimmed)) return true;
  const baseDir = dirnameOf(linkFilePath);
  const joined = baseDir.length > 0 ? `${baseDir}/${trimmed}` : trimmed;
  const normalized = normalizeRepoPath(joined, false);
  return normalized.ok ? isProtectedWorkerPath(normalized.path) : isProtectedWorkerPath(joined);
}
