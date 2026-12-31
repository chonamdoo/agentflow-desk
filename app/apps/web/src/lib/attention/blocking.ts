import type { InboxItem } from "@codeden/contracts";
import { t } from "@/lib/i18n";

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

export function attentionEventKey(
  item: Pick<InboxItem, "id" | "kind" | "sessionId" | "requestId">,
): string {
  if ((item.kind === "approval" || item.kind === "question") && item.sessionId && item.requestId) {
    return `${item.kind}::${item.sessionId}::${item.requestId}`;
  }
  return `id::${item.id}`;
}

export function mergeAttentionInboxItems(
  inbox: readonly InboxItem[],
  toolApprovals: readonly InboxItem[],
): InboxItem[] {
  const seen = new Map<string, InboxItem>();
  const order: string[] = [];
  for (const item of [...inbox, ...toolApprovals]) {
    const key = attentionEventKey(item);
    const existing = seen.get(key);
    if (!existing) {
      seen.set(key, item);
      order.push(key);
      continue;
    }
    const existingOpen = existing.status === "open";
    const incomingOpen = item.status === "open";
    if (
      (incomingOpen && !existingOpen) ||
      (incomingOpen === existingOpen && item.updatedAt > existing.updatedAt)
    ) {
      seen.set(key, item);
    }
  }
  return order.map((key) => seen.get(key)).filter((item): item is InboxItem => item !== undefined);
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
  const safeTitle = item.title.replace(/\s+/g, " ").trim();
  return {
    title: t("approval.needed"),
    body: safeTitle.length > 0 ? safeTitle : t("attention.toolApproval"),
  };
}
