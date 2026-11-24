import { createHash, createHmac, randomBytes } from "node:crypto";
import type { BoundingBox, InputArbiter } from "./input-arbiter";
import type { RunAttentionState, TakeoverController } from "./takeover-fsm";
import { normalizeHttpsOrigin } from "./wall-detector";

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
  | "E_SUBMIT_UNCERTAIN"
  | "E_STALE_REDACTION_COORDS"
  | "E_VAULT_BINDING_INVALID"
  | "E_ESTOPPED"
  | "E_ORIGIN_ESCAPED";

export const VAULT_MAGIC = "afdesk.vault.v1";

export interface VaultAadBinding {
  readonly hostId: string;
  readonly ownerId: string;
  readonly vaultId: string;
  readonly origin?: string;
  readonly purpose?: string;
}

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

export interface SubmitDomContext {
  target: DomTargetDescriptor;
  extractedAmount?: string;
  extractedRecipient?: string;
}

export interface CredentialFillRequest {
  botId: string;
  runId: string;
  sessionId: string;
  credentialId: string;
  useId: string;
  fieldHint: string;
  allowedOrigins: readonly string[];
  hostId: string;
  ownerId: string;
  purpose?: string;
  approvalId?: string;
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
  getPolicyEpoch(botId: string): Promise<number>;
  decideCredentialFill(params: {
    botId: string;
    credentialId: string;
    origin: string;
  }): Promise<{ decision: "allow" | "ask" | "deny"; reason?: string }>;
}

export interface BrowserMainPort {
  getCommittedState(): Promise<BrowserCommittedState>;
  resolveTarget(fieldHint: string): Promise<DomTargetDescriptor | null>;
  readSubmitContext(fieldHint: string): Promise<SubmitDomContext | null>;
  setScriptExecutionDisabled(disabled: boolean): Promise<void>;
  dispatchInputAndChange(backendNodeId: number): Promise<void>;
  clickSubmit(backendNodeId: number): Promise<void>;
  waitForPostSubmitSettle(): Promise<BrowserCommittedState>;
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

export interface ApprovalConsumePort {
  consumeFillApproval(params: {
    approvalId?: string;
    botId: string;
    runId: string;
    origin: string;
    urlSha256: string;
    elementSha256: string;
    credentialId: string;
    policyEpoch: number;
    useId: string;
  }): Promise<boolean>;
}

export interface VaultUseClaimContext {
  readonly vaultId: string;
  readonly botId: string;
  readonly runId: string;
  readonly sessionId: string;
  readonly origin: string;
  readonly actionHash: string;
  readonly urlSha256: string;
  readonly elementSha256: string;
  readonly policyEpoch: number;
}

export interface VaultUsesPort {
  claim(useId: string, ctx: VaultUseClaimContext): Promise<boolean>;
  markFilled(useId: string): Promise<void>;
  markUncertain(useId: string, reason: string): Promise<void>;
}

export interface VaultPort {
  decrypt(credentialId: string, aad: Buffer, binding: VaultAadBinding): Promise<Buffer>;
}

export interface OpaqueFillExecutorPort {
  decryptAndInsert(params: {
    credentialId: string;
    aadBinding: VaultAadBinding;
    aad: Buffer;
    backendNodeId: number;
    onPlaintextForRedaction: (plaintext: Buffer) => void;
    assertNotEstopped: () => void;
  }): Promise<void>;
}

export interface RedactedScreenshotFrame {
  width: number;
  height: number;
  rgba: Uint8Array;
  metadata?: string;
}

export interface LiveBoundingBox extends BoundingBox {
  backendNodeId: number;
}

export interface ScreenshotRedactionOptions {
  liveBoxes: readonly LiveBoundingBox[];
  dpr: number;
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
        normalizeHttpsOrigin(target.formActionOrigin) ?? target.formActionOrigin.toLowerCase(),
      frameOrigin: normalizeHttpsOrigin(target.frameOrigin) ?? target.frameOrigin.toLowerCase(),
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
      origin: normalizeHttpsOrigin(params.origin) ?? params.origin.toLowerCase(),
      recipient: params.recipient,
      urlSha256: params.urlSha256,
    }),
  );
}

function assertVaultBindingField(value: string, field: string): string {
  if (value.length === 0 || value !== value.trim() || value.includes("\0")) {
    throw new OpaqueFillError(
      "E_VAULT_BINDING_INVALID",
      `Invalid at-rest vault binding field: ${field}`,
    );
  }
  return value;
}

function normalizeVaultBindingOrigin(origin: string | undefined): string {
  if (origin === undefined) {
    return "";
  }
  const trimmed = origin.trim();
  if (trimmed.length === 0) {
    return "";
  }
  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
      throw new OpaqueFillError("E_VAULT_BINDING_INVALID", "Vault origin must use http or https");
    }
    return parsed.origin.toLowerCase();
  } catch (err) {
    if (err instanceof OpaqueFillError) {
      throw err;
    }
    throw new OpaqueFillError("E_VAULT_BINDING_INVALID", "Vault origin is not a valid URL");
  }
}

export function buildAtRestVaultAad(binding: VaultAadBinding): Buffer {
  const hostId = assertVaultBindingField(binding.hostId, "hostId");
  const ownerId = assertVaultBindingField(binding.ownerId, "ownerId");
  const vaultId = assertVaultBindingField(binding.vaultId, "vaultId");
  const origin = normalizeVaultBindingOrigin(binding.origin);
  const purpose = binding.purpose ? assertVaultBindingField(binding.purpose, "purpose") : "";
  return Buffer.from(
    JSON.stringify([VAULT_MAGIC, hostId, ownerId, vaultId, origin, purpose]),
    "utf8",
  );
}

export function computeFillActionHash(params: {
  botId: string;
  runId: string;
  origin: string;
  urlSha256: string;
  elementSha256: string;
  credentialId: string;
  policyEpoch: number;
  useId: string;
}): string {
  return sha256Hex(
    JSON.stringify([
      "afdesk.opaque_fill.v1",
      params.botId,
      params.runId,
      params.origin,
      params.urlSha256,
      params.elementSha256,
      params.credentialId,
      params.policyEpoch,
      params.useId,
    ]),
  );
}

function encodeAllPercentHex(raw: string): string {
  let out = "";
  for (const byte of Buffer.from(raw, "utf8")) {
    out += `%${byte.toString(16).padStart(2, "0").toUpperCase()}`;
  }
  return out;
}

function encodeFormUrlEncoded(raw: string): string {
  return new URLSearchParams([["v", raw]]).toString().slice(2);
}

function encodeRfc3986(raw: string): string {
  return encodeURIComponent(raw).replace(
    /[!'()*]/g,
    (ch) => `%${ch.charCodeAt(0).toString(16).toUpperCase()}`,
  );
}

function encodeHtmlEntities(raw: string): string {
  return raw
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function collectShiftedBase64Slices(buf: Buffer, encoding: "base64" | "base64url"): string[] {
  const results: string[] = [];
  if (buf.length < 3) {
    const direct = buf.toString(encoding).replace(/=+$/, "");
    if (direct.length > 0) {
      results.push(direct);
    }
    return results;
  }
  for (let offset = 0; offset < 3; offset += 1) {
    const padded = Buffer.concat([Buffer.alloc(offset, 0x41), buf, Buffer.alloc(2, 0x41)]);
    const encoded = padded.toString(encoding);
    const startChars = offset === 0 ? 0 : Math.ceil((offset * 4) / 3);
    const endChars = Math.floor(((offset + buf.length) * 4) / 3);
    const inner = encoded.slice(startChars, endChars);
    padded.fill(0);
    if (inner.length >= 4) {
      results.push(inner);
    }
  }
  return results;
}

function lowercasePercentHex(encoded: string): string {
  return encoded.replace(/%[0-9A-F]{2}/g, (seq) => seq.toLowerCase());
}

const ROLLING_MOD = 2_147_483_647;

function fullWindowRollingHash(text: string, start: number, len: number, base: number): number {
  let h = 0;
  for (let idx = 0; idx < len; idx += 1) {
    h = (h * base + text.charCodeAt(start + idx)) % ROLLING_MOD;
  }
  return h;
}

function modPow(base: number, exp: number): number {
  const mod = BigInt(ROLLING_MOD);
  let result = 1n;
  let b = BigInt(base) % mod;
  let e = exp;
  while (e > 0) {
    if (e % 2 === 1) {
      result = (result * b) % mod;
    }
    b = (b * b) % mod;
    e = Math.floor(e / 2);
  }
  return Number(result);
}

interface HashedVariantBucket {
  rollingHashes: Set<number>;
  macs: Set<string>;
}

export class OpaqueLeakRedactor {
  private readonly hmacKey: Buffer;
  private readonly rollingBase: number;
  private readonly rollingSalt: number;
  private readonly pinnedOrigins = new Set<string>();
  private readonly maskedBoxes: BoundingBox[] = [];
  private readonly maskedNodeIds = new Set<number>();
  private readonly fingerprints = new Set<string>();
  private readonly hashedVariants = new Map<number, HashedVariantBucket>();

  constructor() {
    this.hmacKey = randomBytes(32);
    this.rollingBase = (this.hmacKey.readUInt32BE(0) % 65_521) + 257;
    this.rollingSalt = this.hmacKey.readUInt32BE(4);
  }

  private mac(value: string | Buffer): string {
    return createHmac("sha256", this.hmacKey).update(value).digest("hex");
  }

  private keyedRolling(rawHash: number): number {
    return (rawHash ^ this.rollingSalt) >>> 0;
  }

  registerSecretFingerprint(plaintext: Buffer): void {
    if (plaintext.length === 0) {
      return;
    }
    this.fingerprints.add(this.mac(plaintext));

    const raw = plaintext.toString("utf8");
    const jsonEscaped = JSON.stringify(raw).slice(1, -1);
    const jsonSlashEscaped = jsonEscaped.replace(/\//g, "\\/");
    const uriEnc = encodeURIComponent(raw);
    const formEnc = encodeFormUrlEncoded(raw);
    const rfc3986 = encodeRfc3986(raw);
    const allHex = encodeAllPercentHex(raw);
    const htmlEnc = encodeHtmlEntities(raw);
    const variants = new Set<string>([
      raw,
      plaintext.toString("base64"),
      plaintext.toString("base64").replace(/=+$/, ""),
      plaintext.toString("base64url"),
      uriEnc,
      lowercasePercentHex(uriEnc),
      rfc3986,
      lowercasePercentHex(rfc3986),
      formEnc,
      lowercasePercentHex(formEnc),
      allHex,
      lowercasePercentHex(allHex),
      jsonEscaped,
      jsonSlashEscaped,
      htmlEnc,
      htmlEnc.replace(/&#39;/g, "&#x27;"),
      ...collectShiftedBase64Slices(plaintext, "base64"),
      ...collectShiftedBase64Slices(plaintext, "base64url"),
    ]);

    for (const variant of variants) {
      if (variant.length < 1) {
        continue;
      }
      const len = variant.length;
      let bucket = this.hashedVariants.get(len);
      if (!bucket) {
        bucket = {
          rollingHashes: new Set<number>(),
          macs: new Set<string>(),
        };
        this.hashedVariants.set(len, bucket);
      }
      const fullHash = fullWindowRollingHash(variant, 0, len, this.rollingBase);
      bucket.rollingHashes.add(this.keyedRolling(fullHash));
      bucket.macs.add(this.mac(variant));
    }
  }

  dispose(): void {
    this.hmacKey.fill(0);
    this.hashedVariants.clear();
    this.fingerprints.clear();
  }

  registerPinnedOrigin(origin: string): void {
    const normalized = normalizeHttpsOrigin(origin);
    if (normalized) {
      this.pinnedOrigins.add(normalized);
    }
  }

  registerMaskedTarget(backendNodeId: number, boundingBox: BoundingBox): void {
    this.maskedNodeIds.add(backendNodeId);
    this.maskedBoxes.push({ ...boundingBox });
  }

  shouldRecordRequestBody(urlOrOrigin: string): boolean {
    const normalized = normalizeHttpsOrigin(urlOrOrigin);
    if (!normalized) {
      return false;
    }
    return !this.pinnedOrigins.has(normalized);
  }

  getFingerprints(): ReadonlySet<string> {
    return this.fingerprints;
  }

  redactText(input: string): string {
    if (this.hashedVariants.size === 0 || input.length === 0) {
      return input;
    }
    const entries = Array.from(this.hashedVariants.entries()).sort((a, b) => b[0] - a[0]);
    const matchLenAt = new Map<number, number>();
    for (const [len, bucket] of entries) {
      if (len > input.length) {
        continue;
      }
      const highPow = modPow(this.rollingBase, len - 1);
      let h = fullWindowRollingHash(input, 0, len, this.rollingBase);
      const lastStart = input.length - len;
      for (let i = 0; i <= lastStart; i += 1) {
        if (
          !matchLenAt.has(i) &&
          bucket.rollingHashes.has(this.keyedRolling(h)) &&
          bucket.macs.has(this.mac(input.slice(i, i + len)))
        ) {
          matchLenAt.set(i, len);
        }
        if (i < lastStart) {
          const remove = (input.charCodeAt(i) * highPow) % ROLLING_MOD;
          let next = h - remove;
          if (next < 0) {
            next += ROLLING_MOD;
          }
          h = (next * this.rollingBase + input.charCodeAt(i + len)) % ROLLING_MOD;
        }
      }
    }
    if (matchLenAt.size === 0) {
      return input;
    }
    let out = "";
    let i = 0;
    while (i < input.length) {
      const matchedLen = matchLenAt.get(i);
      if (matchedLen && matchedLen > 0) {
        out += "[REDACTED_SECRET]";
        i += matchedLen;
      } else {
        out += input[i] ?? "";
        i += 1;
      }
    }
    return out;
  }

  redactDomSnapshot<
    T extends {
      backendNodeId?: number;
      value?: string;
      textContent?: string;
      attributes?: Record<string, string>;
    },
  >(nodes: readonly T[]): T[] {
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

  hasSensitiveFieldsActive(): boolean {
    return this.maskedNodeIds.size > 0 || this.maskedBoxes.length > 0;
  }

  clearActivePageMasks(): void {
    this.maskedNodeIds.clear();
    this.maskedBoxes.length = 0;
  }

  redactScreenshot(
    frame: RedactedScreenshotFrame,
    options?: ScreenshotRedactionOptions,
  ): RedactedScreenshotFrame {
    const sensitiveActive = this.hasSensitiveFieldsActive();
    let scale = 1;
    let boxes: readonly BoundingBox[] = [];
    if (sensitiveActive) {
      if (
        !options ||
        !Array.isArray(options.liveBoxes) ||
        options.liveBoxes.length === 0 ||
        typeof options.dpr !== "number" ||
        !Number.isFinite(options.dpr) ||
        options.dpr <= 0
      ) {
        throw new OpaqueFillError(
          "E_STALE_REDACTION_COORDS",
          "Per-frame liveBoxes and positive finite dpr are required while sensitive fields are active",
        );
      }
      const coveredNodeIds = new Set<number>();
      for (const box of options.liveBoxes) {
        if (
          !Number.isInteger(box.backendNodeId) ||
          !Number.isFinite(box.x) ||
          !Number.isFinite(box.y) ||
          !Number.isFinite(box.width) ||
          !Number.isFinite(box.height) ||
          box.width <= 0 ||
          box.height <= 0
        ) {
          throw new OpaqueFillError(
            "E_STALE_REDACTION_COORDS",
            "Invalid per-frame liveBoxes coordinates while sensitive fields are active",
          );
        }
        coveredNodeIds.add(box.backendNodeId);
      }
      for (const nodeId of this.maskedNodeIds) {
        if (!coveredNodeIds.has(nodeId)) {
          throw new OpaqueFillError(
            "E_STALE_REDACTION_COORDS",
            `Missing per-frame live bounding box for active sensitive node ${nodeId}`,
          );
        }
      }
      scale = options.dpr;
      boxes = [...this.maskedBoxes, ...options.liveBoxes];
    } else if (options) {
      if (!Number.isFinite(options.dpr) || options.dpr <= 0) {
        throw new OpaqueFillError(
          "E_STALE_REDACTION_COORDS",
          "dpr must be a positive finite number",
        );
      }
      scale = options.dpr;
      boxes = options.liveBoxes;
    }
    const rgba = new Uint8Array(frame.rgba);
    for (const box of boxes) {
      const minX = Math.max(0, Math.floor(box.x * scale));
      const minY = Math.max(0, Math.floor(box.y * scale));
      const maxX = Math.min(frame.width, Math.ceil((box.x + box.width) * scale));
      const maxY = Math.min(frame.height, Math.ceil((box.y + box.height) * scale));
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
  const committedOrigin = normalizeHttpsOrigin(state.committedUrl);
  const frameOrigin = normalizeHttpsOrigin(state.frameOrigin);
  if (!committedOrigin || !allowedSet.has(committedOrigin)) {
    throw new OpaqueFillError(
      "E_ORIGIN_MISMATCH",
      `Committed origin "${committedOrigin ?? "invalid"}" is not an allowed HTTPS origin`,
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
  requireFillInputType: boolean,
): { target: DomTargetDescriptor; elementSha256: string } {
  if (!target) {
    throw new OpaqueFillError("E_TARGET_REJECTED", "Target element not found");
  }
  if (requireFillInputType) {
    if (target.tag.trim().toLowerCase() !== "input") {
      throw new OpaqueFillError("E_TARGET_REJECTED", `Target tag "${target.tag}" is not <input>`);
    }
    if (!ALLOWED_FILL_INPUT_TYPES.has(target.type.trim().toLowerCase())) {
      throw new OpaqueFillError(
        "E_TARGET_REJECTED",
        `Target input type "${target.type}" is not allowed for credential fill`,
      );
    }
  }
  if (!target.visible) {
    throw new OpaqueFillError("E_TARGET_REJECTED", "Target element is not visible");
  }
  const frameOrigin = normalizeHttpsOrigin(target.frameOrigin);
  if (frameOrigin !== expectedOrigin) {
    throw new OpaqueFillError("E_ORIGIN_MISMATCH", "Target frame origin mismatch");
  }
  const formActionOrigin = normalizeHttpsOrigin(target.formActionOrigin);
  if (!formActionOrigin || !allowedSet.has(formActionOrigin)) {
    throw new OpaqueFillError(
      "E_TARGET_REJECTED",
      `Form action origin "${formActionOrigin ?? "invalid"}" is outside allowed HTTPS origins`,
    );
  }
  return { target, elementSha256: computeElementSha256(target) };
}

export class TrustedMainOpaqueFillExecutor implements OpaqueFillExecutorPort {
  private readonly vault: VaultPort;
  private readonly focusAndInsertText: (backendNodeId: number, plaintext: Buffer) => Promise<void>;

  constructor(deps: {
    vault: VaultPort;
    focusAndInsertText: (backendNodeId: number, plaintext: Buffer) => Promise<void>;
  }) {
    this.vault = deps.vault;
    this.focusAndInsertText = deps.focusAndInsertText;
  }

  async decryptAndInsert(params: {
    credentialId: string;
    aadBinding: VaultAadBinding;
    aad: Buffer;
    backendNodeId: number;
    onPlaintextForRedaction: (plaintext: Buffer) => void;
    assertNotEstopped: () => void;
  }): Promise<void> {
    if (params.aadBinding.vaultId !== params.credentialId) {
      throw new OpaqueFillError(
        "E_VAULT_BINDING_INVALID",
        "Vault AAD binding vaultId must match credentialId",
      );
    }
    const expectedAad = buildAtRestVaultAad(params.aadBinding);
    if (!params.aad.equals(expectedAad)) {
      throw new OpaqueFillError(
        "E_VAULT_BINDING_INVALID",
        "Supplied AAD does not match static at-rest VaultAadBinding",
      );
    }
    params.assertNotEstopped();
    const plaintext = await this.vault.decrypt(params.credentialId, expectedAad, params.aadBinding);
    try {
      params.onPlaintextForRedaction(plaintext);
      params.assertNotEstopped();
      await this.focusAndInsertText(params.backendNodeId, plaintext);
    } finally {
      plaintext.fill(0);
    }
  }
}

export interface OpaqueFillDependencies {
  arbiter: InputArbiter;
  takeover: TakeoverController;
  policy: PolicyPort;
  browser: BrowserMainPort;
  commitGate: CommitGatePort;
  approvalConsume: ApprovalConsumePort;
  vaultUses: VaultUsesPort;
  fillExecutor: OpaqueFillExecutorPort;
  redactor: OpaqueLeakRedactor;
}

const MAX_CONSUMED_SUBMIT_TICKETS = 10_000;

export class OpaqueCredentialFillCoordinator {
  private readonly deps: OpaqueFillDependencies;
  private readonly consumedSubmitActionIds = new Set<string>();

  constructor(deps: OpaqueFillDependencies) {
    this.deps = deps;
  }

  private recordConsumedSubmitAction(actionId: string): void {
    if (this.consumedSubmitActionIds.size >= MAX_CONSUMED_SUBMIT_TICKETS) {
      const oldest = this.consumedSubmitActionIds.values().next().value;
      if (oldest !== undefined) {
        this.consumedSubmitActionIds.delete(oldest);
      }
    }
    this.consumedSubmitActionIds.add(actionId);
  }

  private assertNotEstopped(): void {
    if (this.deps.takeover.getState() === "ESTOPPED") {
      throw new OpaqueFillError("E_ESTOPPED", "Session is estopped");
    }
  }

  async fill(req: CredentialFillRequest): Promise<OpaqueFillResult> {
    this.assertNotEstopped();
    this.deps.arbiter.assertBotControl("input");

    const allowedSet = new Set(
      req.allowedOrigins.map((o) => normalizeHttpsOrigin(o)).filter((o): o is string => o !== null),
    );
    if (allowedSet.size === 0) {
      throw new OpaqueFillError(
        "E_ORIGIN_MISMATCH",
        "allowed_origins must contain valid HTTPS origins",
      );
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

    const policyEpoch = await this.deps.policy.getPolicyEpoch(req.botId);
    const resolvedBefore = await this.deps.browser.resolveTarget(req.fieldHint);
    const { target: targetBefore, elementSha256: elementHashBefore } = validateDomTarget(
      resolvedBefore,
      origin,
      allowedSet,
      true,
    );

    const gateRes = await this.deps.commitGate.issueOrVerifyFillTicket({
      botId: req.botId,
      runId: req.runId,
      origin,
      urlSha256,
      elementSha256: elementHashBefore,
      credentialId: req.credentialId,
      policyEpoch,
    });
    if (!gateRes.ok) {
      throw new OpaqueFillError(
        gateRes.reason === "approval_required"
          ? "E_COMMIT_GATE_APPROVAL_REQUIRED"
          : "E_COMMIT_GATE_REJECTED",
        `ComputerCommitGate ${gateRes.reason}`,
      );
    }

    this.assertNotEstopped();
    this.deps.takeover.acquireSystemLock();

    let scriptPaused = false;
    let keepLocked = false;
    let fieldLabel = targetBefore.fieldLabel;

    try {
      await this.deps.browser.setScriptExecutionDisabled(true);
      scriptPaused = true;

      this.assertNotEstopped();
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
        const validated = validateDomTarget(resolvedLocked, recheckedOrigin, allowedSet, true);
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
      const lockedEpoch = await this.deps.policy.getPolicyEpoch(req.botId);
      if (lockedEpoch !== policyEpoch) {
        throw new OpaqueFillError(
          "E_TOCTOU",
          "Policy epoch changed between verification and claim",
        );
      }

      const aadBinding: VaultAadBinding = {
        hostId: req.hostId,
        ownerId: req.ownerId,
        vaultId: req.credentialId,
        origin,
        purpose: req.purpose ?? "credential_fill",
      };
      const aad = buildAtRestVaultAad(aadBinding);

      this.assertNotEstopped();
      const approvalConsumed = await this.deps.approvalConsume.consumeFillApproval({
        approvalId: req.approvalId,
        botId: req.botId,
        runId: req.runId,
        origin,
        urlSha256,
        elementSha256: recheckedHash,
        credentialId: req.credentialId,
        policyEpoch,
        useId: req.useId,
      });
      if (!approvalConsumed) {
        throw new OpaqueFillError(
          "E_COMMIT_GATE_REJECTED",
          `Single-use fill approval CAS failed for ${req.useId}`,
          req.useId,
        );
      }

      const actionHash = computeFillActionHash({
        botId: req.botId,
        runId: req.runId,
        origin,
        urlSha256,
        elementSha256: recheckedHash,
        credentialId: req.credentialId,
        policyEpoch,
        useId: req.useId,
      });

      this.assertNotEstopped();
      const claimed = await this.deps.vaultUses.claim(req.useId, {
        vaultId: req.credentialId,
        botId: req.botId,
        runId: req.runId,
        sessionId: req.sessionId,
        origin,
        actionHash,
        urlSha256,
        elementSha256: recheckedHash,
        policyEpoch,
      });
      if (!claimed) {
        throw new OpaqueFillError(
          "E_USE_ALREADY_CLAIMED",
          `Vault use ${req.useId} already claimed`,
          req.useId,
        );
      }

      this.deps.redactor.registerPinnedOrigin(origin);
      this.deps.redactor.registerMaskedTarget(targetLocked.backendNodeId, targetLocked.boundingBox);
      this.deps.arbiter.registerMaskedField({
        fieldId: targetLocked.id || undefined,
        name: targetLocked.name || undefined,
        selector: req.fieldHint || undefined,
        boundingBox: targetLocked.boundingBox,
      });

      try {
        await this.deps.fillExecutor.decryptAndInsert({
          credentialId: req.credentialId,
          aadBinding,
          aad,
          backendNodeId: targetLocked.backendNodeId,
          onPlaintextForRedaction: (pt) => {
            this.deps.redactor.registerSecretFingerprint(pt);
          },
          assertNotEstopped: () => {
            this.assertNotEstopped();
          },
        });
        await this.deps.vaultUses.markFilled(req.useId);
      } catch (err) {
        keepLocked = true;
        this.deps.takeover.markNeedsYou("fill_uncertain");
        let uncertainPersistError = "";
        try {
          await this.deps.vaultUses.markUncertain(
            req.useId,
            err instanceof Error ? err.message : String(err),
          );
        } catch (markErr) {
          keepLocked = true;
          uncertainPersistError = `; markUncertain failed: ${markErr instanceof Error ? markErr.message : String(markErr)}`;
        }
        throw new OpaqueFillError(
          "E_FILL_UNCERTAIN",
          `Credential fill interrupted after claim for ${req.useId}; manual resolution required${uncertainPersistError}`,
          req.useId,
        );
      }

      fieldLabel = targetLocked.fieldLabel;
      try {
        await this.deps.browser.setScriptExecutionDisabled(false);
        scriptPaused = false;
        await this.deps.browser.dispatchInputAndChange(targetLocked.backendNodeId);
      } catch (err) {
        keepLocked = true;
        this.deps.takeover.markNeedsYou("fill_uncertain");
        throw new OpaqueFillError(
          "E_FILL_UNCERTAIN",
          `Post-fill resume or input/change dispatch failed: ${err instanceof Error ? err.message : String(err)}`,
          req.useId,
        );
      }

      return {
        status: "filled",
        fieldLabel,
      };
    } finally {
      if (scriptPaused) {
        try {
          await this.deps.browser.setScriptExecutionDisabled(false);
        } catch {
          keepLocked = true;
          this.deps.takeover.markNeedsYou("fill_uncertain");
        }
      }
      if (
        keepLocked ||
        this.deps.takeover.getState() !== "AUTONOMOUS" ||
        this.deps.takeover.getRunAttention() !== "active"
      ) {
        this.deps.arbiter.setOwner("none");
      } else {
        this.deps.arbiter.setOwner("bot");
      }
    }
  }

  async submit(req: PinnedSubmitRequest): Promise<PinnedSubmitResult> {
    this.assertNotEstopped();
    const allowedSet = new Set(
      req.allowedOrigins.map((o) => normalizeHttpsOrigin(o)).filter((o): o is string => o !== null),
    );
    if (allowedSet.size === 0) {
      throw new OpaqueFillError(
        "E_ORIGIN_MISMATCH",
        "allowed_origins must contain valid HTTPS origins",
      );
    }

    this.deps.takeover.acquireSystemLock();
    let scriptPaused = false;
    let keepLocked = false;

    try {
      await this.deps.browser.setScriptExecutionDisabled(true);
      scriptPaused = true;

      this.assertNotEstopped();
      const stateLocked = await this.deps.browser.getCommittedState();
      const { origin, urlSha256 } = validateOriginPinning(stateLocked, allowedSet);

      const submitCtx = await this.deps.browser.readSubmitContext(req.fieldHint);
      if (!submitCtx) {
        throw new OpaqueFillError("E_COMMIT_GATE_REJECTED", "Submit DOM context unavailable");
      }
      const { target, elementSha256 } = validateDomTarget(
        submitCtx.target,
        origin,
        allowedSet,
        false,
      );
      if (target.backendNodeId !== req.backendNodeId) {
        throw new OpaqueFillError("E_COMMIT_GATE_REJECTED", "Submit target backendNodeId mutated");
      }

      const policyEpoch = await this.deps.policy.getPolicyEpoch(req.ticket.botId);
      const payloadSha256 = computeSubmitPayloadSha256({
        action: req.action,
        origin,
        urlSha256,
        elementSha256,
        amount: submitCtx.extractedAmount,
        recipient: submitCtx.extractedRecipient,
      });

      if (this.consumedSubmitActionIds.has(req.ticket.actionId)) {
        throw new OpaqueFillError(
          "E_COMMIT_GATE_REJECTED",
          `Submit ticket "${req.ticket.actionId}" has already been consumed`,
        );
      }
      const verified = await this.deps.commitGate.verifySubmitTicket({
        ticket: req.ticket,
        action: req.action,
        origin,
        urlSha256,
        elementSha256,
        payloadSha256,
        policyEpoch,
      });
      if (!verified) {
        throw new OpaqueFillError(
          "E_COMMIT_GATE_REJECTED",
          "Submit ticket hash, origin, policy epoch, amount, or element binding mismatch",
        );
      }

      this.assertNotEstopped();
      this.recordConsumedSubmitAction(req.ticket.actionId);
      try {
        await this.deps.browser.clickSubmit(req.backendNodeId);
      } catch (err) {
        keepLocked = true;
        this.deps.takeover.markNeedsYou("submit_uncertain");
        throw new OpaqueFillError(
          "E_SUBMIT_UNCERTAIN",
          `Submit click interrupted: ${err instanceof Error ? err.message : String(err)}`,
        );
      }

      try {
        await this.deps.browser.setScriptExecutionDisabled(false);
        scriptPaused = false;
      } catch (err) {
        keepLocked = true;
        this.deps.takeover.markNeedsYou("submit_uncertain");
        throw new OpaqueFillError(
          "E_SUBMIT_UNCERTAIN",
          `Post-submit script resume failed: ${err instanceof Error ? err.message : String(err)}`,
        );
      }

      let stateAfter: BrowserCommittedState;
      try {
        stateAfter = await this.deps.browser.waitForPostSubmitSettle();
      } catch (err) {
        keepLocked = true;
        this.deps.takeover.markNeedsYou("submit_uncertain");
        throw new OpaqueFillError(
          "E_SUBMIT_UNCERTAIN",
          `Post-submit settle failed: ${err instanceof Error ? err.message : String(err)}`,
        );
      }
      const afterOrigin = normalizeHttpsOrigin(stateAfter.committedUrl);
      if (
        stateAfter.navigationInProgress ||
        !stateAfter.tlsValid ||
        !afterOrigin ||
        !allowedSet.has(afterOrigin)
      ) {
        this.deps.takeover.freezeOnOriginEscape();
        keepLocked = true;
        return {
          status: "origin_escaped",
          committedOrigin: afterOrigin ?? stateAfter.committedUrl,
          runAttention: this.deps.takeover.getRunAttention(),
        };
      }

      return {
        status: "submitted",
        committedOrigin: afterOrigin,
      };
    } finally {
      if (scriptPaused) {
        try {
          await this.deps.browser.setScriptExecutionDisabled(false);
        } catch {
          keepLocked = true;
          this.deps.takeover.markNeedsYou("submit_uncertain");
        }
      }
      if (
        keepLocked ||
        this.deps.takeover.getState() !== "AUTONOMOUS" ||
        this.deps.takeover.getRunAttention() !== "active"
      ) {
        this.deps.arbiter.setOwner("none");
      } else {
        this.deps.arbiter.setOwner("bot");
      }
    }
  }
}
