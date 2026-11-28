import { randomUUID } from "node:crypto";
import {
  AF_COMPOSITION_MAX_BYTES,
  AfCheckCompositionRequest,
  AfCompositionProjectId,
  type AfOperationResult,
  AfSaveCompositionRequest,
  AfStartReceipt,
  utf8ByteLength,
} from "@codeden/contracts";
import { Hono } from "hono";
import { z } from "zod";
import {
  checkCompositionDraft,
  CompositionConflictError,
  deleteCustomComposition,
  getProjectComposition,
  listProjectCompositions,
  saveCustomComposition,
} from "../af/compositions";
import type { AfDiagnosticsTracker } from "../af/diagnostics";
import { canonicalPath } from "../af/legacy-guard";
import type { AfBoardKit } from "../af/projection-types";
import { UuidSchema } from "../af/routes-schemas";
import {
  AF_ROUTES,
  type AfBuildContext,
  type AfCall,
  type AfCwdScope,
  type AfInvokeFn,
  type AfInvokerLike,
  type AfOp,
  type AfResponseMode,
  type AfStartTarget,
  extractRunActions,
  type ProjectedRun,
  type ProjectionReader,
  toAfInvokeFn,
} from "../af/routes-table";
import { classifyAfStartRefusal } from "../af/tools";
import { badRequest, notFound, ServiceError } from "../services/errors";
import { errorResponse } from "./validate";

export type AfLogger = ((message: string) => void) | { readonly error: (message: string) => void };

export interface AfRouteDeps {
  af: AfInvokerLike;
  projection: ProjectionReader;
  hostId?: string | (() => string | Promise<string>);
  enabledOps?: ReadonlySet<AfOp>;
  homeDir: string;
  resolveProjectPath?: (projectId: string) => string | undefined | Promise<string | undefined>;
  testMode?: boolean;
  newRequestId?: () => string;
  newCardId?: () => string;
  onBackgroundError?: (op: string, error: unknown) => void;
  onAfterOp?: (
    op: string,
    context?: {
      readonly input: Readonly<Record<string, unknown>>;
      readonly code: number | null;
      readonly timedOut: boolean;
    },
  ) => void | Promise<void>;
  diagnostics?: AfDiagnosticsTracker;
  resolvePreStartProvider?: (requested: string, cwd: string) => Promise<string>;
  log?: AfLogger;
}

export type AfRouteResponse = AfOperationResult;

export type AfExecutionOutcome =
  | { readonly status: 200; readonly body: AfRouteResponse }
  | {
      readonly status: 409 | 422 | 502 | 504;
      readonly body: AfRouteResponse & {
        readonly error: { readonly code: string; readonly message: string };
      };
    };

function writeLog(logger: AfLogger | undefined, message: string): void {
  if (!logger) return;
  if (typeof logger === "function") {
    logger(message);
    return;
  }
  logger.error(message);
}

function parseRequestedLine(line: string, expected: AfStartTarget): AfStartReceipt | null {
  const trimmed = line.trim();
  if (!trimmed.startsWith("{")) return null;
  let parsed: unknown;
  try {
    parsed = JSON.parse(trimmed);
  } catch {
    return null;
  }
  const receipt = AfStartReceipt.safeParse(parsed);
  if (
    !receipt.success ||
    receipt.data.requested !== expected.requestId ||
    receipt.data.origin !== expected.origin
  ) {
    return null;
  }
  return receipt.data;
}

async function resolveProjectTarget(
  cwdScope: AfCwdScope,
  input: Record<string, unknown>,
  deps: AfRouteDeps,
): Promise<string> {
  if (cwdScope === "home") return deps.homeDir;
  const project = input.project;
  if (typeof project !== "string" || project.length === 0) {
    throw badRequest("Missing project");
  }
  const ready = await deps.projection.isReady?.();
  if (ready === "pending") throw notFound(`Unknown project: ${project}`, "project_not_found");
  if (ready === false) {
    throw new ServiceError(503, "projection_unavailable", "af board projection is unavailable");
  }
  const projects = await deps.projection.getProjects();
  const matched =
    projects.find((item) => item.id === project) ??
    projects.find((item) => canonicalPath(item.path) === canonicalPath(project));
  if (matched) {
    input.project = matched.id;
    return matched.path;
  }
  const fallback = deps.resolveProjectPath ? await deps.resolveProjectPath(project) : undefined;
  if (fallback) {
    const ownedByAnother = projects.some(
      (item) => canonicalPath(item.path) === canonicalPath(fallback),
    );
    if (ownedByAnother) {
      throw notFound(`Unknown project: ${project}`, "project_not_found");
    }
    return fallback;
  }
  throw notFound(`Unknown project: ${project}`, "project_not_found");
}

function notifyBackgroundError(
  deps: Pick<AfRouteDeps, "onBackgroundError" | "log">,
  op: string,
  error: unknown,
): void {
  const detail = error instanceof Error ? (error.stack ?? error.message) : String(error);
  if (deps.onBackgroundError) {
    try {
      deps.onBackgroundError(op, error);
    } catch (notifyErr) {
      const notifyMsg = notifyErr instanceof Error ? notifyErr.message : String(notifyErr);
      writeLog(deps.log, `af background error callback failed for ${op}: ${notifyMsg}`);
    }
    return;
  }
  writeLog(deps.log, `af background call failed for ${op}: ${detail}`);
}

async function invokeUntilExit(invoke: AfInvokeFn, call: AfCall): Promise<AfExecutionOutcome> {
  const result = await invoke({ ...call, human: call.human ?? true });
  return {
    status: 200,
    body: {
      code: result.code,
      stdout: result.stdout,
      stderr: result.stderr,
      timedOut: result.timedOut,
    },
  };
}

function invokeUntilRequestedLine(
  invoke: AfInvokeFn,
  call: AfCall,
  expected: AfStartTarget,
  onBackgroundFailure: (error: unknown) => void,
): Promise<AfExecutionOutcome> {
  return new Promise<AfExecutionOutcome>((resolve, reject) => {
    let httpSettled = false;

    const afPromise = Promise.resolve().then(() =>
      invoke({
        ...call,
        human: call.human ?? true,
        onLine: (line) => {
          call.onLine?.(line);
          if (httpSettled) return;
          const requested = parseRequestedLine(line, expected);
          if (!requested) return;
          httpSettled = true;
          resolve({
            status: 200,
            body: {
              code: 0,
              stdout: line,
              stderr: "",
              timedOut: false,
              ...requested,
            },
          });
        },
      }),
    );

    afPromise.then(
      (result) => {
        if (!httpSettled) {
          httpSettled = true;
          if (result.timedOut) {
            const detail = (result.stderr || result.stdout).trim();
            resolve({
              status: 504,
              body: {
                error: {
                  code: "af_start_timeout",
                  message: detail
                    ? `af start timed out (exit ${result.code}): ${detail}`
                    : `af start timed out (exit ${result.code})`,
                },
                code: result.code,
                stdout: result.stdout,
                stderr: result.stderr,
                timedOut: true,
              },
            });
            return;
          }
          if (result.code !== 0) {
            const detail = (result.stderr || result.stdout).trim();
            const refusal = classifyAfStartRefusal(result);
            if (refusal) {
              resolve({
                status: refusal.status,
                body: {
                  error: {
                    code: refusal.diagnostic.code,
                    message: detail || `af start refused (${refusal.diagnostic.code})`,
                  },
                  code: result.code,
                  stdout: result.stdout,
                  stderr: result.stderr,
                  timedOut: false,
                  diagnostic: refusal.diagnostic,
                },
              });
              return;
            }
            resolve({
              status: 502,
              body: {
                error: {
                  code: "af_start_failed",
                  message: detail
                    ? `af start failed (exit ${result.code}): ${detail}`
                    : `af start failed with exit code ${result.code}`,
                },
                code: result.code,
                stdout: result.stdout,
                stderr: result.stderr,
                timedOut: false,
              },
            });
            return;
          }
          for (const line of result.stdout.split("\n")) {
            const requested = parseRequestedLine(line, expected);
            if (requested) {
              resolve({ status: 200, body: { ...result, ...requested } });
              return;
            }
          }
          const detail = result.stderr.trim();
          resolve({
            status: 502,
            body: {
              error: {
                code: "invalid_start_response",
                message: detail
                  ? `af start did not confirm the requested run (exit ${result.code}): ${detail}`
                  : `af start did not confirm the requested run (exit ${result.code})`,
              },
              code: result.code,
              stdout: result.stdout,
              stderr: result.stderr,
              timedOut: false,
            },
          });
          return;
        }
        if (result.code !== 0 || result.timedOut) {
          onBackgroundFailure(
            new Error(
              `af background call exited with code=${result.code} timedOut=${String(result.timedOut)}`,
            ),
          );
        }
      },
      (error: unknown) => {
        if (!httpSettled) {
          httpSettled = true;
          reject(error);
          return;
        }
        onBackgroundFailure(error);
      },
    );
  });
}

export const RESPONSE_EXECUTORS: Readonly<
  Record<
    AfResponseMode,
    (
      invoke: AfInvokeFn,
      call: AfCall,
      expected: AfStartTarget | undefined,
      onBackgroundFailure: (error: unknown) => void,
    ) => Promise<AfExecutionOutcome>
  >
> = Object.freeze({
  exit: (invoke, call) => invokeUntilExit(invoke, call),
  on_requested_line: (invoke, call, expected, onBackgroundFailure) => {
    if (!expected) throw new ServiceError(500, "missing_start_target", "Missing af start target");
    return invokeUntilRequestedLine(invoke, call, expected, onBackgroundFailure);
  },
});

async function resolveProjectContext(
  projectParam: string | undefined,
  deps: AfRouteDeps,
): Promise<{
  readonly projectId: string;
  readonly projectRoot: string;
  readonly projectedKit: AfBoardKit | null | undefined;
  readonly projectedRuns: readonly ProjectedRun[] | null | undefined;
}> {
  const parsedProject = AfCompositionProjectId.safeParse(projectParam);
  if (!parsedProject.success) {
    throw badRequest("Missing or invalid project parameter");
  }
  const project = parsedProject.data;
  const ready = await deps.projection.isReady?.();
  if (ready === "pending") throw notFound(`Unknown project: ${project}`, "project_not_found");
  if (ready === false) {
    throw new ServiceError(503, "projection_unavailable", "af board projection is unavailable");
  }
  const projects = await deps.projection.getProjects();
  const matched =
    projects.find((item) => item.id === project) ??
    projects.find((item) => canonicalPath(item.path) === canonicalPath(project));
  if (matched) {
    const projectedRuns = deps.projection.getRuns
      ? await deps.projection.getRuns(matched.id)
      : undefined;
    return {
      projectId: matched.id,
      projectRoot: matched.path,
      projectedKit: matched.kit,
      projectedRuns,
    };
  }
  const fallback = deps.resolveProjectPath ? await deps.resolveProjectPath(project) : undefined;
  if (fallback) {
    const ownedByAnother = projects.some(
      (item) => canonicalPath(item.path) === canonicalPath(fallback),
    );
    if (ownedByAnother) {
      throw notFound(`Unknown project: ${project}`, "project_not_found");
    }
    return {
      projectId: project,
      projectRoot: fallback,
      projectedKit: undefined,
      projectedRuns: undefined,
    };
  }
  throw notFound(`Unknown project: ${project}`, "project_not_found");
}

function assertRawYamlSize(rawBody: Record<string, unknown>): void {
  if (typeof rawBody.yaml === "string" && utf8ByteLength(rawBody.yaml) > AF_COMPOSITION_MAX_BYTES) {
    throw new ServiceError(
      413,
      "composition_too_large",
      `Composition YAML exceeds maximum size of ${AF_COMPOSITION_MAX_BYTES} bytes`,
    );
  }
}

export function afCompositionsRoutes(deps: AfRouteDeps) {
  const invokeFn = toAfInvokeFn(deps.af);
  const logFn = deps.log ? (message: string) => writeLog(deps.log, message) : undefined;

  return new Hono()
    .onError((error, c) => errorResponse(error, c, logFn))
    .get("/", async (c) => {
      const target = await resolveProjectContext(c.req.query("project"), deps);
      const list = await listProjectCompositions({ ...target, invoke: invokeFn });
      return c.json(list, 200);
    })
    .post("/check", async (c) => {
      const rawBody: unknown = await c.req.json().catch(() => undefined);
      if (!rawBody || typeof rawBody !== "object" || Array.isArray(rawBody)) {
        throw badRequest("Expected a JSON object");
      }
      assertRawYamlSize(rawBody as Record<string, unknown>);
      const parsed = AfCheckCompositionRequest.safeParse(rawBody);
      if (!parsed.success) {
        throw badRequest(z.prettifyError(parsed.error));
      }
      const target = await resolveProjectContext(parsed.data.project, deps);
      const checked = await checkCompositionDraft({
        projectRoot: target.projectRoot,
        yaml: parsed.data.yaml,
        invoke: invokeFn,
      });
      return c.json(checked, 200);
    })
    .get("/:id", async (c) => {
      const target = await resolveProjectContext(c.req.query("project"), deps);
      const detail = await getProjectComposition({ ...target, invoke: invokeFn }, c.req.param("id"));
      return c.json(detail, 200);
    })
    .put("/:id", async (c) => {
      const rawBody: unknown = await c.req.json().catch(() => undefined);
      if (!rawBody || typeof rawBody !== "object" || Array.isArray(rawBody)) {
        throw badRequest("Expected a JSON object");
      }
      assertRawYamlSize(rawBody as Record<string, unknown>);
      const parsed = AfSaveCompositionRequest.safeParse(rawBody);
      if (!parsed.success) {
        throw badRequest(z.prettifyError(parsed.error));
      }
      const target = await resolveProjectContext(parsed.data.project, deps);
      try {
        const saved = await saveCustomComposition({
          projectRoot: target.projectRoot,
          id: c.req.param("id"),
          yaml: parsed.data.yaml,
          expectedSha256: parsed.data.expectedSha256,
          invoke: invokeFn,
        });
        return c.json(saved, 200);
      } catch (error) {
        if (error instanceof CompositionConflictError) {
          return c.json(
            {
              error: { code: error.code, message: error.message },
              currentSha256: error.currentSha256,
            },
            409,
          );
        }
        throw error;
      }
    })
    .delete("/:id", async (c) => {
      const target = await resolveProjectContext(c.req.query("project"), deps);
      const deleted = await deleteCustomComposition({
        projectRoot: target.projectRoot,
        id: c.req.param("id"),
      });
      return c.json(deleted, 200);
    });
}

export function afRoutes(deps: AfRouteDeps) {
  const invokeFn = toAfInvokeFn(deps.af);
  const logFn = deps.log ? (message: string) => writeLog(deps.log, message) : undefined;

  return new Hono()
    .onError((error, c) => errorResponse(error, c, logFn))
    .post("/af/:op", async (c) => {
      const op = c.req.param("op");
      if (!Object.hasOwn(AF_ROUTES, op) || (deps.enabledOps && !deps.enabledOps.has(op as AfOp))) {
        throw notFound(`Unknown af operation: ${op}`, "unknown_af_op");
      }
      const entry = AF_ROUTES[op as AfOp];
      const rawBody: unknown = await c.req.json().catch(() => undefined);
      if (!rawBody || typeof rawBody !== "object" || Array.isArray(rawBody)) {
        throw badRequest("Expected a JSON object");
      }
      const parsed = entry.schema.safeParse(rawBody);
      if (!parsed.success) {
        throw badRequest(z.prettifyError(parsed.error));
      }
      const inputRecord = parsed.data as Record<string, unknown>;
      const resolvedScope =
        typeof entry.cwdScope === "function" ? entry.cwdScope(parsed.data) : entry.cwdScope;
      const cwd = await resolveProjectTarget(resolvedScope, inputRecord, deps);
      let expectedStartTarget: AfStartTarget | undefined;
      const ctx: AfBuildContext = {
        cwd,
        homeDir: deps.homeDir,
        getHostId: async () =>
          typeof deps.hostId === "function" ? deps.hostId() : (deps.hostId ?? ""),
        resolveStartTarget: (candidate, card) => {
          let resolved: string;
          if (deps.testMode === true && candidate !== undefined) {
            const parsedReqId = UuidSchema.safeParse(candidate);
            if (!parsedReqId.success) {
              throw badRequest("Invalid request_id UUID");
            }
            resolved = parsedReqId.data;
          } else {
            resolved = (deps.newRequestId ?? randomUUID)();
          }
          expectedStartTarget = {
            requestId: resolved,
            origin: `card:${card ?? (deps.newCardId ?? randomUUID)()}`,
          };
          return expectedStartTarget;
        },
        readRunActions: async (project, run) => {
          try {
            return extractRunActions(await deps.projection.getRun(project, run));
          } catch (error) {
            const detail = error instanceof Error ? error.message : String(error);
            writeLog(deps.log, `projection getRun failed for ${project}/${run}: ${detail}`);
            return [];
          }
        },
        resolvePreStartProvider: deps.resolvePreStartProvider,
      };
      const call = await entry.buildCall(parsed.data, ctx);
      const preTarget =
        deps.diagnostics?.isEnabled() && entry.diagnosticTarget
          ? entry.diagnosticTarget(parsed.data, expectedStartTarget)
          : null;
      const press = preTarget ? deps.diagnostics?.recordButtonPress(preTarget, op) : null;
      const executed = await RESPONSE_EXECUTORS[entry.responseMode](
        invokeFn,
        call,
        expectedStartTarget,
        (error) => notifyBackgroundError(deps, op, error),
      );
      if (deps.diagnostics?.isEnabled() && entry.diagnosticTarget) {
        const postTarget = entry.diagnosticTarget(parsed.data, expectedStartTarget, executed.body);
        if (postTarget) {
          deps.diagnostics.recordAfCommandResult(postTarget, {
            op,
            code: executed.body.code,
            timedOut: executed.body.timedOut,
            buttonPressedMono: press?.buttonPressedMono ?? null,
          });
        }
      }
      if (executed.status !== 200) {
        return c.json(executed.body, executed.status);
      }
      const body = entry.mapResult?.(executed.body, call) ?? executed.body;
      await deps.onAfterOp?.(op, {
        input: inputRecord,
        code: executed.body.code,
        timedOut: executed.body.timedOut,
      });
      return c.json(body, 200);
    });
}
