import { z } from "zod";
import { badRequest, conflict, ServiceError } from "../services/errors";

export interface AfCall {
  argv: string[];
  cwd: string;
  kind: "read" | "write";
  timeoutMs?: number;
  human?: boolean;
  onLine?: (line: string) => void;
}

export interface AfResult {
  code: number;
  stdout: string;
  stderr: string;
  timedOut: boolean;
}

export type AfInvoker = (call: AfCall) => Promise<AfResult>;

export interface ProjectedProject {
  id: string;
  path: string;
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
  argv?: readonly string[];
  choices?: readonly BoardActionChoice[];
}

export interface ProjectedRun {
  project?: string;
  run?: string;
  actions?: readonly BoardAction[];
  row_json?: string;
  rowJson?: string;
  row?: { actions?: readonly BoardAction[] };
}

export interface ProjectionReader {
  getProjects(): readonly ProjectedProject[] | Promise<readonly ProjectedProject[]>;
  getRun(
    projectId: string,
    runId: string,
  ): ProjectedRun | null | undefined | Promise<ProjectedRun | null | undefined>;
}

export type AfCwdScope = "project" | "home";
export type AfResponseMode = "on_requested_line" | "exit";

export interface AfBuildContext {
  cwd: string;
  getHostId: () => Promise<string>;
  testMode: boolean;
  newRequestId: () => string;
  newCardId: () => string;
  readRunActions: (project: string, run: string) => Promise<readonly BoardAction[]>;
}

export interface AfRouteEntry<TInput = unknown> {
  readonly schema: z.ZodType<TInput>;
  readonly cwdScope: AfCwdScope;
  readonly responseMode: AfResponseMode;
  readonly buildCall: (input: TInput, ctx: AfBuildContext) => AfCall | Promise<AfCall>;
}

const AF_WRITE_TIMEOUT_MS = 60_000;
const AF_START_TIMEOUT_MS = 600_000;

const SafeIdSchema = z.string().regex(/^[A-Za-z0-9][A-Za-z0-9_.-]{0,127}$/);
const CardIdSchema = z.string().regex(/^[A-Za-z0-9_-]{1,64}$/);
const UuidSchema = z
  .string()
  .regex(/^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$/);
const NonEmptyTextSchema = z.string().refine((v) => v.trim().length > 0 && !v.includes("\0"));
const SafeNonFlagTextSchema = z
  .string()
  .refine((v) => v.trim().length > 0 && !v.trimStart().startsWith("-") && !v.includes("\0"));

const ProviderSchema = z.enum(["claude", "codex"]);
const HoldModeSchema = z.enum(["pause", "cancel", "clear"]);
const ActOpSchema = z.enum(["approve", "spec_approve", "spec_confirm", "decide"]);

const HOLD_MODE_FLAGS: Readonly<Record<z.infer<typeof HoldModeSchema>, string>> = Object.freeze({
  pause: "--pause",
  cancel: "--cancel",
  clear: "--clear",
});

const ProjectScopedSchema = z
  .object({
    project: SafeIdSchema,
  })
  .strict();

const RunScopedSchema = z
  .object({
    project: SafeIdSchema,
    run: SafeIdSchema,
  })
  .strict();

const CardScopedSchema = z
  .object({
    project: SafeIdSchema,
    card: CardIdSchema,
  })
  .strict();

const HoldSchema = z
  .object({
    project: SafeIdSchema,
    mode: HoldModeSchema,
  })
  .strict();

const ProjectAddSchema = z
  .object({
    path: SafeNonFlagTextSchema,
  })
  .strict();

const ProjectRemoveSchema = z
  .object({
    id: SafeIdSchema,
  })
  .strict();

const StartSchema = z
  .object({
    project: SafeIdSchema,
    card: CardIdSchema.optional(),
    request_id: z.unknown().optional(),
    title: NonEmptyTextSchema,
    provider: ProviderSchema,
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
  .superRefine((val, ctx) => {
    if (val.composition !== undefined && val.flow !== undefined) {
      ctx.addIssue({
        code: "custom",
        message: "composition and flow are mutually exclusive",
      });
    }
    if (val.route !== undefined && val.composition === undefined) {
      ctx.addIssue({
        code: "custom",
        message: "route requires composition",
      });
    }
    if ((val.flow !== undefined) !== (val.reason !== undefined)) {
      ctx.addIssue({
        code: "custom",
        message: "flow and reason must be provided together",
      });
    }
  });

const ActSchema = z
  .object({
    project: SafeIdSchema,
    run: SafeIdSchema,
    op: ActOpSchema,
    index: z.number().int().nonnegative(),
    choice: z.union([z.number().int().nonnegative(), NonEmptyTextSchema]).optional(),
    text: NonEmptyTextSchema.optional(),
  })
  .strict()
  .superRefine((val, ctx) => {
    if (val.op === "decide") {
      const hasChoice = val.choice !== undefined;
      const hasText = val.text !== undefined;
      if (hasChoice === hasText) {
        ctx.addIssue({
          code: "custom",
          message: "decide requires exactly one of choice or text",
        });
      }
      return;
    }
    if (val.choice !== undefined || val.text !== undefined) {
      ctx.addIssue({
        code: "custom",
        message: "choice and text are only valid for decide",
      });
    }
  });

function buildStartS2Args(input: z.infer<typeof StartSchema>): string[] {
  const args: string[] = [];
  if (input.composition !== undefined) args.push("--composition", input.composition);
  if (input.route !== undefined) args.push("--route", input.route);
  if (input.flow !== undefined) args.push("--flow", input.flow);
  if (input.reason !== undefined) args.push("--reason", input.reason);
  if (input.spec !== undefined) args.push("--spec", input.spec);
  if (input.profile !== undefined) args.push("--profile", input.profile);
  if (input.model !== undefined) {
    const models = Array.isArray(input.model) ? input.model : [input.model];
    for (const model of models) {
      args.push("--model", model);
    }
  }
  if (input.allowDirty === true) args.push("--allow-dirty");
  if (input.reuseExistingWorktree === true) args.push("--reuse-existing-worktree");
  if (input.noApproval === true) args.push("--no-approval");
  if (input.budget !== undefined) args.push("--budget", String(input.budget));
  if (input.managed === true) args.push("--managed");
  return args;
}

function isValidArgv(argv: unknown): argv is readonly string[] {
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

function isValidChoice(choice: unknown): choice is BoardActionChoice {
  return (
    Boolean(choice) &&
    typeof choice === "object" &&
    !Array.isArray(choice) &&
    isValidArgv((choice as { argv?: unknown }).argv)
  );
}

function findChoiceByLabel(
  choices: readonly unknown[],
  label: string | undefined,
): BoardActionChoice | undefined {
  if (label === undefined) return undefined;
  for (const item of choices) {
    if (
      item &&
      typeof item === "object" &&
      !Array.isArray(item) &&
      (item as { label?: unknown }).label === label &&
      isValidChoice(item)
    ) {
      return item;
    }
  }
  return undefined;
}

function resolveActionArgv(
  input: z.infer<typeof ActSchema>,
  actions: readonly BoardAction[],
): string[] {
  const action = actions[input.index];
  if (!action || typeof action !== "object" || Array.isArray(action) || action.op !== input.op) {
    throw conflict("Action is not available in projection", "action_unavailable");
  }
  if (input.op === "decide") {
    if (!Array.isArray(action.choices)) {
      throw conflict("Action choices are not available in projection", "action_unavailable");
    }
    const choices: readonly unknown[] = action.choices;
    if (typeof input.choice === "number") {
      const matched = choices[input.choice];
      if (!isValidChoice(matched)) {
        throw conflict("Action choice is not available in projection", "action_unavailable");
      }
      return [...matched.argv];
    }
    const targetLabel = typeof input.choice === "string" ? input.choice : input.text;
    const matched = findChoiceByLabel(choices, targetLabel);
    if (!matched) {
      throw conflict("Action choice is not available in projection", "action_unavailable");
    }
    return [...matched.argv];
  }
  if (!isValidArgv(action.argv)) {
    throw conflict("Action is not available in projection", "action_unavailable");
  }
  return [...action.argv];
}

function defineRoute<TSchema extends z.ZodType>(entry: {
  readonly schema: TSchema;
  readonly cwdScope: AfCwdScope;
  readonly responseMode: AfResponseMode;
  readonly buildCall: (input: z.infer<TSchema>, ctx: AfBuildContext) => AfCall | Promise<AfCall>;
}): AfRouteEntry {
  return Object.freeze({
    schema: entry.schema,
    cwdScope: entry.cwdScope,
    responseMode: entry.responseMode,
    buildCall: (rawInput: unknown, ctx: AfBuildContext) => {
      const validated = entry.schema.parse(rawInput);
      return entry.buildCall(validated, ctx);
    },
  });
}

function runScopedRoute(buildArgv: (run: string) => string[]): AfRouteEntry {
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

const ROUTE_DEFINITIONS = {
  start: defineRoute({
    schema: StartSchema,
    cwdScope: "project",
    responseMode: "on_requested_line",
    buildCall: async (input, ctx) => {
      let requestId: string;
      if (ctx.testMode && input.request_id !== undefined) {
        const parsedReqId = UuidSchema.safeParse(input.request_id);
        if (!parsedReqId.success) {
          throw badRequest("Invalid request_id UUID");
        }
        requestId = parsedReqId.data;
      } else {
        requestId = ctx.newRequestId();
      }
      const hostId = await ctx.getHostId();
      if (!hostId || hostId.startsWith("-") || /[\s\0\p{Cc}]/u.test(hostId)) {
        throw new ServiceError(500, "missing_host_id", "Host ID is unavailable");
      }
      const card = input.card ?? ctx.newCardId();
      return {
        argv: [
          "start",
          "--request-id",
          requestId,
          "--origin",
          `card:${card}`,
          "--host",
          hostId,
          "--title",
          input.title,
          "--provider",
          input.provider,
          ...buildStartS2Args(input),
          input.task,
        ],
        cwd: ctx.cwd,
        kind: "write",
        timeoutMs: AF_START_TIMEOUT_MS,
      };
    },
  }),
  abort: cardScopedRoute((card) => ["abort", "--origin", `card:${card}`]),
  "abort-run": runScopedRoute((run) => ["abort", "--run", run]),
  pause: runScopedRoute((run) => ["pause", "--run", run]),
  resume: runScopedRoute((run) => ["resume", "--run", run]),
  act: defineRoute({
    schema: ActSchema,
    cwdScope: "project",
    responseMode: "exit",
    buildCall: async (input, ctx) => {
      const actions = await ctx.readRunActions(input.project, input.run);
      return {
        argv: resolveActionArgv(input, actions),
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
  claim: cardScopedRoute((card) => ["host", "claim", "--origin", `card:${card}`]),
  "project-add": defineRoute({
    schema: ProjectAddSchema,
    cwdScope: "home",
    responseMode: "exit",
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
    schema: ProjectScopedSchema,
    cwdScope: "project",
    responseMode: "exit",
    buildCall: (input, ctx) => ({
      argv: ["install", "--project", input.project],
      cwd: ctx.cwd,
      kind: "write",
      timeoutMs: AF_WRITE_TIMEOUT_MS,
    }),
  }),
} as const;

export type AfOp = keyof typeof ROUTE_DEFINITIONS;
export const AF_ROUTES: Readonly<Record<AfOp, AfRouteEntry>> = Object.freeze(ROUTE_DEFINITIONS);
