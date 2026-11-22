import { randomUUID } from "node:crypto";
import { type AfOperationResult, AfStartReceipt } from "@codeden/contracts";
import { Hono } from "hono";
import { z } from "zod";
import { canonicalPath } from "../af/legacy-guard";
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
  type ProjectionReader,
} from "../af/routes-table";
import { badRequest, notFound, ServiceError } from "../services/errors";
import { errorResponse } from "./validate";

export type AfLogger = ((message: string) => void) | { readonly error: (message: string) => void };

export interface AfRouteDeps {
  af: AfInvokerLike;
  projection: ProjectionReader;
  hostId: string | (() => string | Promise<string>);
  homeDir: string;
  resolveProjectPath?: (projectId: string) => string | undefined | Promise<string | undefined>;
  testMode?: boolean;
  newRequestId?: () => string;
  newCardId?: () => string;
  onBackgroundError?: (op: string, error: unknown) => void;
  onAfterOp?: (op: string) => void;
  log?: AfLogger;
}

export type AfRouteResponse = AfOperationResult;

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

async function resolveCwd(
  cwdScope: AfCwdScope,
  input: Record<string, unknown>,
  deps: AfRouteDeps,
): Promise<string> {
  if (cwdScope === "home") return deps.homeDir;
  const project = input.project;
  if (typeof project !== "string" || project.length === 0) {
    throw badRequest("Missing project");
  }
  const projects = await deps.projection.getProjects();
  const matched = projects.find(
    (item) => item.id === project || canonicalPath(item.path) === canonicalPath(project),
  );
  if (matched) return matched.path;
  const fallback = deps.resolveProjectPath ? await deps.resolveProjectPath(project) : undefined;
  if (fallback) {
    const matchedFallback = projects.find(
      (item) => canonicalPath(item.path) === canonicalPath(fallback),
    );
    if (matchedFallback) return matchedFallback.path;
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

async function invokeUntilExit(invoke: AfInvokeFn, call: AfCall): Promise<AfRouteResponse> {
  const result = await invoke({ ...call, human: true });
  return {
    code: result.code,
    stdout: result.stdout,
    stderr: result.stderr,
    timedOut: result.timedOut,
  };
}

function invokeUntilRequestedLine(
  invoke: AfInvokeFn,
  call: AfCall,
  expected: AfStartTarget,
  onBackgroundFailure: (error: unknown) => void,
): Promise<AfRouteResponse> {
  return new Promise<AfRouteResponse>((resolve, reject) => {
    let httpSettled = false;

    const afPromise = Promise.resolve().then(() =>
      invoke({
        ...call,
        human: true,
        onLine: (line) => {
          call.onLine?.(line);
          if (httpSettled) return;
          const requested = parseRequestedLine(line, expected);
          if (!requested) return;
          httpSettled = true;
          resolve({
            code: 0,
            stdout: line,
            stderr: "",
            timedOut: false,
            ...requested,
          });
        },
      }),
    );

    afPromise.then(
      (result) => {
        if (!httpSettled) {
          httpSettled = true;
          if (result.code !== 0 || result.timedOut) {
            resolve(result);
            return;
          }
          for (const line of result.stdout.split("\n")) {
            const requested = parseRequestedLine(line, expected);
            if (requested) {
              resolve({ ...result, ...requested });
              return;
            }
          }
          reject(
            new ServiceError(
              502,
              "invalid_start_response",
              "af start did not confirm the requested run",
            ),
          );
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

const RESPONSE_EXECUTORS: Readonly<
  Record<
    AfResponseMode,
    (
      invoke: AfInvokeFn,
      call: AfCall,
      expected: AfStartTarget | undefined,
      onBackgroundFailure: (error: unknown) => void,
    ) => Promise<AfRouteResponse>
  >
> = Object.freeze({
  exit: (invoke, call) => invokeUntilExit(invoke, call),
  on_requested_line: (invoke, call, expected, onBackgroundFailure) => {
    if (!expected) throw new ServiceError(500, "missing_start_target", "Missing af start target");
    return invokeUntilRequestedLine(invoke, call, expected, onBackgroundFailure);
  },
});

export function afRoutes(deps: AfRouteDeps) {
  const invokeFn: AfInvokeFn =
    typeof deps.af === "function"
      ? deps.af
      : (call) => (deps.af as { readonly af: AfInvokeFn }).af(call);
  const logFn = deps.log ? (message: string) => writeLog(deps.log, message) : undefined;

  return new Hono()
    .onError((error, c) => errorResponse(error, c, logFn))
    .post("/af/:op", async (c) => {
      const op = c.req.param("op");
      if (!Object.hasOwn(AF_ROUTES, op)) {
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
      if (typeof inputRecord.project === "string") {
        const afProjects = await deps.projection.getProjects();
        const found =
          afProjects.find((p) => p.id === inputRecord.project) ??
          afProjects.find(
            (p) => canonicalPath(p.path) === canonicalPath(inputRecord.project as string),
          );
        if (found) {
          inputRecord.project = found.id;
        } else if (deps.resolveProjectPath) {
          const fallbackPath = await deps.resolveProjectPath(inputRecord.project as string);
          if (fallbackPath) {
            const foundByFallback = afProjects.find(
              (p) => canonicalPath(p.path) === canonicalPath(fallbackPath),
            );
            if (foundByFallback) {
              inputRecord.project = foundByFallback.id;
            }
          }
        }
      }
      const cwd = await resolveCwd(entry.cwdScope, inputRecord, deps);
      let expectedStartTarget: AfStartTarget | undefined;
      const ctx: AfBuildContext = {
        cwd,
        getHostId: async () => (typeof deps.hostId === "function" ? deps.hostId() : deps.hostId),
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
      };
      const call = await entry.buildCall(parsed.data, ctx);
      const responseBody = await RESPONSE_EXECUTORS[entry.responseMode](
        invokeFn,
        call,
        expectedStartTarget,
        (error) => notifyBackgroundError(deps, op, error),
      );
      deps.onAfterOp?.(op);
      return c.json(entry.mapResult?.(responseBody) ?? responseBody, 200);
    });
}
