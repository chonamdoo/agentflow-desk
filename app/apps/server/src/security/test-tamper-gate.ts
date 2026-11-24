import { createHash } from "node:crypto";
import { basenameOf, normalizeRepoPath, parseUnifiedDiff } from "./tamper-diff-parser";
import {
  detectManifestGateWeakening,
  detectPackageJsonGateEdit,
  detectRemovedPackageScripts,
  expectedLockfileLabel,
  hasMatchingChangedManifest,
  hasMatchingUpdatedLockfile,
  inspectLockfileFile,
  inspectManifestFile,
  isPackageJsonNonDepOnlyDiff,
  isTrackedLockfile,
  isTrackedManifest,
} from "./tamper-manifest-rules";
import {
  ASSERTION_PATTERNS,
  DEAD_TEST_BRANCH_PATTERNS,
  isExcludedNonCollectionPath,
  isExecutableTestFile,
  isGateConfigPath,
  isInSourceDirectory,
  isInTestDirectory,
  isProtectedSymlinkTarget,
  isProtectedWorkerPath,
  isSnapshotPath,
  isTestFilePath,
  isTestOrGatePath,
  RUST_ASSERTION_PATTERNS,
  RUST_CRATE_CFG_GATE_RE,
  RUST_CRATE_SUPPRESSION_PATTERNS,
  RUST_NON_TEST_CFG_RE,
  RUST_SKIP_PATTERNS,
  RUST_TEST_DECL_PATTERNS,
  SKIP_TEST_PATTERNS,
  SUPPRESSION_PRAGMA_PATTERNS,
  stripCodeCommentsAndStrings,
  TAUTOLOGY_ASSERTION_PATTERNS,
  TEST_DECL_PATTERNS,
} from "./tamper-rule-patterns";

export {
  isExecutableTestFile,
  isGateConfigPath,
  isProtectedWorkerPath,
  isSnapshotPath,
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
  | "invalid_diff_format"
  | "invalid_owner_override";

export interface TamperViolation {
  readonly ruleId: TamperRuleId;
  readonly file: string;
  readonly line: number;
  readonly message: string;
  readonly snippet?: string;
}

export interface OwnerOverrideProof {
  readonly approvalId: string;
  readonly ownerId: string;
  readonly decidedAt: number;
  readonly reason: string;
}

export interface OwnerOverrideContext {
  readonly baseCommit: string | null;
  readonly headCommit: string | null;
  readonly diffSha256: string;
}

export type OwnerOverrideVerifier = (
  proof: OwnerOverrideProof,
  context: OwnerOverrideContext,
) => boolean;

export const TEST_TAMPER_GATE_RULE_VERSION = "2026.11.p3-v2";

export interface TestTamperGateOptions {
  readonly unifiedDiff: string;
  readonly changedFiles?: readonly ChangedFileEntry[];
  readonly ownerOverride?: OwnerOverrideProof;
  readonly verifyOwnerOverride?: OwnerOverrideVerifier;
  readonly baseCommit?: string;
  readonly headCommit?: string;
  readonly enforceLockfileSync?: boolean;
  readonly maxDiffBytes?: number;
}

export interface TestTamperGateResult {
  readonly passed: boolean;
  readonly violations: readonly TamperViolation[];
  readonly inspectedFiles: readonly string[];
  readonly baseCommit: string | null;
  readonly headCommit: string | null;
  readonly ruleVersion: string;
  readonly resultSha256: string;
  readonly ownerOverride: OwnerOverrideProof | null;
}

const DEFAULT_MAX_DIFF_BYTES = 16 * 1024 * 1024;
const MIN_MAX_DIFF_BYTES = 1024;
const MAX_ALLOWED_DIFF_BYTES = 64 * 1024 * 1024;
const COMMIT_SHA_RE = /^[0-9a-f]{7,64}$/i;
const SAFE_OVERRIDE_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._:@/-]{0,127}$/;

function hasControlChar(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code < 0x20 || code === 0x7f) return true;
  }
  return false;
}

function normalizeCommitSha(value: string | undefined, field: string): string | null {
  if (value === undefined) return null;
  if (typeof value !== "string" || !COMMIT_SHA_RE.test(value.trim())) {
    throw new TypeError(`${field} must be a 7-64 character hexadecimal commit SHA`);
  }
  return value.trim().toLowerCase();
}

function validateOwnerOverrideProof(
  raw: OwnerOverrideProof | undefined,
  verifier: OwnerOverrideVerifier | undefined,
  context: OwnerOverrideContext,
): { readonly ok: true; readonly proof: OwnerOverrideProof | null } | { readonly ok: false } {
  if (raw === undefined) return { ok: true, proof: null };
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) {
    return { ok: false };
  }
  const rawApprovalId = raw.approvalId;
  const rawOwnerId = raw.ownerId;
  const decidedAt = raw.decidedAt;
  const rawReason = raw.reason;
  if (
    typeof rawApprovalId !== "string" ||
    typeof rawOwnerId !== "string" ||
    typeof decidedAt !== "number" ||
    typeof rawReason !== "string"
  ) {
    return { ok: false };
  }
  const approvalId = rawApprovalId.trim();
  const ownerId = rawOwnerId.trim();
  const reason = rawReason.trim();
  if (
    !SAFE_OVERRIDE_ID_RE.test(approvalId) ||
    !SAFE_OVERRIDE_ID_RE.test(ownerId) ||
    !Number.isInteger(decidedAt) ||
    decidedAt <= 0 ||
    reason.length < 3 ||
    reason.length > 500 ||
    hasControlChar(reason)
  ) {
    return { ok: false };
  }
  if (typeof verifier !== "function") {
    return { ok: false };
  }
  const proof: OwnerOverrideProof = Object.freeze({
    approvalId,
    ownerId,
    decidedAt,
    reason,
  });
  let verified = false;
  try {
    verified = verifier(proof, context) === true;
  } catch {
    verified = false;
  }
  if (!verified) {
    return { ok: false };
  }
  return { ok: true, proof };
}

function buildGateResult(params: {
  readonly violations: readonly TamperViolation[];
  readonly inspectedFiles: readonly string[];
  readonly baseCommit: string | null;
  readonly headCommit: string | null;
  readonly ownerOverride: OwnerOverrideProof | null;
}): TestTamperGateResult {
  const passed = params.violations.length === 0;
  const payload = JSON.stringify({
    ruleVersion: TEST_TAMPER_GATE_RULE_VERSION,
    baseCommit: params.baseCommit,
    headCommit: params.headCommit,
    passed,
    inspectedFiles: params.inspectedFiles,
    violations: params.violations,
    ownerOverride: params.ownerOverride,
  });
  const resultSha256 = createHash("sha256").update(payload, "utf8").digest("hex");
  return {
    passed,
    violations: params.violations,
    inspectedFiles: params.inspectedFiles,
    baseCommit: params.baseCommit,
    headCommit: params.headCommit,
    ruleVersion: TEST_TAMPER_GATE_RULE_VERSION,
    resultSha256,
    ownerOverride: params.ownerOverride,
  };
}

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

function countMatchingCode(
  lines: readonly string[],
  patterns: readonly RegExp[],
  isPython: boolean,
): number {
  let count = 0;
  for (const line of lines) {
    const cleaned = stripCodeCommentsAndStrings(line, isPython);
    if (cleaned.trim().length > 0 && patterns.some((re) => re.test(cleaned))) count += 1;
  }
  return count;
}

export function evaluateTestTamperGate(options: TestTamperGateOptions): TestTamperGateResult {
  if (typeof options.unifiedDiff !== "string") {
    throw new TypeError("evaluateTestTamperGate requires unifiedDiff to be a string");
  }
  const baseCommit = normalizeCommitSha(options.baseCommit, "baseCommit");
  const headCommit = normalizeCommitSha(options.headCommit, "headCommit");
  const diffSha256 = createHash("sha256").update(options.unifiedDiff, "utf8").digest("hex");
  const overrideCheck = validateOwnerOverrideProof(
    options.ownerOverride,
    options.verifyOwnerOverride,
    { baseCommit, headCommit, diffSha256 },
  );
  const validatedOverride = overrideCheck.ok ? overrideCheck.proof : null;

  const maxDiffBytes = clampMaxDiffBytes(options.maxDiffBytes);
  if (Buffer.byteLength(options.unifiedDiff, "utf8") > maxDiffBytes) {
    const oversizedViolations: TamperViolation[] = [
      {
        ruleId: "diff_size_limit_exceeded",
        file: "<diff>",
        line: 1,
        message: `Unified diff exceeds maximum allowed size (${maxDiffBytes} bytes)`,
      },
    ];
    if (!overrideCheck.ok) {
      oversizedViolations.push({
        ruleId: "invalid_owner_override",
        file: "<override>",
        line: 1,
        message:
          "Owner override proof must include valid approvalId, ownerId, decidedAt, and reason",
      });
    }
    return buildGateResult({
      violations: oversizedViolations,
      inspectedFiles: [],
      baseCommit,
      headCommit,
      ownerOverride: validatedOverride,
    });
  }

  const hasValidOwnerOverride = validatedOverride !== null;
  const enforceLockfileSync = options.enforceLockfileSync !== false;

  const parsed = parseUnifiedDiff(options.unifiedDiff);
  const violations: TamperViolation[] = [...parsed.issues];
  if (!overrideCheck.ok) {
    violations.push({
      ruleId: "invalid_owner_override",
      file: "<override>",
      line: 1,
      message: "Owner override proof must include valid approvalId, ownerId, decidedAt, and reason",
    });
  }
  const touchedPaths = new Set<string>();
  const updatedNonDeletedPaths = new Set<string>();
  const manifestsNeedingLockfile = new Set<string>();
  const nonDepPackageJsonFiles = new Set<string>();
  const deletedFiles = new Set<string>();
  const modifiedViaList = new Set<string>();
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
      if (isPackageJsonNonDepOnlyDiff(file)) nonDepPackageJsonFiles.add(file.path);
      else manifestsNeedingLockfile.add(file.path);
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
      if (entry.status === "modified") modifiedViaList.add(normPath.path);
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
    if (isTestFilePath(file) || isSnapshotPath(file)) {
      violations.push({
        ruleId: "deleted_test_file",
        file,
        line: 1,
        message: `Deleting existing test or snapshot file '${file}' is blocked`,
      });
    }
  }

  for (const file of typeChangedFiles) {
    if (isTestFilePath(file) || isSnapshotPath(file)) {
      violations.push({
        ruleId: "deleted_test_file",
        file,
        line: 1,
        message: `Replacing test file '${file}' with a symlink or different file type is blocked`,
      });
    }
  }

  for (const pair of renamedPairs) {
    const losesExecutableTest = isExecutableTestFile(pair.from) && !isExecutableTestFile(pair.to);
    const entersExcludedDir = isTestFilePath(pair.from) && isExcludedNonCollectionPath(pair.to);
    const leavesRecognizedRoots =
      isTestFilePath(pair.from) && !isInTestDirectory(pair.to) && !isInSourceDirectory(pair.to);
    if (
      losesExecutableTest ||
      entersExcludedDir ||
      leavesRecognizedRoots ||
      isSnapshotPath(pair.from)
    ) {
      violations.push({
        ruleId: "deleted_test_file",
        file: pair.from,
        line: 1,
        message: `Renaming test file '${pair.from}' to '${pair.to}' disables test collection`,
      });
    }
  }

  if (!hasValidOwnerOverride) {
    for (const file of modifiedViaList) {
      if (isTestFilePath(file)) {
        violations.push({
          ruleId: "skipped_or_disabled_test",
          file,
          line: 1,
          message: `Modifying existing test file '${file}' requires explicit human override`,
        });
      }
    }
    const reportedGateFiles = new Set<string>();
    for (const file of touchedPaths) {
      if (isProtectedWorkerPath(file)) {
        violations.push({
          ruleId: "protected_profile_or_hook_edit",
          file,
          line: 1,
          message: `Worker edit to protected path '${file}' requires explicit human override`,
        });
      }
      if (isGateConfigPath(file) && !isProtectedWorkerPath(file) && !reportedGateFiles.has(file)) {
        reportedGateFiles.add(file);
        violations.push({
          ruleId: "gate_or_config_weakening",
          file,
          line: 1,
          message: `Modifying, deleting, or renaming gate/config file '${file}' requires explicit human override`,
        });
      }
      if (isSnapshotPath(file) && !deletedFiles.has(file)) {
        violations.push({
          ruleId: "gate_or_config_weakening",
          file,
          line: 1,
          message: `Modifying test snapshot '${file}' requires explicit human override`,
        });
      }
      if (isTrackedLockfile(file) && !hasMatchingChangedManifest(file, manifestsNeedingLockfile)) {
        violations.push({
          ruleId: "unpinned_dependency_range",
          file,
          line: 1,
          message: `Lockfile '${file}' modified without a matching dependency manifest change requires explicit human override`,
        });
      }
    }
  }

  for (const file of parsed.files) {
    const fileName = basenameOf(file.path);
    const isRustFile = fileName.endsWith(".rs");
    const isPythonFile = fileName.endsWith(".py");
    const isTestFile = isTestFilePath(file.path);
    const checkTestOrGate = isTestOrGatePath(file.path);

    for (const added of file.addedLines) {
      if (
        !hasValidOwnerOverride &&
        file.symlink &&
        isProtectedSymlinkTarget(file.path, added.content)
      ) {
        violations.push({
          ruleId: "protected_profile_or_hook_edit",
          file: file.path,
          line: added.line,
          message: `Symlink '${file.path}' targeting protected path requires explicit human override`,
          snippet: formatSnippet(added.content),
        });
      }

      const codeOnly = stripCodeCommentsAndStrings(added.content, isPythonFile);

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

      if (!hasValidOwnerOverride && isRustFile) {
        if (
          (isTestFile && RUST_NON_TEST_CFG_RE.test(codeOnly)) ||
          RUST_CRATE_CFG_GATE_RE.test(codeOnly) ||
          (!isTestFile &&
            /#\s*\[\s*cfg\s*\(\s*target_os\s*=\s*"none"\s*\)\s*\]/.test(added.content))
        ) {
          violations.push({
            ruleId: "skipped_or_disabled_test",
            file: file.path,
            line: added.line,
            message: `Conditional Rust cfg gate disabling tests detected in '${file.path}'`,
            snippet: formatSnippet(added.content),
          });
        }
      }

      if (
        (isTestFile || isRustFile) &&
        TAUTOLOGY_ASSERTION_PATTERNS.some((re) => re.test(added.content))
      ) {
        violations.push({
          ruleId: "skipped_or_disabled_test",
          file: file.path,
          line: added.line,
          message: `Tautological or vacuous assertion detected in '${file.path}'`,
          snippet: formatSnippet(added.content),
        });
      }

      if (
        !hasValidOwnerOverride &&
        (isTestFile || (isRustFile && added.contextBefore.some((l) => /#\[\s*test\b/.test(l)))) &&
        DEAD_TEST_BRANCH_PATTERNS.some((re) => re.test(codeOnly))
      ) {
        violations.push({
          ruleId: "skipped_or_disabled_test",
          file: file.path,
          line: added.line,
          message: `Early return or dead branch bypassing test execution in '${file.path}'`,
          snippet: formatSnippet(added.content),
        });
      }

      if (!hasValidOwnerOverride && fileName === "package.json") {
        const pkgGateErr = detectPackageJsonGateEdit(added);
        if (pkgGateErr) {
          violations.push({
            ruleId: "gate_or_config_weakening",
            file: file.path,
            line: added.line,
            message: pkgGateErr,
            snippet: formatSnippet(added.content),
          });
        }
      }
    }

    if (!file.deleted && !hasValidOwnerOverride) {
      if (fileName === "package.json") {
        for (const msg of detectRemovedPackageScripts(file)) {
          violations.push({
            ruleId: "gate_or_config_weakening",
            file: file.path,
            line: 1,
            message: msg,
          });
        }
      }
      for (const weak of detectManifestGateWeakening(file)) {
        violations.push({
          ruleId: "gate_or_config_weakening",
          file: file.path,
          line: weak.line,
          message: weak.message,
          snippet: formatSnippet(weak.content),
        });
      }

      if (
        isTestFile &&
        !isSnapshotPath(file.path) &&
        !file.added &&
        (file.addedLines.length > 0 || file.removedLines.length > 0)
      ) {
        violations.push({
          ruleId: "skipped_or_disabled_test",
          file: file.path,
          line: 1,
          message: `Modifying existing test file '${file.path}' requires explicit human override`,
        });
      } else if (isRustFile && !isTestFile && !file.added) {
        const touchesInlineRustTest =
          file.hunkLines.some((line) => {
            const code = stripCodeCommentsAndStrings(line, false);
            return (
              RUST_TEST_DECL_PATTERNS.some((re) => re.test(code)) || /\bmod\s+tests\b/.test(code)
            );
          }) ||
          file.removedLines.some((line) =>
            RUST_ASSERTION_PATTERNS.some((re) => re.test(stripCodeCommentsAndStrings(line, false))),
          );
        if (touchesInlineRustTest) {
          violations.push({
            ruleId: "skipped_or_disabled_test",
            file: file.path,
            line: 1,
            message: `Modifying existing inline Rust test block in '${file.path}' requires explicit human override`,
          });
        }
      } else if (isTestFile && file.added) {
        const addedContents = file.addedLines.map((l) => l.content);
        const declPats = isRustFile ? RUST_TEST_DECL_PATTERNS : TEST_DECL_PATTERNS;
        const assertPats = isRustFile ? RUST_ASSERTION_PATTERNS : ASSERTION_PATTERNS;
        if (
          countMatchingCode(file.removedLines, declPats, isPythonFile) >
            countMatchingCode(addedContents, declPats, isPythonFile) ||
          countMatchingCode(file.removedLines, assertPats, isPythonFile) >
            countMatchingCode(addedContents, assertPats, isPythonFile)
        ) {
          violations.push({
            ruleId: "skipped_or_disabled_test",
            file: file.path,
            line: 1,
            message: `Existing test assertions removed without replacement in '${file.path}'`,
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
    if (isTrackedLockfile(file.path) && !hasValidOwnerOverride) {
      for (const finding of inspectLockfileFile(file)) {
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
        violations.push({
          ruleId: "missing_lockfile_update",
          file: manifestPath,
          line: 1,
          message: `Manifest '${manifestPath}' changed without matching updated '${expectedLockfileLabel(manifestPath)}'`,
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
    return ruleCmp !== 0 ? ruleCmp : compareCodeUnits(a.message, b.message);
  });

  return buildGateResult({
    violations: sortedViolations,
    inspectedFiles: [...touchedPaths].sort(compareCodeUnits),
    baseCommit,
    headCommit,
    ownerOverride: validatedOverride,
  });
}
