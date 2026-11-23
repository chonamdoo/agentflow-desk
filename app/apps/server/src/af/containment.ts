import { existsSync } from "node:fs";
import { isAbsolute } from "node:path";
import { type AfUnregisteredScope, AfUnregisteredScopeSchema } from "@codeden/contracts";
import { z } from "zod";
import type { ProjectionDb } from "./projection-db";
import type { AfInvokeFn } from "./routes-table";

const DoctorDiagnosticsSchema = z.object({
  doctor: z.object({
    scope: z.object({
      grade: z.string().optional(),
      containment: z.enum(["landlock", "none"]),
      root: z.string().nullable().optional(),
    }),
    recovery: z.object({ timer: z.boolean() }).optional(),
    unregistered_scopes: z.array(AfUnregisteredScopeSchema).optional(),
    unregistered: z.array(AfUnregisteredScopeSchema).optional(),
  }),
});

type Containment = z.infer<typeof DoctorDiagnosticsSchema>["doctor"]["scope"]["containment"];

export interface DoctorScopeSnapshot {
  grade?: string;
  containment: Containment;
  root?: string | null;
  timer?: boolean;
  unregistered_scopes?: AfUnregisteredScope[];
}

const DOCTOR_TIMEOUT_MS = 5000;
const DEFAULT_DOCTOR_TTL_MS = 30_000;

async function readDoctorDiagnostics(
  invoke: AfInvokeFn,
  cwd: string,
  argv: string[],
  scanSignal: AbortSignal,
): Promise<DoctorScopeSnapshot | undefined> {
  const deadline = new AbortController();
  const signal = AbortSignal.any([scanSignal, deadline.signal]);
  if (signal.aborted) return;
  const aborted = Promise.withResolvers<undefined>();
  const onAbort = () => aborted.resolve(undefined);
  signal.addEventListener("abort", onAbort, { once: true });
  const timer = setTimeout(() => deadline.abort(), DOCTOR_TIMEOUT_MS);
  timer.unref();
  try {
    const result = await Promise.race([
      invoke({ argv, cwd, kind: "read", timeoutMs: DOCTOR_TIMEOUT_MS, signal }),
      aborted.promise,
    ]);
    if (!result || signal.aborted || result.timedOut || (result.code !== 0 && result.code !== 1)) {
      return;
    }
    const parsed = DoctorDiagnosticsSchema.safeParse(JSON.parse(result.stdout));
    if (!parsed.success) return undefined;
    const { scope, recovery, unregistered_scopes, unregistered } = parsed.data.doctor;
    const unregisteredScopes = unregistered_scopes ?? unregistered;
    return {
      ...(scope.grade !== undefined ? { grade: scope.grade } : {}),
      containment: scope.containment,
      ...(scope.root !== undefined ? { root: scope.root } : {}),
      ...(recovery?.timer !== undefined ? { timer: recovery.timer } : {}),
      ...(unregisteredScopes && unregisteredScopes.length > 0
        ? { unregistered_scopes: unregisteredScopes }
        : {}),
    };
  } catch {
    return undefined;
  } finally {
    clearTimeout(timer);
    signal.removeEventListener("abort", onAbort);
  }
}

export interface ContainmentReaderOptions {
  readonly fallbackCwd?: string;
  readonly ttlMs?: number;
}

export function createContainmentReader(invoke: AfInvokeFn, opts: ContainmentReaderOptions = {}) {
  const ttlMs = opts.ttlMs ?? DEFAULT_DOCTOR_TTL_MS;
  let cached: DoctorScopeSnapshot | undefined;
  let cachedAt = 0;
  let inFlight: Promise<Containment | undefined> | undefined;
  let activeScan: AbortController | undefined;
  let retryAfter = 0;
  const refresh = async (projection: ProjectionDb) => {
    if (!projection.isInitialized()) return;
    if (cached !== undefined && Date.now() - cachedAt < ttlMs) return;
    if (inFlight) return inFlight;
    if (Date.now() < retryAfter) return;
    const projectPaths = projection
      .getProjects()
      .map((project) => project.path)
      .filter((path) => isAbsolute(path) && existsSync(path));
    const targets: Array<{ cwd: string; argv: string[] }> =
      projectPaths.length > 0
        ? projectPaths.map((cwd) => ({ cwd, argv: ["doctor"] }))
        : opts.fallbackCwd && isAbsolute(opts.fallbackCwd) && existsSync(opts.fallbackCwd)
          ? [{ cwd: opts.fallbackCwd, argv: ["doctor", "--all"] }]
          : [];
    if (targets.length === 0) return;
    const scan = new AbortController();
    activeScan = scan;
    inFlight = (async () => {
      for (const target of targets) {
        if (scan.signal.aborted) return;
        const diagnostics = await readDoctorDiagnostics(
          invoke,
          target.cwd,
          target.argv,
          scan.signal,
        );
        if (diagnostics !== undefined) {
          cached = diagnostics;
          cachedAt = Date.now();
          return diagnostics.containment;
        }
      }
      if (!scan.signal.aborted) retryAfter = Date.now() + 10_000;
    })().finally(() => {
      activeScan = undefined;
      inFlight = undefined;
    });
    return inFlight;
  };
  const invalidate = () => {
    cachedAt = 0;
    retryAfter = 0;
  };
  return {
    refresh,
    invalidate,
    cached: () => cached?.containment,
    diagnostics: () => cached,
    cancel: () => activeScan?.abort(),
  };
}
