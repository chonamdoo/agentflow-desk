import { existsSync } from "node:fs";
import { isAbsolute } from "node:path";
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
  }),
});

type Containment = z.infer<typeof DoctorDiagnosticsSchema>["doctor"]["scope"]["containment"];

export interface DoctorScopeSnapshot {
  grade?: string;
  containment: Containment;
  root?: string | null;
  timer?: boolean;
}

const DOCTOR_TIMEOUT_MS = 5000;

async function readDoctorDiagnostics(
  invoke: AfInvokeFn,
  cwd: string,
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
      invoke({ argv: ["doctor"], cwd, kind: "read", timeoutMs: DOCTOR_TIMEOUT_MS, signal }),
      aborted.promise,
    ]);
    if (!result || signal.aborted || result.timedOut || (result.code !== 0 && result.code !== 1)) {
      return;
    }
    const parsed = DoctorDiagnosticsSchema.safeParse(JSON.parse(result.stdout));
    if (!parsed.success) return undefined;
    const { scope, recovery } = parsed.data.doctor;
    return {
      ...(scope.grade !== undefined ? { grade: scope.grade } : {}),
      containment: scope.containment,
      ...(scope.root !== undefined ? { root: scope.root } : {}),
      ...(recovery?.timer !== undefined ? { timer: recovery.timer } : {}),
    };
  } catch {
    return undefined;
  } finally {
    clearTimeout(timer);
    signal.removeEventListener("abort", onAbort);
  }
}

export function createContainmentReader(invoke: AfInvokeFn) {
  let cached: DoctorScopeSnapshot | undefined;
  let inFlight: Promise<Containment | undefined> | undefined;
  let activeScan: AbortController | undefined;
  let retryAfter = 0;
  const refresh = async (projection: ProjectionDb) => {
    if (!projection.isInitialized() || cached !== undefined) return;
    if (inFlight) return inFlight;
    if (Date.now() < retryAfter) return;
    const paths = projection
      .getProjects()
      .map((project) => project.path)
      .filter((path) => isAbsolute(path) && existsSync(path));
    if (paths.length === 0) return;
    const scan = new AbortController();
    activeScan = scan;
    inFlight = (async () => {
      for (const path of paths) {
        if (scan.signal.aborted) return;
        const diagnostics = await readDoctorDiagnostics(invoke, path, scan.signal);
        if (diagnostics !== undefined) {
          cached = diagnostics;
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
  return {
    refresh,
    cached: () => cached?.containment,
    diagnostics: () => cached,
    cancel: () => activeScan?.abort(),
  };
}
