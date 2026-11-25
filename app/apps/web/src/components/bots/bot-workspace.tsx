import { useEffect, useMemo, useRef, useState } from "react";
import { type BotCardItem, BotCardView, type CardTicketDispatch } from "./bot-cards";

export type BotInspectorTab =
  | "overview"
  | "live_computer"
  | "memory_notes"
  | "permissions"
  | "routines"
  | "library_vault"
  | "usage";

export interface BotRosterItem {
  botId: string;
  name: string;
  role: string;
  isPrimary: boolean;
  status: "idle" | "thinking" | "browsing" | "waiting" | "delegating" | "paused";
  autonomyLevel: 0 | 1 | 2 | 3;
  soulSha256: string;
  modelLabel: string;
  harnessLabel: string;
  currentRunId?: string | null;
  ephemeralSessions: Array<{ sessionId: string; title: string }>;
  computerState: "idle" | "bot_control" | "wall_wait" | "human_control";
  memoryNotes: Array<{
    noteId: string;
    title: string;
    provenance: "owner" | "bot_proposed" | "external";
    status: "active" | "pending" | "quarantined";
    expiresAt?: string;
  }>;
  guards: Array<{ actionClass: string; mode: string }>;
  capabilities: Array<{ capability: string; granted: boolean }>;
  routines: Array<{
    routineId: string;
    name: string;
    triggerKind: string;
    precheckStatus: "ok" | "quiet" | "failed" | "paused";
    lastTickResult: string;
  }>;
  deliverables: Array<{
    artifactId: string;
    filename: string;
    receiptStatus: "sealed" | "pending_signoff" | "failed";
  }>;
  vaultCredentialRefs: Array<{ refId: string; label: string; scopeHost: string }>;
  usageSummary: {
    tokens24h: number;
    costUsd24h: number;
    detectorAlert?: string | null;
  };
}

export interface BotRoomSummary {
  roomId: string;
  name: string;
  memberCount: number;
  activeChainStatus: "idle" | "running" | "halted_loop";
}

export interface WorkspaceLinkItem {
  id: string;
  name: string;
  kind: "studio" | "af_project";
  categoryLabel: string;
  updatedAt: string;
}

export interface BotWorkspaceProps {
  bots: BotRosterItem[];
  rooms: BotRoomSummary[];
  needsYouCards: BotCardItem[];
  studios: WorkspaceLinkItem[];
  afProjects: WorkspaceLinkItem[];
  onDispatchTicket: (ticket: CardTicketDispatch) => void;
  onTakeControl?: (botId: string) => void;
  onHandBackControl?: (botId: string) => void;
  onAutonomyChange?: (botId: string, level: 0 | 1 | 2 | 3) => void;
  onSubscribeComputerFrames?: (botId: string) => () => void;
}

const INSPECTOR_TABS: ReadonlyArray<{ id: BotInspectorTab; label: string }> = [
  { id: "overview", label: "Overview" },
  { id: "live_computer", label: "Live Computer" },
  { id: "memory_notes", label: "Memory Notes" },
  { id: "permissions", label: "Permissions" },
  { id: "routines", label: "Routines" },
  { id: "library_vault", label: "Library / Vault" },
  { id: "usage", label: "Usage" },
];

const WORK_RECENT_CAP = 5;

export function BotWorkspace({
  bots,
  rooms,
  needsYouCards,
  studios,
  afProjects,
  onDispatchTicket,
  onTakeControl,
  onHandBackControl,
  onAutonomyChange,
  onSubscribeComputerFrames,
}: BotWorkspaceProps) {
  const orderedBots = useMemo(() => {
    return [...bots].sort((a, b) => Number(b.isPrimary) - Number(a.isPrimary));
  }, [bots]);

  const [selectedView, setSelectedView] = useState<"needs_you" | "bot" | "room">("needs_you");
  const [selectedBotId, setSelectedBotId] = useState<string>(orderedBots[0]?.botId ?? "");
  const [selectedRoomId, setSelectedRoomId] = useState<string>(rooms[0]?.roomId ?? "");
  const [workExpanded, setWorkExpanded] = useState(false);
  const [workSearch, setWorkSearch] = useState("");
  const [expandedEphemeralBotId, setExpandedEphemeralBotId] = useState<string | null>(null);
  const [inspectorOpen, setInspectorOpen] = useState(true);
  const [inspectorTab, setInspectorTab] = useState<BotInspectorTab>("overview");

  const activeBot = useMemo(
    () => orderedBots.find((b) => b.botId === selectedBotId) ?? orderedBots[0] ?? null,
    [orderedBots, selectedBotId],
  );
  const activeBotId = activeBot?.botId ?? null;

  const activeRoom = useMemo(
    () => rooms.find((r) => r.roomId === selectedRoomId) ?? rooms[0] ?? null,
    [rooms, selectedRoomId],
  );

  const subscribeFramesRef = useRef(onSubscribeComputerFrames);
  subscribeFramesRef.current = onSubscribeComputerFrames;
  const hasFrameSubscriber = Boolean(onSubscribeComputerFrames);

  useEffect(() => {
    if (
      !inspectorOpen ||
      inspectorTab !== "live_computer" ||
      !activeBotId ||
      !hasFrameSubscriber ||
      !subscribeFramesRef.current
    ) {
      return;
    }
    const unsubscribe = subscribeFramesRef.current(activeBotId);
    return () => {
      unsubscribe();
    };
  }, [inspectorOpen, inspectorTab, activeBotId, hasFrameSubscriber]);

  const visibleStudios = useMemo(() => {
    const q = workSearch.trim().toLowerCase();
    const filtered = q
      ? studios.filter(
          (item) =>
            item.name.toLowerCase().includes(q) || item.categoryLabel.toLowerCase().includes(q),
        )
      : studios.slice(0, WORK_RECENT_CAP);
    return filtered;
  }, [studios, workSearch]);

  const visibleProjects = useMemo(() => {
    const q = workSearch.trim().toLowerCase();
    const filtered = q
      ? afProjects.filter(
          (item) =>
            item.name.toLowerCase().includes(q) || item.categoryLabel.toLowerCase().includes(q),
        )
      : afProjects.slice(0, WORK_RECENT_CAP);
    return filtered;
  }, [afProjects, workSearch]);

  const activeBotCards = useMemo(() => {
    if (!activeBot) return [];
    return needsYouCards.filter((card) => card.botId === activeBot.botId);
  }, [needsYouCards, activeBot]);

  return (
    <div data-testid="bot-workspace" className="grid grid-cols-12 gap-3 p-3">
      <aside
        aria-label="Bot workspace sidebar"
        className="col-span-3 flex flex-col gap-3 border-r pr-3"
      >
        <section data-testid="sidebar-group-needs-you">
          <button
            type="button"
            onClick={() => setSelectedView("needs_you")}
            className="w-full text-left font-semibold text-sm flex items-center justify-between py-1"
          >
            <span>Needs you</span>
            <span data-testid="needs-you-count">{needsYouCards.length}</span>
          </button>
        </section>

        <section data-testid="sidebar-group-bots" className="flex flex-col gap-1">
          <div className="text-xs font-semibold uppercase opacity-70">
            Bots ({orderedBots.length})
          </div>
          {orderedBots.map((bot) => {
            const showEphemeral = expandedEphemeralBotId === bot.botId;
            return (
              <div key={bot.botId} className="flex flex-col">
                <div className="flex items-center justify-between gap-1">
                  <button
                    type="button"
                    onClick={() => {
                      setSelectedBotId(bot.botId);
                      setSelectedView("bot");
                    }}
                    className="flex-1 text-left text-sm py-1"
                  >
                    {bot.isPrimary ? "★ " : ""}
                    {bot.name}
                  </button>
                  {bot.ephemeralSessions.length > 0 ? (
                    <button
                      type="button"
                      aria-expanded={showEphemeral}
                      onClick={() => setExpandedEphemeralBotId(showEphemeral ? null : bot.botId)}
                      className="text-xs opacity-70 px-1"
                    >
                      +{bot.ephemeralSessions.length}
                    </button>
                  ) : null}
                </div>
                {showEphemeral ? (
                  <ul className="pl-4 text-xs opacity-80">
                    {bot.ephemeralSessions.map((sess) => (
                      <li key={sess.sessionId}>{sess.title}</li>
                    ))}
                  </ul>
                ) : null}
              </div>
            );
          })}
        </section>

        <section data-testid="sidebar-group-rooms" className="flex flex-col gap-1">
          <div className="text-xs font-semibold uppercase opacity-70">Rooms ({rooms.length})</div>
          {rooms.map((room) => (
            <button
              key={room.roomId}
              type="button"
              onClick={() => {
                setSelectedRoomId(room.roomId);
                setSelectedView("room");
              }}
              className="text-left text-sm py-1 flex items-center justify-between"
            >
              <span>{room.name}</span>
              <span className="text-xs opacity-70">{room.memberCount}</span>
            </button>
          ))}
        </section>

        <section data-testid="sidebar-group-work" className="flex flex-col gap-1">
          <button
            type="button"
            aria-expanded={workExpanded}
            onClick={() => setWorkExpanded((prev) => !prev)}
            className="text-left text-xs font-semibold uppercase opacity-70 py-1"
          >
            Work {workExpanded ? "▾" : "▸"}
          </button>
          {workExpanded ? (
            <div data-testid="work-expanded-panel" className="flex flex-col gap-2 pl-2">
              <input
                type="search"
                aria-label="Work 공간 검색"
                placeholder="스튜디오·프로젝트 검색"
                value={workSearch}
                onChange={(event) => setWorkSearch(event.target.value)}
                className="rounded border px-2 py-1 text-xs"
              />
              <div>
                <div className="text-xs font-medium opacity-70">Studios ({studios.length})</div>
                <ul data-testid="work-studios-list" className="text-xs flex flex-col gap-0.5">
                  {visibleStudios.map((studio) => (
                    <li key={studio.id}>{studio.name}</li>
                  ))}
                </ul>
              </div>
              <div>
                <div className="text-xs font-medium opacity-70">Projects ({afProjects.length})</div>
                <ul data-testid="work-projects-list" className="text-xs flex flex-col gap-0.5">
                  {visibleProjects.map((project) => (
                    <li key={project.id}>{project.name}</li>
                  ))}
                </ul>
              </div>
            </div>
          ) : null}
        </section>
      </aside>

      <main className="col-span-5 flex flex-col gap-3">
        <div className="flex items-center justify-end">
          <button
            type="button"
            data-testid="toggle-inspector-btn"
            onClick={() => setInspectorOpen((prev) => !prev)}
            className="rounded border px-2 py-1 text-xs"
          >
            {inspectorOpen ? "Inspector 닫기" : "Inspector 열기"}
          </button>
        </div>

        {selectedView === "needs_you" ? (
          <section data-testid="needs-you-feed" className="flex flex-col gap-2">
            <h2 className="text-base font-semibold">Needs you ({needsYouCards.length})</h2>
            {needsYouCards.map((card) => (
              <BotCardView key={card.cardId} card={card} onDispatchTicket={onDispatchTicket} />
            ))}
          </section>
        ) : null}

        {selectedView === "bot" && activeBot ? (
          <section data-testid="bot-thread-view" className="flex flex-col gap-2">
            <h2 className="text-base font-semibold">{activeBot.name}</h2>
            <p className="text-xs opacity-75">{activeBot.role}</p>
            {activeBotCards.map((card) => (
              <BotCardView key={card.cardId} card={card} onDispatchTicket={onDispatchTicket} />
            ))}
          </section>
        ) : null}

        {selectedView === "room" && activeRoom ? (
          <section data-testid="room-thread-view" className="flex flex-col gap-2">
            <h2 className="text-base font-semibold">{activeRoom.name}</h2>
            <div className="text-xs opacity-75">
              참여 봇 {activeRoom.memberCount}명 · 체인 상태: {activeRoom.activeChainStatus}
            </div>
          </section>
        ) : null}
      </main>

      {inspectorOpen && activeBot ? (
        <section
          aria-label="Bot Inspector"
          data-testid="bot-inspector"
          className="col-span-4 border-l pl-3 flex flex-col gap-2"
        >
          <div role="tablist" aria-label="Inspector tabs" className="flex flex-wrap gap-1">
            {INSPECTOR_TABS.map((tab) => (
              <button
                key={tab.id}
                type="button"
                role="tab"
                aria-selected={inspectorTab === tab.id}
                onClick={() => setInspectorTab(tab.id)}
                className="rounded border px-2 py-1 text-xs"
              >
                {tab.label}
              </button>
            ))}
          </div>

          <div
            data-testid={`inspector-panel-${inspectorTab}`}
            className="text-xs flex flex-col gap-2"
          >
            {inspectorTab === "overview" ? (
              <div>
                <div className="font-semibold">{activeBot.name}</div>
                <div>역할: {activeBot.role}</div>
                <div>
                  모델/하네스: {activeBot.modelLabel} · {activeBot.harnessLabel}
                </div>
                <div>SOUL SHA-256: {activeBot.soulSha256.slice(0, 12)}</div>
                <div>현재 Run: {activeBot.currentRunId ?? "없음"}</div>
              </div>
            ) : null}

            {inspectorTab === "live_computer" ? (
              <div className="flex flex-col gap-2">
                <div>제어 상태: {activeBot.computerState}</div>
                <div className="flex gap-2">
                  <button
                    type="button"
                    onClick={() => onTakeControl?.(activeBot.botId)}
                    className="rounded border px-2 py-1"
                  >
                    Take control
                  </button>
                  <button
                    type="button"
                    onClick={() => onHandBackControl?.(activeBot.botId)}
                    className="rounded border px-2 py-1"
                  >
                    Hand back
                  </button>
                </div>
              </div>
            ) : null}

            {inspectorTab === "memory_notes" ? (
              <ul className="flex flex-col gap-1">
                {activeBot.memoryNotes.map((note) => (
                  <li key={note.noteId} className="rounded border p-1.5">
                    <div>{note.title}</div>
                    <div className="opacity-70">
                      출처: {note.provenance} · 상태: {note.status}
                      {note.expiresAt ? ` · 만료: ${note.expiresAt}` : ""}
                    </div>
                  </li>
                ))}
              </ul>
            ) : null}

            {inspectorTab === "permissions" ? (
              <div className="flex flex-col gap-2">
                <label className="flex items-center gap-2">
                  <span>자율 등급 L{activeBot.autonomyLevel}</span>
                  <input
                    type="range"
                    min={0}
                    max={3}
                    step={1}
                    aria-label="Autonomy level"
                    value={activeBot.autonomyLevel}
                    onChange={(event) => {
                      const next = Number(event.target.value) as 0 | 1 | 2 | 3;
                      onAutonomyChange?.(activeBot.botId, next);
                    }}
                  />
                </label>
                <ul>
                  {activeBot.guards.map((g) => (
                    <li key={g.actionClass}>
                      {g.actionClass}: {g.mode}
                    </li>
                  ))}
                </ul>
                <ul>
                  {activeBot.capabilities.map((cap) => (
                    <li key={cap.capability}>
                      {cap.capability}: {cap.granted ? "허용" : "요청됨"}
                    </li>
                  ))}
                </ul>
              </div>
            ) : null}

            {inspectorTab === "routines" ? (
              <ul className="flex flex-col gap-1">
                {activeBot.routines.map((rt) => (
                  <li key={rt.routineId} className="rounded border p-1.5">
                    <div>
                      {rt.name} ({rt.triggerKind})
                    </div>
                    <div className="opacity-70">
                      precheck: {rt.precheckStatus} · 최근: {rt.lastTickResult}
                    </div>
                  </li>
                ))}
              </ul>
            ) : null}

            {inspectorTab === "library_vault" ? (
              <div className="flex flex-col gap-2">
                <div>
                  <div className="font-semibold">Deliverables</div>
                  <ul>
                    {activeBot.deliverables.map((del) => (
                      <li key={del.artifactId}>
                        {del.filename} ({del.receiptStatus})
                      </li>
                    ))}
                  </ul>
                </div>
                <div>
                  <div className="font-semibold">Vault 자격 증명 참조 (평문 비노출)</div>
                  <ul>
                    {activeBot.vaultCredentialRefs.map((ref) => (
                      <li key={ref.refId}>
                        {ref.label} · {ref.scopeHost} ({ref.refId})
                      </li>
                    ))}
                  </ul>
                </div>
              </div>
            ) : null}

            {inspectorTab === "usage" ? (
              <div className="flex flex-col gap-1">
                <div>24시간 토큰: {activeBot.usageSummary.tokens24h}</div>
                <div>24시간 추정 비용: ${activeBot.usageSummary.costUsd24h.toFixed(2)}</div>
                {activeBot.usageSummary.detectorAlert ? (
                  <div className="rounded border p-1.5">{activeBot.usageSummary.detectorAlert}</div>
                ) : null}
              </div>
            ) : null}
          </div>
        </section>
      ) : null}
    </div>
  );
}
