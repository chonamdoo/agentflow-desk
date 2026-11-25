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

export interface LiveComputerFrame {
  readonly seq?: number;
  readonly botId: string;
  readonly timestamp: number;
  readonly url?: string | null;
  readonly mimeType?: string;
  readonly previewUrl?: string | null;
  readonly width?: number;
  readonly height?: number;
  readonly redacted?: boolean;
  readonly arbiterOwner?: string | null;
}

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
  selectedBotId?: string;
  onSelectBot?: (botId: string) => void;
  liveComputerFrame?: LiveComputerFrame | null;
  liveComputerConnected?: boolean;
  onToggleBotState?: (botId: string, nextState: "active" | "paused") => void;
  onDeleteBot?: (botId: string) => void;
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

const AUTONOMY_BADGE_STYLES: Record<0 | 1 | 2 | 3, string> = {
  0: "border-status-waiting/35 bg-status-waiting/15 text-status-waiting",
  1: "border-border bg-muted text-muted-foreground",
  2: "border-status-running/35 bg-status-running/15 text-status-running",
  3: "border-indigo-500/35 bg-indigo-500/15 text-indigo-700 dark:text-indigo-300",
};

const COMPUTER_STATE_STYLES: Record<BotRosterItem["computerState"], string> = {
  idle: "border-border bg-muted text-muted-foreground",
  bot_control: "border-status-running/35 bg-status-running/15 text-status-running",
  wall_wait: "border-status-waiting/35 bg-status-waiting/15 text-status-waiting",
  human_control: "border-sky-500/35 bg-sky-500/15 text-sky-700 dark:text-sky-300",
};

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
  selectedBotId: controlledBotId,
  onSelectBot,
  liveComputerFrame,
  liveComputerConnected,
  onToggleBotState,
  onDeleteBot,
}: BotWorkspaceProps) {
  const orderedBots = useMemo(() => {
    return [...bots].sort((a, b) => Number(b.isPrimary) - Number(a.isPrimary));
  }, [bots]);

  const [selectedView, setSelectedView] = useState<"needs_you" | "bot" | "room">("needs_you");
  const [internalSelectedBotId, setInternalSelectedBotId] = useState<string>(
    orderedBots[0]?.botId ?? "",
  );
  const [selectedRoomId, setSelectedRoomId] = useState<string>(rooms[0]?.roomId ?? "");
  const [workExpanded, setWorkExpanded] = useState(false);
  const [workSearch, setWorkSearch] = useState("");
  const [expandedEphemeralBotId, setExpandedEphemeralBotId] = useState<string | null>(null);
  const [inspectorOpen, setInspectorOpen] = useState(true);
  const [inspectorTab, setInspectorTab] = useState<BotInspectorTab>("overview");

  const effectiveBotId = controlledBotId ?? internalSelectedBotId;

  const activeBot = useMemo(
    () => orderedBots.find((b) => b.botId === effectiveBotId) ?? orderedBots[0] ?? null,
    [orderedBots, effectiveBotId],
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

  const selectBot = (botId: string) => {
    setInternalSelectedBotId(botId);
    onSelectBot?.(botId);
    setSelectedView("bot");
  };

  return (
    <div
      data-testid="bot-workspace"
      className="grid grid-cols-1 gap-3 rounded-xl border border-border bg-card p-3 lg:grid-cols-12"
    >
      <aside
        aria-label="Bot workspace sidebar"
        className="flex flex-col gap-3 border-b border-border pb-3 lg:col-span-3 lg:border-r lg:border-b-0 lg:pr-3 lg:pb-0"
      >
        <section data-testid="sidebar-group-needs-you">
          <button
            type="button"
            onClick={() => setSelectedView("needs_you")}
            className={`flex w-full items-center justify-between rounded-lg px-2.5 py-1.5 text-left text-sm font-semibold transition-colors ${
              selectedView === "needs_you"
                ? "bg-status-waiting/15 text-status-waiting"
                : "text-foreground hover:bg-accent"
            }`}
          >
            <span>Needs you</span>
            <span
              data-testid="needs-you-count"
              className="rounded-full bg-status-waiting/20 px-2 py-0.5 font-mono text-xs tabular-nums"
            >
              {needsYouCards.length}
            </span>
          </button>
        </section>

        <section data-testid="sidebar-group-bots" className="flex flex-col gap-1">
          <div className="px-2 text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">
            Bots ({orderedBots.length})
          </div>
          {orderedBots.map((bot) => {
            const showEphemeral = expandedEphemeralBotId === bot.botId;
            const isSelected = selectedView === "bot" && activeBot?.botId === bot.botId;
            return (
              <div key={bot.botId} className="flex flex-col">
                <div
                  className={`flex items-center justify-between gap-1 rounded-lg px-2 py-1 transition-colors ${
                    isSelected ? "bg-accent text-accent-foreground" : "hover:bg-accent/60"
                  }`}
                >
                  <button
                    type="button"
                    onClick={() => selectBot(bot.botId)}
                    className="flex flex-1 items-center justify-between gap-1.5 text-left text-sm"
                  >
                    <span className="truncate font-medium">
                      {bot.isPrimary ? "★ " : ""}
                      {bot.name}
                    </span>
                    <span
                      className={`shrink-0 rounded-full border px-1.5 py-0.5 font-mono text-[10px] font-semibold ${AUTONOMY_BADGE_STYLES[bot.autonomyLevel]}`}
                    >
                      L{bot.autonomyLevel}
                    </span>
                  </button>
                  {bot.ephemeralSessions.length > 0 ? (
                    <button
                      type="button"
                      aria-expanded={showEphemeral}
                      onClick={() => setExpandedEphemeralBotId(showEphemeral ? null : bot.botId)}
                      className="rounded px-1 text-xs text-muted-foreground hover:bg-muted"
                    >
                      +{bot.ephemeralSessions.length}
                    </button>
                  ) : null}
                </div>
                {showEphemeral ? (
                  <ul className="flex flex-col gap-0.5 pl-5 text-xs text-muted-foreground">
                    {bot.ephemeralSessions.map((sess) => (
                      <li key={sess.sessionId} className="truncate py-0.5">
                        ↳ {sess.title}
                      </li>
                    ))}
                  </ul>
                ) : null}
              </div>
            );
          })}
        </section>

        <section data-testid="sidebar-group-rooms" className="flex flex-col gap-1">
          <div className="px-2 text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">
            Rooms ({rooms.length})
          </div>
          {rooms.map((room) => {
            const isSelected = selectedView === "room" && activeRoom?.roomId === room.roomId;
            return (
              <button
                key={room.roomId}
                type="button"
                onClick={() => {
                  setSelectedRoomId(room.roomId);
                  setSelectedView("room");
                }}
                className={`flex items-center justify-between rounded-lg px-2 py-1 text-left text-sm transition-colors ${
                  isSelected ? "bg-accent text-accent-foreground" : "hover:bg-accent/60"
                }`}
              >
                <span className="truncate">{room.name}</span>
                <span className="font-mono text-xs text-muted-foreground">{room.memberCount}</span>
              </button>
            );
          })}
        </section>

        <section data-testid="sidebar-group-work" className="flex flex-col gap-1">
          <button
            type="button"
            aria-expanded={workExpanded}
            onClick={() => setWorkExpanded((prev) => !prev)}
            className="px-2 py-1 text-left text-[11px] font-semibold tracking-wider text-muted-foreground uppercase hover:text-foreground"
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
                className="rounded-md border border-input bg-surface px-2 py-1 text-xs text-foreground placeholder:text-muted-foreground"
              />
              <div>
                <div className="text-xs font-medium text-muted-foreground">
                  Studios ({studios.length})
                </div>
                <ul
                  data-testid="work-studios-list"
                  className="mt-0.5 flex flex-col gap-0.5 text-xs"
                >
                  {visibleStudios.map((studio) => (
                    <li key={studio.id} className="truncate py-0.5 text-foreground/90">
                      {studio.name}
                    </li>
                  ))}
                </ul>
              </div>
              <div>
                <div className="text-xs font-medium text-muted-foreground">
                  Projects ({afProjects.length})
                </div>
                <ul
                  data-testid="work-projects-list"
                  className="mt-0.5 flex flex-col gap-0.5 text-xs"
                >
                  {visibleProjects.map((project) => (
                    <li key={project.id} className="truncate py-0.5 text-foreground/90">
                      {project.name}
                    </li>
                  ))}
                </ul>
              </div>
            </div>
          ) : null}
        </section>
      </aside>

      <main className="flex flex-col gap-3 lg:col-span-5">
        <div className="flex items-center justify-end">
          <button
            type="button"
            data-testid="toggle-inspector-btn"
            onClick={() => setInspectorOpen((prev) => !prev)}
            className="rounded-md border border-border bg-surface px-2.5 py-1 text-xs font-medium text-foreground transition-colors hover:bg-accent"
          >
            {inspectorOpen ? "Inspector 닫기" : "Inspector 열기"}
          </button>
        </div>

        {selectedView === "needs_you" ? (
          <section data-testid="needs-you-feed" className="flex flex-col gap-2.5">
            <h2 className="text-base font-semibold text-foreground">
              Needs you ({needsYouCards.length})
            </h2>
            {needsYouCards.length === 0 ? (
              <div className="rounded-lg border border-dashed border-border bg-surface/60 px-4 py-6 text-center text-xs text-muted-foreground">
                대기 중인 승인·질문·제어 요청 카드가 없습니다.
              </div>
            ) : (
              needsYouCards.map((card) => (
                <BotCardView key={card.cardId} card={card} onDispatchTicket={onDispatchTicket} />
              ))
            )}
          </section>
        ) : null}

        {selectedView === "bot" && activeBot ? (
          <section data-testid="bot-thread-view" className="flex flex-col gap-2.5">
            <div className="flex items-center justify-between gap-2">
              <div>
                <h2 className="text-base font-semibold text-foreground">{activeBot.name}</h2>
                <p className="text-xs text-muted-foreground">{activeBot.role}</p>
              </div>
              <span
                className={`rounded-full border px-2 py-0.5 font-mono text-[11px] font-semibold ${AUTONOMY_BADGE_STYLES[activeBot.autonomyLevel]}`}
              >
                L{activeBot.autonomyLevel} · {activeBot.status}
              </span>
            </div>
            {activeBotCards.length === 0 ? (
              <div className="rounded-lg border border-dashed border-border bg-surface/60 px-4 py-5 text-xs text-muted-foreground">
                이 봇에 대기 중인 카드가 없습니다.
              </div>
            ) : (
              activeBotCards.map((card) => (
                <BotCardView key={card.cardId} card={card} onDispatchTicket={onDispatchTicket} />
              ))
            )}
          </section>
        ) : null}

        {selectedView === "room" && activeRoom ? (
          <section data-testid="room-thread-view" className="flex flex-col gap-2">
            <h2 className="text-base font-semibold text-foreground">{activeRoom.name}</h2>
            <div className="rounded-lg border border-border bg-surface px-3 py-2 text-xs text-muted-foreground">
              참여 봇 {activeRoom.memberCount}명 · 체인 상태: {activeRoom.activeChainStatus}
            </div>
          </section>
        ) : null}
      </main>

      {inspectorOpen && activeBot ? (
        <section
          aria-label="Bot Inspector"
          data-testid="bot-inspector"
          className="flex flex-col gap-2.5 border-t border-border pt-3 lg:col-span-4 lg:border-t-0 lg:border-l lg:pt-0 lg:pl-3"
        >
          <div role="tablist" aria-label="Inspector tabs" className="flex flex-wrap gap-1">
            {INSPECTOR_TABS.map((tab) => (
              <button
                key={tab.id}
                type="button"
                role="tab"
                aria-selected={inspectorTab === tab.id}
                onClick={() => setInspectorTab(tab.id)}
                className={`rounded-md border px-2 py-1 text-xs font-medium transition-colors ${
                  inspectorTab === tab.id
                    ? "border-primary bg-primary/15 text-foreground"
                    : "border-border bg-surface text-muted-foreground hover:text-foreground"
                }`}
              >
                {tab.label}
              </button>
            ))}
          </div>

          <div
            data-testid={`inspector-panel-${inspectorTab}`}
            className="flex flex-col gap-2 text-xs text-foreground"
          >
            {inspectorTab === "overview" ? (
              <div className="flex flex-col gap-2 rounded-lg border border-border bg-surface p-3">
                <div className="font-semibold text-foreground">{activeBot.name}</div>
                <div className="text-muted-foreground">역할: {activeBot.role}</div>
                <div>
                  모델/하네스: {activeBot.modelLabel} · {activeBot.harnessLabel}
                </div>
                <div className="font-mono text-[11px] text-muted-foreground">
                  SOUL SHA-256: {activeBot.soulSha256.slice(0, 12)}
                </div>
                <div>현재 Run: {activeBot.currentRunId ?? "없음"}</div>
                {onToggleBotState || onDeleteBot ? (
                  <div className="flex flex-wrap gap-2 pt-1">
                    {onToggleBotState ? (
                      <button
                        type="button"
                        data-testid="inspector-toggle-bot-state"
                        onClick={() =>
                          onToggleBotState(
                            activeBot.botId,
                            activeBot.status === "paused" ? "active" : "paused",
                          )
                        }
                        className="rounded-md border border-border bg-card px-2.5 py-1 text-xs font-medium hover:bg-accent"
                      >
                        {activeBot.status === "paused" ? "Resume Bot" : "Pause Bot"}
                      </button>
                    ) : null}
                    {onDeleteBot ? (
                      <button
                        type="button"
                        data-testid="inspector-archive-bot"
                        onClick={() => onDeleteBot(activeBot.botId)}
                        className="rounded-md border border-destructive/40 bg-destructive/10 px-2.5 py-1 text-xs font-medium text-destructive hover:bg-destructive/20"
                      >
                        Archive Bot
                      </button>
                    ) : null}
                  </div>
                ) : null}
              </div>
            ) : null}

            {inspectorTab === "live_computer" ? (
              <div className="flex flex-col gap-2.5 rounded-lg border border-border bg-surface p-3">
                <div className="flex items-center justify-between gap-2">
                  <span>제어 상태: {activeBot.computerState}</span>
                  <span
                    className={`rounded-full border px-2 py-0.5 text-[10px] font-semibold ${COMPUTER_STATE_STYLES[activeBot.computerState]}`}
                  >
                    {liveComputerConnected ? "STREAM LIVE" : activeBot.computerState}
                  </span>
                </div>
                {liveComputerFrame && liveComputerFrame.botId === activeBot.botId ? (
                  <div
                    data-testid="live-computer-frame-panel"
                    className="flex flex-col gap-1.5 rounded-md border border-border bg-card p-2 text-[11px]"
                  >
                    <div className="flex items-center justify-between font-mono text-muted-foreground">
                      <span className="truncate">{liveComputerFrame.url ?? "about:blank"}</span>
                      <span>
                        {liveComputerFrame.arbiterOwner
                          ? `owner:${liveComputerFrame.arbiterOwner}`
                          : "frame"}
                      </span>
                    </div>
                    {liveComputerFrame.previewUrl ? (
                      <img
                        src={liveComputerFrame.previewUrl}
                        alt={`Live computer frame for ${activeBot.name}`}
                        className="max-h-48 w-full rounded border border-border object-contain"
                      />
                    ) : (
                      <div className="rounded border border-dashed border-border px-2 py-4 text-center text-muted-foreground">
                        {liveComputerFrame.redacted
                          ? "HUMAN CONTROL / REDACTED FRAME"
                          : `Frame #${liveComputerFrame.seq ?? 0}`}
                      </div>
                    )}
                  </div>
                ) : null}
                <div className="flex gap-2">
                  <button
                    type="button"
                    onClick={() => onTakeControl?.(activeBot.botId)}
                    className="rounded-md border border-primary bg-primary px-2.5 py-1 font-medium text-primary-foreground transition-colors hover:bg-primary/90"
                  >
                    Take control
                  </button>
                  <button
                    type="button"
                    onClick={() => onHandBackControl?.(activeBot.botId)}
                    className="rounded-md border border-border bg-card px-2.5 py-1 font-medium text-foreground transition-colors hover:bg-accent"
                  >
                    Hand back
                  </button>
                </div>
              </div>
            ) : null}

            {inspectorTab === "memory_notes" ? (
              <ul className="flex flex-col gap-1.5">
                {activeBot.memoryNotes.map((note) => (
                  <li key={note.noteId} className="rounded-lg border border-border bg-surface p-2">
                    <div className="font-medium text-foreground">{note.title}</div>
                    <div className="mt-0.5 text-muted-foreground">
                      출처: {note.provenance} · 상태: {note.status}
                      {note.expiresAt ? ` · 만료: ${note.expiresAt}` : ""}
                    </div>
                  </li>
                ))}
              </ul>
            ) : null}

            {inspectorTab === "permissions" ? (
              <div className="flex flex-col gap-2.5 rounded-lg border border-border bg-surface p-3">
                <label className="flex items-center gap-2">
                  <span className="font-semibold">자율 등급 L{activeBot.autonomyLevel}</span>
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
                <ul className="flex flex-col gap-1">
                  {activeBot.guards.map((g) => (
                    <li key={g.actionClass} className="font-mono text-[11px]">
                      {g.actionClass}: {g.mode}
                    </li>
                  ))}
                </ul>
                <ul className="flex flex-col gap-1">
                  {activeBot.capabilities.map((cap) => (
                    <li key={cap.capability} className="font-mono text-[11px]">
                      {cap.capability}: {cap.granted ? "허용" : "요청됨"}
                    </li>
                  ))}
                </ul>
              </div>
            ) : null}

            {inspectorTab === "routines" ? (
              <ul className="flex flex-col gap-1.5">
                {activeBot.routines.map((rt) => (
                  <li key={rt.routineId} className="rounded-lg border border-border bg-surface p-2">
                    <div className="font-medium">
                      {rt.name} ({rt.triggerKind})
                    </div>
                    <div className="mt-0.5 text-muted-foreground">
                      precheck: {rt.precheckStatus} · 최근: {rt.lastTickResult}
                    </div>
                  </li>
                ))}
              </ul>
            ) : null}

            {inspectorTab === "library_vault" ? (
              <div className="flex flex-col gap-2.5 rounded-lg border border-border bg-surface p-3">
                <div>
                  <div className="font-semibold">Deliverables</div>
                  <ul className="mt-1 flex flex-col gap-1">
                    {activeBot.deliverables.map((del) => (
                      <li key={del.artifactId}>
                        {del.filename} ({del.receiptStatus})
                      </li>
                    ))}
                  </ul>
                </div>
                <div>
                  <div className="font-semibold">Vault 자격 증명 참조 (평문 비노출)</div>
                  <ul className="mt-1 flex flex-col gap-1 font-mono text-[11px]">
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
              <div className="flex flex-col gap-1.5 rounded-lg border border-border bg-surface p-3">
                <div>24시간 토큰: {activeBot.usageSummary.tokens24h}</div>
                <div>24시간 추정 비용: ${activeBot.usageSummary.costUsd24h.toFixed(2)}</div>
                {activeBot.usageSummary.detectorAlert ? (
                  <div className="rounded-md border border-status-waiting/35 bg-status-waiting/10 p-2 text-status-waiting">
                    {activeBot.usageSummary.detectorAlert}
                  </div>
                ) : null}
              </div>
            ) : null}
          </div>
        </section>
      ) : null}
    </div>
  );
}
