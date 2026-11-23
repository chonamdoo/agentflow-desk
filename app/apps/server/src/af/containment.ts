import { existsSync } from "node:fs";
import { isAbsolute } from "node:path";
import { z } from "zod";
import type { ProjectionDb } from "./projection-db";
import type { AfInvokeFn } from "./routes-table";

const DoctorContainment = z.object({
  doctor: z.object({ scope: z.object({ containment: z.enum(["landlock", "none"]) }) }),
});
type Containment = z.infer<typeof DoctorContainment>["doctor"]["scope"]["containment"];
const DOCTOR_TIMEOUT_MS = 5000;

async function readContainment(
  invoke: AfInvokeFn,
  cwd: string,
  scanSignal: AbortSignal,
): Promise<Containment | undefined> {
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
    const parsed = DoctorContainment.safeParse(JSON.parse(result.stdout));
    if (parsed.success) return parsed.data.doctor.scope.containment;
  } catch {
    return undefined;
  } finally {
    clearTimeout(timer);
    signal.removeEventListener("abort", onAbort);
  }
}

export function createContainmentReader(invoke: AfInvokeFn) {
  let cached: Containment | undefined;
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
        const containment = await readContainment(invoke, path, scan.signal);
        if (containment !== undefined) {
          cached = containment;
          return containment;
        }
      }
      if (!scan.signal.aborted) retryAfter = Date.now() + 10_000;
    })().finally(() => {
      activeScan = undefined;
      inFlight = undefined;
    });
    return inFlight;
  };
  return { refresh, cached: () => cached, cancel: () => activeScan?.abort() };
}
