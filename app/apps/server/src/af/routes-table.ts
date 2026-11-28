import {
  AfActionChoice,
  AfConditionalChoiceArgv,
  type AfOperationResult,
  AfTextDecisionArgv,
  afActionChoiceKey,
  afActionKey,
  normalizeAfModelValue,
} from "@codeden/contracts";
import type { z } from "zod";
import { isAfdeskBOff } from "../afdesk-flags";
import { badRequest, conflict, ServiceError } from "../services/errors";
import type { DiagnosticTargetRef } from "./diagnostics";
import { resolveStartProvider } from "./presets";
import type { AfBoardKit } from "./projection-types";
import {
  type ActInput,
  ActSchema,
  CardScopedSchema,
  GlobalHoldSchema,
  type HoldMode,
  HoldSchema,
  InstallSchema,
  MergeSchema,
  type PmStartInput,
  PmStartSchema,
  ProjectAddSchema,
  ProjectRemoveSchema,
  ProjectScopedSchema,
  RunScopedSchema,
  type StartInput,
  StartSchema,
  UuidSchema,
} from "./routes-schemas";
import { parseProjectAddOutput } from "./tools";

export interface AfCall {
  argv: string[];
  cwd: string;
  kind: "read" | "write";
  timeoutMs?: number;
  human?: boolean;
  onLine?: (line: string) => void;
  signal?: AbortSignal;
  stdin?: string;
}

export interface AfResult {
  code: number;
  stdout: string;
  stderr: string;
  timedOut: boolean;
}

export type AfInvokeFn = (call: AfCall) => Promise<AfResult>;
export type AfInvokerLike =
  | AfInvokeFn
  | { readonly af: AfInvokeFn; readonly resolveStateRoot?: () => Promise<string> };

export function toAfInvokeFn(invoker: AfInvokerLike): AfInvokeFn {
  return typeof invoker === "function" ? invoker : (call) => invoker.af(call);
}

export function invokeAf(invoker: AfInvokerLike, call: AfCall): Promise<AfResult> {
  return typeof invoker === "function" ? invoker(call) : invoker.af(call);
}

export interface ProjectedProject {
  id: string;
  path: string;
  kit?: AfBoardKit | null;
}

export interface BoardActionChoice {
  label?: string;
  argv: readonly string[];
}

export interface BoardAction {
  op: string;
  label?: string;
  rev?: number;
  delta?: string;
  decision?: string;
  question?: string;
  input?: string;
  argv?: readonly string[];
  choices?: readonly BoardActionChoice[];
}

export interface ProjectedRun {
  project?: string;
  run?: string;
  origin?: string | null;
  card_state?: string;
  desired?: string;
  actions?: readonly BoardAction[];
  row_json?: string;
  rowJson?: string;
  row?: { actions?: readonly BoardAction[] };
}

export interface ProjectionReader {
  isReady?(): boolean | "pending" | Promise<boolean | "pending">;
  getProjects(): readonly ProjectedProject[] | Promise<readonly ProjectedProject[]>;
  getRun(
    projectId: string,
    runId: string,
  ): ProjectedRun | null | undefined | Promise<ProjectedRun | null | undefined>;
  getRuns?(projectId?: string): readonly ProjectedRun[] | Promise<readonly ProjectedRun[]>;
}

export type AfCwdScope = "project" | "home";
export type AfCwdScopeResolver<TInput = unknown> = AfCwdScope | ((input: TInput) => AfCwdScope);
export type AfResponseMode = "on_requested_line" | "exit";

export interface AfStartTarget {
  requestId: string;
  origin: string;
}

export interface AfBuildContext {
  cwd: string;
  homeDir?: string;
  getHostId: () => Promise<string>;
  resolveStartTarget: (candidate: unknown, card: string | undefined) => AfStartTarget;
  readRunActions: (project: string, run: string) => Promise<readonly BoardAction[]>;
  resolvePreStartProvider?: (requested: string, cwd: string) => Promise<string>;
}

export interface AfRouteEntry<TInput = unknown> {
  readonly schema: z.ZodType<TInput>;
  readonly cwdScope: AfCwdScopeResolver<TInput>;
  readonly responseMode: AfResponseMode;
  readonly mapResult?: (result: AfOperationResult, call: AfCall) => AfOperationResult;
  readonly buildCall: (input: TInput, ctx: AfBuildContext) => AfCall | Promise<AfCall>;
  readonly diagnosticTarget?: (
    input: TInput,
    startTarget?: AfStartTarget,
    body?: AfOperationResult,
  ) => DiagnosticTargetRef | null;
}

const AF_WRITE_TIMEOUT_MS = 60_000;
const AF_START_TIMEOUT_MS = 600_000;
const AF_GLOBAL_HOLD_TIMEOUT_MS = 600_000;

const HOLD_MODE_FLAGS: Readonly<Record<HoldMode, string>> = Object.freeze({
  pause: "--pause",
  cancel: "--cancel",
  clear: "--clear",
});

function normalizeStartModelSpecs(rawModel: StartInput["model"]): {
  readonly entries: string[];
  readonly hadModelInput: boolean;
} {
  if (rawModel === undefined) return { entries: [], hadModelInput: false };
  const models = Array.isArray(rawModel) ? rawModel : [rawModel];
  const entries: string[] = [];
  for (const raw of models) {
    const trimmed = raw.trim();
    const eq = trimmed.indexOf("=");
    if (eq === -1) {
      if (normalizeAfModelValue(trimmed) === null) continue;
      entries.push(trimmed);
      continue;
    }
    const role = trimmed.slice(0, eq).trim();
    const normalized = normalizeAfModelValue(trimmed.slice(eq + 1));
    if (normalized === null) {
      if (role.length === 0) entries.push(trimmed);
      continue;
    }
    entries.push(`${role}=${normalized}`);
  }
  return { entries, hadModelInput: true };
}

function buildStartS2Args(input: StartInput | PmStartInput): string[] {
  const args: string[] = [];
  if (input.composition !== undefined) args.push("--composition", input.composition);
  if (input.route !== undefined) args.push("--route", input.route);
  if (input.flow !== undefined) args.push("--flow", input.flow);
  if (input.reason !== undefined) args.push("--reason", input.reason);
  if (input.spec !== undefined) args.push("--spec", input.spec);
  if (input.profile !== undefined) args.push("--profile", input.profile);
  const { entries: modelEntries, hadModelInput } = normalizeStartModelSpecs(input.model);
  const emittedModelRoles = new Set<string>();
  if (modelEntries.length > 0) {
    if (input.managed !== true) {
      throw badRequest(
        "Direct model is not supported for unmanaged af start; configure worker model and effort via a preset in presets.json",
        "af_preset_required",
      );
    }
    for (const model of modelEntries) {
      const eq = model.indexOf("=");
      if (eq <= 0) {
        throw badRequest(
          "Bare --model is not supported; use worker=<model> for managed runs or a preset in presets.json",
          "af_preset_required",
        );
      }
      emittedModelRoles.add(model.slice(0, eq));
      args.push("--model", model);
    }
  }
  if (input.effort !== undefined) {
    if (input.managed !== true || !hadModelInput) {
      throw badRequest(
        "Direct effort requires managed mode and --model; configure worker effort via a preset in presets.json",
        "af_effort_requires_model",
      );
    }
    const efforts = Array.isArray(input.effort) ? input.effort : [input.effort];
    for (const effort of efforts) {
      const trimmed = effort.trim();
      const eq = trimmed.indexOf("=");
      if (eq <= 0) {
        throw badRequest(
          "Bare --effort is not supported; use worker=<level> with --model worker=<model>",
          "af_effort_requires_model",
        );
      }
      const role = trimmed.slice(0, eq).trim();
      if (!emittedModelRoles.has(role)) continue;
      args.push("--effort", `${role}=${trimmed.slice(eq + 1).trim()}`);
    }
  }
  if (input.allowDirty === true) args.push("--allow-dirty");
  if (input.reuseExistingWorktree === true) args.push("--reuse-existing-worktree");
  if (input.noApproval === true) args.push("--no-approval");
  if (input.budget !== undefined) args.push("--budget", String(input.budget));
  if (input.managed === true) args.push("--managed");
  return args;
}

export function isValidArgv(argv: unknown): argv is readonly string[] {
  return (
    Array.isArray(argv) &&
    argv.length > 0 &&
    argv.every((item) => typeof item === "string" && item.length > 0)
  );
}

export function extractRunActions(run: ProjectedRun | null | undefined): readonly BoardAction[] {
  if (!run) return [];
  if (Array.isArray(run.actions)) return run.actions;
  if (run.row && Array.isArray(run.row.actions)) return run.row.actions;
  const raw = run.row_json ?? run.rowJson;
  if (typeof raw === "string" && raw.length > 0) {
    try {
      const parsed = JSON.parse(raw) as unknown;
      if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
        const actions = (parsed as { actions?: unknown }).actions;
        if (Array.isArray(actions)) return actions as BoardAction[];
      }
    } catch {
      return [];
    }
  }
  return [];
}

function resolveActionChoice(
  input: ActInput,
  choices: readonly unknown[],
): AfActionChoice | undefined {
  const selector = input.choice ?? input.text;
  const candidates = typeof selector === "number" ? [choices[selector]] : choices;
  for (const candidate of candidates) {
    const choice = AfActionChoice.safeParse(candidate);
    if (!choice.success || afActionChoiceKey(choice.data) !== input.choice_key) continue;
    if (typeof selector === "number" || choice.data.label === selector) return choice.data;
  }
}

export function resolveActionCall(
  input: ActInput,
  actions: readonly BoardAction[],
): Pick<AfCall, "argv" | "stdin"> {
  const action = actions[input.index];
  if (!action || action.op !== input.op || afActionKey(action) !== input.action_key) {
    throw conflict("Action is not available in projection", "action_unavailable");
  }
  if (input.op === "decide") {
    if (action.input === "text") {
      const parsed = AfTextDecisionArgv.safeParse(action.argv);
      if (
        input.text === undefined ||
        input.choice_key !== undefined ||
        !parsed.success ||
        !isValidArgv(parsed.data) ||
        parsed.data[5] !== input.run ||
        parsed.data[7] !== action.decision
      ) {
        throw conflict("Text action is not available in projection", "action_unavailable");
      }
      return { argv: parsed.data, stdin: input.text };
    }
    if (!Array.isArray(action.choices)) {
      throw conflict("Action choices are not available in projection", "action_unavailable");
    }
    const matched = resolveActionChoice(input, action.choices);
    const parsed = AfConditionalChoiceArgv.safeParse(matched?.argv);
    if (!parsed.success || parsed.data[5] !== input.run || parsed.data[10] !== action.decision) {
      throw conflict("Action choice is not available in projection", "action_unavailable");
    }
    return { argv: parsed.data };
  }
  if (!isValidArgv(action.argv)) {
    throw conflict("Action argv is not available in projection", "action_unavailable");
  }
  return { argv: [...action.argv] };
}

function mapActionResult(result: AfOperationResult, call: AfCall): AfOperationResult {
  if (
    !result.timedOut &&
    result.code === 2 &&
    result.stderr.split(/\r?\n/, 1)[0] === "af: action_unavailable: decision already answered" &&
    ((call.stdin !== undefined && call.argv.at(-1) === "--text-stdin") ||
      AfConditionalChoiceArgv.safeParse(call.argv).success)
  ) {
    throw conflict("Action is no longer available", "action_unavailable");
  }
  return result;
}

function defineRoute<TSchema extends z.ZodType>(entry: {
  readonly schema: TSchema;
  readonly cwdScope: AfCwdScopeResolver<z.infer<TSchema>>;
  readonly responseMode: AfResponseMode;
  readonly mapResult?: AfRouteEntry["mapResult"];
  readonly buildCall: (input: z.infer<TSchema>, ctx: AfBuildContext) => AfCall | Promise<AfCall>;
  readonly diagnosticTarget?: (
    input: z.infer<TSchema>,
    startTarget?: AfStartTarget,
    body?: AfOperationResult,
  ) => DiagnosticTargetRef | null;
}): AfRouteEntry {
  return Object.freeze({
    schema: entry.schema,
    cwdScope: entry.cwdScope as AfCwdScopeResolver,
    responseMode: entry.responseMode,
    mapResult: entry.mapResult,
    buildCall: entry.buildCall as (input: unknown, ctx: AfBuildContext) => AfCall | Promise<AfCall>,
    diagnosticTarget: entry.diagnosticTarget as AfRouteEntry["diagnosticTarget"],
  });
}

function runScopedRoute(
  buildArgv: (run: string) => string[],
  diagnosticTarget?: AfRouteEntry<z.infer<typeof RunScopedSchema>>["diagnosticTarget"],
): AfRouteEntry {
  return defineRoute({
    schema: RunScopedSchema,
    cwdScope: "project",
    responseMode: "exit",
    buildCall: (input, ctx) => ({
      argv: buildArgv(input.run),
      cwd: ctx.cwd,
      kind: "write",
      timeoutMs: AF_WRITE_TIMEOUT_MS,
    }),
    diagnosticTarget,
  });
}

function cardScopedRoute(buildArgv: (card: string) => string[]): AfRouteEntry {
  return defineRoute({
    schema: CardScopedSchema,
    cwdScope: "project",
    responseMode: "exit",
    buildCall: (input, ctx) => ({
      argv: buildArgv(input.card),
      cwd: ctx.cwd,
      kind: "write",
      timeoutMs: AF_WRITE_TIMEOUT_MS,
    }),
  });
}

async function buildStartCall(
  input: StartInput | PmStartInput,
  ctx: AfBuildContext,
  human?: boolean,
): Promise<AfCall> {
  const initial = resolveStartProvider(input.provider, ctx.homeDir);
  let resolved = initial;
  if (!isAfdeskBOff() && ctx.resolvePreStartProvider) {
    const candidate = await ctx.resolvePreStartProvider(initial.provider, ctx.cwd);
    if (candidate !== initial.provider && (candidate === "claude" || candidate === "codex")) {
      resolved = resolveStartProvider(candidate, ctx.homeDir);
    }
  }
  const { requestId, origin } = ctx.resolveStartTarget(input.request_id, input.card);
  const hostId = await ctx.getHostId();
  if (!hostId || hostId.startsWith("-") || /[\s\0\p{Cc}]/u.test(hostId)) {
    throw new ServiceError(500, "missing_host_id", "Host ID is unavailable");
  }
  const execArgFlags = resolved.execArgs.flatMap((arg) => ["--exec-arg", arg]);
  return {
    argv: [
      "start",
      "--request-id",
      requestId,
      "--origin",
      origin,
      "--host",
      hostId,
      "--title",
      input.title,
      "--provider",
      resolved.provider,
      ...execArgFlags,
      ...buildStartS2Args(input),
      input.task,
    ],
    cwd: ctx.cwd,
    kind: "write",
    timeoutMs: AF_START_TIMEOUT_MS,
    ...(human !== undefined ? { human } : {}),
  };
}

const ROUTE_DEFINITIONS = {
  start: defineRoute({
    schema: StartSchema,
    cwdScope: "project",
    responseMode: "on_requested_line",
    buildCall: (input, ctx) => buildStartCall(input, ctx),
  }),
  abort: defineRoute({
    schema: CardScopedSchema.or(ProjectScopedSchema.extend({ request_id: UuidSchema })),
    cwdScope: "project",
    responseMode: "exit",
    buildCall: (input, ctx) => ({
      argv:
        "request_id" in input
          ? ["abort", "--request", input.request_id]
          : ["abort", "--origin", `card:${input.card}`],
      cwd: ctx.cwd,
      kind: "write",
      timeoutMs: AF_WRITE_TIMEOUT_MS,
    }),
    diagnosticTarget: (input) =>
      "request_id" in input
        ? { projectId: input.project, requestId: input.request_id }
        : { projectId: input.project, origin: `card:${input.card}` },
  }),
  "abort-run": runScopedRoute(
    (run) => ["abort", "--run", run],
    (input) => ({ projectId: input.project, runId: input.run }),
  ),
  pause: runScopedRoute((run) => ["pause", "--run", run]),
  resume: runScopedRoute((run) => ["resume", "--run", run]),
  act: defineRoute({
    schema: ActSchema,
    cwdScope: "project",
    responseMode: "exit",
    mapResult: mapActionResult,
    buildCall: async (input, ctx) => {
      const actions = await ctx.readRunActions(input.project, input.run);
      return {
        ...resolveActionCall(input, actions),
        cwd: ctx.cwd,
        kind: "write",
        timeoutMs: AF_WRITE_TIMEOUT_MS,
      };
    },
  }),
  reconcile: runScopedRoute((run) => ["reconcile", "--run", run]),
  close: runScopedRoute((run) => ["reconcile", "--run", run, "--end-workers"]),
  gc: runScopedRoute((run) => ["gc", "--run", run]),
  publish: runScopedRoute((run) => ["publish", "--run", run]),
  hold: defineRoute({
    schema: HoldSchema,
    cwdScope: "project",
    responseMode: "exit",
    buildCall: (input, ctx) => ({
      argv: ["hold", HOLD_MODE_FLAGS[input.mode]],
      cwd: ctx.cwd,
      kind: "write",
      timeoutMs: AF_WRITE_TIMEOUT_MS,
    }),
  }),
  "hold-global": defineRoute({
    schema: GlobalHoldSchema,
    cwdScope: "home",
    responseMode: "exit",
    buildCall: (input, ctx) => ({
      argv: ["hold", "--global", HOLD_MODE_FLAGS[input.mode]],
      cwd: ctx.cwd,
      kind: "write",
      timeoutMs: AF_GLOBAL_HOLD_TIMEOUT_MS,
    }),
  }),
  claim: cardScopedRoute((card) => ["host", "claim", "--origin", `card:${card}`]),
  "project-add": defineRoute({
    schema: ProjectAddSchema,
    cwdScope: "home",
    responseMode: "exit",
    mapResult: (result) => {
      if (result.timedOut || result.code !== 0) return result;
      try {
        const registration = parseProjectAddOutput(result);
        return registration.ok ? { ...result, registration } : result;
      } catch (error) {
        throw new ServiceError(
          502,
          "invalid_project_add_output",
          error instanceof Error ? error.message : String(error),
        );
      }
    },
    buildCall: (input, ctx) => ({
      argv: ["project", "add", input.path],
      cwd: ctx.cwd,
      kind: "write",
      timeoutMs: AF_WRITE_TIMEOUT_MS,
    }),
  }),
  "project-remove": defineRoute({
    schema: ProjectRemoveSchema,
    cwdScope: "home",
    responseMode: "exit",
    buildCall: (input, ctx) => ({
      argv: ["project", "remove", input.id],
      cwd: ctx.cwd,
      kind: "write",
      timeoutMs: AF_WRITE_TIMEOUT_MS,
    }),
  }),
  install: defineRoute({
    schema: InstallSchema,
    cwdScope: (input) => ("path" in input ? "home" : "project"),
    responseMode: "exit",
    buildCall: (input, ctx) => ({
      argv:
        "path" in input
          ? ["install", "--root", input.path, "--remove-v1-registrations"]
          : ["install", "--root", ctx.cwd],
      cwd: ctx.cwd,
      kind: "write",
      timeoutMs: AF_WRITE_TIMEOUT_MS,
    }),
  }),
  merge: defineRoute({
    schema: MergeSchema,
    cwdScope: "project",
    responseMode: "exit",
    buildCall: (input, ctx) => ({
      argv: ["merge", "--run", input.run, "--expect", input.expect],
      cwd: ctx.cwd,
      kind: "write",
      timeoutMs: AF_WRITE_TIMEOUT_MS,
    }),
  }),
} as const;

export type AfOp = keyof typeof ROUTE_DEFINITIONS;
export const AF_ROUTES: Readonly<Record<AfOp, AfRouteEntry>> = Object.freeze(ROUTE_DEFINITIONS);

export const AF_PM_ROUTES = Object.freeze({
  start: defineRoute({
    schema: PmStartSchema,
    cwdScope: "project",
    responseMode: "on_requested_line",
    buildCall: (input, ctx) => buildStartCall(input, ctx, false),
  }),
  status: defineRoute({
    schema: ProjectScopedSchema,
    cwdScope: "project",
    responseMode: "exit",
    buildCall: (_input, ctx) => ({
      argv: ["status", "--board"],
      cwd: ctx.cwd,
      kind: "read",
      human: false,
    }),
  }),
});
