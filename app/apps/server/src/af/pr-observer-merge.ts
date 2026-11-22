import { backoffUntil, type CardPollState, type PollOutcome } from "./pr-observer-state";
import type { AfInvokerLike } from "./routes-table";

const AF_WRITE_TIMEOUT_MS = 60_000;

export class PrObserverMerge {
  private readonly activeRuns = new Set<string>();

  constructor(
    private readonly invoker: AfInvokerLike,
    private readonly pollIntervalMs: number,
    private readonly now: () => number,
    private readonly log?: (message: string) => void,
  ) {}

  resetBackoff(state: CardPollState): void {
    state.afConsecutiveFailures = 0;
    state.afBackoffUntil = undefined;
  }

  async record(state: CardPollState, cwd: string, signal: AbortSignal): Promise<PollOutcome> {
    const key = state.compositeKey;
    if (this.activeRuns.has(key) || this.now() < (state.afBackoffUntil ?? 0)) return "polled";
    const requestUrl = state.requestUrl;
    this.activeRuns.add(key);
    try {
      const call = {
        argv: ["merge", "--run", state.run, "--observed"],
        cwd,
        kind: "write" as const,
        human: false,
        timeoutMs: AF_WRITE_TIMEOUT_MS,
        signal,
      };
      const invoker = this.invoker;
      const result = await (typeof invoker === "function" ? invoker(call) : invoker.af(call));
      signal.throwIfAborted();
      if (result.code !== 0 || result.timedOut) {
        throw new Error(`af merge exited with code=${result.code} timedOut=${result.timedOut}`);
      }
      if (state.requestUrl === requestUrl) {
        state.observedMergePending = false;
        this.resetBackoff(state);
      }
      return "merged";
    } catch (error) {
      if (signal.aborted) return "skipped";
      if (state.requestUrl === requestUrl && state.observedMergePending) {
        state.afBackoffUntil = backoffUntil(
          this.now(),
          this.pollIntervalMs,
          state.afConsecutiveFailures,
        );
        state.afConsecutiveFailures += 1;
        this.log?.(
          `Observed merge failed for ${state.project}/${state.run}: ${error instanceof Error ? error.message : String(error)}`,
        );
      }
      return "polled";
    } finally {
      this.activeRuns.delete(key);
    }
  }
}
