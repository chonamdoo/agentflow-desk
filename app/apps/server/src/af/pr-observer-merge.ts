import { backoffUntil, type CardPollState, type PollOutcome } from "./pr-observer-state";
import { type AfInvokerLike, invokeAf } from "./routes-table";

const AF_WRITE_TIMEOUT_MS = 60_000;

export class PrObserverMerge {
  private readonly activeRuns = new Set<string>();

  constructor(
    private readonly invoker: AfInvokerLike,
    private readonly pollIntervalMs: number,
    private readonly now: () => number,
    private readonly log?: (message: string) => void,
    private readonly onMergeRefused?: (state: CardPollState) => void,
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
      const result = await invokeAf(this.invoker, {
        argv: ["merge", "--run", state.run, "--observed"],
        cwd,
        kind: "write",
        human: false,
        timeoutMs: AF_WRITE_TIMEOUT_MS,
        signal,
      });
      signal.throwIfAborted();
      if (!result.timedOut && result.code === 2) {
        if (state.requestUrl === requestUrl) {
          state.etag = undefined;
          state.mergedEtag = null;
          state.observedMergePending = false;
          this.resetBackoff(state);
          const detail = (result.stderr || result.stdout || "refused").trim();
          this.log?.(
            `Observed merge refused for ${state.project}/${state.run} (code=2): ${detail}`,
          );
          this.onMergeRefused?.(state);
        }
        return "polled";
      }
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
