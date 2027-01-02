import { z } from "zod";
import { GitHubIssueRef, GitHubPrRef, Id, JsonValue, Timestamp } from "../common";

/** What an inbox item asks of the user (§11.1). */
export const InboxItemKind = z.enum([
  "question",
  "approval",
  "pr_review",
  "run_failed",
  "triage",
  "automation_result",
  "message",
  /** A start request that matched running work (§8.4); resolved with wait/skip/join/force. */
  "conflict",
  /**
   * A session's worktree could not be removed (§9), for example because a program outside
   * CodeDen still uses it. Resolved by CodeDen once a later attempt removes it.
   */
  "cleanup_failed",
  /**
   * A software factory feature's spec waiting for the user's approval before it is built
   * (§10.1, `FactoryLimits.specApproval`); resolved once they approve it or ask for changes.
   */
  "spec_approval",
  /**
   * Factory merges set aside for a person's quick look (§10.1, `factory-spot-checks.ts`): one item
   * per project ("3 merges to spot-check"), refreshed as merges are sampled and resolved once none
   * is outstanding. Nothing waits on it.
   */
  "spot_check",
  /**
   * `.codeden/project.json` setup commands that changed since a person last saw them (§9 setup
   * scripts): held in new worktrees until the user allows them. One item per project and command
   * list, so a change asks once. Resolved: allowed, they run in new worktrees from then on.
   * Dismissed: still held, and not asked again.
   */
  "setup_change",
  "attach_failed",
  "attach_stalled",
]);
export type InboxItemKind = z.infer<typeof InboxItemKind>;

export const ReceivedInboxItemKind = z.union([
  InboxItemKind,
  z.string().brand<"UnknownInboxItemKind">(),
]);
export type ReceivedInboxItemKind = z.infer<typeof ReceivedInboxItemKind>;

const KNOWN_KINDS: ReadonlySet<string> = new Set(InboxItemKind.options);

export function isKnownInboxItemKind(kind: ReceivedInboxItemKind): kind is InboxItemKind {
  return KNOWN_KINDS.has(kind);
}

export const InboxItemStatus = z.enum(["open", "resolved", "dismissed"]);
export type InboxItemStatus = z.infer<typeof InboxItemStatus>;

export const InboxNotify = z
  .enum(["needs_you", "failure", "factory", "automation"])
  .describe(
    "needs_you covers decisions and requests for help, including high-priority factory item-budget holds. " +
      "failure covers failures that need a person. factory covers activity the factory handles itself. " +
      "automation covers automation results and triage decisions. A usage budget that reaches its alert level or limit files one needs_you message per period and level. Daily-budget loop pauses do not create inbox items.",
  );
export type InboxNotify = z.infer<typeof InboxNotify>;

const ReceivedInboxNotify = z.union([
  InboxNotify,
  z.string().transform((): InboxNotify => "needs_you"),
]);

/** One thing waiting on the user. Links to its session, issue and PR and is answerable in place. */
export const InboxItem = z.object({
  id: Id,
  kind: ReceivedInboxItemKind,
  status: InboxItemStatus,
  priority: z.enum(["low", "normal", "high"]).default("normal"),
  /** Which notification category it raises (items stored before it existed read as `needs_you`). */
  notify: ReceivedInboxNotify.default("needs_you"),
  title: z.string(),
  body: z.string().nullable(),
  securityWarning: z.string().optional(),
  projectId: Id.nullable(),
  sessionId: Id.nullable(),
  threadId: Id.nullable(),
  /** The transcript item (approval_request / user_question) this mirrors. */
  itemId: Id.nullable(),
  /** Provider request id to answer, for approvals and questions. */
  requestId: Id.nullable(),
  issue: GitHubIssueRef.nullable(),
  pr: GitHubPrRef.nullable(),
  automationRunId: Id.nullable(),
  /**
   * How many times it happened; absent means once (`inboxAttempts`). A session has one
   * `run_failed` item: a later failure of the same session (a failed Retry, another crash)
   * updates it in place, counting here, with the latest error as its `body`.
   */
  attempts: z.int().positive().optional(),
  createdAt: Timestamp,
  updatedAt: Timestamp,
  resolvedAt: Timestamp.nullable(),
  /**
   * How it was resolved (decision, answers, note). Items CodeDen settles by itself carry
   * `{ by: "codeden" | "factory", note }` (`InboxSettlement`).
   */
  resolution: JsonValue.nullable(),
});
export type InboxItem = z.infer<typeof InboxItem>;

/** How many times an item happened (`InboxItem.attempts`, absent: once). */
export function inboxAttempts(item: Pick<InboxItem, "attempts">): number {
  return item.attempts ?? 1;
}

/**
 * Kinds that ask the user for an answer or a decision before work goes on: approvals, questions
 * (an MCP server's form is a question too), factory specs, changed setup commands, start
 * conflicts and triage decisions.
 */
export const INBOX_ANSWER_KINDS: readonly InboxItemKind[] = [
  "question",
  "approval",
  "spec_approval",
  "setup_change",
  "conflict",
  "triage",
];
const ANSWER_KINDS: ReadonlySet<ReceivedInboxItemKind> = new Set(INBOX_ANSWER_KINDS);

/** The `notify` of a high-priority item a person has to act on (see `inboxWaitsOnYou`). */
export const INBOX_ACT_NOTIFY: readonly InboxNotify[] = ["needs_you", "failure"];

export function inboxWaitsOnYou(item: Pick<InboxItem, "kind" | "priority" | "notify">): boolean {
  if (ANSWER_KINDS.has(item.kind)) return true;
  return item.priority === "high" && INBOX_ACT_NOTIFY.includes(item.notify);
}

/**
 * The resolution of an item CodeDen closed by itself, never a person: a `run_failed` item the
 * factory handles (`factory`: it restarts the work, on another provider when this one can't
 * run), or one whose work moved on (`codeden`: the session ran again, another session of the same
 * work succeeded, its pull request merged or closed, its factory item finished). `note` says
 * which, in a few words.
 */
export const InboxSettlement = z.object({
  by: z.enum(["codeden", "factory"]),
  note: z.string(),
});
export type InboxSettlement = z.infer<typeof InboxSettlement>;
