import { createHash, randomBytes, randomUUID } from "node:crypto";
import {
  AfActionChoice,
  AfConditionalChoiceArgv,
  type AfOperationResult,
  AfTextDecisionArgv,
  afActionChoiceKey,
  afActionKey,
} from "@codeden/contracts";
import { z } from "zod";
import { type AfdeskFlags, DEFAULT_AFDESK_FLAGS, isAfdeskFeatureEnabled } from "../afdesk-flags";
import { RESPONSE_EXECUTORS } from "../routes/af";
import {
  badRequest,
  conflict,
  featureDisabledError,
  forbidden,
  notFound,
  ServiceError,
} from "../services/errors";
import type { AfBoardProjectBoard, AfBoardRunRow } from "./projection-types";
import {
  CardIdSchema,
  NonEmptyTextSchema,
  refineFlowReason,
  SafeIdSchema,
  StartBaseObject,
  UuidSchema,
} from "./routes-schemas";
import {
  AF_PM_ROUTES,
  AF_ROUTES,
  type AfBuildContext,
  type AfCall,
  type AfInvokerLike,
  type AfResult,
  type AfRouteEntry,
  type AfStartTarget,
  type BoardAction,
  extractRunActions,
  invokeAf,
  isValidArgv,
  toAfInvokeFn,
} from "./routes-table";

const ACTION_TOKEN_BYTES = 24;
const DEFAULT_TOKEN_TTL_MS = 5 * 60 * 1000;
const MIN_TOKEN_TTL_MS = 1;
const MAX_TOKEN_TTL_MS = 30 * 60 * 1000;
const DEFAULT_MAX_TOKENS = 1024;
const MAX_ALLOWED_TOKENS = 10_000;
const MAX_TOKENS_PER_SLOT = 4;
const OPAQUE_TOKEN_RE = /^[A-Za-z0-9][A-Za-z0-9_-]{15,127}$/;
const VALID_DESIRED_STATES = new Set(["live", "paused", "held", "aborted", "done", "unknown"]);

export const BridgeActionTokenSchema = z.string().regex(OPAQUE_TOKEN_RE);

export const BridgeStartSchema = StartBaseObject.omit({
  request_id: true,
  allowDirty: true,
  reuseExistingWorktree: true,
  noApproval: true,
  budget: true,
  managed: true,
})
  .extend({
    op: z.literal("start"),
    request_id: UuidSchema.optional(),
  })
  .strict()
  .superRefine((val, ctx) => {
    const { op: _op, ...startInput } = val;
    refineFlowReason(startInput, ctx, true);
  });

export const BridgeAbortSchema = z.union([
  z
    .object({
      op: z.literal("abort"),
      project: SafeIdSchema,
      run: SafeIdSchema,
    })
    .strict(),
  z
    .object({
      op: z.literal("abort"),
      project: SafeIdSchema,
      card: CardIdSchema,
    })
    .strict(),
  z
    .object({
      op: z.literal("abort"),
      project: SafeIdSchema,
      request_id: UuidSchema,
    })
    .strict(),
]);

export const BridgeStatusSchema = z
  .object({
    op: z.literal("status"),
    project: SafeIdSchema,
    run: SafeIdSchema.optional(),
  })
  .strict();

export const BridgeActSchema = z
  .object({
    op: z.literal("act"),
    project: SafeIdSchema,
    action_id: BridgeActionTokenSchema,
    text: NonEmptyTextSchema.optional(),
  })
  .strict();

export const BridgeCommandSchema = z.union([
  BridgeStartSchema,
  BridgeAbortSchema,
  BridgeStatusSchema,
  BridgeActSchema,
]);

export type BridgeStartCommand = z.infer<typeof BridgeStartSchema>;
export type BridgeAbortCommand = z.infer<typeof BridgeAbortSchema>;
export type BridgeStatusCommand = z.infer<typeof BridgeStatusSchema>;
export type BridgeActCommand = z.infer<typeof BridgeActSchema>;
export type BridgeCommand = z.infer<typeof BridgeCommandSchema>;

export interface BridgeCallerContext {
  readonly human?: boolean;
}

export interface ExternalCompletionClaim {
  readonly claimedComplete?: boolean;
  readonly text?: string;
  readonly workerDone?: boolean;
  readonly exitCode?: number;
}

export interface BoardCompletionAuthority {
  readonly complete: boolean;
  readonly authority: "af_status_board";
  readonly desired: AfBoardRunRow["desired"] | null;
  readonly cardState: string | null;
  readonly ignoredExternalClaim: boolean;
}

export interface BridgeOfferedAction {
  readonly action_id: string;
  readonly run: string;
  readonly op: "approve" | "spec_approve" | "spec_confirm" | "decide";
  readonly label?: string;
  readonly decision?: string;
  readonly question?: string;
  readonly choiceLabel?: string;
  readonly requiresText: boolean;
  readonly expiresAt: number;
}

export interface BridgeRunStatus {
  readonly run: string;
  readonly desired: AfBoardRunRow["desired"];
  readonly cardState: string;
  readonly complete: boolean;
  readonly authority: "af_status_board";
  readonly waitingOn: string;
  readonly actions: readonly BridgeOfferedAction[];
}

export interface BridgeStatusResult {
  readonly op: "status";
  readonly project: string;
  readonly runs: readonly BridgeRunStatus[];
}

export interface BridgeMutationResult {
  readonly op: "start" | "abort" | "act";
  readonly project: string;
  readonly result: AfOperationResult;
  readonly executedArgv: readonly string[];
}

export type BridgeExecuteResult = BridgeStatusResult | BridgeMutationResult;

export interface AfControlBridgeOptions {
  readonly invoker: AfInvokerLike;
  readonly resolveProjectCwd: (projectId: string) => string | Promise<string>;
  readonly getHostId: () => Promise<string>;
  readonly homeDir?: string;
  readonly flags?: Readonly<AfdeskFlags>;
  readonly tokenTtlMs?: number;
  readonly maxTokens?: number;
  readonly now?: () => number;
  readonly testMode?: boolean;
  readonly newRequestId?: () => string;
  readonly newCardId?: () => string;
  readonly onBackgroundError?: (op: string, error: unknown) => void;
}

interface ActionTokenRecord {
  readonly tokenHash: string;
  readonly project: string;
  readonly run: string;
  readonly op: "approve" | "spec_approve" | "spec_confirm" | "decide";
  readonly actionKey: string;
  readonly slotKey: string;
  readonly argv: readonly string[];
  readonly choiceKey?: string;
  readonly choiceLabel?: string;
  readonly requiresText: boolean;
  readonly decision?: string;
  readonly expiresAt: number;
  used: boolean;
}

function hashToken(token: string): string {
  return createHash("sha256").update(token, "utf8").digest("hex");
}

function arraysEqual(a: readonly string[], b: readonly string[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

function isHumanApprovalOp(op: ActionTokenRecord["op"]): boolean {
  return op === "approve" || op === "spec_approve" || op === "spec_confirm";
}

function actionLockKey(project: string, run: string, actionKey: string): string {
  return `${project}\0${run}\0${actionKey}`;
}

function actionSlotKey(
  project: string,
  run: string,
  actionKey: string,
  choiceKey: string | undefined,
): string {
  return `${project}\0${run}\0${actionKey}\0${choiceKey ?? ""}`;
}

function isValidBoardRunRow(value: unknown): value is AfBoardRunRow {
  if (!value || typeof value !== "object" || Array.isArray(value)) return false;
  const row = value as Partial<AfBoardRunRow>;
  return (
    typeof row.run === "string" &&
    row.run.length > 0 &&
    typeof row.desired === "string" &&
    VALID_DESIRED_STATES.has(row.desired) &&
    typeof row.card_state === "string" &&
    typeof row.waiting_on === "string"
  );
}

export function isBoardRunComplete(
  row: Pick<AfBoardRunRow, "desired" | "card_state"> | null | undefined,
): boolean {
  if (!row || typeof row !== "object") return false;
  return row.desired === "done";
}

export function evaluateBoardRunCompletion(
  board: Pick<AfBoardProjectBoard, "runs">,
  runId: string,
  externalClaim?: ExternalCompletionClaim,
): BoardCompletionAuthority {
  const runs = Array.isArray(board?.runs) ? board.runs : [];
  const row = runs.find((item) => isValidBoardRunRow(item) && item.run === runId);
  const complete = isBoardRunComplete(row);
  const hasExternalCompletionClaim =
    externalClaim !== undefined &&
    (externalClaim.claimedComplete === true ||
      externalClaim.workerDone === true ||
      externalClaim.exitCode === 0 ||
      (typeof externalClaim.text === "string" && externalClaim.text.trim().length > 0));
  return {
    complete,
    authority: "af_status_board",
    desired: row?.desired ?? null,
    cardState: row?.card_state ?? null,
    ignoredExternalClaim: hasExternalCompletionClaim && !complete,
  };
}

function parseBoardOutput(result: AfResult): AfBoardProjectBoard {
  if (result.timedOut) {
    throw new ServiceError(504, "af_status_timeout", "af status --board timed out");
  }
  if (result.code !== 0) {
    throw new ServiceError(
      502,
      "af_status_failed",
      `af status --board failed with exit code ${result.code}`,
    );
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(result.stdout);
  } catch {
    throw new ServiceError(502, "invalid_board_json", "Invalid JSON from af status --board");
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    throw new ServiceError(502, "invalid_board_json", "Expected object from af status --board");
  }
  const board = parsed as Partial<AfBoardProjectBoard>;
  if (!Array.isArray(board.runs)) {
    throw new ServiceError(502, "invalid_board_json", "Expected runs array from af status --board");
  }
  for (const row of board.runs) {
    if (!isValidBoardRunRow(row)) {
      throw new ServiceError(
        502,
        "invalid_board_json",
        "Expected valid run rows from af status --board",
      );
    }
  }
  return board as AfBoardProjectBoard;
}

function sanitizeRouteErrorMessage(op: "start" | "abort" | "act", code: string): string {
  if (code === "af_start_timeout") return `af ${op} timed out`;
  if (code === "invalid_start_response") return "af start did not confirm the requested run";
  if (code === "composition_invalid") return "af start refused: invalid custom composition";
  if (code === "kit_too_old") {
    return "af start refused: repository kit is too old; run `af install`";
  }
  if (code === "kit_upgrade_blocked") {
    return "af start refused: repository kit upgrade is blocked by unfinished runs";
  }
  return `af ${op} failed`;
}

function sanitizeOperationResult(result: AfOperationResult): AfOperationResult {
  return {
    ...result,
    stderr: "",
  };
}

function resolveLiveActionMatch(
  record: ActionTokenRecord,
  actions: readonly BoardAction[],
): { index: number; choice?: number | string } | null {
  for (let index = 0; index < actions.length; index += 1) {
    const action = actions[index];
    if (!action || action.op !== record.op) continue;
    if (afActionKey(action) !== record.actionKey) continue;
    if (record.op === "decide") {
      if (record.requiresText) {
        if (action.input !== "text") continue;
        const parsed = AfTextDecisionArgv.safeParse(action.argv);
        if (
          parsed.success &&
          parsed.data[5] === record.run &&
          parsed.data[7] === action.decision &&
          arraysEqual(parsed.data, record.argv)
        ) {
          return { index };
        }
        continue;
      }
      if (!Array.isArray(action.choices) || !record.choiceKey) continue;
      for (let choiceIdx = 0; choiceIdx < action.choices.length; choiceIdx += 1) {
        const parsedChoice = AfActionChoice.safeParse(action.choices[choiceIdx]);
        if (!parsedChoice.success) continue;
        if (afActionChoiceKey(parsedChoice.data) !== record.choiceKey) continue;
        const parsedArgv = AfConditionalChoiceArgv.safeParse(parsedChoice.data.argv);
        if (
          parsedArgv.success &&
          parsedArgv.data[5] === record.run &&
          parsedArgv.data[10] === action.decision &&
          arraysEqual(parsedArgv.data, record.argv)
        ) {
          return { index, choice: choiceIdx };
        }
      }
      continue;
    }
    if (isValidArgv(action.argv) && arraysEqual(action.argv, record.argv)) {
      return { index };
    }
  }
  return null;
}

function clampTokenTtlMs(ttlMs: number | undefined): number {
  if (ttlMs === undefined || !Number.isFinite(ttlMs) || ttlMs <= 0) {
    return DEFAULT_TOKEN_TTL_MS;
  }
  return Math.min(MAX_TOKEN_TTL_MS, Math.max(MIN_TOKEN_TTL_MS, Math.trunc(ttlMs)));
}

function clampMaxTokens(maxTokens: number | undefined): number {
  if (maxTokens === undefined || !Number.isFinite(maxTokens) || maxTokens < 1) {
    return DEFAULT_MAX_TOKENS;
  }
  return Math.min(MAX_ALLOWED_TOKENS, Math.max(1, Math.trunc(maxTokens)));
}

function isTokenExpired(record: Pick<ActionTokenRecord, "expiresAt">, nowMs: number): boolean {
  return !Number.isFinite(nowMs) || !Number.isFinite(record.expiresAt) || nowMs >= record.expiresAt;
}

export class AfControlBridge {
  private readonly invoker: AfInvokerLike;
  private readonly resolveProjectCwd: (projectId: string) => string | Promise<string>;
  private readonly getHostId: () => Promise<string>;
  private readonly homeDir?: string;
  private readonly flags: Readonly<AfdeskFlags>;
  private readonly tokenTtlMs: number;
  private readonly maxTokens: number;
  private readonly now: () => number;
  private readonly testMode: boolean;
  private readonly newRequestId: () => string;
  private readonly newCardId: () => string;
  private readonly onBackgroundError?: (op: string, error: unknown) => void;
  private readonly tokens = new Map<string, ActionTokenRecord>();
  private readonly activeActions = new Set<string>();

  constructor(options: AfControlBridgeOptions) {
    this.invoker = options.invoker;
    this.resolveProjectCwd = options.resolveProjectCwd;
    this.getHostId = options.getHostId;
    this.homeDir = options.homeDir;
    this.flags = options.flags ?? DEFAULT_AFDESK_FLAGS;
    this.tokenTtlMs = clampTokenTtlMs(options.tokenTtlMs);
    this.maxTokens = clampMaxTokens(options.maxTokens);
    this.now = options.now ?? (() => Date.now());
    this.testMode = options.testMode === true;
    this.newRequestId = options.newRequestId ?? randomUUID;
    this.newCardId = options.newCardId ?? randomUUID;
    this.onBackgroundError = options.onBackgroundError;
  }

  private assertEnabled(): void {
    if (!isAfdeskFeatureEnabled(this.flags, "remoteAccess")) {
      throw featureDisabledError(
        "remoteAccess",
        "Remote control bridge is disabled by afdesk-flags",
        409,
      );
    }
  }

  private pruneTokens(nowMs: number, slotKey: string): void {
    for (const [hash, record] of this.tokens) {
      if (record.used || isTokenExpired(record, nowMs)) {
        this.tokens.delete(hash);
      }
    }

    const slotHashes: string[] = [];
    for (const [hash, record] of this.tokens) {
      if (record.slotKey === slotKey) {
        slotHashes.push(hash);
      }
    }
    while (slotHashes.length >= MAX_TOKENS_PER_SLOT) {
      const oldestSlotHash = slotHashes.shift();
      if (oldestSlotHash === undefined) break;
      this.tokens.delete(oldestSlotHash);
    }

    if (this.tokens.size >= this.maxTokens) {
      throw new ServiceError(
        503,
        "action_token_capacity",
        "Action token capacity exhausted; retry after active tokens expire",
      );
    }
  }

  private cancelSiblingTokens(project: string, run: string, actionKey: string): void {
    for (const record of this.tokens.values()) {
      if (record.project === project && record.run === run && record.actionKey === actionKey) {
        record.used = true;
      }
    }
  }

  private mintToken(
    spec: Omit<ActionTokenRecord, "tokenHash" | "slotKey" | "expiresAt" | "used">,
    mintedHashes?: string[],
  ): {
    token: string;
    expiresAt: number;
  } {
    const nowMs = this.now();
    const slotKey = actionSlotKey(spec.project, spec.run, spec.actionKey, spec.choiceKey);
    this.pruneTokens(nowMs, slotKey);
    const token = `tok_${randomBytes(ACTION_TOKEN_BYTES).toString("base64url")}`;
    const tokenHash = hashToken(token);
    const expiresAt = nowMs + this.tokenTtlMs;
    this.tokens.set(tokenHash, {
      ...spec,
      tokenHash,
      slotKey,
      expiresAt,
      used: false,
    });
    mintedHashes?.push(tokenHash);
    return { token, expiresAt };
  }

  private issueActionsForRun(
    project: string,
    row: AfBoardRunRow,
    isHuman: boolean,
    mintedHashes?: string[],
  ): BridgeOfferedAction[] {
    const actions = extractRunActions(row);
    const offered: BridgeOfferedAction[] = [];
    for (const action of actions) {
      if (action.op === "approve" || action.op === "spec_approve" || action.op === "spec_confirm") {
        if (!isHuman) continue;
        const actionKey = afActionKey(action);
        if (!isValidArgv(action.argv) || actionKey === null) continue;
        if (this.activeActions.has(actionLockKey(project, row.run, actionKey))) continue;
        const { token, expiresAt } = this.mintToken(
          {
            project,
            run: row.run,
            op: action.op,
            actionKey,
            argv: [...action.argv],
            requiresText: false,
          },
          mintedHashes,
        );
        offered.push({
          action_id: token,
          run: row.run,
          op: action.op,
          label: action.label,
          requiresText: false,
          expiresAt,
        });
        continue;
      }
      if (action.op !== "decide") continue;
      const actionKey = afActionKey(action);
      if (actionKey === null) continue;
      if (this.activeActions.has(actionLockKey(project, row.run, actionKey))) continue;
      if (action.input === "text") {
        const parsed = AfTextDecisionArgv.safeParse(action.argv);
        if (!parsed.success || parsed.data[5] !== row.run || parsed.data[7] !== action.decision) {
          continue;
        }
        const { token, expiresAt } = this.mintToken(
          {
            project,
            run: row.run,
            op: "decide",
            actionKey,
            argv: [...parsed.data],
            requiresText: true,
            decision: action.decision,
          },
          mintedHashes,
        );
        offered.push({
          action_id: token,
          run: row.run,
          op: "decide",
          decision: action.decision,
          question: action.question,
          requiresText: true,
          expiresAt,
        });
        continue;
      }
      if (!Array.isArray(action.choices)) continue;
      for (const candidate of action.choices) {
        const parsedChoice = AfActionChoice.safeParse(candidate);
        if (!parsedChoice.success) continue;
        const parsedArgv = AfConditionalChoiceArgv.safeParse(parsedChoice.data.argv);
        if (
          !parsedArgv.success ||
          parsedArgv.data[5] !== row.run ||
          parsedArgv.data[10] !== action.decision
        ) {
          continue;
        }
        const { token, expiresAt } = this.mintToken(
          {
            project,
            run: row.run,
            op: "decide",
            actionKey,
            argv: [...parsedArgv.data],
            choiceKey: afActionChoiceKey(parsedChoice.data),
            choiceLabel: parsedChoice.data.label,
            requiresText: false,
            decision: action.decision,
          },
          mintedHashes,
        );
        offered.push({
          action_id: token,
          run: row.run,
          op: "decide",
          decision: action.decision,
          question: action.question,
          choiceLabel: parsedChoice.data.label,
          requiresText: false,
          expiresAt,
        });
      }
    }
    return offered;
  }

  private resolveStartTarget(candidate: unknown, card: string | undefined): AfStartTarget {
    let requestId: string;
    if (candidate !== undefined) {
      if (!this.testMode) {
        throw badRequest(
          "Client-supplied request_id is only allowed in testMode",
          "client_request_id_forbidden",
        );
      }
      const parsedReqId = UuidSchema.safeParse(candidate);
      if (!parsedReqId.success) {
        throw badRequest("Invalid request_id UUID", "invalid_request_id");
      }
      requestId = parsedReqId.data;
    } else {
      requestId = this.newRequestId();
    }
    const resolvedCard = card ?? this.newCardId();
    if (!CardIdSchema.safeParse(resolvedCard).success) {
      throw new ServiceError(500, "invalid_card_id", "Generated card ID is invalid");
    }
    return {
      requestId,
      origin: `card:${resolvedCard}`,
    };
  }

  private buildContext(
    cwd: string,
    readRunActions: (project: string, run: string) => Promise<readonly BoardAction[]>,
    onStartTarget?: (target: AfStartTarget) => void,
  ): AfBuildContext {
    return {
      cwd,
      homeDir: this.homeDir,
      getHostId: this.getHostId,
      resolveStartTarget: (candidate, card) => {
        const target = this.resolveStartTarget(candidate, card);
        onStartTarget?.(target);
        return target;
      },
      readRunActions,
    };
  }

  private async fetchLiveBoard(project: string, cwd: string): Promise<AfBoardProjectBoard> {
    const ctx = this.buildContext(cwd, async () => []);
    const call = await AF_PM_ROUTES.status.buildCall({ project }, ctx);
    const result = await invokeAf(this.invoker, call);
    return parseBoardOutput(result);
  }

  private async executeRouteWriteCall(
    op: "start" | "abort" | "act",
    project: string,
    route: AfRouteEntry,
    call: AfCall,
    isHuman: boolean,
    expectedStartTarget?: AfStartTarget,
  ): Promise<BridgeMutationResult> {
    const callWithPrincipal: AfCall = { ...call, human: isHuman };
    const executed = await RESPONSE_EXECUTORS[route.responseMode](
      toAfInvokeFn(this.invoker),
      callWithPrincipal,
      expectedStartTarget,
      (error) => {
        this.onBackgroundError?.(op, error);
      },
    );
    if (executed.status !== 200) {
      throw new ServiceError(
        executed.status,
        executed.body.error.code,
        sanitizeRouteErrorMessage(op, executed.body.error.code),
        executed.body.diagnostic !== undefined
          ? { diagnostic: executed.body.diagnostic }
          : undefined,
      );
    }
    const mapped = route.mapResult
      ? route.mapResult(executed.body, callWithPrincipal)
      : executed.body;
    return {
      op,
      project,
      result: sanitizeOperationResult(mapped),
      executedArgv: [...callWithPrincipal.argv],
    };
  }

  async execute(
    rawCommand: unknown,
    caller: BridgeCallerContext = {},
  ): Promise<BridgeExecuteResult> {
    this.assertEnabled();
    const isHuman = caller.human === true;
    const parsed = BridgeCommandSchema.safeParse(rawCommand);
    if (!parsed.success) {
      throw badRequest(
        parsed.error.issues.map((issue) => issue.message).join("; ") ||
          "Invalid control bridge command",
        "invalid_bridge_command",
      );
    }
    const command = parsed.data;
    const cwd = await this.resolveProjectCwd(command.project);

    if (command.op === "status") {
      const board = await this.fetchLiveBoard(command.project, cwd);
      const selectedRows =
        command.run !== undefined
          ? board.runs.filter((row) => row.run === command.run)
          : board.runs;
      const mintedHashes: string[] = [];
      try {
        const runs: BridgeRunStatus[] = selectedRows.map((row) => ({
          run: row.run,
          desired: row.desired,
          cardState: row.card_state,
          complete: isBoardRunComplete(row),
          authority: "af_status_board",
          waitingOn: row.waiting_on,
          actions: this.issueActionsForRun(command.project, row, isHuman, mintedHashes),
        }));
        return {
          op: "status",
          project: command.project,
          runs,
        };
      } catch (error) {
        for (const hash of mintedHashes) {
          this.tokens.delete(hash);
        }
        throw error;
      }
    }

    if (command.op === "start") {
      const { op: _op, ...startPayload } = command;
      const parsedStart = AF_ROUTES.start.schema.safeParse(startPayload);
      if (!parsedStart.success) {
        throw badRequest(
          parsedStart.error.issues.map((issue) => issue.message).join("; ") ||
            "Invalid start command",
          "invalid_bridge_command",
        );
      }
      let expectedStartTarget: AfStartTarget | undefined;
      const ctx = this.buildContext(
        cwd,
        async () => [],
        (target) => {
          expectedStartTarget = target;
        },
      );
      const call = await AF_ROUTES.start.buildCall(parsedStart.data, ctx);
      return this.executeRouteWriteCall(
        "start",
        command.project,
        AF_ROUTES.start,
        call,
        isHuman,
        expectedStartTarget,
      );
    }

    if (command.op === "abort") {
      const { op: _op, ...abortPayload } = command;
      const route = "run" in abortPayload ? AF_ROUTES["abort-run"] : AF_ROUTES.abort;
      const parsedAbort = route.schema.safeParse(abortPayload);
      if (!parsedAbort.success) {
        throw badRequest(
          parsedAbort.error.issues.map((issue) => issue.message).join("; ") ||
            "Invalid abort command",
          "invalid_bridge_command",
        );
      }
      const ctx = this.buildContext(cwd, async () => []);
      const call = await route.buildCall(parsedAbort.data, ctx);
      return this.executeRouteWriteCall("abort", command.project, route, call, isHuman);
    }

    return this.executeAct(command, cwd, isHuman);
  }

  private async executeAct(
    command: BridgeActCommand,
    cwd: string,
    isHuman: boolean,
  ): Promise<BridgeMutationResult> {
    const tokenHash = hashToken(command.action_id);
    const record = this.tokens.get(tokenHash);
    if (!record) {
      throw notFound("Action token is invalid or unknown", "action_token_invalid");
    }
    if (record.project !== command.project) {
      throw forbidden(
        "Action token does not match requested project",
        "action_token_scope_mismatch",
      );
    }
    if (isHumanApprovalOp(record.op) && !isHuman) {
      throw forbidden(
        "Approval actions require an authenticated human caller",
        "human_principal_required",
      );
    }
    if (isTokenExpired(record, this.now())) {
      this.tokens.delete(tokenHash);
      throw conflict("Action token has expired", "action_token_expired");
    }
    if (record.used) {
      throw conflict("Action token has already been used", "action_token_used");
    }
    if (record.requiresText && command.text === undefined) {
      throw badRequest("Text response is required for this action", "missing_action_text");
    }
    if (!record.requiresText && command.text !== undefined) {
      throw badRequest("Unexpected text response for non-text action", "unexpected_action_text");
    }

    const lockKey = actionLockKey(record.project, record.run, record.actionKey);
    if (this.activeActions.has(lockKey)) {
      throw conflict("Action is already in progress", "action_in_progress");
    }

    record.used = true;
    this.cancelSiblingTokens(record.project, record.run, record.actionKey);
    this.activeActions.add(lockKey);

    try {
      const board = await this.fetchLiveBoard(command.project, cwd);
      const liveRow = board.runs.find((row) => row.run === record.run);
      if (!liveRow) {
        throw conflict("Run is no longer available on board", "action_unavailable");
      }
      const liveActions = extractRunActions(liveRow);
      const matched = resolveLiveActionMatch(record, liveActions);
      if (!matched) {
        throw conflict("Action is no longer available on live board", "action_unavailable");
      }

      const parsedAct = AF_ROUTES.act.schema.safeParse({
        project: record.project,
        run: record.run,
        op: record.op,
        index: matched.index,
        action_key: record.actionKey,
        ...(matched.choice !== undefined ? { choice: matched.choice } : {}),
        ...(record.choiceKey !== undefined ? { choice_key: record.choiceKey } : {}),
        ...(record.requiresText ? { text: command.text } : {}),
      });
      if (!parsedAct.success) {
        throw badRequest(
          parsedAct.error.issues.map((issue) => issue.message).join("; ") || "Invalid act command",
          "invalid_bridge_command",
        );
      }

      const ctx = this.buildContext(cwd, async () => liveActions);
      const call = await AF_ROUTES.act.buildCall(parsedAct.data, ctx);
      if (!arraysEqual(call.argv, record.argv)) {
        throw conflict("Resolved action argv diverged from issued token", "action_unavailable");
      }

      return await this.executeRouteWriteCall("act", command.project, AF_ROUTES.act, call, isHuman);
    } finally {
      this.activeActions.delete(lockKey);
    }
  }
}
