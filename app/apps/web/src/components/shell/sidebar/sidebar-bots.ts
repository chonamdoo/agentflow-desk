import type { InboxItem, SessionToolApprovalRecord } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import type { BotCardItem } from "@/components/bots/bot-cards";
import type { BotApiSummaryRow } from "@/components/bots/bots-api";
import { dedupeApprovalInboxItems } from "@/components/inbox/approval-review-model";
import { isMockMode, serverOrigin, useClient } from "@/lib/api";
import { isWorkRequestItem } from "@/lib/inbox";
import { useSnapshotData } from "@/lib/queries";
import {
  fetchPendingToolApprovals,
  pendingToolApprovalsKey,
  sessionToolApprovalToInboxItem,
} from "@/lib/tool-approvals";

export const SIDEBAR_BOTS_QUERY_KEY = ["shell", "sidebar-bots"] as const;
const BOT_APPROVALS_QUERY_KEY = [...SIDEBAR_BOTS_QUERY_KEY, "approvals"] as const;
export const LIVE_BOTS = !isMockMode && import.meta.env.MODE !== "test";
const NON_ACTIONABLE_INBOX_KINDS = new Set(["message", "automation_result"]);
const NO_INBOX: readonly InboxItem[] = [];
const NO_APPROVALS: readonly SessionToolApprovalRecord[] = [];
const NO_CONFLICTS: readonly { readonly id: string }[] = [];

interface SidebarBotRoom {
  readonly roomId: string;
  readonly name: string;
  readonly memberCount: number;
  readonly turnOwner?: string | null;
  readonly activeChainStatus:
    | "idle"
    | "running"
    | "completed"
    | "halted"
    | "archived"
    | "halted_loop";
}

interface SidebarBotsData {
  readonly bots: readonly BotApiSummaryRow[];
  readonly rooms: readonly SidebarBotRoom[];
}

type SidebarBotStatus = "working" | "needs" | "paused" | "stopped" | "idle";

export function sidebarBotStatus(
  bot: Pick<BotApiSummaryRow, "botId" | "state">,
  rooms: readonly SidebarBotRoom[],
  waitingBotIds: readonly string[],
  answering: string,
): SidebarBotStatus {
  if (bot.state === "paused") return "paused";
  if (bot.state === "estopped") return "stopped";
  if (waitingBotIds.includes(bot.botId)) return "needs";
  const answers =
    answering.split("\0").includes(bot.botId) ||
    rooms.some((room) => room.activeChainStatus === "running" && room.turnOwner === bot.botId);
  return answers ? "working" : "idle";
}

async function fetchSidebarBotsData(): Promise<SidebarBotsData> {
  try {
    const [botsRes, roomsRes] = await Promise.all([
      fetch(`${serverOrigin}/api/bots`, { credentials: "include" }),
      fetch(`${serverOrigin}/api/bots/rooms`, { credentials: "include" }),
    ]);
    const botsJson = botsRes.ok
      ? ((await botsRes.json().catch(() => null)) as { bots?: BotApiSummaryRow[] } | null)
      : null;
    const roomsJson = roomsRes.ok
      ? ((await roomsRes.json().catch(() => null)) as { rooms?: SidebarBotRoom[] } | null)
      : null;
    return {
      bots: Array.isArray(botsJson?.bots) ? botsJson.bots : [],
      rooms: Array.isArray(roomsJson?.rooms) ? roomsJson.rooms : [],
    };
  } catch {
    return { bots: [], rooms: [] };
  }
}

async function fetchBotApprovalCards(): Promise<BotCardItem[]> {
  const res = await fetch(`${serverOrigin}/api/bots/approvals`, { credentials: "include" });
  if (!res.ok) throw new Error(`Bot approvals request failed (${res.status})`);
  const { cards } = (await res.json()) as { cards?: BotCardItem[] };
  if (!Array.isArray(cards)) throw new Error("Bot approvals response has no cards");
  return cards;
}

export function waitsForConfirmation(item: InboxItem): boolean {
  return (
    item.status === "open" &&
    (isWorkRequestItem(item) || !NON_ACTIONABLE_INBOX_KINDS.has(item.kind))
  );
}

export function useSidebarBots(enabled = LIVE_BOTS) {
  return useQuery({
    queryKey: SIDEBAR_BOTS_QUERY_KEY,
    queryFn: fetchSidebarBotsData,
    enabled,
    staleTime: 15_000,
    retry: false,
  });
}

export function useBotApprovals(enabled = LIVE_BOTS) {
  return useQuery({
    queryKey: BOT_APPROVALS_QUERY_KEY,
    queryFn: fetchBotApprovalCards,
    enabled,
    staleTime: 15_000,
    retry: false,
  });
}

export function usePendingToolApprovals() {
  return useQuery({
    queryKey: pendingToolApprovalsKey(),
    queryFn: fetchPendingToolApprovals,
    enabled: !isMockMode,
    retry: false,
    refetchOnWindowFocus: true,
  });
}

export function useOpenConflicts() {
  const client = useClient();
  return useQuery({
    queryKey: ["conflicts"],
    queryFn: () => client.listConflicts(),
    refetchOnWindowFocus: true,
  });
}

export function withToolApprovals(
  inbox: readonly InboxItem[],
  approvals: readonly SessionToolApprovalRecord[],
  sessions: readonly { readonly id: string; readonly projectId: string | null }[] = [],
): InboxItem[] {
  const projects = new Map(sessions.map((s) => [s.id, s.projectId]));
  return dedupeApprovalInboxItems([
    ...inbox,
    ...approvals.map((rec) =>
      sessionToolApprovalToInboxItem(rec, rec.projectId ?? projects.get(rec.sessionId) ?? null),
    ),
  ]);
}

export function countWaiting(
  items: readonly InboxItem[],
  conflicts: readonly { readonly id: string }[],
  botCards: number,
): number {
  const waiting = items.filter(waitsForConfirmation);
  const listed = new Set(waiting.map((item) => item.id));
  return waiting.length + conflicts.filter((c) => !listed.has(c.id)).length + botCards;
}

export function useConfirmCount(enabled = LIVE_BOTS): number {
  const inbox = useSnapshotData((s) => s.inbox, NO_INBOX);
  const approvals = usePendingToolApprovals().data ?? NO_APPROVALS;
  const conflicts = useOpenConflicts().data ?? NO_CONFLICTS;
  const botCards = useBotApprovals(enabled).data?.length ?? 0;
  return countWaiting(withToolApprovals(inbox, approvals), conflicts, botCards);
}
