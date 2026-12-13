import type { AfCard, AfRun } from "@codeden/contracts";

const COMPLETION_CARD_STATES = new Set(["DONE", "READY_TO_MERGE", "MERGED"]);

export interface AuthoritativeBoardState {
  readonly displayState: string;
  readonly runDoneConfirmed: boolean;
  readonly unverifiedCompletionClaim: boolean;
  readonly claimedState: string | null;
}

function fallbackNonDoneState(matchingRun?: AfRun): string {
  if (matchingRun?.desired === "aborted") {
    return (matchingRun.cleanup?.pending?.length ?? 0) > 0 ? "ABORTING" : "CANCELLED";
  }
  if (matchingRun?.desired === "paused" || matchingRun?.desired === "held") {
    return "PAUSED";
  }
  if (matchingRun?.waiting && matchingRun.waiting.kind !== "none") {
    return "NEEDS_YOU";
  }
  return "WORKING";
}

export function resolveAuthoritativeCardState(
  card: Pick<AfCard, "card_state" | "run">,
  matchingRun?: AfRun,
): AuthoritativeBoardState {
  const rawState = card.card_state.toUpperCase();
  const isCompletionClaim = COMPLETION_CARD_STATES.has(rawState);

  if (matchingRun) {
    const runDoneConfirmed = matchingRun.desired === "done";
    if (isCompletionClaim && !runDoneConfirmed) {
      return {
        displayState: fallbackNonDoneState(matchingRun),
        runDoneConfirmed: false,
        unverifiedCompletionClaim: true,
        claimedState: rawState,
      };
    }
    return {
      displayState: card.card_state,
      runDoneConfirmed,
      unverifiedCompletionClaim: false,
      claimedState: null,
    };
  }

  if (rawState === "DONE") {
    return {
      displayState: "WORKING",
      runDoneConfirmed: false,
      unverifiedCompletionClaim: true,
      claimedState: rawState,
    };
  }

  return {
    displayState: card.card_state,
    runDoneConfirmed: false,
    unverifiedCompletionClaim: false,
    claimedState: null,
  };
}

export function resolveAuthoritativeRunState(run: AfRun): AuthoritativeBoardState {
  return resolveAuthoritativeCardState({ card_state: run.card_state, run: run.run }, run);
}
