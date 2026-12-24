import type { InboxItem } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import type { BotCardItem } from "@/components/bots/bot-cards";
import type { BotApiSummaryRow } from "@/components/bots/bots-api";
import { isMockMode, serverOrigin } from "@/lib/api";
import { useSnapshotData } from "@/lib/queries";

export const SIDEBAR_BOTS_QUERY_KEY = ["shell", "sidebar-bots"] as const;
const BOT_APPROVALS_QUERY_KEY = [...SIDEBAR_BOTS_QUERY_KEY, "approvals"] as const;
export const LIVE_BOTS = !isMockMode && import.meta.env.MODE !== "test";
const NON_ACTIONABLE_INBOX_KINDS = new Set(["message", "automation_result"]);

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
  return item.status === "open" && !NON_ACTIONABLE_INBOX_KINDS.has(item.kind);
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

export function useConfirmCount(enabled = LIVE_BOTS): number {
  const inbox = useSnapshotData((s) => s.inbox.filter(waitsForConfirmation).length, 0);
  return inbox + (useBotApprovals(enabled).data?.length ?? 0);
}
