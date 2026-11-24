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
  ProviderOrPresetSchema,
  SafeIdSchema,
  SafeNonFlagTextSchema,
  StartSchema,
  UuidSchema,
} from "./routes-schemas";
import {
  AF_PM_ROUTES,
  AF_ROUTES,
  type AfBuildContext,
  type AfCall,
  type AfInvokerLike,
  type AfResult,
  type AfStartTarget,
  type BoardAction,
  extractRunActions,
  invokeAf,
} from "./routes-table";

const ACTION_TOKEN_BYTES = 24;
const DEFAULT_TOKEN_TTL_MS = 5 * 60 * 1000;
const MIN_TOKEN_TTL_MS = 1;
const MAX_TOKEN_TTL_MS = 30 * 60 * 1000;
const DEFAULT_MAX_TOKENS = 1024;
const MAX_ALLOWED_TOKENS = 10_000;
const OPAQUE_TOKEN_RE = /^[A-Za-z0-9_-]{16,128}$/;

export const BridgeActionTokenSchema = z.string().regex(OPAQUE_TOKEN_RE);

export const BridgeStartSchema = z
  .object({
    op: z.literal("start"),
    project: SafeIdSchema,
    card: CardIdSchema.optional(),
    request_id: UuidSchema.optional(),
    title: NonEmptyTextSchema,
    provider: ProviderOrPresetSchema,
    task: SafeNonFlagTextSchema,
    composition: SafeNonFlagTextSchema.optional(),
    route: SafeNonFlagTextSchema.optional(),
    flow: SafeNonFlagTextSchema.optional(),
    reason: NonEmptyTextSchema.optional(),
    spec: SafeNonFlagTextSchema.optional(),
    profile: SafeNonFlagTextSchema.optional(),
    model: z.union([SafeNonFlagTextSchema, z.array(SafeNonFlagTextSchema)]).optional(),
    allowDirty: z.boolean().optional(),
    reuseExistingWorktree: z.boolean().optional(),
    noApproval: z.boolean().optional(),
    budget: z.number().positive().finite().optional(),
    managed: z.boolean().optional(),
  })
  .strict()
  .superRefine((val, ctx) => {
    const { op: _op, ...startInput } = val;
    const parsed = StartSchema.safeParse(startInput);
    if (!parsed.success) {
      for (const issue of parsed.error.issues) {
        ctx.addIssue({
          code: "custom",
          path: issue.path,
          message: issue.message,
        });
      }
    }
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
}

interface ActionTokenRecord {
  readonly tokenHash: string;
  readonly project: string;
  readonly run: string;
  readonly op: "approve" | "spec_approve" | "spec_confirm" | "decide";
  readonly actionKey: string;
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

function isValidArgv(argv: unknown): argv is readonly string[] {
  return (
    Array.isArray(argv) &&
    argv.length > 0 &&
    argv.every((item) => typeof item === "string" && item.length > 0)
  );
}

function defaultResolveStartTarget(candidate: unknown, card: string | undefined): AfStartTarget {
  const parsed = UuidSchema.safeParse(candidate);
  const requestId = parsed.success ? parsed.data : randomUUID();
  return {
    requestId,
    origin: card !== undefined ? `card:${card}` : `request:${requestId}`,
  };
}

export function isBoardRunComplete(
  row: Pick<AfBoardRunRow, "desired" | "card_state"> | null | undefined,
): boolean {
  if (!row) return false;
  return row.desired === "done";
}

export function evaluateBoardRunCompletion(
  board: Pick<AfBoardProjectBoard, "runs">,
  runId: string,
  externalClaim?: ExternalCompletionClaim,
): BoardCompletionAuthority {
  const row = board.runs.find((item) => item.run === runId);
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
      result.stderr.trim() || `af status --board exited with code ${result.code}`,
    );
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(result.stdout);
  } catch (error) {
    throw new ServiceError(
      502,
      "invalid_board_json",
      error instanceof Error ? error.message : "Invalid JSON from af status --board",
    );
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    throw new ServiceError(502, "invalid_board_json", "Expected object from af status --board");
  }
  const board = parsed as Partial<AfBoardProjectBoard>;
  if (!Array.isArray(board.runs)) {
    throw new ServiceError(502, "invalid_board_json", "Expected runs array from af status --board");
  }
  return board as AfBoardProjectBoard;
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
  private readonly tokens = new Map<string, ActionTokenRecord>();

  constructor(options: AfControlBridgeOptions) {
    this.invoker = options.invoker;
    this.resolveProjectCwd = options.resolveProjectCwd;
    this.getHostId = options.getHostId;
    this.homeDir = options.homeDir;
    this.flags = options.flags ?? DEFAULT_AFDESK_FLAGS;
    this.tokenTtlMs = clampTokenTtlMs(options.tokenTtlMs);
    this.maxTokens = clampMaxTokens(options.maxTokens);
    this.now = options.now ?? (() => Date.now());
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

  private pruneTokens(nowMs: number): void {
    for (const [hash, record] of this.tokens) {
      if (isTokenExpired(record, nowMs)) {
        this.tokens.delete(hash);
      }
    }
    if (this.tokens.size >= this.maxTokens) {
      for (const [hash, record] of this.tokens) {
        if (record.used) {
          this.tokens.delete(hash);
          if (this.tokens.size < this.maxTokens) break;
        }
      }
    }
    while (this.tokens.size >= this.maxTokens) {
      const oldestKey = this.tokens.keys().next().value;
      if (oldestKey === undefined) break;
      this.tokens.delete(oldestKey);
    }
  }

  private mintToken(spec: Omit<ActionTokenRecord, "tokenHash" | "expiresAt" | "used">): {
    token: string;
    expiresAt: number;
  } {
    const nowMs = this.now();
    this.pruneTokens(nowMs);
    const token = randomBytes(ACTION_TOKEN_BYTES).toString("base64url");
    const tokenHash = hashToken(token);
    const expiresAt = nowMs + this.tokenTtlMs;
    this.tokens.set(tokenHash, {
      ...spec,
      tokenHash,
      expiresAt,
      used: false,
    });
    return { token, expiresAt };
  }

  private issueActionsForRun(project: string, row: AfBoardRunRow): BridgeOfferedAction[] {
    const actions = extractRunActions(row);
    const offered: BridgeOfferedAction[] = [];
    for (const action of actions) {
      if (action.op === "approve" || action.op === "spec_approve" || action.op === "spec_confirm") {
        const actionKey = afActionKey(action);
        if (!isValidArgv(action.argv) || actionKey === null) continue;
        const { token, expiresAt } = this.mintToken({
          project,
          run: row.run,
          op: action.op,
          actionKey,
          argv: [...action.argv],
          requiresText: false,
        });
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
      if (action.input === "text") {
        const parsed = AfTextDecisionArgv.safeParse(action.argv);
        if (!parsed.success || parsed.data[5] !== row.run || parsed.data[7] !== action.decision) {
          continue;
        }
        const { token, expiresAt } = this.mintToken({
          project,
          run: row.run,
          op: "decide",
          actionKey,
          argv: [...parsed.data],
          requiresText: true,
          decision: action.decision,
        });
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
        const { token, expiresAt } = this.mintToken({
          project,
          run: row.run,
          op: "decide",
          actionKey,
          argv: [...parsedArgv.data],
          choiceKey: afActionChoiceKey(parsedChoice.data),
          choiceLabel: parsedChoice.data.label,
          requiresText: false,
          decision: action.decision,
        });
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

  private buildContext(
    cwd: string,
    readRunActions: (project: string, run: string) => Promise<readonly BoardAction[]>,
  ): AfBuildContext {
    return {
      cwd,
      homeDir: this.homeDir,
      getHostId: this.getHostId,
      resolveStartTarget: defaultResolveStartTarget,
      readRunActions,
    };
  }

  private async fetchLiveBoard(project: string, cwd: string): Promise<AfBoardProjectBoard> {
    const ctx = this.buildContext(cwd, async () => []);
    const call = await AF_PM_ROUTES.status.buildCall({ project }, ctx);
    const result = await invokeAf(this.invoker, call);
    return parseBoardOutput(result);
  }

  private async executeWriteCall(
    op: "start" | "abort" | "act",
    project: string,
    call: AfCall,
    mapResult?: (result: AfOperationResult, call: AfCall) => AfOperationResult,
  ): Promise<BridgeMutationResult> {
    const raw = await invokeAf(this.invoker, call);
    const operationResult: AfOperationResult = {
      code: raw.code,
      stdout: raw.stdout,
      stderr: raw.stderr,
      timedOut: raw.timedOut,
    };
    const mapped = mapResult ? mapResult(operationResult, call) : operationResult;
    return {
      op,
      project,
      result: mapped,
      executedArgv: [...call.argv],
    };
  }

  async execute(rawCommand: unknown): Promise<BridgeExecuteResult> {
    this.assertEnabled();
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
      const runs: BridgeRunStatus[] = selectedRows.map((row) => ({
        run: row.run,
        desired: row.desired,
        cardState: row.card_state,
        complete: isBoardRunComplete(row),
        authority: "af_status_board",
        waitingOn: row.waiting_on,
        actions: this.issueActionsForRun(command.project, row),
      }));
      return {
        op: "status",
        project: command.project,
        runs,
      };
    }

    if (command.op === "start") {
      const { op: _op, ...startPayload } = command;
      const startInput = AF_ROUTES.start.schema.parse(startPayload);
      const ctx = this.buildContext(cwd, async () => []);
      const call = await AF_ROUTES.start.buildCall(startInput, ctx);
      return this.executeWriteCall("start", command.project, call, AF_ROUTES.start.mapResult);
    }

    if (command.op === "abort") {
      const { op: _op, ...abortPayload } = command;
      const route = "run" in abortPayload ? AF_ROUTES["abort-run"] : AF_ROUTES.abort;
      const abortInput = route.schema.parse(abortPayload);
      const ctx = this.buildContext(cwd, async () => []);
      const call = await route.buildCall(abortInput, ctx);
      return this.executeWriteCall("abort", command.project, call, route.mapResult);
    }

    return this.executeAct(command, cwd);
  }

  private async executeAct(command: BridgeActCommand, cwd: string): Promise<BridgeMutationResult> {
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

    record.used = true;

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

    const actInput = AF_ROUTES.act.schema.parse({
      project: record.project,
      run: record.run,
      op: record.op,
      index: matched.index,
      action_key: record.actionKey,
      ...(matched.choice !== undefined ? { choice: matched.choice } : {}),
      ...(record.choiceKey !== undefined ? { choice_key: record.choiceKey } : {}),
      ...(record.requiresText ? { text: command.text } : {}),
    });

    const ctx = this.buildContext(cwd, async () => liveActions);
    const call = await AF_ROUTES.act.buildCall(actInput, ctx);
    if (!arraysEqual(call.argv, record.argv)) {
      throw conflict("Resolved action argv diverged from issued token", "action_unavailable");
    }

    return this.executeWriteCall("act", command.project, call, AF_ROUTES.act.mapResult);
  }
}
