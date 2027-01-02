import type { InboxItem } from "@codeden/contracts";
import { t } from "@/lib/i18n";
import { formatVisibleApprovalText } from "@/lib/invisible-chars";

/**
 * Inbox kinds that leave an agent blocked until the user acts. Only these chime, keep a sticky
 * toast and badge the favicon; every other kind is informational.
 */
export const BLOCKING_KINDS: ReadonlySet<InboxItem["kind"]> = new Set(["approval", "question"]);

/** The item is an approval or a question (whatever its status). */
export function isBlockingKind(item: Pick<InboxItem, "kind">): boolean {
  return BLOCKING_KINDS.has(item.kind);
}

/** The item is an approval or a question that still waits on the user. */
export function isOpenBlocking(item: Pick<InboxItem, "kind" | "status">): boolean {
  return item.status === "open" && isBlockingKind(item);
}

/** Where "Open" goes for an item: its session when it has one, else the inbox. */
export type AttentionTarget =
  | { to: "/sessions/$sessionId"; params: { sessionId: string } }
  | { to: "/inbox" };

export function attentionTarget(item: Pick<InboxItem, "sessionId">): AttentionTarget {
  const sessionId = item.sessionId?.trim();
  return sessionId ? { to: "/sessions/$sessionId", params: { sessionId } } : { to: "/inbox" };
}

export function toolApprovalInboxId(approvalId: string): string {
  return `tool-approval:${approvalId}`;
}

export function isToolApprovalInboxId(itemId: string): boolean {
  return itemId.startsWith("tool-approval:");
}

export function attentionEventKey(
  item: Pick<InboxItem, "id" | "kind" | "sessionId" | "requestId">,
): string {
  if ((item.kind === "approval" || item.kind === "question") && item.sessionId && item.requestId) {
    return `${item.kind}::${item.sessionId}::${item.requestId}`;
  }
  return `id::${item.id}`;
}

function pickPreferredItem(existing: InboxItem, incoming: InboxItem): InboxItem {
  const existingOpen = existing.status === "open";
  const incomingOpen = incoming.status === "open";
  if (
    (incomingOpen && !existingOpen) ||
    (incomingOpen === existingOpen && incoming.updatedAt > existing.updatedAt)
  ) {
    return incoming;
  }
  return existing;
}

export function mergeAttentionInboxItems(
  inbox: readonly InboxItem[],
  toolApprovals: readonly InboxItem[],
): InboxItem[] {
  const merged: InboxItem[] = [];
  const inboxIndexByKey = new Map<string, number>();
  const approvalIndexById = new Map<string, number>();
  const unmatchedInboxIndexByKey = new Map<string, number>();

  for (const item of inbox) {
    const key = attentionEventKey(item);
    const existingIndex = inboxIndexByKey.get(key);
    if (existingIndex === undefined) {
      const idx = merged.length;
      merged.push(item);
      inboxIndexByKey.set(key, idx);
      unmatchedInboxIndexByKey.set(key, idx);
      continue;
    }
    const existing = merged[existingIndex];
    if (existing) {
      merged[existingIndex] = pickPreferredItem(existing, item);
    }
  }

  for (const item of toolApprovals) {
    const existingApprovalIndex = approvalIndexById.get(item.id);
    if (existingApprovalIndex !== undefined) {
      const existing = merged[existingApprovalIndex];
      if (existing) {
        merged[existingApprovalIndex] = pickPreferredItem(existing, item);
      }
      continue;
    }
    const corrKey = attentionEventKey(item);
    const unmatchedInboxIndex = unmatchedInboxIndexByKey.get(corrKey);
    if (unmatchedInboxIndex !== undefined) {
      const existing = merged[unmatchedInboxIndex];
      if (existing) {
        merged[unmatchedInboxIndex] = pickPreferredItem(existing, item);
      }
      unmatchedInboxIndexByKey.delete(corrKey);
      approvalIndexById.set(item.id, unmatchedInboxIndex);
      continue;
    }
    const idx = merged.length;
    merged.push(item);
    approvalIndexById.set(item.id, idx);
  }

  return merged;
}

export function nativeNotificationContent(item: Pick<InboxItem, "kind" | "title">): {
  title: string;
  body: string;
} {
  if (item.kind === "question") {
    return {
      title: t("attention.question"),
      body: t("attention.waitingResponse"),
    };
  }
  const safeTitle = formatVisibleApprovalText(item.title).replace(/\s+/g, " ").trim();
  return {
    title: t("approval.needed"),
    body: safeTitle.length > 0 ? safeTitle : t("attention.toolApproval"),
  };
}
