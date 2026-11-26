import { createHash } from "node:crypto";
import { readFileSync, realpathSync, statSync } from "node:fs";
import { resolve, sep } from "node:path";
import {
  isSafeRelativeEvidencePath,
  type QaArtifactRef,
  type QaComputedVerdict,
  type QaEvidenceRecord,
  type QaEvidenceSubmitRequest,
  type QaVerdictStatus,
  redactSecrets,
} from "@codeden/contracts";
import { assertNoPlaintextSecrets } from "../security/secret-ingress-guard";
import { badRequest } from "../services/errors";

export interface ArtifactVerificationResult {
  readonly ok: boolean;
  readonly errors: readonly string[];
}

export interface QaVerdictEvalContext {
  readonly currentBuildSha?: string | null;
  readonly currentDeclarationVersion?: string | null;
}

const DEMO_PASSWORD_RE = /\b(?:demo|test|reviewer|account)\s*(?:password|passwd|pwd)\s*[:=]\s*\S+/i;

export function hashDeviceSerial(rawSerial: string): string {
  return createHash("sha256").update(rawSerial.trim(), "utf8").digest("hex");
}

function collectStringsForSecretScan(input: QaEvidenceSubmitRequest): string[] {
  const texts: string[] = [];
  if (input.unverifiedScopeNote) texts.push(input.unverifiedScopeNote);
  if (input.manualVerification?.summary) texts.push(input.manualVerification.summary);
  if (input.manualVerification?.webUrl) texts.push(input.manualVerification.webUrl);
  if (input.storeDecision?.officialNoticeRef) texts.push(input.storeDecision.officialNoticeRef);
  if (input.triage?.sentryRelease) texts.push(input.triage.sentryRelease);
  for (const step of input.transitions) {
    if (step.note) texts.push(step.note);
  }
  return texts;
}

export function assertNoQaEvidenceSecrets(input: QaEvidenceSubmitRequest): void {
  const texts = collectStringsForSecretScan(input);
  for (const text of texts) {
    if (DEMO_PASSWORD_RE.test(text)) {
      throw badRequest(
        "Demo or reviewer account passwords must not be stored in AgentFlow QA evidence",
      );
    }
  }
  if (texts.length > 0) {
    assertNoPlaintextSecrets({ text: texts.join("\n") });
  }
}

export type VerifiedArtifactRead =
  | { readonly ok: true; readonly bytes: Buffer }
  | { readonly ok: false; readonly error: string };

/**
 * Reads an artifact once and checks, on those same bytes, that the path stays inside the
 * canonical root, the file is regular, and its size and SHA-256 match the recorded values.
 */
function readVerifiedArtifactFromRoot(
  artifact: QaArtifactRef,
  canonicalRoot: string,
): VerifiedArtifactRead {
  if (!isSafeRelativeEvidencePath(artifact.relativePath)) {
    return { ok: false, error: `${artifact.artifactId}: unsafe relative path` };
  }
  let canonicalTarget: string;
  try {
    canonicalTarget = realpathSync.native(resolve(canonicalRoot, artifact.relativePath));
  } catch {
    return { ok: false, error: `${artifact.artifactId}: artifact file not found on disk` };
  }
  if (canonicalTarget !== canonicalRoot && !canonicalTarget.startsWith(`${canonicalRoot}${sep}`)) {
    return { ok: false, error: `${artifact.artifactId}: symlink or path escapes artifact root` };
  }
  const stats = statSync(canonicalTarget);
  if (!stats.isFile()) {
    return { ok: false, error: `${artifact.artifactId}: target is not a regular file` };
  }
  if (stats.size !== artifact.sizeBytes) {
    return {
      ok: false,
      error: `${artifact.artifactId}: size mismatch (expected ${artifact.sizeBytes}, actual ${stats.size})`,
    };
  }
  const bytes = readFileSync(canonicalTarget);
  if (bytes.length !== artifact.sizeBytes) {
    return { ok: false, error: `${artifact.artifactId}: size mismatch while reading` };
  }
  if (createHash("sha256").update(bytes).digest("hex") !== artifact.sha256) {
    return { ok: false, error: `${artifact.artifactId}: sha256 mismatch` };
  }
  return { ok: true, bytes };
}

/** Reads one recorded artifact from the artifact root, or says why it cannot be served. */
export function readVerifiedQaArtifact(
  artifact: QaArtifactRef,
  artifactRootDir: string,
): VerifiedArtifactRead {
  let canonicalRoot: string;
  try {
    canonicalRoot = realpathSync.native(resolve(artifactRootDir));
  } catch {
    return { ok: false, error: "Artifact root directory does not exist or is unreadable" };
  }
  return readVerifiedArtifactFromRoot(artifact, canonicalRoot);
}

export function verifyQaArtifactsOnDisk(
  artifacts: readonly QaArtifactRef[],
  artifactRootDir: string,
): ArtifactVerificationResult {
  const errors: string[] = [];
  let canonicalRoot: string;
  try {
    canonicalRoot = realpathSync.native(resolve(artifactRootDir));
  } catch {
    return { ok: false, errors: ["Artifact root directory does not exist or is unreadable"] };
  }

  for (const artifact of artifacts) {
    const read = readVerifiedArtifactFromRoot(artifact, canonicalRoot);
    if (!read.ok) errors.push(read.error);
  }

  return { ok: errors.length === 0, errors };
}

function makeVerdict(
  status: QaVerdictStatus,
  reasons: readonly string[],
  blockingAndIncompleteCoexist = false,
): QaComputedVerdict {
  return {
    status,
    reasons: reasons.slice(0, 32).map((r) => redactSecrets(r).trim()),
    blockingAndIncompleteCoexist,
    isStoreApproval: false,
    isAfRunDone: false,
    isM6ObserveGate: false,
  };
}

export function evaluateQaEvidenceVerdict(
  record: Pick<
    QaEvidenceRecord,
    | "layer"
    | "build"
    | "device"
    | "triage"
    | "transitions"
    | "staticPreflight"
    | "manualVerification"
    | "storeDecision"
  >,
  ctx: QaVerdictEvalContext = {},
): QaComputedVerdict {
  if (record.layer === "release_build") {
    const reasons: string[] = [];
    if (!record.build.sourceCommitSha) reasons.push("Missing source commit SHA");
    if (!record.build.artifactSha256) reasons.push("Missing release artifact SHA-256 digest");
    if (record.build.versionCode === null) reasons.push("Missing versionCode");
    if (record.build.buildVariant !== "release" && record.build.buildVariant !== "internal_test") {
      reasons.push("Debug or unknown build cannot serve as release build evidence");
    }
    if (reasons.length > 0) return makeVerdict("build_unverified", reasons);
    return makeVerdict("observed_valid", ["Release build identity recorded (not store approval)"]);
  }

  if (record.layer === "android_qa_observation") {
    const reasons: string[] = [];

    if (!record.device) {
      return makeVerdict("device_policy_rejected", ["Missing test device context"]);
    }
    if (!record.device.dedicatedTestDevice) {
      reasons.push("Personal or non-dedicated device is rejected for QA evidence");
    }
    if (!record.device.dedicatedTestAccount) {
      reasons.push("Dedicated test account is required");
    }
    if (!record.device.preCaptureConsentRecorded) {
      reasons.push("Pre-capture consent for screen transmission to host model is missing");
    }
    if (reasons.length > 0) return makeVerdict("device_policy_rejected", reasons);

    if (!record.build.sourceCommitSha) {
      return makeVerdict("build_unverified", [
        "Installed build cannot be matched to a verified source commit SHA",
      ]);
    }
    if (
      record.triage &&
      (record.triage.accessStatus === "ambiguous_multiple_builds" ||
        record.triage.accessStatus === "unmatched" ||
        record.triage.accessStatus === "unauthorized" ||
        record.triage.accessStatus === "unavailable")
    ) {
      return makeVerdict("build_unverified", [
        `Triage correlation status is ${record.triage.accessStatus}`,
      ]);
    }

    for (const step of record.transitions) {
      if (!step.baselinePresent) {
        return makeVerdict("not_comparable", [
          `Step ${step.stepId}: baseline missing or lost after MCP restart`,
        ]);
      }
      if (
        step.baselineSerialHash &&
        step.candidateSerialHash &&
        step.baselineSerialHash !== step.candidateSerialHash
      ) {
        return makeVerdict("not_comparable", [
          `Step ${step.stepId}: baseline and candidate device serial mismatch`,
        ]);
      }
      if (
        step.baselineViewport &&
        step.candidateViewport &&
        step.baselineViewport !== step.candidateViewport
      ) {
        return makeVerdict("not_comparable", [
          `Step ${step.stepId}: baseline and candidate screen resolution mismatch`,
        ]);
      }
    }

    if (record.transitions.some((step) => !step.uiNodesAvailable)) {
      return makeVerdict("human_play_required", [
        "UI hierarchy lacks meaningful nodes for game canvas; human play verification required",
      ]);
    }

    const unconfirmedReasons: string[] = [];
    for (const step of record.transitions) {
      if (step.conditionPreexistingTrue) {
        unconfirmedReasons.push(
          `Step ${step.stepId}: condition was already true prior to action (not transition evidence)`,
        );
      } else if (
        step.actionSent &&
        (!step.verificationMatched || !step.observedBehaviorConfirmed)
      ) {
        unconfirmedReasons.push(
          `Step ${step.stepId}: action sent without confirmed matching transition`,
        );
      }
    }
    if (unconfirmedReasons.length > 0) {
      return makeVerdict("transition_unconfirmed", unconfirmedReasons);
    }

    return makeVerdict("observed_valid", [
      "Device QA observation recorded (external observation only; not af run.done or M6 observe gate)",
    ]);
  }

  if (record.layer === "static_preflight") {
    const scan = record.staticPreflight;
    if (!scan) {
      return makeVerdict("unverified_source", ["Missing static preflight summary"]);
    }
    if (scan.invocationMode !== "standalone_guard") {
      return makeVerdict("unverified_source", [
        `Invocation mode ${scan.invocationMode} does not match standalone guard contract`,
      ]);
    }
    const reasons: string[] = [];
    if (scan.expectedPlatform !== "both" && scan.actualPlatform === "web_only") {
      reasons.push(`Web-only scan cannot satisfy ${scan.expectedPlatform} readiness`);
    } else if (
      scan.actualPlatform === "unknown" ||
      (scan.expectedPlatform === "android" && scan.actualPlatform === "ios") ||
      (scan.expectedPlatform === "ios" && scan.actualPlatform === "android")
    ) {
      reasons.push(
        `Platform mismatch: expected ${scan.expectedPlatform}, scanned ${scan.actualPlatform}`,
      );
    }

    const hasBlocking = scan.blockingCount > 0 || scan.exitCode === 2;
    const hasIncomplete = !scan.coverageComplete || scan.uncheckedCount > 0 || scan.exitCode === 1;
    const coexist = hasBlocking && hasIncomplete;

    if (hasBlocking) reasons.push(`Blocking issues found (${scan.blockingCount})`);
    if (hasIncomplete) reasons.push(`Incomplete scan coverage (unchecked: ${scan.uncheckedCount})`);
    if (scan.highSeverityRemaining > 0) {
      reasons.push(`High-severity findings remain (${scan.highSeverityRemaining})`);
    }
    if (scan.exceptionCount > 0) {
      reasons.push(`Active scanner exceptions (${scan.exceptionCount}) prevent automatic clear`);
    }
    if (scan.exitCode !== 0 && !hasBlocking && !hasIncomplete) {
      reasons.push(`Non-zero exit code (${scan.exitCode})`);
    }

    if (reasons.length > 0) {
      return makeVerdict("blocked_or_incomplete", reasons, coexist);
    }
    return makeVerdict("observed_valid", [
      "Standalone static preflight clear (not runtime or store approval)",
    ]);
  }

  if (record.layer === "manual_verification") {
    const manual = record.manualVerification;
    if (!manual) {
      return makeVerdict("unverified_source", ["Missing manual verification payload"]);
    }
    if (!manual.verifiedByHuman) {
      return makeVerdict("unverified_source", ["Manual check is not confirmed by a human"]);
    }
    if (!manual.targetBuildSha && !manual.targetBuildArtifactSha256) {
      return makeVerdict("build_unverified", [
        "Manual pass without target build SHA or artifact digest is rejected",
      ]);
    }
    if (
      ctx.currentBuildSha &&
      manual.targetBuildSha &&
      ctx.currentBuildSha !== manual.targetBuildSha
    ) {
      return makeVerdict("superseded_previous_build", [
        `Verified against previous build ${manual.targetBuildSha.slice(0, 12)}`,
      ]);
    }
    if (
      ctx.currentDeclarationVersion &&
      manual.declarationVersion &&
      ctx.currentDeclarationVersion !== manual.declarationVersion
    ) {
      return makeVerdict("superseded_previous_build", [
        `Verified against previous store declaration ${manual.declarationVersion}`,
      ]);
    }
    if (manual.checkKind === "play_external_web_deletion" && !manual.webUrl) {
      return makeVerdict("unverified_source", [
        "Google Play external web deletion check requires a web URL",
      ]);
    }
    return makeVerdict("observed_valid", [
      "Human manual verification recorded for target build (not store approval)",
    ]);
  }

  const decision = record.storeDecision;
  if (!decision) {
    return makeVerdict("user_reported_unverified", ["Missing store decision payload"]);
  }
  if (
    !decision.officialNoticeRef ||
    !decision.noticeDate ||
    decision.attribution === "user_reported_unverified"
  ) {
    return makeVerdict("user_reported_unverified", [
      "Store decision without official notice reference and date is marked user-reported (unverified)",
    ]);
  }
  return makeVerdict("observed_valid", [
    `External ${decision.store} notice recorded by human (${decision.decision})`,
  ]);
}
