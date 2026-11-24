import type {
  BotLibraryEntry,
  CompiledPageBundle,
  PackInstallPreview,
  WalkthroughGraph,
  WorktreeCockpitSnapshot,
} from "@codeden/contracts/bots";
import { useEffect, useState } from "react";
import type { CardTicketDispatch } from "@/components/bots/bot-cards";
import {
  type BotRoomSummary,
  type BotRosterItem,
  BotWorkspace,
} from "@/components/bots/bot-workspace";
import { BotLibraryPanel } from "@/components/bots/p45-pages/BotLibraryPanel";
import { BotPackInstallerModal } from "@/components/bots/p45-pages/BotPackInstallerModal";
import { BotPagesViewer } from "@/components/bots/p45-pages/BotPagesViewer";
import { WalkthroughSvgGraph } from "@/components/bots/p45-worktrees/WalkthroughSvgGraph";
import { WorktreeCockpitPanel } from "@/components/bots/p45-worktrees/WorktreeCockpitPanel";
import { serverOrigin } from "@/lib/api";

interface BotApiSummaryRow {
  readonly botId: string;
  readonly slug: string;
  readonly displayName: string;
  readonly kind: string;
  readonly role: string;
  readonly autonomyLevel: number;
  readonly execTier: number;
  readonly policyEpoch: number;
  readonly state: string;
}

interface BotsStatusPayload {
  readonly estop: boolean;
  readonly runDriverRunning: boolean;
  readonly classBEnabled: boolean;
}

function mapApiBotToRosterItem(row: BotApiSummaryRow): BotRosterItem {
  const clampedAutonomy: 0 | 1 | 2 | 3 =
    row.autonomyLevel === 1 || row.autonomyLevel === 2 || row.autonomyLevel === 3
      ? row.autonomyLevel
      : 0;
  return {
    botId: row.botId,
    name: row.displayName,
    role: row.role,
    isPrimary: row.kind === "primary",
    status: row.state === "paused" || row.state === "archived" ? "paused" : "idle",
    autonomyLevel: clampedAutonomy,
    soulSha256: "",
    modelLabel: "default",
    harnessLabel: `tier-${row.execTier}`,
    currentRunId: null,
    ephemeralSessions: [],
    computerState: "idle",
    memoryNotes: [],
    guards: [],
    capabilities: [],
    routines: [],
    deliverables: [],
    vaultCredentialRefs: [],
    usageSummary: { tokens24h: 0, costUsd24h: 0 },
  };
}

export interface BotsPageProps {
  readonly initialBots?: BotRosterItem[];
  readonly initialRooms?: BotRoomSummary[];
  readonly initialLibrary?: readonly BotLibraryEntry[];
  readonly initialPageBundle?: CompiledPageBundle | null;
  readonly initialWorktree?: WorktreeCockpitSnapshot | null;
  readonly initialWalkthrough?: WalkthroughGraph | null;
  readonly initialInstallPreview?: PackInstallPreview | null;
  readonly onTicketDispatched?: (ticket: CardTicketDispatch) => void;
  readonly onHumanSteer?: (sessionId: string, message: string) => void;
}

export function BotsPage({
  initialBots = [],
  initialRooms = [],
  initialLibrary = [],
  initialPageBundle = null,
  initialWorktree = null,
  initialWalkthrough = null,
  initialInstallPreview = null,
  onTicketDispatched,
  onHumanSteer,
}: BotsPageProps = {}) {
  const [bots, setBots] = useState<BotRosterItem[]>(initialBots);
  const [status, setStatus] = useState<BotsStatusPayload | null>(null);
  const [selectedNodeId, setSelectedNodeId] = useState<string | null>(null);
  const [installPreview, setInstallPreview] = useState<PackInstallPreview | null>(
    initialInstallPreview,
  );
  const [activeBundle] = useState<CompiledPageBundle | null>(initialPageBundle);
  const [lastDispatchedTicket, setLastDispatchedTicket] = useState<string | null>(null);
  const [dispatchError, setDispatchError] = useState<string | null>(null);

  useEffect(() => {
    const controller = new AbortController();
    const load = async () => {
      try {
        const [statusRes, botsRes] = await Promise.all([
          fetch(`${serverOrigin}/api/bots/status`, {
            credentials: "include",
            signal: controller.signal,
          }),
          fetch(`${serverOrigin}/api/bots`, {
            credentials: "include",
            signal: controller.signal,
          }),
        ]);
        if (controller.signal.aborted) return;
        if (statusRes.ok) {
          const parsedStatus = (await statusRes.json()) as BotsStatusPayload;
          setStatus(parsedStatus);
        }
        if (botsRes.ok) {
          const parsedBots = (await botsRes.json()) as { bots?: BotApiSummaryRow[] };
          if (Array.isArray(parsedBots.bots) && parsedBots.bots.length > 0) {
            setBots(parsedBots.bots.map(mapApiBotToRosterItem));
          }
        }
      } catch {}
    };
    void load();
    return () => controller.abort();
  }, []);

  const handleDispatchTicket = (ticket: CardTicketDispatch) => {
    setDispatchError(null);
    if (ticket.action === "take_control" || ticket.action === "hand_back") {
      void fetch(`${serverOrigin}/api/bots/tickets/dispatch`, {
        method: "POST",
        credentials: "include",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          kind: "control",
          action: ticket.action,
        }),
      })
        .then(async (res) => {
          if (res.ok) {
            setLastDispatchedTicket(`${ticket.cardId}:${ticket.action}`);
            onTicketDispatched?.(ticket);
            return;
          }
          const err = (await res.json().catch(() => null)) as {
            error?: { message?: string };
          } | null;
          setDispatchError(err?.error?.message ?? `Dispatch failed (${res.status})`);
        })
        .catch(() => {
          setDispatchError("Failed to reach Desk server");
        });
      return;
    }
    if (onTicketDispatched) {
      setLastDispatchedTicket(`${ticket.cardId}:${ticket.action}`);
      onTicketDispatched(ticket);
      return;
    }
    setDispatchError(`Signed action ticket required for "${ticket.action}"`);
  };

  const handleHumanSteer = (message: string) => {
    const sessionId = initialWorktree?.activeCodingSessionId;
    const trimmed = message.trim();
    if (!sessionId || !trimmed) return;
    setDispatchError(null);
    void fetch(`${serverOrigin}/api/sessions/${encodeURIComponent(sessionId)}/messages`, {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        input: { text: trimmed },
        whenBusy: "steer",
      }),
    })
      .then(async (res) => {
        if (res.ok) {
          onHumanSteer?.(sessionId, trimmed);
          return;
        }
        const err = (await res.json().catch(() => null)) as {
          error?: { message?: string };
        } | null;
        setDispatchError(err?.error?.message ?? `Steer failed (${res.status})`);
      })
      .catch(() => {
        setDispatchError("Failed to reach Desk server");
      });
  };

  return (
    <div className="flex h-full flex-col gap-4 overflow-y-auto p-4">
      {status ? (
        <div
          className="flex items-center gap-3 rounded-md border px-3 py-2 text-xs text-muted-foreground"
          data-testid="bots-status-bar"
        >
          <span>E-STOP: {status.estop ? "ACTIVE" : "OFF"}</span>
          <span>Driver: {status.runDriverRunning ? "RUNNING" : "STOPPED"}</span>
          <span>Class B: {status.classBEnabled ? "ON" : "OFF"}</span>
          {lastDispatchedTicket ? <span>Last Ticket: {lastDispatchedTicket}</span> : null}
          {dispatchError ? <span className="text-destructive">{dispatchError}</span> : null}
        </div>
      ) : null}
      <BotWorkspace
        bots={bots}
        rooms={initialRooms}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        onDispatchTicket={handleDispatchTicket}
      />
      {initialLibrary.length > 0 ? <BotLibraryPanel entries={initialLibrary} /> : null}
      {activeBundle ? <BotPagesViewer bundle={activeBundle} /> : null}
      {initialWorktree ? (
        <WorktreeCockpitPanel snapshot={initialWorktree} onHumanSteer={handleHumanSteer} />
      ) : null}
      {initialWalkthrough ? (
        <WalkthroughSvgGraph
          graph={initialWalkthrough}
          selectedNodeId={selectedNodeId}
          onSelectNode={setSelectedNodeId}
        />
      ) : null}
      {installPreview ? (
        <BotPackInstallerModal
          preview={installPreview}
          onConfirmInstall={() => setInstallPreview(null)}
          onCancel={() => setInstallPreview(null)}
        />
      ) : null}
    </div>
  );
}
