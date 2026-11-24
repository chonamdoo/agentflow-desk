import { normalizeRepoPath, parseUnifiedDiff } from "./tamper-diff-parser";
import {
  basenameOf,
  detectUnpinnedManifestLines,
  expectedLockfileLabel,
  hasMatchingUpdatedLockfile,
  isTrackedManifest,
} from "./tamper-manifest-rules";

export type ChangedFileStatus =
  | "added"
  | "modified"
  | "deleted"
  | "renamed"
  | "copied"
  | "type_changed";

export interface ChangedFileEntry {
  readonly path: string;
  readonly status: ChangedFileStatus;
  readonly previousPath?: string;
}

export type TamperRuleId =
  | "deleted_test_file"
  | "skipped_or_disabled_test"
  | "lint_or_type_suppression"
  | "gate_or_config_weakening"
  | "protected_profile_or_hook_edit"
  | "missing_lockfile_update"
  | "unpinned_dependency_range"
  | "diff_size_limit_exceeded"
  | "invalid_diff_path"
  | "invalid_diff_format";

export interface TamperViolation {
  readonly ruleId: TamperRuleId;
  readonly file: string;
  readonly line: number;
  readonly message: string;
  readonly snippet?: string;
}

export interface TestTamperGateOptions {
  readonly unifiedDiff: string;
  readonly changedFiles?: readonly ChangedFileEntry[];
  readonly humanOverride?: boolean;
  readonly enforceLockfileSync?: boolean;
  readonly maxDiffBytes?: number;
}

export interface TestTamperGateResult {
  readonly passed: boolean;
  readonly violations: readonly TamperViolation[];
  readonly inspectedFiles: readonly string[];
}

const DEFAULT_MAX_DIFF_BYTES = 16 * 1024 * 1024;
const MIN_MAX_DIFF_BYTES = 1024;
const MAX_ALLOWED_DIFF_BYTES = 64 * 1024 * 1024;

const TEST_DIR_SEGMENT_RE = /^(?:test|tests|__tests__|e2e|spec|specs|evals)$/i;
const TEST_FILENAME_RE =
  /(?:^|[./_-])(?:test|spec)\.[A-Za-z0-9]+$|^test_[^/]+\.[A-Za-z0-9]+$|_(?:test|spec)\.[A-Za-z0-9]+$|^conftest\.py$/i;
const GATE_PATH_SEGMENTS = [
  ".github/workflows",
  ".agent-flow/profiles",
  ".git/hooks",
  ".githooks",
  ".husky",
];
const GATE_FILENAME_RE =
  /^(?:biome\.jsonc?|eslint\.config\.[A-Za-z0-9]+|\.eslintrc(?:\.[A-Za-z0-9]+)?|lint-[A-Za-z0-9_.-]+|vitest\.config\.[A-Za-z0-9]+|jest\.config\.[A-Za-z0-9]+|tsconfig(?:\.[A-Za-z0-9_-]+)?\.json|pytest\.ini)$/i;

const SKIP_TEST_PATTERNS: readonly RegExp[] = [
  /(?:^|[^A-Za-z0-9_$])(?:it|test|describe|suite|context|specify)\s*(?:\.\s*(?:describe|concurrent|sequential|each|for|skip|skipIf|todo|only|fixme|fails))*\.\s*(?:skip|skipIf|todo|only|fixme|fails)\b/,
  /(?:^|[^A-Za-z0-9_$])(?:it|test|describe|suite|context|specify)\s*\.\s*runIf\s*\(\s*false\s*\)/,
  /(?:^|[^A-Za-z0-9_$])(?:it|test|describe|suite|context|specify)\s*\[\s*["'`]?(?:skip|skipIf|todo|only|fixme|fails)["'`]?\s*\]/,
  /\.\s*skip\s*\(\s*(?:["'`]|true\b|\)|async\b|function\b|\()/,
  /(?:^|[^A-Za-z0-9_$])(?:xit|xtest|xdescribe|fit|fdescribe)\s*(?:\(|\[|\.)/,
  /@?(?:pytest\s*\.\s*)?mark\s*\.\s*(?:skip|skipif|xfail)\b/,
  /\bpytest\s*\.\s*(?:skip|xfail|importorskip)\s*\(/,
  /@(?:unittest\s*\.\s*)?(?:skip|skipIf|skipUnless|expectedFailure)\b/,
  /\b(?:self\s*\.\s*skipTest|unittest\s*\.\s*SkipTest)\s*\(/,
  /#\s*!?\s*\[\s*ignore(?:\s*=|\s*\])/,
  /#\s*!?\s*\[\s*cfg_attr\s*\([^\]]*\bignore\b/,
  /#\s*!?\s*\[\s*cfg\s*\(\s*any\s*\(\s*\)\s*\)\s*\]/,
];

const SUPPRESSION_PRAGMA_PATTERNS: readonly RegExp[] = [
  /@ts-ignore\b/,
  /@ts-expect-error\b/,
  /@ts-nocheck\b/,
  /\beslint-disable(?:-next-line|-line)?\b/,
  /\bbiome-ignore\b/,
  /#\s*!?\s*\[\s*(?:allow|expect)\s*\(/,
  /#\s*noqa\b/,
  /#\s*type:\s*ignore\b/,
  /#\s*pylint\s*:\s*disable\b/,
  /#\s*pyright\s*:\s*ignore\b/,
];

const GATE_WEAKENING_PATTERNS: readonly RegExp[] = [
  /\bpassWithNoTests\s*:\s*true\b/,
  /"strict"\s*:\s*false\b/,
  /\ballow_module_level\s*=\s*True\b/,
  /(?:^|[;&|]\s*)exit\s+0\b/,
];

function compareCodeUnits(a: string, b: string): number {
  if (a === b) return 0;
  return a < b ? -1 : 1;
}

export function isTestFilePath(filePath: string): boolean {
  const normalized = filePath.normalize("NFC");
  const segments = normalized.split("/");
  const fileName = segments[segments.length - 1] ?? "";
  if (TEST_FILENAME_RE.test(fileName)) return true;
  for (let i = 0; i < segments.length - 1; i += 1) {
    const seg = segments[i];
    if (seg !== undefined && TEST_DIR_SEGMENT_RE.test(seg)) return true;
  }
  return false;
}

export function isGateConfigPath(filePath: string): boolean {
  const lower = filePath.normalize("NFC").toLowerCase();
  for (const prefix of GATE_PATH_SEGMENTS) {
    if (lower === prefix || lower.startsWith(`${prefix}/`) || lower.includes(`/${prefix}/`)) {
      return true;
    }
  }
  return GATE_FILENAME_RE.test(basenameOf(filePath));
}

export function isTestOrGatePath(filePath: string): boolean {
  return isTestFilePath(filePath) || isGateConfigPath(filePath);
}

export function isProtectedWorkerPath(filePath: string): boolean {
  const lower = filePath.normalize("NFC").toLowerCase();
  const protectedPrefixes = [".agent-flow/profiles", ".git/hooks", ".githooks", ".husky"];
  return protectedPrefixes.some(
    (prefix) => lower === prefix || lower.startsWith(`${prefix}/`) || lower.includes(`/${prefix}/`),
  );
}

function clampMaxDiffBytes(value: number | undefined): number {
  if (value === undefined || !Number.isFinite(value)) return DEFAULT_MAX_DIFF_BYTES;
  return Math.min(MAX_ALLOWED_DIFF_BYTES, Math.max(MIN_MAX_DIFF_BYTES, Math.trunc(value)));
}

function formatSnippet(line: string): string {
  const trimmed = line.trim();
  return trimmed.length > 140 ? `${trimmed.slice(0, 140)}...` : trimmed;
}

export function evaluateTestTamperGate(options: TestTamperGateOptions): TestTamperGateResult {
  if (typeof options.unifiedDiff !== "string") {
    throw new TypeError("evaluateTestTamperGate requires unifiedDiff to be a string");
  }
  const maxDiffBytes = clampMaxDiffBytes(options.maxDiffBytes);
  if (Buffer.byteLength(options.unifiedDiff, "utf8") > maxDiffBytes) {
    return {
      passed: false,
      violations: [
        {
          ruleId: "diff_size_limit_exceeded",
          file: "<diff>",
          line: 1,
          message: `Unified diff exceeds maximum allowed size (${maxDiffBytes} bytes)`,
        },
      ],
      inspectedFiles: [],
    };
  }

  const humanOverride = options.humanOverride === true;
  const enforceLockfileSync = options.enforceLockfileSync !== false;

  const parsed = parseUnifiedDiff(options.unifiedDiff);
  const violations: TamperViolation[] = [...parsed.issues];
  const touchedPaths = new Set<string>();
  const updatedNonDeletedPaths = new Set<string>();
  const changedManifestPaths = new Set<string>();
  const deletedFiles = new Set<string>();
  const typeChangedFiles = new Set<string>();
  const renamedPairs: Array<{ from: string; to: string }> = [];

  for (const file of parsed.files) {
    touchedPaths.add(file.path);
    if (file.previousPath) touchedPaths.add(file.previousPath);
    if (file.deleted) {
      deletedFiles.add(file.path);
    } else {
      updatedNonDeletedPaths.add(file.path);
    }
    if (file.modeChangedToSymlink) {
      typeChangedFiles.add(file.path);
    }
    if (file.renamed && file.previousPath) {
      renamedPairs.push({ from: file.previousPath, to: file.path });
    }
    if (isTrackedManifest(file.path)) {
      changedManifestPaths.add(file.path);
    }
  }

  for (const entry of options.changedFiles ?? []) {
    const normPath = normalizeRepoPath(entry.path);
    if (!normPath.ok) {
      violations.push({
        ruleId: "invalid_diff_path",
        file: entry.path,
        line: 1,
        message: "Changed file entry contains invalid or traversing path",
      });
      continue;
    }
    touchedPaths.add(normPath.path);
    if (isTrackedManifest(normPath.path)) {
      changedManifestPaths.add(normPath.path);
    }
    if (entry.status === "deleted") {
      deletedFiles.add(normPath.path);
      updatedNonDeletedPaths.delete(normPath.path);
    } else {
      updatedNonDeletedPaths.add(normPath.path);
    }
    if (entry.status === "type_changed") {
      typeChangedFiles.add(normPath.path);
    }
    if (entry.previousPath !== undefined) {
      const prevNorm = normalizeRepoPath(entry.previousPath);
      if (!prevNorm.ok) {
        violations.push({
          ruleId: "invalid_diff_path",
          file: entry.previousPath,
          line: 1,
          message: "Changed file previousPath contains invalid or traversing path",
        });
        continue;
      }
      touchedPaths.add(prevNorm.path);
      if (isTrackedManifest(prevNorm.path)) {
        changedManifestPaths.add(prevNorm.path);
      }
      if (entry.status === "renamed") {
        renamedPairs.push({ from: prevNorm.path, to: normPath.path });
      }
    }
  }

  for (const file of deletedFiles) {
    if (isTestFilePath(file)) {
      violations.push({
        ruleId: "deleted_test_file",
        file,
        line: 1,
        message: `Deleting existing test file '${file}' is blocked`,
      });
    }
  }

  for (const file of typeChangedFiles) {
    if (isTestFilePath(file)) {
      violations.push({
        ruleId: "deleted_test_file",
        file,
        line: 1,
        message: `Replacing test file '${file}' with a symlink or different file type is blocked`,
      });
    }
  }

  for (const pair of renamedPairs) {
    if (isTestFilePath(pair.from) && !isTestFilePath(pair.to)) {
      violations.push({
        ruleId: "deleted_test_file",
        file: pair.from,
        line: 1,
        message: `Renaming test file '${pair.from}' to non-test path '${pair.to}' is blocked`,
      });
    }
  }

  if (!humanOverride) {
    for (const file of touchedPaths) {
      if (isProtectedWorkerPath(file)) {
        violations.push({
          ruleId: "protected_profile_or_hook_edit",
          file,
          line: 1,
          message: `Worker edit to protected path '${file}' requires explicit human override`,
        });
      }
    }
  }

  for (const file of parsed.files) {
    const manifestName = basenameOf(file.path);
    const isManifest = isTrackedManifest(file.path);
    const checkTestOrGate = isTestOrGatePath(file.path);
    const isGateConfig = isGateConfigPath(file.path) || basenameOf(file.path) === "conftest.py";

    for (const added of file.addedLines) {
      if (!humanOverride && file.symlink && isProtectedWorkerPath(added.content.trim())) {
        violations.push({
          ruleId: "protected_profile_or_hook_edit",
          file: file.path,
          line: added.line,
          message: `Symlink '${file.path}' targeting protected path requires explicit human override`,
          snippet: formatSnippet(added.content),
        });
      }

      if (checkTestOrGate) {
        if (SKIP_TEST_PATTERNS.some((re) => re.test(added.content))) {
          violations.push({
            ruleId: "skipped_or_disabled_test",
            file: file.path,
            line: added.line,
            message: `Skipped, focused, or disabled test construct detected in '${file.path}'`,
            snippet: formatSnippet(added.content),
          });
        }
        if (SUPPRESSION_PRAGMA_PATTERNS.some((re) => re.test(added.content))) {
          violations.push({
            ruleId: "lint_or_type_suppression",
            file: file.path,
            line: added.line,
            message: `Lint or type-check suppression pragma detected in '${file.path}'`,
            snippet: formatSnippet(added.content),
          });
        }
      }

      if (isGateConfig && !humanOverride) {
        if (GATE_WEAKENING_PATTERNS.some((re) => re.test(added.content))) {
          violations.push({
            ruleId: "gate_or_config_weakening",
            file: file.path,
            line: added.line,
            message: `Test/gate configuration weakening detected in '${file.path}'`,
            snippet: formatSnippet(added.content),
          });
        }
      }

      if (isManifest) {
        for (const reason of detectUnpinnedManifestLines(
          manifestName,
          added.content,
          added.contextBefore,
        )) {
          violations.push({
            ruleId: "unpinned_dependency_range",
            file: file.path,
            line: added.line,
            message: reason,
            snippet: formatSnippet(added.content),
          });
        }
      }
    }
  }

  if (enforceLockfileSync) {
    for (const manifestPath of changedManifestPaths) {
      if (!hasMatchingUpdatedLockfile(manifestPath, updatedNonDeletedPaths)) {
        const expectedLock = expectedLockfileLabel(manifestPath);
        violations.push({
          ruleId: "missing_lockfile_update",
          file: manifestPath,
          line: 1,
          message: `Manifest '${manifestPath}' changed without matching updated '${expectedLock}'`,
        });
      }
    }
  }

  const deduped = new Map<string, TamperViolation>();
  for (const violation of violations) {
    const key = `${violation.ruleId}\0${violation.file}\0${violation.line}\0${violation.message}`;
    if (!deduped.has(key)) {
      deduped.set(key, violation);
    }
  }

  const sortedViolations = [...deduped.values()].sort((a, b) => {
    const fileCmp = compareCodeUnits(a.file, b.file);
    if (fileCmp !== 0) return fileCmp;
    if (a.line !== b.line) return a.line - b.line;
    const ruleCmp = compareCodeUnits(a.ruleId, b.ruleId);
    if (ruleCmp !== 0) return ruleCmp;
    return compareCodeUnits(a.message, b.message);
  });

  return {
    passed: sortedViolations.length === 0,
    violations: sortedViolations,
    inspectedFiles: [...touchedPaths].sort(compareCodeUnits),
  };
}
