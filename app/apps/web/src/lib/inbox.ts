import {
  type InboxItem,
  type InboxItemKind,
  inboxWaitsOnYou,
  isKnownInboxItemKind,
  WORK_REQUEST_PREFIX,
} from "@codeden/contracts";

export type InboxFilter = "all" | "asks" | "reviews" | "problems";

export interface InboxGroup {
  id: InboxItemKind | "other";
  title: string;
  items: InboxItem[];
}

const GROUPS: { id: InboxGroup["id"]; title: string; filter: Exclude<InboxFilter, "all"> }[] = [
  { id: "approval", title: "Approvals", filter: "asks" },
  { id: "question", title: "Questions", filter: "asks" },
  { id: "spec_approval", title: "Specs to approve", filter: "asks" },
  { id: "setup_change", title: "Setup changes", filter: "asks" },
  { id: "pr_review", title: "Pull requests ready", filter: "reviews" },
  { id: "spot_check", title: "Spot-checks", filter: "reviews" },
  { id: "run_failed", title: "Failed runs", filter: "problems" },
  { id: "attach_failed", title: "Worker attachment failures", filter: "problems" },
  { id: "attach_stalled", title: "Stalled worker attachments", filter: "problems" },
  { id: "conflict", title: "File conflicts", filter: "problems" },
  { id: "cleanup_failed", title: "Worktrees not removed", filter: "problems" },
  { id: "triage", title: "Triage decisions", filter: "asks" },
  { id: "automation_result", title: "Automation results", filter: "reviews" },
  { id: "message", title: "Messages", filter: "reviews" },
  { id: "other", title: "Other notices", filter: "reviews" },
];

function groupIdOf(item: Pick<InboxItem, "kind">): InboxGroup["id"] {
  return isKnownInboxItemKind(item.kind) ? item.kind : "other";
}

const priorityRank = { high: 0, normal: 1, low: 2 };

/** Open items grouped by kind (asks first), sorted by priority then newest. Empty groups dropped. */
export function groupInbox(items: InboxItem[], filter: InboxFilter = "all"): InboxGroup[] {
  const open = items.filter((i) => i.status === "open");
  return GROUPS.filter((g) => filter === "all" || g.filter === filter)
    .map((g) => ({
      id: g.id,
      title: g.title,
      items: open
        .filter((i) => groupIdOf(i) === g.id)
        .sort(
          (a, b) =>
            priorityRank[a.priority] - priorityRank[b.priority] ||
            Date.parse(b.createdAt) - Date.parse(a.createdAt),
        ),
    }))
    .filter((g) => g.items.length > 0);
}

export function recentInboxItems(items: InboxItem[], filter: InboxFilter): InboxItem[] {
  return items
    .filter(
      (item) =>
        item.status !== "open" &&
        (filter === "all" || GROUPS.some((g) => g.id === groupIdOf(item) && g.filter === filter)),
    )
    .slice(0, 5);
}

export type WorkRequestItem = InboxItem & { sessionId: string };

export const isWorkRequestItem = (item: InboxItem): item is WorkRequestItem =>
  item.id.startsWith(WORK_REQUEST_PREFIX) && Boolean(item.sessionId);

export function openWorkRequests(items: InboxItem[], filter: InboxFilter): WorkRequestItem[] {
  if (filter !== "all" && filter !== "asks") return [];
  return items
    .filter(isWorkRequestItem)
    .filter((item) => item.status === "open")
    .sort((a, b) => Date.parse(b.createdAt) - Date.parse(a.createdAt));
}

export function isAfInboxItem(item: Pick<InboxItem, "id"> & { resolution?: unknown }): boolean {
  return (
    (typeof item.id === "string" && item.id.startsWith("af:")) ||
    Boolean((item.resolution as { af?: unknown } | null | undefined)?.af)
  );
}

export function isBudgetAlert(item: Pick<InboxItem, "id" | "kind">): boolean {
  return item.kind === "message" && item.id.startsWith("budget:");
}

export function splitForDismiss(items: InboxItem[]): { dismiss: InboxItem[]; stay: InboxItem[] } {
  const dismiss: InboxItem[] = [];
  const stay: InboxItem[] = [];
  for (const item of items) {
    if (item.status !== "open") continue;
    (isAfInboxItem(item) || inboxWaitsOnYou(item) ? stay : dismiss).push(item);
  }
  return { dismiss, stay };
}

/** Count per filter tab. */
export function inboxCounts(items: InboxItem[], conflicts: number): Record<InboxFilter, number> {
  const listed = items.filter((item) => !isWorkRequestItem(item));
  const count = (f: InboxFilter) =>
    groupInbox(listed, f).reduce((n, g) => n + g.items.length, 0) +
    openWorkRequests(items, f).length;
  return {
    all: count("all") + conflicts,
    asks: count("asks") + conflicts,
    reviews: count("reviews"),
    problems: count("problems"),
  };
}

export function isComputedPrOutageItem(item: Pick<InboxItem, "id" | "kind">): boolean {
  return item.kind === "run_failed" && isAfInboxItem(item) && item.id.endsWith(":pr_unreachable");
}
