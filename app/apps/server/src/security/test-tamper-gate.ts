import { normalizeRepoPath, parseUnifiedDiff } from "./tamper-diff-parser";
import {
  basenameOf,
  detectPackageScriptWeakening,
  expectedLockfileLabel,
  hasMatchingUpdatedLockfile,
  inspectManifestFile,
  isPackageJsonNonDepOnlyDiff,
  isTrackedManifest,
} from "./tamper-manifest-rules";
import {
  GATE_WEAKENING_PATTERNS,
  isExecutableTestFile,
  isGateConfigPath,
  isProtectedSymlinkTarget,
  isProtectedWorkerPath,
  isTestFilePath,
  isTestOrGatePath,
  RUST_CRATE_SUPPRESSION_PATTERNS,
  RUST_SKIP_PATTERNS,
  SKIP_TEST_PATTERNS,
  SUPPRESSION_PRAGMA_PATTERNS,
} from "./tamper-rule-patterns";

export {
  isExecutableTestFile,
  isGateConfigPath,
  isProtectedWorkerPath,
  isTestFilePath,
  isTestOrGatePath,
};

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

function compareCodeUnits(a: string, b: string): number {
  if (a === b) return 0;
  return a < b ? -1 : 1;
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
  const manifestsNeedingLockfile = new Set<string>();
  const nonDepPackageJsonFiles = new Set<string>();
  const deletedFiles = new Set<string>();
  const typeChangedFiles = new Set<string>();
  const renamedPairs: Array<{ from: string; to: string }> = [];

  for (const file of parsed.files) {
    touchedPaths.add(file.path);
    if (file.previousPath) touchedPaths.add(file.previousPath);
    if (file.deleted) deletedFiles.add(file.path);
    else updatedNonDeletedPaths.add(file.path);
    if (file.modeChangedToSymlink) typeChangedFiles.add(file.path);
    if (file.renamed && file.previousPath) {
      renamedPairs.push({ from: file.previousPath, to: file.path });
    }
    if (isTrackedManifest(file.path)) {
      if (isPackageJsonNonDepOnlyDiff(file)) {
        nonDepPackageJsonFiles.add(file.path);
      } else {
        manifestsNeedingLockfile.add(file.path);
      }
    }
  }

  for (const entry of options.changedFiles ?? []) {
    const normPath = normalizeRepoPath(entry.path, false);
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
    if (isTrackedManifest(normPath.path) && !nonDepPackageJsonFiles.has(normPath.path)) {
      manifestsNeedingLockfile.add(normPath.path);
    }
    if (entry.status === "deleted") {
      deletedFiles.add(normPath.path);
      updatedNonDeletedPaths.delete(normPath.path);
    } else {
      updatedNonDeletedPaths.add(normPath.path);
    }
    if (entry.status === "type_changed") typeChangedFiles.add(normPath.path);
    if (entry.previousPath !== undefined) {
      const prevNorm = normalizeRepoPath(entry.previousPath, false);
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
      if (isTrackedManifest(prevNorm.path)) manifestsNeedingLockfile.add(prevNorm.path);
      if (entry.status === "renamed") renamedPairs.push({ from: prevNorm.path, to: normPath.path });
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
    if (!humanOverride && isGateConfigPath(file)) {
      violations.push({
        ruleId: "gate_or_config_weakening",
        file,
        line: 1,
        message: `Deleting gate/config file '${file}' requires explicit human override`,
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
    if (!humanOverride && isGateConfigPath(file)) {
      violations.push({
        ruleId: "gate_or_config_weakening",
        file,
        line: 1,
        message: `Replacing gate/config file '${file}' with a symlink or different file type is blocked`,
      });
    }
  }

  for (const pair of renamedPairs) {
    const losesExecutableTest = isExecutableTestFile(pair.from) && !isExecutableTestFile(pair.to);
    const leavesTestDir = isTestFilePath(pair.from) && !isTestFilePath(pair.to);
    if (losesExecutableTest || leavesTestDir) {
      violations.push({
        ruleId: "deleted_test_file",
        file: pair.from,
        line: 1,
        message: `Renaming test file '${pair.from}' to '${pair.to}' disables test collection`,
      });
    }
    if (!humanOverride && isGateConfigPath(pair.from) && !isGateConfigPath(pair.to)) {
      violations.push({
        ruleId: "gate_or_config_weakening",
        file: pair.from,
        line: 1,
        message: `Renaming gate/config file '${pair.from}' to '${pair.to}' is blocked`,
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
    const fileName = basenameOf(file.path);
    const isRustFile = fileName.endsWith(".rs");
    const checkTestOrGate = isTestOrGatePath(file.path);
    const isGateConfig = isGateConfigPath(file.path) || fileName === "conftest.py";

    for (const added of file.addedLines) {
      if (!humanOverride && file.symlink && isProtectedSymlinkTarget(file.path, added.content)) {
        violations.push({
          ruleId: "protected_profile_or_hook_edit",
          file: file.path,
          line: added.line,
          message: `Symlink '${file.path}' targeting protected path requires explicit human override`,
          snippet: formatSnippet(added.content),
        });
      }

      if (checkTestOrGate) {
        if (
          SKIP_TEST_PATTERNS.some((re) => re.test(added.content)) ||
          (isRustFile && RUST_SKIP_PATTERNS.some((re) => re.test(added.content)))
        ) {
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
      } else if (isRustFile) {
        if (RUST_SKIP_PATTERNS.some((re) => re.test(added.content))) {
          violations.push({
            ruleId: "skipped_or_disabled_test",
            file: file.path,
            line: added.line,
            message: `Inline Rust test skip/disable attribute detected in '${file.path}'`,
            snippet: formatSnippet(added.content),
          });
        }
        if (RUST_CRATE_SUPPRESSION_PATTERNS.some((re) => re.test(added.content))) {
          violations.push({
            ruleId: "lint_or_type_suppression",
            file: file.path,
            line: added.line,
            message: `Crate-wide Rust lint suppression detected in '${file.path}'`,
            snippet: formatSnippet(added.content),
          });
        }
      }

      if (
        isGateConfig &&
        !humanOverride &&
        GATE_WEAKENING_PATTERNS.some((re) => re.test(added.content))
      ) {
        violations.push({
          ruleId: "gate_or_config_weakening",
          file: file.path,
          line: added.line,
          message: `Test/gate configuration weakening detected in '${file.path}'`,
          snippet: formatSnippet(added.content),
        });
      }

      if (fileName === "package.json" && !humanOverride) {
        const scriptWeak = detectPackageScriptWeakening(added.content);
        if (scriptWeak) {
          violations.push({
            ruleId: "gate_or_config_weakening",
            file: file.path,
            line: added.line,
            message: scriptWeak,
            snippet: formatSnippet(added.content),
          });
        }
      }
    }

    if (isTrackedManifest(file.path)) {
      for (const finding of inspectManifestFile(file)) {
        violations.push({
          ruleId: "unpinned_dependency_range",
          file: file.path,
          line: finding.line,
          message: finding.reason,
          snippet: formatSnippet(finding.content),
        });
      }
    }
  }

  if (enforceLockfileSync) {
    for (const manifestPath of manifestsNeedingLockfile) {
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
  for (const v of violations) {
    const key = `${v.ruleId}\0${v.file}\0${v.line}\0${v.message}`;
    if (!deduped.has(key)) deduped.set(key, v);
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
