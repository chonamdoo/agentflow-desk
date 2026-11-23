import { tmpdir } from "node:os";
import type { ProjectionDb } from "./projection-db";
import type { AfInvokeFn } from "./routes-table";

export interface AfQueueLoopDeps {
  readonly db: ProjectionDb;
  readonly invoker: { readonly af: AfInvokeFn };
  readonly localHostId?: string | (() => string | Promise<string>);
  readonly getHostId?: () => Promise<string>;
  readonly intervalMs?: number;
  readonly log?: (message: string) => void;
}

export interface AfQueueTickResult {
  readonly startedRequestIds: string[];
  readonly atCapacityRequestIds: string[];
  readonly busyRequestIds: string[];
  readonly skippedRequestIds: string[];
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function isSafeCliArgToken(value: unknown): value is string {
  return (
    typeof value === "string" &&
    value.length > 0 &&
    !value.startsWith("-") &&
    !/[\s\0\p{Cc}]/u.test(value)
  );
}

function validateStartArgs(raw: unknown): readonly string[] | null {
  if (raw === undefined || raw === null) return [];
  if (!Array.isArray(raw)) return null;
  for (const item of raw) {
    if (typeof item !== "string" || item.includes("\0")) return null;
  }
  return raw as readonly string[];
}

export class AfQueueLoop {
  private readonly shutdown = new AbortController();
  private readonly inFlightRequests = new Set<string>();
  private inFlightTick: Promise<AfQueueTickResult> | undefined;
  private timer: ReturnType<typeof setInterval> | undefined;
  private cachedHostId: string | undefined;

  constructor(private readonly deps: AfQueueLoopDeps) {}

  start(): void {
    if (this.timer || this.shutdown.signal.aborted) return;
    const intervalMs = this.deps.intervalMs ?? 5_000;
    this.timer = setInterval(() => {
      void this.tick();
    }, intervalMs);
    this.timer.unref?.();
    void this.tick();
  }

  async stop(): Promise<void> {
    if (this.timer) {
      clearInterval(this.timer);
      this.timer = undefined;
    }
    this.shutdown.abort();
    await this.inFlightTick?.catch(() => undefined);
  }

  async tick(): Promise<AfQueueTickResult> {
    if (this.inFlightTick || this.shutdown.signal.aborted) {
      return {
        startedRequestIds: [],
        atCapacityRequestIds: [],
        busyRequestIds: [],
        skippedRequestIds: [],
      };
    }
    this.inFlightTick = this.doTick();
    try {
      return await this.inFlightTick;
    } finally {
      this.inFlightTick = undefined;
    }
  }

  private async doTick(): Promise<AfQueueTickResult> {
    const startedRequestIds: string[] = [];
    const atCapacityRequestIds: string[] = [];
    const busyRequestIds: string[] = [];
    const skippedRequestIds: string[] = [];

    if (!this.deps.db.isInitialized()) {
      return { startedRequestIds, atCapacityRequestIds, busyRequestIds, skippedRequestIds };
    }

    const hostId = await this.resolveLocalHostId();
    if (!isSafeCliArgToken(hostId) || this.shutdown.signal.aborted) {
      return { startedRequestIds, atCapacityRequestIds, busyRequestIds, skippedRequestIds };
    }

    const projects = this.deps.db.getProjects();
    for (const project of projects) {
      if (this.shutdown.signal.aborted) break;
      const boardMeta = this.deps.db.getBoardMeta(project.id);
      const requests = boardMeta?.requests ?? [];
      for (const req of requests) {
        if (this.shutdown.signal.aborted) break;
        const startArgs = validateStartArgs(req.start_args);
        if (
          req.state !== "queued" ||
          req.refused ||
          req.host !== hostId ||
          !isSafeCliArgToken(req.request_id) ||
          !isSafeCliArgToken(req.origin) ||
          !startArgs
        ) {
          continue;
        }
        if (this.inFlightRequests.has(req.request_id)) {
          skippedRequestIds.push(req.request_id);
          continue;
        }

        this.inFlightRequests.add(req.request_id);
        try {
          const res = await this.deps.invoker.af({
            argv: [
              "start",
              "--request-id",
              req.request_id,
              "--origin",
              req.origin,
              "--host",
              hostId,
              ...startArgs,
            ],
            cwd: project.path,
            kind: "write",
            human: false,
            timeoutMs: 60_000,
            signal: this.shutdown.signal,
          });
          if (res.code === 0) {
            startedRequestIds.push(req.request_id);
          } else if (res.code === 2) {
            atCapacityRequestIds.push(req.request_id);
          } else if (res.code === 3) {
            busyRequestIds.push(req.request_id);
          } else {
            skippedRequestIds.push(req.request_id);
            this.deps.log?.(
              `queue loop: request ${req.request_id} exited ${res.code}${res.stderr ? `: ${res.stderr.trim()}` : ""}`,
            );
          }
        } catch (error) {
          skippedRequestIds.push(req.request_id);
          this.deps.log?.(`queue loop: request ${req.request_id} failed: ${errorMessage(error)}`);
        } finally {
          this.inFlightRequests.delete(req.request_id);
        }
      }
    }

    return { startedRequestIds, atCapacityRequestIds, busyRequestIds, skippedRequestIds };
  }

  private async resolveLocalHostId(): Promise<string | null> {
    if (typeof this.deps.localHostId === "string" && this.deps.localHostId.length > 0) {
      return this.deps.localHostId;
    }
    if (typeof this.deps.localHostId === "function") {
      try {
        const resolved = await this.deps.localHostId();
        return resolved.length > 0 ? resolved : null;
      } catch (error) {
        this.deps.log?.(`queue loop: failed to resolve host id: ${errorMessage(error)}`);
        return null;
      }
    }
    if (this.deps.getHostId) {
      try {
        const resolved = await this.deps.getHostId();
        return resolved.length > 0 ? resolved : null;
      } catch (error) {
        this.deps.log?.(`queue loop: failed to resolve host id: ${errorMessage(error)}`);
        return null;
      }
    }
    if (this.cachedHostId) return this.cachedHostId;
    try {
      const res = await this.deps.invoker.af({
        argv: ["host", "id"],
        kind: "read",
        cwd: tmpdir(),
        signal: this.shutdown.signal,
      });
      if (res.code === 0) {
        const trimmed = res.stdout.trim();
        if (trimmed.length > 0) {
          this.cachedHostId = trimmed;
          return trimmed;
        }
      }
    } catch (error) {
      this.deps.log?.(`queue loop: failed to read host id: ${errorMessage(error)}`);
    }
    return null;
  }
}
