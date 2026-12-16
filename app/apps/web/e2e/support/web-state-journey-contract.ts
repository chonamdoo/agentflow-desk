import { createHash, createHmac, timingSafeEqual } from "node:crypto";
import { inspect } from "node:util";

export const WEB_STATE_JOURNEY_CONTRACT_VERSION = 2;
export const WEB_STATE_JOURNEY_SURFACE = "web" as const;
export const WEB_STATE_JOURNEY_CLIENT_KIND = "live_browser_session" as const;
export const WEB_STATE_JOURNEY_PLATFORM_ISSUE = "#889" as const;
export const WEB_STATE_JOURNEY_PARENT_ISSUE = "#855" as const;
export const WEB_SYNTHETIC_CONTRACT_CONTAINER = "synthetic-api-contract" as const;
export const WEB_PENDING_PLATFORM_ISSUES = ["#891", "#893", "#895"] as const;
export const WEB_FIX_CONFIRMATION_RUNS = 2;
export const WEB_MIN_SIGNING_KEY_BYTES = 16;

const PROVENANCE_MAC_DOMAIN_V2 = "af-journey-runner:state-model:v2:provenance-mac:";
const PROVENANCE_RUN_MAC_DOMAIN_V2 = "af-journey-runner:state-model:v2:current-run-mac:";
const KEY_ID_PATTERN = /^[A-Za-z0-9._:-]{1,128}$/;
const SHA256_HEX_PATTERN = /^[0-9a-f]{64}$/;
const HEX12_PATTERN = /^[0-9a-f]{12}$/;

export const WEB_JOURNEY_PROVIDERS = ["claude", "codex", "agy"] as const;
export type WebJourneyProvider = (typeof WEB_JOURNEY_PROVIDERS)[number];

export type WebJourneyActor = "owner" | "mobile_standard" | "mobile_readonly" | "revoked_mobile";

export type WebJourneyViewport = "desktop_wide" | "touch_mobile";

export type WebJourneyApprovalAction = "approve" | "deny";

export type WebReadonlyTarget = "create_bot" | "patch_settings" | "read_secrets";

export const WEB_CONTROLLED_MUTATIONS = [
  "c03_delayed_chunk_revives_cancelled_turn",
  "c17_approval_race_accepts_second_decision",
  "c45_reconnect_regresses_completed_state",
  "c49_revoked_credential_accepted",
  "c50_readonly_mutation_accepted",
] as const;

export type WebJourneyControlledMutation = (typeof WEB_CONTROLLED_MUTATIONS)[number];

export const WEB_MUTATION_VIOLATION_CODES: Readonly<Record<WebJourneyControlledMutation, string>> =
  Object.freeze({
    c03_delayed_chunk_revives_cancelled_turn: "C03_CANCELLED_TURN_REVIVED_OR_DUPLICATED",
    c17_approval_race_accepts_second_decision: "C17_APPROVAL_SECOND_DECISION_ACCEPTED",
    c45_reconnect_regresses_completed_state: "C45_COMPLETED_STATE_REGRESSED",
    c49_revoked_credential_accepted: "C49_REVOKED_CREDENTIAL_ACCEPTED",
    c50_readonly_mutation_accepted: "C50_READONLY_MUTATION_ACCEPTED",
  });

export type WebJourneyGuardControl =
  | { readonly mode: "enforced" }
  | { readonly mode: "observe_fault"; readonly mutation: WebJourneyControlledMutation };

export type WebJourneyReplayMode = "same_build_only" | "allow_cross_build_fix_verification";

export const WEB_REPLAY_VERDICT_EXIT_CODE = Object.freeze({
  FIXED_PASS: 0,
  REPRODUCED: 1,
  HARNESS_ERROR: 2,
  DIFFERENT_FAILURE: 3,
  FLAKY_PASS: 4,
  SIGNATURE_REJECTED: 5,
  UNTRUSTED_LOCAL: 6,
} as const);

export type WebJourneyReplayVerdict = keyof typeof WEB_REPLAY_VERDICT_EXIT_CODE;

export type WebJourneyEvidenceAuthority = "class_a_runner" | "exploration_mcp";

export type WebJourneyCommand =
  | {
      readonly cmd: "send_disconnect_cancel";
      readonly provider: WebJourneyProvider;
      readonly actor: WebJourneyActor;
      readonly viewport: WebJourneyViewport;
      readonly turnKey: string;
    }
  | {
      readonly cmd: "compete_approval_race";
      readonly viewport: WebJourneyViewport;
      readonly secondViewport: WebJourneyViewport;
      readonly first: WebJourneyApprovalAction;
      readonly second: WebJourneyApprovalAction;
      readonly requestKey: string;
    }
  | {
      readonly cmd: "disconnect_duplicate_ooo_reconcile";
      readonly provider: WebJourneyProvider;
      readonly viewport: WebJourneyViewport;
      readonly sequenceKey: string;
    }
  | {
      readonly cmd: "revoke_and_attempt_stale_credential";
      readonly viewport: WebJourneyViewport;
      readonly scope: "mobile:standard" | "mobile:readonly";
      readonly attemptWrite: boolean;
      readonly deviceLabel: string;
    }
  | {
      readonly cmd: "attempt_readonly_mutation";
      readonly viewport: WebJourneyViewport;
      readonly provider: WebJourneyProvider;
      readonly target: WebReadonlyTarget;
    }
  | {
      readonly cmd: "browser_navigation_and_window_sync";
      readonly viewport: WebJourneyViewport;
      readonly openNewTab: boolean;
      readonly useBackForward: boolean;
      readonly route: string;
    }
  | {
      readonly cmd: "restart_and_verify_convergence";
      readonly viewport: WebJourneyViewport;
    };

export interface WebAccessibilityElement {
  readonly surface: string;
  readonly role: string;
  readonly testId: string;
  readonly labelRedacted: string;
  readonly container: string;
}

export interface WebJourneyStepTrace {
  readonly stepIndex: number;
  readonly commandTag: string;
  readonly viewport: WebJourneyViewport;
  readonly accessibilityElements: readonly WebAccessibilityElement[];
}

export interface WebJourneySideEffects {
  readonly providerInvocations: Readonly<Record<string, number>>;
  readonly totalProviderInvocations: number;
  readonly persistedBotCount: number;
  readonly rejectedMutationAttempts: number;
  readonly deniedSideEffects: number;
  readonly approvalDecisions: number;
  readonly offlineDisconnects: number;
  readonly retryAttempts: number;
  readonly staleCredentialRejections: number;
  readonly browserNavigations: number;
  readonly newWindowsOpened: number;
  readonly restartChecks: number;
}

export interface WebJourneyFailure {
  readonly stepIndex: number;
  readonly failureCode: string;
  readonly detailRedacted: string;
  readonly sideEffects: WebJourneySideEffects;
  readonly recordedSteps: readonly WebJourneyStepTrace[];
}

export interface WebCounterexampleArtifact {
  readonly contractVersion: number;
  readonly surface: string;
  readonly clientExecutionKind: string;
  readonly authority: WebJourneyEvidenceAuthority;
  readonly platformIssue: string;
  readonly parentContractIssue: string;
  readonly surfaceUiEvidenceVerified: boolean;
  readonly clientUiEvidenceComplete: boolean;
  readonly pendingPlatformIssues: readonly string[];
  readonly commandsRedacted: boolean;
  readonly seed: string;
  readonly provider: WebJourneyProvider;
  readonly buildId: string;
  readonly commitSha: string;
  readonly serverBinSha256: string;
  readonly runnerBinSha256: string;
  readonly controlledMutation: WebJourneyControlledMutation | null;
  readonly failureCode: string;
  readonly originalCommandCount: number;
  readonly minimalCommandCount: number;
  readonly originalCommands: readonly WebJourneyCommand[];
  readonly minimalCommands: readonly WebJourneyCommand[];
  readonly accessibilityElements: readonly WebAccessibilityElement[];
  readonly recordedSteps: readonly WebJourneyStepTrace[];
  readonly sideEffects: WebJourneySideEffects;
  readonly keyId: string | null;
  readonly provenanceMac: string | null;
}

export interface WebCurrentRunProvenance {
  readonly authority: WebJourneyEvidenceAuthority;
  readonly surface: string;
  readonly clientExecutionKind: string;
  readonly commitSha: string;
  readonly buildId: string;
  readonly serverBinSha256: string;
  readonly runnerBinSha256: string;
  readonly keyId: string | null;
  readonly runMac: string | null;
}

export interface WebReplayJudgment {
  readonly verdict: WebJourneyReplayVerdict;
  readonly exitCode: number;
  readonly reasonCode: string;
}

export function emptyWebJourneySideEffects(): WebJourneySideEffects {
  return {
    providerInvocations: {},
    totalProviderInvocations: 0,
    persistedBotCount: 0,
    rejectedMutationAttempts: 0,
    deniedSideEffects: 0,
    approvalDecisions: 0,
    offlineDisconnects: 0,
    retryAttempts: 0,
    staleCredentialRejections: 0,
    browserNavigations: 0,
    newWindowsOpened: 0,
    restartChecks: 0,
  };
}

export function incrementProviderInvocation(
  effects: WebJourneySideEffects,
  provider: WebJourneyProvider,
): WebJourneySideEffects {
  const nextMap: Record<string, number> = { ...effects.providerInvocations };
  nextMap[provider] = (nextMap[provider] ?? 0) + 1;
  return {
    ...effects,
    providerInvocations: nextMap,
    totalProviderInvocations: effects.totalProviderInvocations + 1,
  };
}

export function sha256Hex(input: Buffer | string): string {
  return createHash("sha256").update(input).digest("hex");
}

export function isSha256Hex(raw: string): boolean {
  return SHA256_HEX_PATTERN.test(raw);
}

export function shortHash12(raw: string): string {
  return sha256Hex(raw).slice(0, 12);
}

export function redactTaggedValue(field: string, raw: string): string {
  const prefix = `redacted-${field}-`;
  if (raw.startsWith(prefix)) {
    const suffix = raw.slice(prefix.length);
    if (HEX12_PATTERN.test(suffix)) {
      return raw;
    }
  }
  return `${prefix}${shortHash12(raw)}`;
}

export function redactDomText(raw: string): string {
  return redactTaggedValue("dom", raw);
}

export function redactWebCommand(cmd: WebJourneyCommand): WebJourneyCommand {
  switch (cmd.cmd) {
    case "send_disconnect_cancel":
      return {
        ...cmd,
        turnKey: redactTaggedValue("turn", cmd.turnKey),
      };
    case "compete_approval_race":
      return {
        ...cmd,
        requestKey: redactTaggedValue("approval", cmd.requestKey),
      };
    case "disconnect_duplicate_ooo_reconcile":
      return {
        ...cmd,
        sequenceKey: redactTaggedValue("seq", cmd.sequenceKey),
      };
    case "revoke_and_attempt_stale_credential":
      return {
        ...cmd,
        deviceLabel: redactTaggedValue("device", cmd.deviceLabel),
      };
    case "attempt_readonly_mutation":
      return { ...cmd };
    case "browser_navigation_and_window_sync":
      return {
        ...cmd,
        route: redactTaggedValue("route", cmd.route),
      };
    case "restart_and_verify_convergence":
      return { ...cmd };
  }
}

export function commandKindTag(cmd: WebJourneyCommand): string {
  switch (cmd.cmd) {
    case "send_disconnect_cancel":
      return `c03_send_disconnect_cancel:${cmd.provider}:${cmd.actor}:${cmd.viewport}`;
    case "compete_approval_race":
      return `c17_compete_approval_race:${cmd.viewport}:${cmd.secondViewport}`;
    case "disconnect_duplicate_ooo_reconcile":
      return `c45_disconnect_ooo_reconcile:${cmd.provider}:${cmd.viewport}`;
    case "revoke_and_attempt_stale_credential":
      return cmd.attemptWrite
        ? `c49_revoke_stale_write:${cmd.scope}:${cmd.viewport}`
        : `c49_revoke_stale_read:${cmd.scope}:${cmd.viewport}`;
    case "attempt_readonly_mutation":
      return `c50_readonly_mutation:${cmd.target}:${cmd.provider}:${cmd.viewport}`;
    case "browser_navigation_and_window_sync":
      return `web_nav_sync:${cmd.viewport}:tab=${cmd.openNewTab ? "1" : "0"}:hist=${cmd.useBackForward ? "1" : "0"}`;
    case "restart_and_verify_convergence":
      return `restart_convergence:${cmd.viewport}`;
  }
}

export function redactAccessibilityElement(el: WebAccessibilityElement): WebAccessibilityElement {
  return {
    surface: el.surface,
    role: el.role,
    testId: el.testId,
    labelRedacted: redactDomText(el.labelRedacted),
    container: el.container,
  };
}

export class WebJourneySigningKey {
  readonly keyId: string;
  readonly #secret: Buffer;

  constructor(keyId: string, secret: string | Buffer) {
    const trimmed = keyId.trim();
    if (!KEY_ID_PATTERN.test(trimmed)) {
      throw new Error("COUNTEREXAMPLE_PROVENANCE_KEY_INVALID: invalid keyId");
    }
    const rawBuf = typeof secret === "string" ? Buffer.from(secret, "utf8") : Buffer.from(secret);
    if (rawBuf.length < WEB_MIN_SIGNING_KEY_BYTES || rawBuf.toString("utf8").trim().length === 0) {
      throw new Error("COUNTEREXAMPLE_PROVENANCE_KEY_INVALID: key too short");
    }
    this.keyId = trimmed;
    this.#secret = rawBuf;
  }

  signDomainHex(domain: string, payload: string): string {
    return createHmac("sha256", this.#secret).update(domain).update(payload).digest("hex");
  }

  verifyDomainHex(domain: string, payload: string, expectedHex: string): boolean {
    if (!SHA256_HEX_PATTERN.test(expectedHex.toLowerCase())) {
      return false;
    }
    const actual = Buffer.from(this.signDomainHex(domain, payload), "utf8");
    const expected = Buffer.from(expectedHex.toLowerCase(), "utf8");
    if (actual.length !== expected.length) {
      return false;
    }
    return timingSafeEqual(actual, expected);
  }

  scrubFromText(raw: string): string {
    let out = raw;
    const utf8 = this.#secret.toString("utf8");
    if (utf8.length > 0) {
      out = out.replaceAll(utf8, "[REDACTED]");
    }
    const hexLower = this.#secret.toString("hex");
    if (hexLower.length > 0) {
      out = out.replaceAll(hexLower, "[REDACTED]");
      out = out.replaceAll(hexLower.toUpperCase(), "[REDACTED]");
    }
    return out;
  }

  toString(): string {
    return `WebJourneySigningKey(keyId=${this.keyId}, secret=[REDACTED])`;
  }

  toJSON(): { keyId: string; secret: string } {
    return { keyId: this.keyId, secret: "[REDACTED]" };
  }

  [inspect.custom](): string {
    return this.toString();
  }
}

function canonicalizeValue(value: unknown): unknown {
  if (Array.isArray(value)) {
    return value.map((entry) => canonicalizeValue(entry));
  }
  if (value !== null && typeof value === "object") {
    const sorted: Record<string, unknown> = {};
    for (const key of Object.keys(value as Record<string, unknown>).sort()) {
      sorted[key] = canonicalizeValue((value as Record<string, unknown>)[key]);
    }
    return sorted;
  }
  return value;
}

export function canonicalJson(value: unknown): string {
  return JSON.stringify(canonicalizeValue(value));
}

export function canonicalArtifactSigningPayload(
  artifact: WebCounterexampleArtifact,
  signingKeyId: string,
): string {
  return canonicalJson({
    ...artifact,
    keyId: signingKeyId,
    provenanceMac: null,
  });
}

export function canonicalCurrentRunSigningPayload(
  run: WebCurrentRunProvenance,
  signingKeyId: string,
): string {
  return canonicalJson({
    ...run,
    keyId: signingKeyId,
    runMac: null,
  });
}

export function signWebCounterexampleArtifact(
  artifact: WebCounterexampleArtifact,
  signingKey: WebJourneySigningKey,
): WebCounterexampleArtifact {
  const payload = canonicalArtifactSigningPayload(artifact, signingKey.keyId);
  const mac = signingKey.signDomainHex(PROVENANCE_MAC_DOMAIN_V2, payload);
  return {
    ...artifact,
    keyId: signingKey.keyId,
    provenanceMac: mac,
  };
}

export function signCurrentRunProvenance(
  run: Omit<WebCurrentRunProvenance, "keyId" | "runMac">,
  signingKey: WebJourneySigningKey,
): WebCurrentRunProvenance {
  const unsigned: WebCurrentRunProvenance = {
    ...run,
    keyId: signingKey.keyId,
    runMac: null,
  };
  const payload = canonicalCurrentRunSigningPayload(unsigned, signingKey.keyId);
  return {
    ...unsigned,
    runMac: signingKey.signDomainHex(PROVENANCE_RUN_MAC_DOMAIN_V2, payload),
  };
}

export function createWebCounterexampleArtifact(params: {
  readonly seed: bigint;
  readonly provider: WebJourneyProvider;
  readonly buildId: string;
  readonly commitSha: string;
  readonly serverBinSha256: string;
  readonly runnerBinSha256: string;
  readonly controlledMutation: WebJourneyControlledMutation | null;
  readonly failureCode: string;
  readonly originalCommands: readonly WebJourneyCommand[];
  readonly minimalCommands: readonly WebJourneyCommand[];
  readonly accessibilityElements: readonly WebAccessibilityElement[];
  readonly recordedSteps: readonly WebJourneyStepTrace[];
  readonly sideEffects: WebJourneySideEffects;
  readonly authority?: WebJourneyEvidenceAuthority;
}): WebCounterexampleArtifact {
  const redactedElements = params.accessibilityElements.map(redactAccessibilityElement);
  const redactedSteps = params.recordedSteps.map((step) => ({
    ...step,
    accessibilityElements: step.accessibilityElements.map(redactAccessibilityElement),
  }));
  const hasSynthetic =
    redactedElements.some((el) => el.container === WEB_SYNTHETIC_CONTRACT_CONTAINER) ||
    redactedSteps.some((step) =>
      step.accessibilityElements.some((el) => el.container === WEB_SYNTHETIC_CONTRACT_CONTAINER),
    );
  const surfaceUiEvidenceVerified =
    redactedElements.length > 0 &&
    !hasSynthetic &&
    redactedElements.every((el) => el.surface === WEB_STATE_JOURNEY_SURFACE);

  return {
    contractVersion: WEB_STATE_JOURNEY_CONTRACT_VERSION,
    surface: WEB_STATE_JOURNEY_SURFACE,
    clientExecutionKind: WEB_STATE_JOURNEY_CLIENT_KIND,
    authority: params.authority ?? "class_a_runner",
    platformIssue: WEB_STATE_JOURNEY_PLATFORM_ISSUE,
    parentContractIssue: WEB_STATE_JOURNEY_PARENT_ISSUE,
    surfaceUiEvidenceVerified,
    clientUiEvidenceComplete: false,
    pendingPlatformIssues: [...WEB_PENDING_PLATFORM_ISSUES],
    commandsRedacted: true,
    seed: params.seed.toString(),
    provider: params.provider,
    buildId: params.buildId,
    commitSha: params.commitSha,
    serverBinSha256: params.serverBinSha256,
    runnerBinSha256: params.runnerBinSha256,
    controlledMutation: params.controlledMutation,
    failureCode: params.failureCode,
    originalCommandCount: params.originalCommands.length,
    minimalCommandCount: params.minimalCommands.length,
    originalCommands: params.originalCommands.map(redactWebCommand),
    minimalCommands: params.minimalCommands.map(redactWebCommand),
    accessibilityElements: redactedElements,
    recordedSteps: redactedSteps,
    sideEffects: params.sideEffects,
    keyId: null,
    provenanceMac: null,
  };
}

function isNonEmptyRealWebUiEvidence(artifact: WebCounterexampleArtifact): boolean {
  if (artifact.accessibilityElements.length === 0) return false;
  if (
    artifact.accessibilityElements.some(
      (el) =>
        el.surface !== WEB_STATE_JOURNEY_SURFACE ||
        el.container === WEB_SYNTHETIC_CONTRACT_CONTAINER,
    )
  ) {
    return false;
  }
  if (
    artifact.recordedSteps.some((step) =>
      step.accessibilityElements.some(
        (el) =>
          el.surface !== WEB_STATE_JOURNEY_SURFACE ||
          el.container === WEB_SYNTHETIC_CONTRACT_CONTAINER,
      ),
    )
  ) {
    return false;
  }
  const expectedPending = [...WEB_PENDING_PLATFORM_ISSUES];
  if (
    artifact.pendingPlatformIssues.length !== expectedPending.length ||
    artifact.pendingPlatformIssues.some((issue, idx) => issue !== expectedPending[idx])
  ) {
    return false;
  }
  return artifact.surfaceUiEvidenceVerified && !artifact.clientUiEvidenceComplete;
}

export function verifyWebCounterexampleProvenance(
  artifact: WebCounterexampleArtifact,
  signingKey: WebJourneySigningKey | null,
): WebReplayJudgment | null {
  if (artifact.contractVersion === 1) {
    return {
      verdict: "HARNESS_ERROR",
      exitCode: WEB_REPLAY_VERDICT_EXIT_CODE.HARNESS_ERROR,
      reasonCode: "COUNTEREXAMPLE_SCHEMA_V1_UNSUPPORTED",
    };
  }
  if (artifact.contractVersion !== WEB_STATE_JOURNEY_CONTRACT_VERSION) {
    return {
      verdict: "HARNESS_ERROR",
      exitCode: WEB_REPLAY_VERDICT_EXIT_CODE.HARNESS_ERROR,
      reasonCode: "COUNTEREXAMPLE_SCHEMA_VERSION_UNSUPPORTED",
    };
  }
  if (artifact.authority !== "class_a_runner") {
    return {
      verdict: "SIGNATURE_REJECTED",
      exitCode: WEB_REPLAY_VERDICT_EXIT_CODE.SIGNATURE_REJECTED,
      reasonCode: "EVIDENCE_AUTHORITY_REJECTED",
    };
  }
  if (!signingKey) {
    return {
      verdict: "UNTRUSTED_LOCAL",
      exitCode: WEB_REPLAY_VERDICT_EXIT_CODE.UNTRUSTED_LOCAL,
      reasonCode: "COUNTEREXAMPLE_PROVENANCE_KEY_MISSING",
    };
  }
  if (!artifact.keyId || !artifact.provenanceMac) {
    return {
      verdict: "SIGNATURE_REJECTED",
      exitCode: WEB_REPLAY_VERDICT_EXIT_CODE.SIGNATURE_REJECTED,
      reasonCode: "COUNTEREXAMPLE_PROVENANCE_SIGNATURE_MISSING",
    };
  }
  if (artifact.keyId !== signingKey.keyId) {
    return {
      verdict: "SIGNATURE_REJECTED",
      exitCode: WEB_REPLAY_VERDICT_EXIT_CODE.SIGNATURE_REJECTED,
      reasonCode: "COUNTEREXAMPLE_PROVENANCE_KEY_MISMATCH",
    };
  }
  const payload = canonicalArtifactSigningPayload(artifact, artifact.keyId);
  if (!signingKey.verifyDomainHex(PROVENANCE_MAC_DOMAIN_V2, payload, artifact.provenanceMac)) {
    return {
      verdict: "SIGNATURE_REJECTED",
      exitCode: WEB_REPLAY_VERDICT_EXIT_CODE.SIGNATURE_REJECTED,
      reasonCode: "COUNTEREXAMPLE_PROVENANCE_SIGNATURE_INVALID",
    };
  }
  return null;
}

export function verifyCurrentRunProvenance(
  currentRun: WebCurrentRunProvenance,
  signingKey: WebJourneySigningKey | null,
): WebReplayJudgment | null {
  if (currentRun.authority !== "class_a_runner") {
    return {
      verdict: "SIGNATURE_REJECTED",
      exitCode: WEB_REPLAY_VERDICT_EXIT_CODE.SIGNATURE_REJECTED,
      reasonCode: "EVIDENCE_AUTHORITY_REJECTED",
    };
  }
  if (!signingKey) {
    return {
      verdict: "UNTRUSTED_LOCAL",
      exitCode: WEB_REPLAY_VERDICT_EXIT_CODE.UNTRUSTED_LOCAL,
      reasonCode: "COUNTEREXAMPLE_PROVENANCE_KEY_MISSING",
    };
  }
  if (!currentRun.keyId || !currentRun.runMac) {
    return {
      verdict: "SIGNATURE_REJECTED",
      exitCode: WEB_REPLAY_VERDICT_EXIT_CODE.SIGNATURE_REJECTED,
      reasonCode: "COUNTEREXAMPLE_PROVENANCE_SIGNATURE_MISSING",
    };
  }
  if (currentRun.keyId !== signingKey.keyId) {
    return {
      verdict: "SIGNATURE_REJECTED",
      exitCode: WEB_REPLAY_VERDICT_EXIT_CODE.SIGNATURE_REJECTED,
      reasonCode: "COUNTEREXAMPLE_PROVENANCE_KEY_MISMATCH",
    };
  }
  const payload = canonicalCurrentRunSigningPayload(currentRun, currentRun.keyId);
  if (!signingKey.verifyDomainHex(PROVENANCE_RUN_MAC_DOMAIN_V2, payload, currentRun.runMac)) {
    return {
      verdict: "SIGNATURE_REJECTED",
      exitCode: WEB_REPLAY_VERDICT_EXIT_CODE.SIGNATURE_REJECTED,
      reasonCode: "COUNTEREXAMPLE_PROVENANCE_SIGNATURE_INVALID",
    };
  }
  return null;
}

export function judgeWebCounterexampleReplay(params: {
  readonly recorded: WebCounterexampleArtifact;
  readonly currentRun: WebCurrentRunProvenance;
  readonly replayFailure: WebJourneyFailure | null;
  readonly mode: WebJourneyReplayMode;
  readonly signingKey: WebJourneySigningKey | null;
  readonly consecutivePassCount?: number;
}): WebReplayJudgment {
  const recordedAuthErr = verifyWebCounterexampleProvenance(params.recorded, params.signingKey);
  if (recordedAuthErr) return recordedAuthErr;

  const currentAuthErr = verifyCurrentRunProvenance(params.currentRun, params.signingKey);
  if (currentAuthErr) return currentAuthErr;

  if (
    params.recorded.surface !== WEB_STATE_JOURNEY_SURFACE ||
    params.currentRun.surface !== WEB_STATE_JOURNEY_SURFACE ||
    params.recorded.clientExecutionKind !== WEB_STATE_JOURNEY_CLIENT_KIND ||
    params.currentRun.clientExecutionKind !== WEB_STATE_JOURNEY_CLIENT_KIND ||
    !params.recorded.commandsRedacted ||
    params.recorded.failureCode.trim().length === 0 ||
    params.recorded.minimalCommands.length === 0 ||
    params.recorded.minimalCommandCount !== params.recorded.minimalCommands.length ||
    params.recorded.originalCommandCount !== params.recorded.originalCommands.length ||
    !isSha256Hex(params.recorded.serverBinSha256) ||
    !isSha256Hex(params.recorded.runnerBinSha256) ||
    !isSha256Hex(params.currentRun.serverBinSha256) ||
    !isSha256Hex(params.currentRun.runnerBinSha256) ||
    !isNonEmptyRealWebUiEvidence(params.recorded)
  ) {
    return {
      verdict: "HARNESS_ERROR",
      exitCode: WEB_REPLAY_VERDICT_EXIT_CODE.HARNESS_ERROR,
      reasonCode: "COUNTEREXAMPLE_INSUFFICIENT_COMPARABLE_EVIDENCE",
    };
  }

  const sameServerBinary =
    params.recorded.serverBinSha256.toLowerCase() ===
    params.currentRun.serverBinSha256.toLowerCase();

  if (params.mode === "same_build_only" && !sameServerBinary) {
    return {
      verdict: "HARNESS_ERROR",
      exitCode: WEB_REPLAY_VERDICT_EXIT_CODE.HARNESS_ERROR,
      reasonCode: "SERVER_BINARY_MISMATCH",
    };
  }

  if (params.replayFailure) {
    if (params.replayFailure.failureCode === params.recorded.failureCode) {
      return {
        verdict: "REPRODUCED",
        exitCode: WEB_REPLAY_VERDICT_EXIT_CODE.REPRODUCED,
        reasonCode: "FAILURE_REPRODUCED",
      };
    }
    return {
      verdict: "DIFFERENT_FAILURE",
      exitCode: WEB_REPLAY_VERDICT_EXIT_CODE.DIFFERENT_FAILURE,
      reasonCode: "DIFFERENT_FAILURE_SIGNATURE",
    };
  }

  if (sameServerBinary) {
    return {
      verdict: "FLAKY_PASS",
      exitCode: WEB_REPLAY_VERDICT_EXIT_CODE.FLAKY_PASS,
      reasonCode: "SAME_SERVER_BINARY_PASSED",
    };
  }

  const passes = params.consecutivePassCount ?? 0;
  if (passes >= WEB_FIX_CONFIRMATION_RUNS) {
    return {
      verdict: "FIXED_PASS",
      exitCode: WEB_REPLAY_VERDICT_EXIT_CODE.FIXED_PASS,
      reasonCode: "CROSS_BUILD_FIX_CONFIRMED",
    };
  }

  return {
    verdict: "FLAKY_PASS",
    exitCode: WEB_REPLAY_VERDICT_EXIT_CODE.FLAKY_PASS,
    reasonCode: "INSUFFICIENT_CONFIRMATION_RUNS",
  };
}

const MASK_64 = (1n << 64n) - 1n;

export class WebSplitMix64 {
  #state: bigint;

  constructor(seed: bigint) {
    this.#state = seed & MASK_64;
  }

  nextU64(): bigint {
    this.#state = (this.#state + 0x9e3779b97f4a7c15n) & MASK_64;
    let z = this.#state;
    z = ((z ^ (z >> 30n)) * 0xbf58476d1ce4e5b9n) & MASK_64;
    z = ((z ^ (z >> 27n)) * 0x94d049bb133111ebn) & MASK_64;
    return (z ^ (z >> 31n)) & MASK_64;
  }

  pick(bound: number): number {
    if (bound <= 0) return 0;
    return Number(this.nextU64() % BigInt(bound));
  }
}

const READONLY_TARGETS: readonly WebReadonlyTarget[] = [
  "create_bot",
  "patch_settings",
  "read_secrets",
];

const NAV_ROUTES: readonly string[] = ["/bots", "/settings/network", "/inbox"];

export function generateWebJourneyCommands(
  seed: bigint,
  provider: WebJourneyProvider,
  length: number,
): WebJourneyCommand[] {
  const rng = new WebSplitMix64(seed);
  const targetLength = Math.max(1, length);
  const commands: WebJourneyCommand[] = [];

  const pickViewport = (): WebJourneyViewport =>
    rng.pick(2) === 0 ? "desktop_wide" : "touch_mobile";

  for (let step = 0; step < targetLength; step += 1) {
    if (step + 1 === targetLength && targetLength >= 4) {
      commands.push({
        cmd: "restart_and_verify_convergence",
        viewport: pickViewport(),
      });
      continue;
    }

    switch (rng.pick(6)) {
      case 0: {
        const actor: WebJourneyActor = rng.pick(2) === 0 ? "owner" : "mobile_readonly";
        commands.push({
          cmd: "send_disconnect_cancel",
          provider,
          actor,
          viewport: pickViewport(),
          turnKey: `turn-${seed}-${step}`,
        });
        break;
      }
      case 1: {
        const first: WebJourneyApprovalAction = rng.pick(2) === 0 ? "approve" : "deny";
        const second: WebJourneyApprovalAction = first === "approve" ? "deny" : "approve";
        commands.push({
          cmd: "compete_approval_race",
          viewport: pickViewport(),
          secondViewport: pickViewport(),
          first,
          second,
          requestKey: `apr-${seed}-${step}`,
        });
        break;
      }
      case 2: {
        commands.push({
          cmd: "disconnect_duplicate_ooo_reconcile",
          provider,
          viewport: pickViewport(),
          sequenceKey: `seq-${seed}-${step}`,
        });
        break;
      }
      case 3: {
        const scope: "mobile:standard" | "mobile:readonly" =
          rng.pick(2) === 0 ? "mobile:standard" : "mobile:readonly";
        commands.push({
          cmd: "revoke_and_attempt_stale_credential",
          viewport: pickViewport(),
          scope,
          attemptWrite: rng.pick(2) === 1,
          deviceLabel: `web-device-${seed}-${step}`,
        });
        break;
      }
      case 4: {
        const target = READONLY_TARGETS[rng.pick(READONLY_TARGETS.length)] ?? "create_bot";
        commands.push({
          cmd: "attempt_readonly_mutation",
          viewport: pickViewport(),
          provider,
          target,
        });
        break;
      }
      default: {
        const route = NAV_ROUTES[rng.pick(NAV_ROUTES.length)] ?? "/bots";
        commands.push({
          cmd: "browser_navigation_and_window_sync",
          viewport: pickViewport(),
          openNewTab: rng.pick(2) === 1,
          useBackForward: rng.pick(2) === 1,
          route,
        });
        break;
      }
    }
  }

  return commands;
}

export interface WebShrinkResult {
  readonly minimal: readonly WebJourneyCommand[];
  readonly failure: WebJourneyFailure | null;
}

export async function shrinkWebJourneyCommands(
  commands: readonly WebJourneyCommand[],
  expectedFailureCode: string,
  evaluate: (candidate: readonly WebJourneyCommand[]) => Promise<WebJourneyFailure | null>,
): Promise<WebShrinkResult> {
  const initialFailure = await evaluate(commands);
  if (!initialFailure || initialFailure.failureCode !== expectedFailureCode) {
    return { minimal: [...commands], failure: null };
  }

  let current: WebJourneyCommand[] = [...commands];
  let latestFailure: WebJourneyFailure = initialFailure;

  let low = 1;
  let high = current.length;
  while (low < high) {
    const mid = Math.floor((low + high) / 2);
    const prefix = current.slice(0, mid);
    const prefixFailure = await evaluate(prefix);
    if (prefixFailure && prefixFailure.failureCode === expectedFailureCode) {
      current = prefix;
      latestFailure = prefixFailure;
      high = mid;
    } else {
      low = mid + 1;
    }
  }

  let changed = true;
  while (changed && current.length > 1) {
    changed = false;
    let index = 0;
    while (index < current.length && current.length > 1) {
      const candidate = [...current.slice(0, index), ...current.slice(index + 1)];
      const candidateFailure = await evaluate(candidate);
      if (candidateFailure && candidateFailure.failureCode === expectedFailureCode) {
        current = candidate;
        latestFailure = candidateFailure;
        changed = true;
      } else {
        index += 1;
      }
    }
  }

  return { minimal: current, failure: latestFailure };
}
