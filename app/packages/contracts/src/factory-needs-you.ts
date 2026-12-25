import { z } from "zod";
import { MAX_FACTORY_FIX_ATTEMPTS } from "./checks";
import type { FactoryItemStage } from "./factory-api";
import type { FactoryFailureKind } from "./factory-prs";

/**
 * "Needs you" (§10.1): the one definition of factory work that waits on a person. The Factory
 * view's lane and header count and the daily digest's "Waiting on you" all use it, so they
 * agree. Work the factory finishes or recovers by itself never counts.
 */

/**
 * What a person has to do:
 * - `merge`: review and merge its pull request (escalated, or every check passed and the
 *   factory doesn't merge it);
 * - `retry`: it stopped with its pull request still open (out of review rounds, or stuck);
 * - `retry_or_dismiss`: it stopped without a pull request;
 * - `answer`: its agent asked a question or for an approval;
 * - `approve_spec`: its feature spec waits for a person to approve it or ask for changes
 *   (`FactoryLimits.specApproval`).
 */
export const FactoryNeedKind = z.enum([
  "merge",
  "retry",
  "retry_or_dismiss",
  "answer",
  "approve_spec",
]);
export type FactoryNeedKind = z.infer<typeof FactoryNeedKind>;

/** How long a failure without an open pull request waits for a decision before it drops off. */
export const FACTORY_FAILED_SHOWN_MS = 24 * 60 * 60 * 1000;

export type FactoryNonActionableWaitKind = "draft_pr" | "dependency_wait";

export interface FactorySupersededStop {
  originalRef: string | null;
}

/** The work item's side of the decision (`FactoryItem` and `FactoryWorkItem` both fit). */
export interface FactoryNeedItem {
  stage: FactoryItemStage;
  failureKind: FactoryFailureKind | null;
  finishedAt: string | null;
  updatedAt: string;
  /** Revise rounds so far. */
  attempts: number;
  reason?: string | null;
  note?: string | null;
}

/** What is known around the item. */
export interface FactoryNeedContext {
  /** Epoch milliseconds. */
  now: number;
  /** The factory still holds an open pull request for it. */
  ownsOpenPr: boolean;
  /** A failure outside its code that the loop still puts back by itself. */
  recovering?: boolean;
  /** Its pull request waits for a person to merge it. */
  prWaitsForYou?: boolean;
  prIsDraft?: boolean;
  prSuperseded?: boolean;
  prNote?: string | null;
  waitingOnDependency?: boolean;
  superseded?: boolean;
  /** Its agent waits on a person (a question or an approval). */
  agentWaiting?: boolean;
  /** Its spec waits for a person's approval (`SpecApproval` pending). */
  specPending?: boolean;
}

const LIVE: ReadonlySet<FactoryItemStage> = new Set([
  "candidate",
  "backlog",
  "building",
  "verifying",
  "watching",
]);

const WORK_REF_RE = /(?:^|[^\w])(pr\s*)?#(\d+)\b/i;
const REPLACEMENT_PATTERNS: readonly RegExp[] = [
  /\bsuperseded\s+by\s+(?:pr\s*|pull\s+request\s*|issue\s*)?#\d+\b/i,
  /\b(?:work|item|issue|pr|pull\s+request|task|ticket)\s+(?:was\s+|is\s+)?superseded\b/i,
  /\b(?:stopped|closed|dismissed|cancell?ed)\s*(?:\(\s*superseded\s*\)|as\s+superseded)\b/i,
  /\b(?:duplicate\s+(?:of\s+(?:(?:pr|pull\s+request|issue|item|work|ticket)\s+)?#\d+|(?:pr|pull\s+request|issue|item|work|ticket)\b)|(?:marked|closed|stopped|dismissed|cancell?ed)\s+as\s+(?:a\s+)?duplicate\b)/i,
  /\breplaced\s+by\s+(?:pr\s*)?#\d+\b/i,
  /\balready\s+(?:covered|resolved|fixed)\s+by\s+(?:pr\s*)?#\d+\b/i,
];
const OPERATOR_STOP_RE =
  /\b(?:intentionally\s+stopped|stopped\s+intentionally|stopped\s+by\s+(?:operator|user|human))\b/i;
const DEPENDENCY_WAIT_PATTERNS: readonly RegExp[] = [
  /\b(?:waiting\s+(?:on|for)|awaiting|blocked\s+by|depends\s+on)\s+(?:a\s+|the\s+)?(?:(?:prerequisite|dependency|upstream|base|parent|earlier)\s+(?:pr|pull\s+request|issue|merge|item|work|change)s?(?:\s+#\d+)?|(?:prerequisite|dependency)\s+#\d+|(?:pr\s*)?#\d+)\b/i,
  /\b(?:(?:unmet|pending)\s+(?:prerequisite|dependency)(?:\s+(?:pr|pull\s+request|issue|merge))?\s+#\d+|(?:prerequisite|dependency)(?:\s+(?:check|checks|pr|pull\s+request|issue|merge))?(?:\s+#\d+)?\s+(?:(?:is|are)\s+)?(?:not\s+(?:yet\s+)?(?:met|merged|ready|satisfied|landed)|unmet|pending|waiting|still\s+open))\b/i,
];

export function extractWorkReference(text: string | null | undefined): string | null {
  if (!text) return null;
  const match = WORK_REF_RE.exec(text);
  if (!match?.[2]) return null;
  return match[1] ? `PR #${match[2]}` : `#${match[2]}`;
}

export function classifySupersededStop(
  item: Pick<FactoryNeedItem, "stage" | "reason" | "note">,
  ctx?: Pick<FactoryNeedContext, "superseded" | "prSuperseded" | "prNote">,
): FactorySupersededStop | null {
  if (item.stage !== "failed" && item.stage !== "rejected") return null;
  const texts = [ctx?.prNote, item.reason, item.note].filter(
    (t): t is string => typeof t === "string" && t.trim().length > 0,
  );
  const replacementText = texts.find((t) => REPLACEMENT_PATTERNS.some((re) => re.test(t)));
  if (ctx?.superseded || ctx?.prSuperseded) {
    const originalRef =
      (replacementText ? extractWorkReference(replacementText) : null) ??
      texts.map((t) => extractWorkReference(t)).find((ref) => ref !== null) ??
      null;
    return { originalRef };
  }
  if (replacementText) {
    return { originalRef: extractWorkReference(replacementText) };
  }
  if (texts.some((t) => OPERATOR_STOP_RE.test(t))) {
    return { originalRef: null };
  }
  return null;
}

export function classifyNonActionableWait(
  item: Pick<FactoryNeedItem, "stage" | "failureKind" | "reason" | "note">,
  ctx: Pick<
    FactoryNeedContext,
    "prIsDraft" | "waitingOnDependency" | "prNote" | "agentWaiting" | "specPending"
  > & { ownsOpenPr?: boolean },
): FactoryNonActionableWaitKind | null {
  if (
    item.stage === "escalated" ||
    item.failureKind === "stuck" ||
    ctx.agentWaiting ||
    ctx.specPending
  ) {
    return null;
  }
  if (item.stage === "failed" && ctx.ownsOpenPr === false) return null;
  if (ctx.prIsDraft) return "draft_pr";
  if (ctx.waitingOnDependency) return "dependency_wait";
  const texts = [ctx.prNote, item.reason, item.note].filter(
    (t): t is string => typeof t === "string" && t.trim().length > 0,
  );
  if (texts.some((t) => DEPENDENCY_WAIT_PATTERNS.some((re) => re.test(t)))) {
    return "dependency_wait";
  }
  return null;
}

/** What a person has to do for the item now, or null when nothing waits on them. */
export function factoryNeed(
  item: FactoryNeedItem,
  ctx: FactoryNeedContext,
): FactoryNeedKind | null {
  if (item.stage === "escalated") return "merge";
  if (classifySupersededStop(item, ctx)) return null;
  if (item.stage === "failed") {
    if (ctx.recovering) return null;
    if (ctx.ownsOpenPr) {
      if (classifyNonActionableWait(item, ctx)) return null;
      return "retry";
    }
    const at = Date.parse(item.finishedAt ?? item.updatedAt);
    return ctx.now - at < FACTORY_FAILED_SHOWN_MS ? "retry_or_dismiss" : null;
  }
  if (!LIVE.has(item.stage)) return null;
  if (ctx.agentWaiting) return "answer";
  if (ctx.specPending) return "approve_spec";
  if (classifyNonActionableWait(item, ctx)) return null;
  if (ctx.prWaitsForYou) return "merge";
  return null;
}

/** The need in a few words, e.g. "Review and merge PR #12" or "Retry: stopped after 3 review rounds". */
export function factoryNeedLabel(
  kind: FactoryNeedKind,
  item: Pick<FactoryNeedItem, "attempts"> & { prNumber: number | null },
): string {
  const pr = item.prNumber ? `PR #${item.prNumber}` : "its pull request";
  switch (kind) {
    case "merge":
      return `Review and merge ${pr}`;
    case "retry":
      if (item.attempts >= MAX_FACTORY_FIX_ATTEMPTS) {
        return `Retry: stopped after ${item.attempts} revise rounds; step back and reconsider the approach`;
      }
      return item.attempts > 0
        ? `Retry: stopped after ${item.attempts} review round${item.attempts === 1 ? "" : "s"}`
        : `Retry: stopped with ${pr} open`;
    case "retry_or_dismiss":
      return "Retry or dismiss: stopped without a pull request";
    case "answer":
      return "Answer the agent's question";
    case "approve_spec":
      return "Approve the spec";
  }
}
