import { randomUUID } from "node:crypto";
import { Hono } from "hono";
import { z } from "zod";
import {
  AF_ROUTES,
  type AfBuildContext,
  type AfCall,
  type AfCwdScope,
  type AfInvoker,
  type AfOp,
  type AfResponseMode,
  extractRunActions,
  type ProjectionReader,
} from "../af/routes-table";
import { badRequest, notFound } from "../services/errors";
import { errorResponse } from "./validate";

export interface AfRouteDeps {
  af: AfInvoker;
  projection: ProjectionReader;
  hostId: string | (() => string | Promise<string>);
  homeDir: string;
  resolveProjectPath?: (projectId: string) => string | undefined | Promise<string | undefined>;
  testMode?: boolean;
  newRequestId?: () => string;
  newCardId?: () => string;
  onBackgroundError?: (op: string, error: unknown) => void;
  log?: (message: string) => void;
}

export interface AfRouteResponse {
  code: number;
  stdout: string;
  stderr: string;
  timedOut: boolean;
  requested?: string;
  origin?: string;
  run?: string;
}

interface RequestedLine {
  requested: string;
  origin?: string;
  run?: string;
}

function parseRequestedLine(line: string): RequestedLine | null {
  const trimmed = line.trim();
  if (!trimmed.startsWith("{")) return null;
  let parsed: unknown;
  try {
    parsed = JSON.parse(trimmed);
  } catch {
    return null;
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return null;
  const record = parsed as Record<string, unknown>;
  if (typeof record.requested !== "string" || record.requested.length === 0) return null;
  return {
    requested: record.requested,
    origin: typeof record.origin === "string" ? record.origin : undefined,
    run: typeof record.run === "string" ? record.run : undefined,
  };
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
  const matched = projects.find((item) => item.id === project);
  if (matched) return matched.path;
  const fallback = deps.resolveProjectPath ? await deps.resolveProjectPath(project) : undefined;
  if (fallback) return fallback;
  throw notFound(`Unknown project: ${project}`, "project_not_found");
}

async function invokeUntilExit(invoke: AfInvoker, call: AfCall): Promise<AfRouteResponse> {
  const result = await invoke({ ...call, human: true });
  return {
    code: result.code,
    stdout: result.stdout,
    stderr: result.stderr,
    timedOut: result.timedOut,
  };
}

function notifyBackgroundError(
  onBackgroundError: ((error: unknown) => void) | undefined,
  log: ((message: string) => void) | undefined,
  error: unknown,
): void {
  if (!onBackgroundError) return;
  try {
    onBackgroundError(error);
  } catch (notifyErr) {
    log?.(
      `af background error callback failed: ${
        notifyErr instanceof Error ? notifyErr.message : String(notifyErr)
      }`,
    );
  }
}

function invokeUntilRequestedLine(
  invoke: AfInvoker,
  call: AfCall,
  onBackgroundError?: (error: unknown) => void,
  log?: (message: string) => void,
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
          const requested = parseRequestedLine(line);
          if (!requested) return;
          httpSettled = true;
          resolve({
            code: 0,
            stdout: line,
            stderr: "",
            timedOut: false,
            requested: requested.requested,
            origin: requested.origin,
            run: requested.run,
          });
        },
      }),
    );

    afPromise.then(
      (result) => {
        if (!httpSettled) {
          httpSettled = true;
          resolve({
            code: result.code,
            stdout: result.stdout,
            stderr: result.stderr,
            timedOut: result.timedOut,
          });
          return;
        }
        if (result.code !== 0 || result.timedOut) {
          notifyBackgroundError(
            onBackgroundError,
            log,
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
        notifyBackgroundError(onBackgroundError, log, error);
      },
    );
  });
}

const RESPONSE_EXECUTORS: Readonly<
  Record<
    AfResponseMode,
    (
      invoke: AfInvoker,
      call: AfCall,
      onBackgroundError?: (error: unknown) => void,
      log?: (message: string) => void,
    ) => Promise<AfRouteResponse>
  >
> = Object.freeze({
  exit: (invoke, call) => invokeUntilExit(invoke, call),
  on_requested_line: (invoke, call, onBackgroundError, log) =>
    invokeUntilRequestedLine(invoke, call, onBackgroundError, log),
});

export function afRoutes(deps: AfRouteDeps) {
  return new Hono()
    .onError((error, c) => errorResponse(error, c, deps.log))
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
      const cwd = await resolveCwd(entry.cwdScope, inputRecord, deps);
      const ctx: AfBuildContext = {
        cwd,
        getHostId: async () => (typeof deps.hostId === "function" ? deps.hostId() : deps.hostId),
        testMode: deps.testMode === true,
        newRequestId: deps.newRequestId ?? randomUUID,
        newCardId: deps.newCardId ?? randomUUID,
        readRunActions: async (project, run) =>
          extractRunActions(await deps.projection.getRun(project, run)),
      };
      const call = await entry.buildCall(parsed.data, ctx);
      const responseBody = await RESPONSE_EXECUTORS[entry.responseMode](
        deps.af,
        call,
        (error) => {
          deps.onBackgroundError?.(op, error);
        },
        deps.log,
      );
      return c.json(responseBody, 200);
    });
}
