import { normalizeRepoPath } from "./tamper-diff-parser";
import { basenameOf, dirnameOf } from "./tamper-manifest-rules";

const TEST_DIR_SEGMENT_RE = /^(?:test|tests|__tests__|e2e|spec|specs|evals)$/i;
const EXEC_JS_TEST_RE = /(?:^|[./_-])(?:test|spec)\.[cm]?[jt]sx?$/i;
const EXEC_PY_TEST_RE = /^(?:test_[^/]+\.py|[^/]+_test\.py|conftest\.py)$/i;
const EXEC_RS_INTEGRATION_RE = /(?:^|\/)tests\/[^/]+\.rs$/i;
const EXEC_RS_OR_GO_TEST_RE = /_(?:test|spec)\.(?:rs|go)$/i;

const GATE_PATH_SEGMENTS = [
  ".github/workflows",
  ".agent-flow/profiles",
  ".git/hooks",
  ".githooks",
  ".husky",
];
const GATE_FILENAME_RE =
  /^(?:biome\.jsonc?|eslint\.config\.[A-Za-z0-9]+|\.eslintrc(?:\.[A-Za-z0-9]+)?|lint-[A-Za-z0-9_.-]+|vitest\.(?:config|workspace)\.[A-Za-z0-9]+|vite\.config\.[A-Za-z0-9]+|jest\.config\.[A-Za-z0-9]+|tsconfig(?:\.[A-Za-z0-9_-]+)?\.json|pytest\.ini|\.?ruff\.toml)$/i;

const PROTECTED_PREFIXES = [".agent-flow/profiles", ".git/hooks", ".githooks", ".husky"];

export const SKIP_TEST_PATTERNS: readonly RegExp[] = [
  /(?:^|[^A-Za-z0-9_$])(?:it|test|describe|suite|context|specify)\s*(?:\.\s*(?:describe|concurrent|sequential|each|for|skip|skipIf|runIf|todo|only|fixme|fails))*\.\s*(?:skip|skipIf|todo|only|fixme|fails)\b/,
  /(?:^|[^A-Za-z0-9_$])(?:it|test|describe|suite|context|specify)\s*\.\s*runIf\s*\(\s*false\s*\)/,
  /(?:^|[^A-Za-z0-9_$])(?:it|test|describe|suite|context|specify)\s*\[\s*["'`]?(?:skip|skipIf|todo|only|fixme|fails)["'`]?\s*\]/,
  /(?:^|[^A-Za-z0-9_$])(?:it|test|describe|suite|context|specify)\s*\.\s*(?:each|for)\s*\(\s*\[\s*\]\s*\)/,
  /\.\s*skip\s*\(\s*(?:["'`]|true\b|\)|async\b|function\b|\()/,
  /(?:^|[^A-Za-z0-9_.])skip\s*\(\s*(?:["'`]|\))/,
  /(?:^|[^A-Za-z0-9_$])(?:xit|xtest|xdescribe|fit|fdescribe)\s*(?:\(|\[|\.)/,
  /@?(?:pytest\s*\.\s*)?mark\s*\.\s*(?:skip|skipif|xfail)\b/,
  /\bpytest\s*\.\s*(?:skip|xfail|importorskip)\s*\(/,
  /@(?:unittest\s*\.\s*)?(?:skip|skipIf|skipUnless|expectedFailure)\b/,
  /\b(?:self\s*\.\s*skipTest|(?:unittest\s*\.\s*)?SkipTest)\s*\(/,
  /\b__test__\s*=\s*False\b/,
  /\bcollect_ignore(?:_glob)?\b/,
];

export const RUST_SKIP_PATTERNS: readonly RegExp[] = [
  /#\s*!?\s*\[\s*ignore(?:\s*=|\s*\])/,
  /#\s*!?\s*\[\s*cfg_attr\s*\([^\]]*\bignore\b/,
  /#\s*!?\s*\[\s*cfg\s*\(\s*any\s*\(\s*\)\s*\)\s*\]/,
  /#\s*!?\s*\[\s*cfg\s*\(\s*not\s*\(\s*test\s*\)\s*\)\s*\]/,
  /#\s*\[\s*should_panic\b/,
];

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

export const GATE_WEAKENING_PATTERNS: readonly RegExp[] = [
  /\bpassWithNoTests\s*:\s*true\b/,
  /"(?:strict|noImplicitAny|strictNullChecks)"\s*:\s*false\b/,
  /\ballow_module_level\s*=\s*True\b/,
  /\bcontinue-on-error\s*:\s*true\b/,
  /\bretry\s*:\s*[1-9]\d*\b/,
  /\bexclude\s*:\s*\[/,
  /(?:^|[;&|]\s*)exit\s+0\b/,
  /\|\|\s*true\b/,
];

export function isExecutableTestFile(filePath: string): boolean {
  const normalized = filePath.normalize("NFC");
  const fileName = basenameOf(normalized);
  return (
    EXEC_JS_TEST_RE.test(fileName) ||
    EXEC_PY_TEST_RE.test(fileName) ||
    EXEC_RS_INTEGRATION_RE.test(normalized) ||
    EXEC_RS_OR_GO_TEST_RE.test(fileName)
  );
}

export function isTestFilePath(filePath: string): boolean {
  if (isExecutableTestFile(filePath)) return true;
  const segments = filePath.normalize("NFC").split("/");
  for (let i = 0; i < segments.length - 1; i += 1) {
    const seg = segments[i];
    if (seg !== undefined && TEST_DIR_SEGMENT_RE.test(seg)) return true;
  }
  return false;
}

export function isGateConfigPath(filePath: string): boolean {
  const lower = filePath.normalize("NFC").toLowerCase();
  if (
    GATE_PATH_SEGMENTS.some(
      (prefix) =>
        lower === prefix || lower.startsWith(`${prefix}/`) || lower.includes(`/${prefix}/`),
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
      lower.startsWith(`${prefix}/`) ||
      lower.startsWith(`./${prefix}`) ||
      lower.includes(`/${prefix}`),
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
