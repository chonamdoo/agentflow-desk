import { existsSync } from "node:fs";
import { isAbsolute } from "node:path";
import { type AfUnregisteredScope, AfUnregisteredScopeSchema } from "@codeden/contracts";
import { z } from "zod";
import type { ProjectionDb } from "./projection-db";
import type { AfInvokeFn } from "./routes-table";

const CoreUnregisteredLiveScopeSchema = z.object({
  run: z.string().min(1),
  scope: z.string().optional(),
  populated: z.boolean().optional(),
});

const DoctorCheckSchema = z.object({
  id: z.string(),
  severity: z.string().optional(),
  subject: z.string().optional(),
  message: z.string().optional(),
});

const ContainmentSchema = z.enum(["landlock", "seatbelt", "none"]);

const PositiveIntNullableSchema = z.number().int().positive().nullable().optional();

const DoctorDiagnosticsSchema = z.object({
  doctor: z
    .object({
      landlock_abi: PositiveIntNullableSchema,
      landlockAbi: PositiveIntNullableSchema,
      scope: z
        .object({
          grade: z.string().optional(),
          containment: ContainmentSchema.optional(),
          root: z.string().nullable().optional(),
          landlock_abi: PositiveIntNullableSchema,
          landlockAbi: PositiveIntNullableSchema,
        })
        .optional(),
      recovery: z.object({ timer: z.boolean() }).optional(),
      checks: z.array(DoctorCheckSchema).optional(),
      unregistered_scopes: z.array(AfUnregisteredScopeSchema).optional(),
      unregistered: z.array(AfUnregisteredScopeSchema).optional(),
      unregistered_live_scopes: z.array(CoreUnregisteredLiveScopeSchema).optional(),
    })
    .optional(),
  global: z
    .object({
      unregistered_scopes: z.array(AfUnregisteredScopeSchema).optional(),
      unregistered: z.array(AfUnregisteredScopeSchema).optional(),
      unregistered_live_scopes: z.array(CoreUnregisteredLiveScopeSchema).optional(),
    })
    .optional(),
});

type Containment = z.infer<typeof ContainmentSchema>;

export interface DoctorScopeSnapshot {
  grade?: string;
  containment?: Containment;
  root?: string | null;
  landlockAbi?: number | null;
  timer?: boolean;
  unregistered_scopes?: AfUnregisteredScope[];
}

const LIVE_SCOPE_MESSAGE_RE = /live scope \(([^)]+)\)/;

function normalizeCoreLiveScope(
  entry: z.infer<typeof CoreUnregisteredLiveScopeSchema>,
): AfUnregisteredScope {
  const leaf = entry.scope && entry.scope.length > 0 ? entry.scope : `run-${entry.run}`;
  return {
    leaf,
    path: null,
    run: entry.run,
    supervisor_alive: entry.populated === true,
  };
}

function extractCheckUnregisteredScopes(
  checks: readonly z.infer<typeof DoctorCheckSchema>[] | undefined,
): AfUnregisteredScope[] {
  if (!checks) return [];
  const items: AfUnregisteredScope[] = [];
  for (const check of checks) {
    if (check.id !== "scope.unregistered_live_scopes") continue;
    const run = check.subject?.trim();
    if (!run) continue;
    const scopeDir = check.message ? LIVE_SCOPE_MESSAGE_RE.exec(check.message)?.[1]?.trim() : "";
    const leaf = scopeDir && scopeDir.length > 0 ? scopeDir : `run-${run}`;
    items.push({
      leaf,
      path: null,
      run,
      supervisor_alive: true,
    });
  }
  return items;
}

function dedupeUnregisteredScopes(items: readonly AfUnregisteredScope[]): AfUnregisteredScope[] {
  const seen = new Set<string>();
  const out: AfUnregisteredScope[] = [];
  for (const item of items) {
    if (seen.has(item.leaf)) continue;
    seen.add(item.leaf);
    out.push(item);
  }
  return out;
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
    const { doctor, global } = parsed.data;
    if (!doctor && !global) return undefined;
    const scope = doctor?.scope;
    const recovery = doctor?.recovery;
    const unregisteredScopes = dedupeUnregisteredScopes([
      ...(doctor?.unregistered_scopes ?? []),
      ...(doctor?.unregistered ?? []),
      ...(doctor?.unregistered_live_scopes ?? []).map(normalizeCoreLiveScope),
      ...extractCheckUnregisteredScopes(doctor?.checks),
      ...(global?.unregistered_scopes ?? []),
      ...(global?.unregistered ?? []),
      ...(global?.unregistered_live_scopes ?? []).map(normalizeCoreLiveScope),
    ]);
    const landlockAbi =
      scope?.landlock_abi ?? scope?.landlockAbi ?? doctor?.landlock_abi ?? doctor?.landlockAbi;
    return {
      ...(scope?.grade !== undefined ? { grade: scope.grade } : {}),
      ...(scope?.containment !== undefined ? { containment: scope.containment } : {}),
      ...(scope?.root !== undefined ? { root: scope.root } : {}),
      ...(landlockAbi !== undefined ? { landlockAbi } : {}),
      ...(recovery?.timer !== undefined ? { timer: recovery.timer } : {}),
      ...(unregisteredScopes.length > 0 ? { unregistered_scopes: unregisteredScopes } : {}),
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
