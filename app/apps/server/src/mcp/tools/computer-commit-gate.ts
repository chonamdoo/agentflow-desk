import { createHash, randomBytes, randomUUID, timingSafeEqual } from "node:crypto";
import { z } from "zod";
import {
  assertDestinationAllowed,
  createSafeEgressGuard,
  resolveDestinationCandidate,
  type SafeEgressGuard,
  SsrfBlockedError,
  type SsrfPolicyOptions,
  type ValidatedDestination,
} from "../../security/ssrf-policy";
import { redactVaultSecrets } from "../../security/vault-crypto";
import { badRequest, conflict, errorMessage, forbidden, ServiceError } from "../../services/errors";
import { defineTool, type ServerTool, ToolError } from "../define";

const APPROVAL_TOKEN_PREFIX = "cba_";
const DEFAULT_APPROVAL_TTL_MS = 5 * 60_000;
const MAX_APPROVAL_TTL_MS = 30 * 60_000;
const DEFAULT_MAX_APPROVALS = 1_024;
const MAX_APPROVALS_CAP = 10_000;
const SAFE_NON_COMMITTING_KEYS: ReadonlySet<string> = new Set(["Tab", "Escape"]);

export const ComputerBrowserStepAction = z.enum([
  "navigate",
  "snapshot",
  "screenshot",
  "scroll",
  "click",
  "type",
  "press",
  "drag",
  "select",
  "check",
  "uncheck",
  "accept_dialog",
  "form_post",
  "upload",
  "sign_in",
  "pay",
  "evaluate",
]);
export type ComputerBrowserStepAction = z.infer<typeof ComputerBrowserStepAction>;

export const ComputerBrowserStepSchema = z.object({
  action: ComputerBrowserStepAction,
  url: z.string().min(1).max(8_000),
  method: z.enum(["GET", "POST", "PUT", "PATCH", "DELETE"]).optional(),
  selector: z.string().max(1_000).optional(),
  ref: z.string().max(128).optional(),
  formAction: z.string().max(8_000).optional(),
  controlLabel: z.string().max(500).optional(),
  dialogMessage: z.string().max(2_000).optional(),
  text: z.string().max(16_000).optional(),
  key: z.string().max(64).optional(),
  readOnly: z.boolean().optional(),
  scriptWrites: z.boolean().optional(),
  submitsForm: z.boolean().optional(),
  fileNames: z.array(z.string().min(1).max(255)).max(32).optional(),
  vaultId: z.string().min(1).max(128).optional(),
  args: z.record(z.string(), z.unknown()).optional(),
});
export type ComputerBrowserStep = z.infer<typeof ComputerBrowserStepSchema>;

export interface BrowserTargetBinding {
  readonly origin: string;
  readonly url: string;
  readonly targetHash: string;
  readonly tabId?: string;
}

export type ApprovalStatus = "pending" | "approved" | "denied" | "consumed" | "invalidated";

export interface BrowserCommitApprovalRecord {
  readonly approvalId: string;
  readonly sessionId: string;
  readonly runId: string | null;
  readonly action: ComputerBrowserStepAction;
  readonly origin: string;
  readonly url: string;
  readonly targetHash: string;
  readonly createdAt: number;
  readonly expiresAt: number;
  readonly status: ApprovalStatus;
}

interface StoredApproval extends BrowserCommitApprovalRecord {
  status: ApprovalStatus;
  tokenHash: Buffer | null;
}

export interface ComputerCommitGateOptions {
  readonly ttlMs?: number;
  readonly maxEntries?: number;
  readonly now?: () => number;
}

function sha256Hex(value: string): string {
  return createHash("sha256").update(value).digest("hex");
}

function sha256Buf(value: string): Buffer {
  return createHash("sha256").update(value).digest();
}

function hashesEqual(a: Buffer, b: Buffer): boolean {
  return a.length === b.length && timingSafeEqual(a, b);
}

function canonicalJson(value: unknown): string {
  if (value === null || typeof value !== "object") {
    return JSON.stringify(value);
  }
  if (Array.isArray(value)) {
    return `[${value.map((item) => canonicalJson(item)).join(",")}]`;
  }
  const entries = Object.entries(value as Record<string, unknown>)
    .filter(([, v]) => v !== undefined)
    .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
  return `{${entries.map(([k, v]) => `${JSON.stringify(k)}:${canonicalJson(v)}`).join(",")}}`;
}

export function commits(step: ComputerBrowserStep): boolean {
  if (
    step.vaultId !== undefined ||
    (step.method !== undefined && step.method !== "GET") ||
    (Array.isArray(step.fileNames) && step.fileNames.length > 0) ||
    (typeof step.formAction === "string" && step.formAction.trim().length > 0)
  ) {
    return true;
  }
  switch (step.action) {
    case "form_post":
    case "upload":
    case "sign_in":
    case "pay":
    case "accept_dialog":
    case "drag":
    case "select":
    case "check":
    case "uncheck":
    case "click":
    case "evaluate":
      return true;
    case "type":
      return (
        step.submitsForm === true || (typeof step.text === "string" && /[\r\n]/.test(step.text))
      );
    case "press":
      return (
        step.submitsForm === true ||
        typeof step.key !== "string" ||
        !SAFE_NON_COMMITTING_KEYS.has(step.key)
      );
    case "navigate":
      return step.method !== undefined && step.method !== "GET";
    case "snapshot":
    case "screenshot":
    case "scroll":
      return false;
  }
}

export function computeBrowserTargetBinding(step: ComputerBrowserStep): BrowserTargetBinding {
  let parsed: URL;
  try {
    parsed = new URL(step.url);
  } catch {
    throw badRequest("Invalid browser step URL", "invalid_step_url");
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    throw badRequest("Browser step URL must use http or https", "invalid_step_url");
  }
  let normalizedFormAction: string | null = null;
  if (typeof step.formAction === "string" && step.formAction.trim().length > 0) {
    let parsedAction: URL;
    try {
      parsedAction = new URL(step.formAction.trim(), parsed);
    } catch {
      throw badRequest("Invalid browser formAction URL", "invalid_step_url");
    }
    if (parsedAction.protocol !== "http:" && parsedAction.protocol !== "https:") {
      throw badRequest("Browser formAction URL must use http or https", "invalid_step_url");
    }
    normalizedFormAction = parsedAction.toString();
  }
  const origin = parsed.origin.toLowerCase();
  const normalizedUrl = parsed.toString();
  const payload = canonicalJson({
    action: step.action,
    origin,
    url: normalizedUrl,
    method: step.method ?? "GET",
    selector: step.selector ?? null,
    ref: step.ref ?? null,
    formAction: normalizedFormAction,
    controlLabel: step.controlLabel ?? null,
    dialogMessage: step.dialogMessage ?? null,
    text: step.text ?? null,
    key: step.key ?? null,
    readOnly: step.readOnly ?? false,
    scriptWrites: step.scriptWrites ?? false,
    submitsForm: step.submitsForm ?? false,
    fileNames: step.fileNames ?? null,
    vaultId: step.vaultId ?? null,
    args: step.args ?? null,
  });
  return {
    origin,
    url: normalizedUrl,
    targetHash: sha256Hex(payload),
  };
}

function clampApprovalTtlMs(value: number | undefined): number {
  if (value === undefined || !Number.isFinite(value) || value <= 0) {
    return DEFAULT_APPROVAL_TTL_MS;
  }
  return Math.min(Math.max(1, Math.floor(value)), MAX_APPROVAL_TTL_MS);
}

function clampMaxApprovals(value: number | undefined): number {
  if (value === undefined || !Number.isFinite(value) || value < 1) {
    return DEFAULT_MAX_APPROVALS;
  }
  return Math.min(Math.floor(value), MAX_APPROVALS_CAP);
}

function isExpiredTimestamp(expiresAt: number, nowMs: number): boolean {
  return !Number.isFinite(expiresAt) || !Number.isFinite(nowMs) || expiresAt <= nowMs;
}

export class ComputerCommitGate {
  private readonly ttlMs: number;
  private readonly maxEntries: number;
  private readonly now: () => number;
  private readonly byId = new Map<string, StoredApproval>();
  private readonly idByTokenHash = new Map<string, string>();

  constructor(opts: ComputerCommitGateOptions = {}) {
    this.ttlMs = clampApprovalTtlMs(opts.ttlMs);
    this.maxEntries = clampMaxApprovals(opts.maxEntries);
    this.now = opts.now ?? Date.now;
  }

  requestApproval(
    step: ComputerBrowserStep,
    ctx: { sessionId: string; runId?: string | null },
  ): BrowserCommitApprovalRecord {
    this.pruneAndEnforceCapacity();
    const binding = computeBrowserTargetBinding(step);
    const createdAt = this.now();
    const expiresAt = createdAt + this.ttlMs;
    if (!Number.isFinite(createdAt) || !Number.isFinite(expiresAt)) {
      throw conflict("Approval clock returned a non-finite timestamp", "invalid_clock");
    }
    const record: StoredApproval = {
      approvalId: randomUUID(),
      sessionId: ctx.sessionId,
      runId: ctx.runId ?? null,
      action: step.action,
      origin: binding.origin,
      url: binding.url,
      targetHash: binding.targetHash,
      createdAt,
      expiresAt,
      status: "pending",
      tokenHash: null,
    };
    this.byId.set(record.approvalId, record);
    return this.toPublic(record);
  }

  approve(approvalId: string): { record: BrowserCommitApprovalRecord; approvalToken: string } {
    const stored = this.byId.get(approvalId);
    if (!stored) {
      throw forbidden("Unknown browser commit approval", "invalid_approval_token");
    }
    if (stored.status !== "pending") {
      throw conflict(
        `Approval ${approvalId} is not pending (${stored.status})`,
        "approval_not_pending",
      );
    }
    if (isExpiredTimestamp(stored.expiresAt, this.now())) {
      stored.status = "invalidated";
      throw forbidden("Browser commit approval expired", "approval_expired");
    }
    const approvalToken = `${APPROVAL_TOKEN_PREFIX}${randomBytes(32).toString("base64url")}`;
    const tokenHash = sha256Buf(approvalToken);
    stored.status = "approved";
    stored.tokenHash = tokenHash;
    this.idByTokenHash.set(tokenHash.toString("hex"), approvalId);
    return { record: this.toPublic(stored), approvalToken };
  }

  deny(approvalId: string): BrowserCommitApprovalRecord {
    const stored = this.byId.get(approvalId);
    if (!stored) {
      throw forbidden("Unknown browser commit approval", "invalid_approval_token");
    }
    if (stored.status === "pending" || stored.status === "approved") {
      stored.status = "denied";
      if (stored.tokenHash) {
        this.idByTokenHash.delete(stored.tokenHash.toString("hex"));
        stored.tokenHash = null;
      }
    }
    return this.toPublic(stored);
  }

  get(approvalId: string): BrowserCommitApprovalRecord | undefined {
    const stored = this.byId.get(approvalId);
    return stored ? this.toPublic(stored) : undefined;
  }

  assertAndConsumeApproval(
    step: ComputerBrowserStep,
    opts: {
      sessionId: string;
      approvalToken?: string;
      liveTarget?: Partial<BrowserTargetBinding>;
      requireLiveTarget?: boolean;
    },
  ): { requiresApproval: boolean; binding: BrowserTargetBinding; approvalId?: string } {
    const binding = computeBrowserTargetBinding(step);
    if (!commits(step)) {
      return { requiresApproval: false, binding };
    }
    const token = opts.approvalToken?.trim();
    if (!token?.startsWith(APPROVAL_TOKEN_PREFIX)) {
      throw forbidden(
        `Browser commit step (${step.action}) requires an explicit INBOX approval token`,
        "approval_required",
      );
    }
    const tokenHash = sha256Buf(token);
    const approvalId = this.idByTokenHash.get(tokenHash.toString("hex"));
    if (!approvalId) {
      throw forbidden(
        "Invalid or already-consumed browser approval token",
        "invalid_approval_token",
      );
    }
    const stored = this.byId.get(approvalId);
    if (
      stored?.status !== "approved" ||
      !stored.tokenHash ||
      !hashesEqual(stored.tokenHash, tokenHash)
    ) {
      throw forbidden(
        "Invalid or already-consumed browser approval token",
        "invalid_approval_token",
      );
    }
    if (stored.sessionId !== opts.sessionId) {
      throw forbidden(
        "Invalid or already-consumed browser approval token",
        "invalid_approval_token",
      );
    }
    if (isExpiredTimestamp(stored.expiresAt, this.now())) {
      this.burn(stored);
      throw forbidden("Browser approval token expired", "approval_expired");
    }

    const stepMatches =
      stored.origin === binding.origin &&
      stored.url === binding.url &&
      stored.targetHash === binding.targetHash;

    const liveTargetComplete =
      typeof opts.liveTarget?.origin === "string" &&
      opts.liveTarget.origin.length > 0 &&
      typeof opts.liveTarget?.url === "string" &&
      opts.liveTarget.url.length > 0 &&
      typeof opts.liveTarget?.targetHash === "string" &&
      opts.liveTarget.targetHash.length > 0;

    if (opts.requireLiveTarget && !liveTargetComplete) {
      this.burn(stored);
      throw conflict(
        "Approved browser target (origin, url, or target_hash) changed before dispatch",
        "browser_target_changed",
      );
    }

    const liveOriginMatches =
      opts.liveTarget?.origin === undefined ||
      opts.liveTarget.origin.toLowerCase() === stored.origin;
    const liveUrlMatches = opts.liveTarget?.url === undefined || opts.liveTarget.url === stored.url;
    const liveHashMatches =
      opts.liveTarget?.targetHash === undefined || opts.liveTarget.targetHash === stored.targetHash;

    if (!stepMatches || !liveOriginMatches || !liveUrlMatches || !liveHashMatches) {
      this.burn(stored);
      throw conflict(
        "Approved browser target (origin, url, or target_hash) changed before dispatch",
        "browser_target_changed",
      );
    }

    stored.status = "consumed";
    this.idByTokenHash.delete(tokenHash.toString("hex"));
    stored.tokenHash = null;
    return { requiresApproval: true, binding, approvalId: stored.approvalId };
  }

  private pruneAndEnforceCapacity(): void {
    const now = this.now();
    for (const [id, stored] of this.byId.entries()) {
      if (isExpiredTimestamp(stored.expiresAt, now)) {
        if (stored.tokenHash) {
          this.idByTokenHash.delete(stored.tokenHash.toString("hex"));
          stored.tokenHash = null;
        }
        this.byId.delete(id);
      }
    }
    if (this.byId.size < this.maxEntries) return;
    for (const [id, stored] of this.byId.entries()) {
      if (stored.status !== "pending" && stored.status !== "approved") {
        this.byId.delete(id);
        if (this.byId.size < this.maxEntries) return;
      }
    }
    if (this.byId.size >= this.maxEntries) {
      throw conflict("Too many pending browser commit approvals", "approval_capacity_exceeded");
    }
  }

  private burn(stored: StoredApproval): void {
    stored.status = "invalidated";
    if (stored.tokenHash) {
      this.idByTokenHash.delete(stored.tokenHash.toString("hex"));
      stored.tokenHash = null;
    }
  }

  private toPublic(stored: StoredApproval): BrowserCommitApprovalRecord {
    return {
      approvalId: stored.approvalId,
      sessionId: stored.sessionId,
      runId: stored.runId,
      action: stored.action,
      origin: stored.origin,
      url: stored.url,
      targetHash: stored.targetHash,
      createdAt: stored.createdAt,
      expiresAt: stored.expiresAt,
      status: stored.status,
    };
  }
}

export const ComputerBrowserToolInput = z
  .object({
    step: ComputerBrowserStepSchema,
    approvalToken: z.string().min(1).max(256).optional(),
  })
  .strict();

export interface ComputerCommitToolDeps {
  readonly gate: ComputerCommitGate;
  readonly ssrf?: SsrfPolicyOptions;
  readonly getKnownSecrets?: () => readonly string[];
  readonly readLiveTarget: (ctx: {
    sessionId: string;
    step: ComputerBrowserStep;
  }) => Promise<Partial<BrowserTargetBinding> | undefined>;
  readonly dispatchStep: (req: {
    sessionId: string;
    step: ComputerBrowserStep;
    destination: ValidatedDestination;
    formActionDestination?: ValidatedDestination;
    egress: SafeEgressGuard;
    binding: BrowserTargetBinding;
    approvalId?: string;
    liveTabId?: string;
  }) => Promise<string>;
}

export function createComputerCommitTool(
  deps: ComputerCommitToolDeps,
): ServerTool<typeof ComputerBrowserToolInput, "session"> {
  return defineTool({
    name: "computer_browser_step",
    description:
      "Execute a sandboxed browser step guarded by SSRF destination policy and deterministic INBOX commit approval.",
    roles: ["agent"],
    scope: "session",
    input: ComputerBrowserToolInput,
    handler: async (input, ctx) => {
      const secrets = deps.getKnownSecrets?.() ?? [];
      try {
        const destination = await assertDestinationAllowed(input.step.url, deps.ssrf);
        let formActionDestination: ValidatedDestination | undefined;
        if (input.step.formAction !== undefined && input.step.formAction.trim().length > 0) {
          const candidateAction = resolveDestinationCandidate(
            input.step.formAction,
            destination.url,
          );
          formActionDestination = await assertDestinationAllowed(candidateAction, deps.ssrf);
        }
        const requiresCommitApproval = commits(input.step);
        const liveTarget =
          requiresCommitApproval && input.approvalToken && typeof deps.readLiveTarget === "function"
            ? await deps.readLiveTarget({ sessionId: ctx.sessionId, step: input.step })
            : undefined;
        const check = deps.gate.assertAndConsumeApproval(input.step, {
          sessionId: ctx.sessionId,
          approvalToken: input.approvalToken,
          liveTarget,
          requireLiveTarget: requiresCommitApproval,
        });
        const egress = createSafeEgressGuard(
          formActionDestination ? [destination, formActionDestination] : [destination],
          deps.ssrf,
        );
        const output = await deps.dispatchStep({
          sessionId: ctx.sessionId,
          step: input.step,
          destination,
          formActionDestination,
          egress,
          binding: check.binding,
          approvalId: check.approvalId,
          liveTabId: liveTarget?.tabId,
        });
        return redactVaultSecrets(output, secrets);
      } catch (error) {
        if (error instanceof ToolError) {
          throw new ToolError(redactVaultSecrets(error.message, secrets));
        }
        if (error instanceof SsrfBlockedError) {
          throw new SsrfBlockedError(error.reason, redactVaultSecrets(error.message, secrets));
        }
        if (error instanceof ServiceError) {
          throw new ServiceError(
            error.status,
            error.code,
            redactVaultSecrets(error.message, secrets),
          );
        }
        throw new ToolError(redactVaultSecrets(errorMessage(error), secrets));
      }
    },
  });
}
