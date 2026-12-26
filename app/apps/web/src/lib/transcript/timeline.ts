import type { FollowupSuggestion, Item, ItemOf, ToolCallItem, ToolKind } from "@codeden/contracts";
import { type MessageKey, t } from "@/lib/i18n";
import type { ItemEntry, TranscriptState, TurnState } from "./reducer";
import { threadItems } from "./reducer";

/** One work entry inside a work group: a tool call or a reasoning block. */
export type WorkEntry = ToolCallItem | ItemOf<"reasoning">;

/** A hook from the user's settings that ran (§12.4). */
export type HookRun = ItemOf<"hook_run">;

/** A step of a work group: a work entry, or a hook run that didn't fail or block. */
export type WorkStep = WorkEntry | HookRun;

/** A row in the rendered transcript. Pure data so it can be virtualised and tested. */
export type TimelineRow =
  | { key: string; type: "user"; item: ItemOf<"user_message">; timestamp?: string }
  | {
      key: string;
      type: "assistant";
      turnId: string;
      item: ItemOf<"assistant_message">;
      streaming: boolean;
      timestamp?: string;
    }
  | { key: string; type: "work"; turnId: string; entries: WorkStep[]; live: boolean }
  /** A hook run that failed or blocked, on a row of its own so it stands out. */
  | { key: string; type: "hook"; item: HookRun }
  | { key: string; type: "card"; item: Item; retryTurnId?: string | null }
  | {
      key: string;
      type: "turn-end";
      turn: TurnState;
      cardErrorCode?: string;
      filesChanged: number;
      changedFilePaths?: readonly string[];
      toolCount?: number;
      stepCount?: number;
      steps?: readonly {
        readonly id: string;
        readonly label: string;
        readonly durationMs: number | null;
      }[];
      durationMs: number | null;
      /** The thread's latest turn (forking from it copies the whole conversation, §9). */
      latest: boolean;
    }
  | { key: string; type: "working"; turn: TurnState };

const CARD_KINDS = new Set<Item["kind"]>([
  "plan",
  "todo_list",
  "approval_request",
  "user_question",
  "subagent",
  "notice",
  "error",
]);

const OWN_CARD_ERRORS = new Set(["account_unavailable", "auth_required", "usage_limit_reached"]);

/** True for a hook run that failed or blocked something: it gets a row of its own. */
export function hookStandsOut(run: HookRun): boolean {
  return run.outcome === "failed" || run.outcome === "blocked";
}

/** A step of a work group, once standing-out hook runs are taken out (`hookStandsOut`). */
function isWork(item: Item): item is WorkStep {
  return item.kind === "tool_call" || item.kind === "reasoning" || item.kind === "hook_run";
}

/**
 * Turn an ordered list of items into display rows:
 * - consecutive tool calls and reasoning in the same turn collapse into one work group, with
 *   the hook runs between them (so a hook around every tool call doesn't split the group);
 * - a hook run that failed or blocked gets a row of its own;
 * - plans, todos, approvals, questions, subagents, notices and errors become cards;
 * - follow-ups are not rows (they render as chips above the composer);
 * - a finished turn gets a slim footer, the running turn a "working" row.
 */
export function buildTimeline(state: TranscriptState, threadId: string): TimelineRow[] {
  const entries = threadItems(state, threadId);
  const rows: TimelineRow[] = [];
  let group: { turnId: string; entries: WorkStep[]; firstId: string } | null = null;
  const filesByTurn = new Map<string, Set<string>>();
  const toolsByTurn = new Map<string, number>();
  const stepsByTurn = new Map<string, { id: string; label: string; durationMs: number | null }[]>();

  const flush = () => {
    if (!group) return;
    const live = group.entries.some((e) => e.status === "in_progress");
    rows.push({
      key: `work:${group.firstId}`,
      type: "work",
      turnId: group.turnId,
      entries: group.entries,
      live,
    });
    group = null;
  };

  let cardTurn: string | null = null;
  let cardCode: string | undefined;
  const lastTurnRows = (turnId: string | null) => {
    if (!turnId) return;
    const turn = state.turns[turnId];
    if (!turn) return;
    if (turn.status === "running") {
      rows.push({ key: `working:${turnId}`, type: "working", turn });
      return;
    }
    const duration =
      turn.completedAt && turn.startedAt
        ? Date.parse(turn.completedAt) - Date.parse(turn.startedAt)
        : null;
    const turnFiles = Array.from(filesByTurn.get(turnId) ?? []);
    const turnSteps = stepsByTurn.get(turnId) ?? [];
    rows.push({
      key: `end:${turnId}`,
      type: "turn-end",
      turn,
      ...(cardTurn === turnId ? { cardErrorCode: cardCode } : {}),
      filesChanged: turnFiles.length,
      changedFilePaths: turnFiles,
      toolCount: toolsByTurn.get(turnId) ?? 0,
      stepCount: turnSteps.length,
      steps: turnSteps,
      durationMs: duration,
      latest: state.threads[threadId]?.turnIds.at(-1) === turnId,
    });
  };

  let currentTurn: string | null = null;
  const completionCheckRowByChain = new Map<string, number>();
  for (const entry of entries) {
    const { item, turnId } = entry;
    // Follow-ups are no rows, and the server's own suggestions for a turn can arrive after the
    // next turn began, so they must not split that turn in two.
    if (item.kind === "followups") continue;
    if (currentTurn !== null && turnId !== currentTurn) {
      flush();
      lastTurnRows(currentTurn);
    }
    currentTurn = turnId;
    if (item.kind === "tool_call") {
      toolsByTurn.set(turnId, (toolsByTurn.get(turnId) ?? 0) + 1);
      const list = stepsByTurn.get(turnId) ?? [];
      list.push({
        id: item.id,
        label: item.title || item.toolKind,
        durationMs: item.durationMs ?? null,
      });
      stepsByTurn.set(turnId, list);
      if (item.toolKind === "file_edit") {
        const set = filesByTurn.get(turnId) ?? new Set<string>();
        for (const c of item.changes) set.add(c.path);
        filesByTurn.set(turnId, set);
      }
    } else if (item.kind === "reasoning") {
      const list = stepsByTurn.get(turnId) ?? [];
      list.push({
        id: item.id,
        label: t("thread.work.thought"),
        durationMs: null,
      });
      stepsByTurn.set(turnId, list);
    }
    if (item.kind === "hook_run" && hookStandsOut(item)) {
      flush();
      rows.push({ key: item.id, type: "hook", item });
      continue;
    }
    if (isWork(item)) {
      if (group && group.turnId === turnId) group.entries.push(item);
      else {
        flush();
        group = { turnId, entries: [item], firstId: item.id };
      }
      continue;
    }
    if (
      item.kind === "assistant_message" &&
      item.status !== "in_progress" &&
      item.text.trim().length === 0
    ) {
      continue;
    }
    flush();
    if (item.kind === "user_message") {
      const timestamp = entry.createdAt ?? state.turns[turnId]?.startedAt;
      rows.push({ key: item.id, type: "user", item, ...(timestamp ? { timestamp } : {}) });
    } else if (item.kind === "assistant_message") {
      const timestamp =
        entry.createdAt ?? state.turns[turnId]?.completedAt ?? state.turns[turnId]?.startedAt;
      rows.push({
        key: item.id,
        type: "assistant",
        turnId,
        item,
        streaming: item.status === "in_progress",
        ...(timestamp ? { timestamp } : {}),
      });
    } else if (item.kind === "error" && OWN_CARD_ERRORS.has(item.error.code ?? "")) {
      const latest =
        state.rootThreadId === threadId && state.threads[threadId]?.turnIds.at(-1) === turnId;
      if (item.error.code === "account_unavailable" && !latest) {
        rows.push({ key: item.id, type: "card", item });
        continue;
      }
      if (cardTurn === turnId) continue;
      cardTurn = turnId;
      cardCode = item.error.code;
      rows.push({ key: item.id, type: "card", item, retryTurnId: latest ? turnId : null });
    } else if (
      item.kind === "notice" &&
      item.code === "completion_check" &&
      item.data &&
      typeof item.data === "object" &&
      !Array.isArray(item.data) &&
      typeof (item.data as Record<string, unknown>).chainId === "string"
    ) {
      const chainId = (item.data as Record<string, unknown>).chainId as string;
      const existingIndex = completionCheckRowByChain.get(chainId);
      const nextRow: TimelineRow = { key: `cc:${chainId}`, type: "card", item };
      if (existingIndex !== undefined) {
        rows[existingIndex] = nextRow;
      } else {
        completionCheckRowByChain.set(chainId, rows.length);
        rows.push(nextRow);
      }
    } else if (CARD_KINDS.has(item.kind)) rows.push({ key: item.id, type: "card", item });
  }
  flush();
  lastTurnRows(currentTurn);
  return rows;
}

/** Index of the row showing `itemId` (a work group shows several items), or -1. */
export function rowIndexOfItem(rows: TimelineRow[], itemId: string): number {
  return rows.findIndex((row) => {
    switch (row.type) {
      case "user":
      case "assistant":
      case "hook":
      case "card":
        return row.item.id === itemId;
      case "work":
        return row.entries.some((e) => e.id === itemId);
      default:
        return false;
    }
  });
}

/** Follow-up suggestions of the latest completed turn, if it's the last turn (§7.5). */
export function latestFollowups(
  state: TranscriptState,
  threadId: string,
): FollowupSuggestion[] | null {
  const thread = state.threads[threadId];
  const lastTurnId = thread?.turnIds.at(-1);
  if (!lastTurnId || state.turns[lastTurnId]?.status !== "completed") return null;
  const items: ItemEntry[] = threadItems(state, threadId).filter((e) => e.turnId === lastTurnId);
  for (let i = items.length - 1; i >= 0; i--) {
    const item = items[i]?.item;
    if (item?.kind === "followups") return item.suggestions;
  }
  return null;
}

/** Final assistant message of a turn (for read-aloud). */
export function finalAssistantText(state: TranscriptState, turnId: string): string | null {
  const turn = state.turns[turnId];
  if (!turn) return null;
  const items = threadItems(state, turn.threadId).filter((e) => e.turnId === turnId);
  let fallback: string | null = null;
  for (let i = items.length - 1; i >= 0; i--) {
    const item = items[i]?.item;
    if (item?.kind === "assistant_message") {
      if (item.text.trim().length > 0) return item.text;
      if (fallback === null) fallback = item.text;
    }
  }
  return fallback;
}

const KIND_VERBS: Record<ToolKind, { verb: MessageKey; one: MessageKey; many: MessageKey }> = {
  command: {
    verb: "thread.work.ran",
    one: "thread.work.summary.commandOne",
    many: "thread.work.summary.commandMany",
  },
  file_edit: {
    verb: "thread.work.edited",
    one: "thread.work.summary.file_editOne",
    many: "thread.work.summary.file_editMany",
  },
  file_read: {
    verb: "thread.work.read",
    one: "thread.work.summary.file_readOne",
    many: "thread.work.summary.file_readMany",
  },
  search: {
    verb: "thread.work.searched",
    one: "thread.work.summary.searchOne",
    many: "thread.work.summary.searchMany",
  },
  web: {
    verb: "thread.work.fetched",
    one: "thread.work.summary.webOne",
    many: "thread.work.summary.webMany",
  },
  mcp: {
    verb: "thread.work.summary.called",
    one: "thread.work.summary.mcpOne",
    many: "thread.work.summary.mcpMany",
  },
  browser: {
    verb: "thread.work.summary.usedBrowser",
    one: "thread.work.summary.browserOne",
    many: "thread.work.summary.browserMany",
  },
  other: {
    verb: "thread.work.ran",
    one: "thread.work.summary.otherOne",
    many: "thread.work.summary.otherMany",
  },
};

const KIND_PRIORITY: ToolKind[] = [
  "file_edit",
  "command",
  "browser",
  "mcp",
  "search",
  "file_read",
  "web",
  "other",
];

/**
 * One-sentence summary of a work group, e.g. "Edited 2 files, ran 3 commands and 2 more". Hook
 * runs only name the group when it has nothing else ("3 hooks ran"); the group counts them aside.
 */
export function summarizeWork(steps: WorkStep[]): string {
  const counts = new Map<ToolKind, number>();
  let thoughts = 0;
  const entries = steps.filter((s): s is WorkEntry => s.kind !== "hook_run");
  if (entries.length === 0) return hooksRan(steps.length);
  for (const e of entries) {
    if (e.kind === "reasoning") thoughts++;
    else if (e.toolKind === "file_edit") {
      counts.set("file_edit", (counts.get("file_edit") ?? 0) + Math.max(1, e.changes.length));
    } else counts.set(e.toolKind, (counts.get(e.toolKind) ?? 0) + 1);
  }
  if (counts.size === 0) {
    return thoughts > 1
      ? t("thread.work.thoughtTimes", { count: thoughts })
      : t("thread.work.thought");
  }
  const kinds = KIND_PRIORITY.filter((k) => counts.has(k));
  const parts = kinds.slice(0, 2).map((k, i) => {
    const n = counts.get(k) ?? 0;
    const spec = KIND_VERBS[k];
    const rawVerb = t(spec.verb);
    const verb = i === 0 ? rawVerb : rawVerb.toLowerCase();
    return t(n === 1 ? spec.one : spec.many, { verb, count: n });
  });
  const rest = kinds.slice(2).reduce((sum, k) => sum + (counts.get(k) ?? 0), 0);
  if (rest > 0) return t("thread.work.summary.andMore", { parts: parts.join(", "), count: rest });
  const joined =
    parts.length === 2
      ? t("thread.work.summary.and", { a: parts[0] ?? "", b: parts[1] ?? "" })
      : (parts[0] ?? "");
  return joined.replace(/^(\w)/, (m) => m.toUpperCase());
}

/** "1 hook ran", "3 hooks ran". */
export function hooksRan(n: number): string {
  return n === 1 ? t("thread.work.hooksRanOne") : t("thread.work.hooksRanMany", { count: n });
}

/** What a work group shows, in order: a step, or a run of hooks that succeeded one after another. */
export type WorkSegment =
  | { type: "step"; step: WorkStep }
  | { type: "hooks"; key: string; runs: HookRun[] };

/**
 * The rows of an open work group: consecutive succeeded hook runs collapse into one "3 hooks ran"
 * segment (busy hooks waste no space); every other step, a lone succeeded run included, is its
 * own. Pure.
 */
export function workSegments(steps: WorkStep[]): WorkSegment[] {
  const out: WorkSegment[] = [];
  let batch: HookRun[] = [];
  const flush = () => {
    const [first] = batch;
    if (batch.length === 1 && first) out.push({ type: "step", step: first });
    else if (first) out.push({ type: "hooks", key: `hooks:${first.id}`, runs: batch });
    batch = [];
  };
  for (const step of steps) {
    if (step.kind === "hook_run" && step.outcome === "succeeded") {
      batch.push(step);
      continue;
    }
    flush();
    out.push({ type: "step", step });
  }
  flush();
  return out;
}
