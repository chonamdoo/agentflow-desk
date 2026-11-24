import { createHash } from "node:crypto";
import type { BoundingBox, InputArbiter } from "./input-arbiter";
import type { RunAttentionState, TakeoverController } from "./takeover-fsm";
import { normalizeOrigin } from "./wall-detector";

export type OpaqueFillErrorCode =
  | "E_POLICY_DENIED"
  | "E_POLICY_APPROVAL_REQUIRED"
  | "E_ORIGIN_MISMATCH"
  | "E_TARGET_REJECTED"
  | "E_COMMIT_GATE_REJECTED"
  | "E_COMMIT_GATE_APPROVAL_REQUIRED"
  | "E_TOCTOU"
  | "E_USE_ALREADY_CLAIMED"
  | "E_FILL_UNCERTAIN"
  | "E_ORIGIN_ESCAPED";

export class OpaqueFillError extends Error {
  readonly code: OpaqueFillErrorCode;
  readonly useId?: string;

  constructor(code: OpaqueFillErrorCode, message: string, useId?: string) {
    super(message);
    this.name = "OpaqueFillError";
    this.code = code;
    this.useId = useId;
  }
}

export interface BrowserCommittedState {
  committedUrl: string;
  tlsValid: boolean;
  navigationInProgress: boolean;
  frameOrigin: string;
  isTopLevel: boolean;
}

export interface DomTargetDescriptor {
  backendNodeId: number;
  tag: string;
  type: string;
  name: string;
  id: string;
  autocomplete: string;
  frameOrigin: string;
  formActionOrigin: string;
  domPath: string;
  visible: boolean;
  fieldLabel: string;
  boundingBox: BoundingBox;
}

export interface CredentialFillRequest {
  botId: string;
  runId: string;
  credentialId: string;
  useId: string;
  fieldHint: string;
  allowedOrigins: readonly string[];
  policyEpoch: number;
}

export interface CommitTicket {
  actionId: string;
  botId: string;
  runId: string;
  origin: string;
  urlSha256: string;
  elementSha256: string;
  credentialId?: string;
  payloadSha256: string;
  policyEpoch: number;
  expiresAt: number;
}

export interface PolicyPort {
  decideCredentialFill(params: {
    botId: string;
    credentialId: string;
    origin: string;
  }): Promise<{ decision: "allow" | "ask" | "deny"; reason?: string }>;
}

export interface BrowserMainPort {
  getCommittedState(): Promise<BrowserCommittedState>;
  resolveTarget(fieldHint: string): Promise<DomTargetDescriptor | null>;
  setScriptExecutionDisabled(disabled: boolean): Promise<void>;
  focusAndInsertText(backendNodeId: number, plaintext: Buffer): Promise<void>;
  dispatchInputAndChange(backendNodeId: number): Promise<void>;
  clickSubmit(backendNodeId: number): Promise<void>;
}

export interface CommitGatePort {
  issueOrVerifyFillTicket(params: {
    botId: string;
    runId: string;
    origin: string;
    urlSha256: string;
    elementSha256: string;
    credentialId: string;
    policyEpoch: number;
  }): Promise<
    { ok: true; ticket: CommitTicket } | { ok: false; reason: "approval_required" | "rejected" }
  >;
  verifySubmitTicket(params: {
    ticket: CommitTicket;
    action: string;
    origin: string;
    urlSha256: string;
    elementSha256: string;
    payloadSha256: string;
    policyEpoch: number;
  }): Promise<boolean>;
}

export interface VaultUsesPort {
  claim(useId: string): Promise<boolean>;
  markFilled(useId: string): Promise<void>;
  markUncertain(useId: string, reason: string): Promise<void>;
}

export interface VaultCryptoPort {
  decryptWithAad(credentialId: string, aad: Buffer): Promise<Buffer>;
}

export interface RedactedScreenshotFrame {
  width: number;
  height: number;
  rgba: Uint8Array;
  metadata?: string;
}

export interface OpaqueFillResult {
  status: "filled";
  fieldLabel: string;
}

export interface PinnedSubmitRequest {
  ticket: CommitTicket;
  action: string;
  backendNodeId: number;
  allowedOrigins: readonly string[];
  policyEpoch: number;
  amount?: string;
  recipient?: string;
  fieldHint: string;
}

export type PinnedSubmitResult =
  | { status: "submitted"; committedOrigin: string }
  | { status: "origin_escaped"; committedOrigin: string; runAttention: RunAttentionState };

const ALLOWED_FILL_INPUT_TYPES = new Set(["password", "text", "email", "tel"]);

function sha256Hex(data: string | Buffer): string {
  return createHash("sha256").update(data).digest("hex");
}

function canonicalJson(value: Record<string, unknown>): string {
  const sorted: Record<string, unknown> = {};
  for (const key of Object.keys(value).sort()) {
    const v = value[key];
    if (v !== undefined) {
      sorted[key] = v;
    }
  }
  return JSON.stringify(sorted);
}

export function computeElementSha256(
  target: Pick<
    DomTargetDescriptor,
    "tag" | "type" | "name" | "id" | "autocomplete" | "frameOrigin" | "formActionOrigin" | "domPath"
  >,
): string {
  return sha256Hex(
    canonicalJson({
      autocomplete: target.autocomplete.trim().toLowerCase(),
      domPath: target.domPath,
      formActionOrigin:
        normalizeOrigin(target.formActionOrigin) ?? target.formActionOrigin.toLowerCase(),
      frameOrigin: normalizeOrigin(target.frameOrigin) ?? target.frameOrigin.toLowerCase(),
      id: target.id,
      name: target.name,
      tag: target.tag.trim().toLowerCase(),
      type: target.type.trim().toLowerCase(),
    }),
  );
}

export function computeSubmitPayloadSha256(params: {
  action: string;
  origin: string;
  urlSha256: string;
  elementSha256: string;
  amount?: string;
  recipient?: string;
}): string {
  return sha256Hex(
    canonicalJson({
      action: params.action,
      amount: params.amount,
      elementSha256: params.elementSha256,
      origin: normalizeOrigin(params.origin) ?? params.origin.toLowerCase(),
      recipient: params.recipient,
      urlSha256: params.urlSha256,
    }),
  );
}

export function buildCredentialAad(params: {
  credentialId: string;
  botId: string;
  origin: string;
  useId: string;
}): Buffer {
  return Buffer.from(
    canonicalJson({
      botId: params.botId,
      credentialId: params.credentialId,
      origin: params.origin,
      useId: params.useId,
    }),
    "utf8",
  );
}

function escapeRegex(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function encodeAllPercentHex(raw: string): string {
  let out = "";
  for (const byte of Buffer.from(raw, "utf8")) {
    out += `%${byte.toString(16).padStart(2, "0").toUpperCase()}`;
  }
  return out;
}

export class OpaqueLeakRedactor {
  private readonly disableRedactionForTest: boolean;
  private readonly pinnedOrigins = new Set<string>();
  private readonly maskedBoxes: BoundingBox[] = [];
  private readonly maskedNodeIds = new Set<number>();
  private readonly fingerprints = new Set<string>();
  private readonly variantPatterns: RegExp[] = [];

  constructor(options: { disableRedactionForTest?: boolean } = {}) {
    this.disableRedactionForTest = options.disableRedactionForTest === true;
  }

  registerSecretFingerprint(plaintext: Buffer): void {
    if (plaintext.length === 0) {
      return;
    }
    this.fingerprints.add(sha256Hex(plaintext));
    if (this.disableRedactionForTest) {
      return;
    }
    const raw = plaintext.toString("utf8");
    const variants = new Set<string>([
      raw,
      plaintext.toString("base64"),
      plaintext.toString("base64url"),
      encodeURIComponent(raw),
      encodeURIComponent(raw).toLowerCase(),
      encodeAllPercentHex(raw),
      encodeAllPercentHex(raw).toLowerCase(),
    ]);
    const sorted = Array.from(variants)
      .filter((v) => v.length >= 4)
      .sort((a, b) => b.length - a.length);
    for (const variant of sorted) {
      this.variantPatterns.push(new RegExp(escapeRegex(variant), "g"));
    }
  }

  registerPinnedOrigin(origin: string): void {
    const normalized = normalizeOrigin(origin);
    if (normalized) {
      this.pinnedOrigins.add(normalized);
    }
  }

  registerMaskedTarget(backendNodeId: number, boundingBox: BoundingBox): void {
    this.maskedNodeIds.add(backendNodeId);
    this.maskedBoxes.push({ ...boundingBox });
  }

  shouldRecordRequestBody(urlOrOrigin: string): boolean {
    if (this.disableRedactionForTest) {
      return true;
    }
    const normalized = normalizeOrigin(urlOrOrigin);
    if (!normalized) {
      return false;
    }
    return !this.pinnedOrigins.has(normalized);
  }

  getFingerprints(): ReadonlySet<string> {
    return this.fingerprints;
  }

  redactText(input: string): string {
    if (this.disableRedactionForTest || this.variantPatterns.length === 0) {
      return input;
    }
    let output = input;
    for (const pattern of this.variantPatterns) {
      output = output.replace(pattern, "[REDACTED_SECRET]");
    }
    return output;
  }

  redactDomSnapshot<
    T extends {
      backendNodeId?: number;
      value?: string;
      textContent?: string;
      attributes?: Record<string, string>;
    },
  >(nodes: readonly T[]): T[] {
    if (this.disableRedactionForTest) {
      return nodes.map((n) => ({ ...n }));
    }
    return nodes.map((node) => {
      const next: T = { ...node };
      if (node.backendNodeId !== undefined && this.maskedNodeIds.has(node.backendNodeId)) {
        next.value = "[REDACTED_SECRET]";
      } else if (typeof node.value === "string") {
        next.value = this.redactText(node.value);
      }
      if (typeof node.textContent === "string") {
        next.textContent = this.redactText(node.textContent);
      }
      if (node.attributes) {
        const cleanedAttrs: Record<string, string> = {};
        for (const [k, v] of Object.entries(node.attributes)) {
          cleanedAttrs[k] = this.redactText(v);
        }
        next.attributes = cleanedAttrs;
      }
      return next;
    });
  }

  redactScreenshot(frame: RedactedScreenshotFrame): RedactedScreenshotFrame {
    const rgba = new Uint8Array(frame.rgba);
    if (!this.disableRedactionForTest) {
      for (const box of this.maskedBoxes) {
        const minX = Math.max(0, Math.floor(box.x));
        const minY = Math.max(0, Math.floor(box.y));
        const maxX = Math.min(frame.width, Math.ceil(box.x + box.width));
        const maxY = Math.min(frame.height, Math.ceil(box.y + box.height));
        for (let y = minY; y < maxY; y += 1) {
          for (let x = minX; x < maxX; x += 1) {
            const idx = (y * frame.width + x) * 4;
            if (idx + 3 < rgba.length) {
              rgba[idx] = 0;
              rgba[idx + 1] = 0;
              rgba[idx + 2] = 0;
              rgba[idx + 3] = 255;
            }
          }
        }
      }
    }
    return {
      width: frame.width,
      height: frame.height,
      rgba,
      metadata: frame.metadata !== undefined ? this.redactText(frame.metadata) : undefined,
    };
  }
}

function validateOriginPinning(
  state: BrowserCommittedState,
  allowedSet: ReadonlySet<string>,
): { origin: string; urlSha256: string } {
  const committedOrigin = normalizeOrigin(state.committedUrl);
  const frameOrigin = normalizeOrigin(state.frameOrigin);
  if (!committedOrigin || !allowedSet.has(committedOrigin)) {
    throw new OpaqueFillError(
      "E_ORIGIN_MISMATCH",
      `Committed origin "${committedOrigin ?? "invalid"}" is not in allowed_origins`,
    );
  }
  if (!state.tlsValid) {
    throw new OpaqueFillError("E_ORIGIN_MISMATCH", "TLS certificate is not valid");
  }
  if (state.navigationInProgress) {
    throw new OpaqueFillError("E_ORIGIN_MISMATCH", "Navigation is currently in progress");
  }
  if (!state.isTopLevel && frameOrigin !== committedOrigin) {
    throw new OpaqueFillError("E_ORIGIN_MISMATCH", "Cross-origin iframe credential fill rejected");
  }
  if (frameOrigin !== committedOrigin) {
    throw new OpaqueFillError("E_ORIGIN_MISMATCH", "Frame origin does not match committed origin");
  }
  return { origin: committedOrigin, urlSha256: sha256Hex(state.committedUrl) };
}

function validateDomTarget(
  target: DomTargetDescriptor | null,
  expectedOrigin: string,
  allowedSet: ReadonlySet<string>,
): { target: DomTargetDescriptor; elementSha256: string } {
  if (!target) {
    throw new OpaqueFillError("E_TARGET_REJECTED", "Credential input target not found");
  }
  if (target.tag.trim().toLowerCase() !== "input") {
    throw new OpaqueFillError("E_TARGET_REJECTED", `Target tag "${target.tag}" is not <input>`);
  }
  if (!ALLOWED_FILL_INPUT_TYPES.has(target.type.trim().toLowerCase())) {
    throw new OpaqueFillError(
      "E_TARGET_REJECTED",
      `Target input type "${target.type}" is not allowed for credential fill`,
    );
  }
  if (!target.visible) {
    throw new OpaqueFillError("E_TARGET_REJECTED", "Target input is not visible");
  }
  const frameOrigin = normalizeOrigin(target.frameOrigin);
  if (frameOrigin !== expectedOrigin) {
    throw new OpaqueFillError("E_ORIGIN_MISMATCH", "Target frame origin mismatch");
  }
  const formActionOrigin = normalizeOrigin(target.formActionOrigin);
  if (!formActionOrigin || !allowedSet.has(formActionOrigin)) {
    throw new OpaqueFillError(
      "E_TARGET_REJECTED",
      `Form action origin "${formActionOrigin ?? "invalid"}" is outside allowed_origins`,
    );
  }
  return { target, elementSha256: computeElementSha256(target) };
}

export interface OpaqueFillDependencies {
  arbiter: InputArbiter;
  takeover: TakeoverController;
  policy: PolicyPort;
  browser: BrowserMainPort;
  commitGate: CommitGatePort;
  vaultUses: VaultUsesPort;
  vaultCrypto: VaultCryptoPort;
  redactor: OpaqueLeakRedactor;
}

export class OpaqueCredentialFillCoordinator {
  private readonly deps: OpaqueFillDependencies;

  constructor(deps: OpaqueFillDependencies) {
    this.deps = deps;
  }

  async fill(req: CredentialFillRequest): Promise<OpaqueFillResult> {
    this.deps.arbiter.assertBotControl("input");

    const allowedSet = new Set(
      req.allowedOrigins.map((o) => normalizeOrigin(o)).filter((o): o is string => o !== null),
    );
    if (allowedSet.size === 0) {
      throw new OpaqueFillError("E_ORIGIN_MISMATCH", "allowed_origins must be non-empty");
    }

    const stateBefore = await this.deps.browser.getCommittedState();
    const { origin, urlSha256 } = validateOriginPinning(stateBefore, allowedSet);

    const decision = await this.deps.policy.decideCredentialFill({
      botId: req.botId,
      credentialId: req.credentialId,
      origin,
    });
    if (decision.decision === "deny") {
      throw new OpaqueFillError("E_POLICY_DENIED", decision.reason ?? "Credential fill denied");
    }
    if (decision.decision === "ask") {
      throw new OpaqueFillError(
        "E_POLICY_APPROVAL_REQUIRED",
        decision.reason ?? "Credential fill requires human approval",
      );
    }

    const resolvedBefore = await this.deps.browser.resolveTarget(req.fieldHint);
    const { target: targetBefore, elementSha256: elementHashBefore } = validateDomTarget(
      resolvedBefore,
      origin,
      allowedSet,
    );

    const gateRes = await this.deps.commitGate.issueOrVerifyFillTicket({
      botId: req.botId,
      runId: req.runId,
      origin,
      urlSha256,
      elementSha256: elementHashBefore,
      credentialId: req.credentialId,
      policyEpoch: req.policyEpoch,
    });
    if (!gateRes.ok) {
      throw new OpaqueFillError(
        gateRes.reason === "approval_required"
          ? "E_COMMIT_GATE_APPROVAL_REQUIRED"
          : "E_COMMIT_GATE_REJECTED",
        `ComputerCommitGate ${gateRes.reason}`,
      );
    }

    let scriptPaused = false;
    let filledBackendNodeId: number | null = null;
    let keepLocked = false;
    this.deps.arbiter.setOwner("system");

    try {
      await this.deps.browser.setScriptExecutionDisabled(true);
      scriptPaused = true;

      const stateLocked = await this.deps.browser.getCommittedState();
      let recheckedOrigin: string;
      let recheckedUrlHash: string;
      try {
        const pin = validateOriginPinning(stateLocked, allowedSet);
        recheckedOrigin = pin.origin;
        recheckedUrlHash = pin.urlSha256;
      } catch {
        throw new OpaqueFillError("E_TOCTOU", "Origin or navigation changed before claim");
      }
      const resolvedLocked = await this.deps.browser.resolveTarget(req.fieldHint);
      let recheckedHash: string;
      let targetLocked: DomTargetDescriptor;
      try {
        const validated = validateDomTarget(resolvedLocked, recheckedOrigin, allowedSet);
        targetLocked = validated.target;
        recheckedHash = validated.elementSha256;
      } catch {
        throw new OpaqueFillError("E_TOCTOU", "DOM target became invalid before claim");
      }
      if (
        recheckedOrigin !== origin ||
        recheckedUrlHash !== urlSha256 ||
        recheckedHash !== elementHashBefore ||
        targetLocked.backendNodeId !== targetBefore.backendNodeId
      ) {
        throw new OpaqueFillError(
          "E_TOCTOU",
          "DOM target or URL mutated between verification and claim",
        );
      }

      const claimed = await this.deps.vaultUses.claim(req.useId);
      if (!claimed) {
        throw new OpaqueFillError(
          "E_USE_ALREADY_CLAIMED",
          `Vault use ${req.useId} already claimed`,
          req.useId,
        );
      }

      const aad = buildCredentialAad({
        credentialId: req.credentialId,
        botId: req.botId,
        origin,
        useId: req.useId,
      });

      let plaintext: Buffer | null = null;
      try {
        plaintext = await this.deps.vaultCrypto.decryptWithAad(req.credentialId, aad);
        this.deps.redactor.registerSecretFingerprint(plaintext);
        await this.deps.browser.focusAndInsertText(targetLocked.backendNodeId, plaintext);
      } catch (err) {
        keepLocked = true;
        await this.deps.vaultUses.markUncertain(
          req.useId,
          err instanceof Error ? err.message : String(err),
        );
        throw new OpaqueFillError(
          "E_FILL_UNCERTAIN",
          `Credential fill interrupted after claim for ${req.useId}; manual resolution required`,
          req.useId,
        );
      } finally {
        if (plaintext) {
          plaintext.fill(0);
          plaintext = null;
        }
      }

      await this.deps.vaultUses.markFilled(req.useId);
      this.deps.redactor.registerPinnedOrigin(origin);
      this.deps.redactor.registerMaskedTarget(targetLocked.backendNodeId, targetLocked.boundingBox);
      this.deps.arbiter.registerMaskedField({
        fieldId: targetLocked.id || undefined,
        name: targetLocked.name || undefined,
        type: targetLocked.type,
        autocomplete: targetLocked.autocomplete || undefined,
        boundingBox: targetLocked.boundingBox,
      });
      filledBackendNodeId = targetLocked.backendNodeId;

      return {
        status: "filled",
        fieldLabel: targetLocked.fieldLabel,
      };
    } finally {
      if (scriptPaused) {
        try {
          await this.deps.browser.setScriptExecutionDisabled(false);
        } catch {
          keepLocked = true;
        }
      }
      if (filledBackendNodeId !== null && !keepLocked) {
        await this.deps.browser.dispatchInputAndChange(filledBackendNodeId);
      }
      if (keepLocked) {
        this.deps.arbiter.setOwner("none");
      } else if (this.deps.takeover.getState() === "AUTONOMOUS") {
        this.deps.arbiter.setOwner("bot");
      } else {
        this.deps.arbiter.setOwner("none");
      }
    }
  }

  async submit(req: PinnedSubmitRequest): Promise<PinnedSubmitResult> {
    this.deps.arbiter.assertBotControl("input");

    const allowedSet = new Set(
      req.allowedOrigins.map((o) => normalizeOrigin(o)).filter((o): o is string => o !== null),
    );
    const stateBefore = await this.deps.browser.getCommittedState();
    const { origin, urlSha256 } = validateOriginPinning(stateBefore, allowedSet);

    const target = await this.deps.browser.resolveTarget(req.fieldHint);
    if (!target || target.backendNodeId !== req.backendNodeId || !target.visible) {
      throw new OpaqueFillError("E_COMMIT_GATE_REJECTED", "Submit target missing or mutated");
    }
    const elementSha256 = computeElementSha256(target);
    const payloadSha256 = computeSubmitPayloadSha256({
      action: req.action,
      origin,
      urlSha256,
      elementSha256,
      amount: req.amount,
      recipient: req.recipient,
    });

    const verified = await this.deps.commitGate.verifySubmitTicket({
      ticket: req.ticket,
      action: req.action,
      origin,
      urlSha256,
      elementSha256,
      payloadSha256,
      policyEpoch: req.policyEpoch,
    });
    if (!verified) {
      throw new OpaqueFillError(
        "E_COMMIT_GATE_REJECTED",
        "Submit ticket hash, origin, amount, or element binding mismatch",
      );
    }

    await this.deps.browser.clickSubmit(req.backendNodeId);

    const stateAfter = await this.deps.browser.getCommittedState();
    const afterOrigin = normalizeOrigin(stateAfter.committedUrl);
    if (!afterOrigin || !allowedSet.has(afterOrigin)) {
      this.deps.takeover.estop();
      return {
        status: "origin_escaped",
        committedOrigin: afterOrigin ?? stateAfter.committedUrl,
        runAttention: "NEEDS_YOU",
      };
    }

    return {
      status: "submitted",
      committedOrigin: afterOrigin,
    };
  }
}
