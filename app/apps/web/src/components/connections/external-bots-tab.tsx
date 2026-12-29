import { Bot, Lock, MessageSquare, Users, X } from "lucide-react";
import { useState } from "react";
import { cn } from "@/lib/utils";
import {
  EXTERNAL_BOT_CATALOG,
  EXTERNAL_BOT_ROOM_BEHAVIOR_COPY,
  EXTERNAL_BOT_SECURITY_BODY,
  EXTERNAL_BOT_SECURITY_TITLE,
  type ExternalBotCatalogItem,
  type ExternalBotEntry,
  externalBotStatusMeta,
} from "./connections-model";

type ExternalBotSelection =
  | { readonly kind: "paired"; readonly botId: string }
  | { readonly kind: "catalog"; readonly id: string }
  | null;

export interface ExternalBotsTabProps {
  readonly search: string;
  readonly pairedBots?: readonly ExternalBotEntry[];
  readonly onDisconnectBot?: (botId: string) => void;
  readonly onOpenRoom?: (roomId: string) => void;
}

function statusToneClass(tone: "neutral" | "muted" | "error" | "amber"): string {
  if (tone === "error") return "text-[var(--failed)]";
  if (tone === "amber") return "text-[var(--amb)]";
  if (tone === "neutral") return "text-[var(--fg2)]";
  return "text-[var(--fg3)]";
}

export function ExternalBotsTab({
  search,
  pairedBots = [],
  onDisconnectBot,
  onOpenRoom,
}: ExternalBotsTabProps) {
  const [selection, setSelection] = useState<ExternalBotSelection | "closed">(null);
  const [confirmDisconnectId, setConfirmDisconnectId] = useState<string | null>(null);

  const query = search.trim().normalize("NFC").toLowerCase();
  const filteredPaired = pairedBots.filter((bot) => {
    if (!query) return true;
    return [bot.displayName, bot.providerLabel, bot.summary]
      .join(" ")
      .normalize("NFC")
      .toLowerCase()
      .includes(query);
  });
  const filteredCatalog = EXTERNAL_BOT_CATALOG.filter((item) => {
    if (!query) return true;
    return [item.displayName, item.providerLabel, item.summary, item.statusLabel]
      .join(" ")
      .normalize("NFC")
      .toLowerCase()
      .includes(query);
  });

  const effectiveSelection: ExternalBotSelection =
    selection === "closed"
      ? null
      : selection?.kind === "paired" && pairedBots.some((bot) => bot.botId === selection.botId)
        ? selection
        : selection?.kind === "catalog" &&
            EXTERNAL_BOT_CATALOG.some((item) => item.id === selection.id)
          ? selection
          : pairedBots[0]
            ? { kind: "paired", botId: pairedBots[0].botId }
            : EXTERNAL_BOT_CATALOG[0]
              ? { kind: "catalog", id: EXTERNAL_BOT_CATALOG[0].id }
              : null;

  const selectedPaired =
    effectiveSelection?.kind === "paired"
      ? (pairedBots.find((bot) => bot.botId === effectiveSelection.botId) ?? null)
      : null;
  const selectedCatalog: ExternalBotCatalogItem | null =
    effectiveSelection?.kind === "catalog"
      ? (EXTERNAL_BOT_CATALOG.find((item) => item.id === effectiveSelection.id) ?? null)
      : null;

  return (
    <div
      className="grid grid-cols-1 gap-6 lg:grid-cols-[minmax(0,1fr)_320px]"
      data-testid="connections-external-bots-panel"
    >
      <div className="flex min-w-0 flex-col gap-6">
        <div
          className="flex items-start gap-3 rounded-[var(--r-md)] bg-[var(--s1)] px-4 py-3"
          data-testid="external-bot-security-banner"
        >
          <Lock className="mt-0.5 size-4 shrink-0 text-[var(--fg2)]" aria-hidden="true" />
          <div className="min-w-0">
            <p className="text-[length:var(--t-ui)] font-semibold text-[var(--fg)]">
              {EXTERNAL_BOT_SECURITY_TITLE}
            </p>
            <p className="mt-0.5 text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg3)]">
              {EXTERNAL_BOT_SECURITY_BODY}
            </p>
          </div>
        </div>

        {filteredPaired.length > 0 ? (
          <section className="flex flex-col gap-1" data-testid="external-bots-paired-section">
            <h3 className="px-2 pb-1 text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]">
              연결된 외부 봇 {filteredPaired.length}
            </h3>
            <div className="flex flex-col divide-y divide-[var(--line)] overflow-hidden rounded-[var(--r-md)] bg-[var(--s1)]">
              {filteredPaired.map((bot) => {
                const meta = externalBotStatusMeta(bot.status);
                const selected = selectedPaired?.botId === bot.botId;
                return (
                  <button
                    key={bot.botId}
                    type="button"
                    data-testid={`external-bot-row-${bot.botId}`}
                    aria-current={selected ? "true" : undefined}
                    onClick={() => {
                      setConfirmDisconnectId(null);
                      setSelection({ kind: "paired", botId: bot.botId });
                    }}
                    className={cn(
                      "flex min-h-14 w-full items-center gap-3 px-4 py-3 text-left transition-colors outline-none focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)]",
                      selected ? "bg-[var(--s2)]" : "hover:bg-[var(--hov)]",
                    )}
                  >
                    <span className="grid size-8 shrink-0 place-items-center rounded-[var(--r-pill)] bg-[var(--s3)] text-[var(--fg2)]">
                      <Bot className="size-4" aria-hidden="true" />
                    </span>
                    <span className="min-w-0 flex-1">
                      <span className="block truncate text-[length:var(--t-body)] font-medium text-[var(--fg)]">
                        {bot.displayName}
                      </span>
                      <span className="block truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
                        {bot.summary} · 방 {bot.rooms.length}개
                      </span>
                    </span>
                    <span
                      className={cn(
                        "shrink-0 text-[length:var(--t-2xs)] font-medium",
                        statusToneClass(meta.tone),
                      )}
                    >
                      {meta.shortLabel}
                    </span>
                  </button>
                );
              })}
            </div>
          </section>
        ) : !query ? (
          <section
            className="rounded-[var(--r-md)] bg-[var(--s1)] px-4 py-4"
            data-testid="external-bots-empty"
          >
            <p className="text-[length:var(--t-body)] font-medium text-[var(--fg)]">
              아직 연결된 외부 봇이 없어요
            </p>
            <p className="mt-1 text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg3)]">
              외부 봇 연결 기능이 열리면 1회용 참여 키나 로그인으로 안전하게 추가할 수 있어요.
            </p>
          </section>
        ) : null}

        <section className="flex flex-col gap-1" data-testid="external-bots-catalog-section">
          <h3 className="px-2 pb-1 text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]">
            더 연결하기
          </h3>
          {filteredCatalog.length > 0 ? (
            <div className="flex flex-col divide-y divide-[var(--line)] overflow-hidden rounded-[var(--r-md)] bg-[var(--s1)]">
              {filteredCatalog.map((item) => {
                const selected = selectedCatalog?.id === item.id;
                return (
                  <button
                    key={item.id}
                    type="button"
                    data-testid={`external-bot-catalog-${item.id}`}
                    aria-current={selected ? "true" : undefined}
                    onClick={() => {
                      setConfirmDisconnectId(null);
                      setSelection({ kind: "catalog", id: item.id });
                    }}
                    className={cn(
                      "flex min-h-14 w-full items-center gap-3 px-4 py-3 text-left transition-colors outline-none focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)]",
                      selected ? "bg-[var(--s2)]" : "hover:bg-[var(--hov)]",
                    )}
                  >
                    <span className="grid size-8 shrink-0 place-items-center rounded-[var(--r-pill)] bg-[var(--s3)] text-[var(--fg2)]">
                      <Bot className="size-4" aria-hidden="true" />
                    </span>
                    <span className="min-w-0 flex-1">
                      <span className="block truncate text-[length:var(--t-body)] font-medium text-[var(--fg)]">
                        {item.displayName}
                      </span>
                      <span className="block truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
                        {item.summary}
                      </span>
                    </span>
                    <span className="shrink-0 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                      {item.statusLabel}
                    </span>
                  </button>
                );
              })}
            </div>
          ) : (
            <p className="px-2 py-3 text-[length:var(--t-2xs)] text-[var(--fg3)]">
              찾는 외부 봇이 없어요.
            </p>
          )}
        </section>
      </div>

      {selectedPaired ? (
        <aside
          aria-label={selectedPaired.displayName}
          data-testid="external-bot-detail-panel"
          className="flex h-fit flex-col gap-5 rounded-[var(--r-lg)] bg-[var(--s1)] p-5"
        >
          <div className="flex items-center justify-between gap-2">
            <div className="flex min-w-0 items-center gap-2.5">
              <span className="grid size-7 shrink-0 place-items-center rounded-[var(--r-pill)] bg-[var(--s3)] text-[var(--fg2)]">
                <Bot className="size-3.5" aria-hidden="true" />
              </span>
              <h4 className="truncate text-[length:var(--t-title)] font-semibold text-[var(--fg)]">
                {selectedPaired.displayName}
              </h4>
            </div>
            <button
              type="button"
              aria-label="상세 닫기"
              onClick={() => setSelection("closed")}
              className="grid size-8 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
            >
              <X className="size-4" aria-hidden="true" />
            </button>
          </div>

          {(() => {
            const meta = externalBotStatusMeta(selectedPaired.status);
            return (
              <>
                <dl className="grid grid-cols-[72px_minmax(0,1fr)] gap-x-3 gap-y-2 text-[length:var(--t-ui)]">
                  <dt className="text-[var(--fg3)]">상태</dt>
                  <dd className={cn("font-medium", statusToneClass(meta.tone))}>{meta.label}</dd>
                  <dt className="text-[var(--fg3)]">제공 서비스</dt>
                  <dd className="text-[var(--fg)]">{selectedPaired.providerLabel}</dd>
                  <dt className="text-[var(--fg3)]">권한</dt>
                  <dd className="text-[var(--fg)]">{EXTERNAL_BOT_SECURITY_TITLE}</dd>
                  {selectedPaired.lastActiveLabel ? (
                    <>
                      <dt className="text-[var(--fg3)]">최근 대화</dt>
                      <dd className="text-[var(--fg)]">{selectedPaired.lastActiveLabel}</dd>
                    </>
                  ) : null}
                </dl>

                {meta.guidance ? (
                  <p className="rounded-[var(--r-md)] bg-[var(--s2)] px-3 py-2.5 text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg2)]">
                    {meta.guidance}
                  </p>
                ) : null}
              </>
            );
          })()}

          <div className="flex flex-col gap-2">
            <h5 className="text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]">
              참여 중인 방 {selectedPaired.rooms.length}
            </h5>
            {selectedPaired.rooms.length > 0 ? (
              <div className="flex flex-col gap-1">
                {selectedPaired.rooms.map((room) => (
                  <div
                    key={room.roomId}
                    className="flex items-center gap-2.5 rounded-[var(--r-md)] bg-[var(--s2)] px-3 py-2 text-[length:var(--t-ui)]"
                  >
                    {room.kind === "direct" ? (
                      <MessageSquare className="size-3.5 shrink-0 text-[var(--fg3)]" />
                    ) : (
                      <Users className="size-3.5 shrink-0 text-[var(--fg3)]" />
                    )}
                    <span className="min-w-0 flex-1 truncate text-[var(--fg)]">{room.name}</span>
                    <span className="shrink-0 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                      {room.active ? "열림" : "쉼"}
                    </span>
                  </div>
                ))}
              </div>
            ) : (
              <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                아직 참여 중인 방이 없어요.
              </p>
            )}
            <p className="text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg3)]">
              {EXTERNAL_BOT_ROOM_BEHAVIOR_COPY}
            </p>
          </div>

          {onDisconnectBot && confirmDisconnectId === selectedPaired.botId ? (
            <div className="flex flex-col gap-2 rounded-[var(--r-md)] bg-[var(--s2)] p-3">
              <p className="text-[length:var(--t-2xs)] text-[var(--fg2)]">
                이 외부 봇의 연결을 끊을까요?
              </p>
              <div className="flex items-center justify-end gap-2">
                <button
                  type="button"
                  onClick={() => setConfirmDisconnectId(null)}
                  className="min-h-8 rounded-[var(--r-md)] px-3 text-[length:var(--t-2xs)] font-medium text-[var(--fg3)] hover:text-[var(--fg)]"
                >
                  취소
                </button>
                <button
                  type="button"
                  data-testid="external-bot-disconnect-confirm"
                  onClick={() => {
                    onDisconnectBot(selectedPaired.botId);
                    setConfirmDisconnectId(null);
                  }}
                  className="min-h-8 rounded-[var(--r-md)] bg-[var(--action)] px-3 text-[length:var(--t-2xs)] font-semibold text-[var(--action-ink)]"
                >
                  연결 끊기
                </button>
              </div>
            </div>
          ) : (
            <div className="flex items-center gap-2 border-t border-[var(--line)] pt-4">
              <button
                type="button"
                disabled={selectedPaired.rooms.length === 0 || !onOpenRoom}
                onClick={() => {
                  const first = selectedPaired.rooms[0];
                  if (first) onOpenRoom?.(first.roomId);
                }}
                className="min-h-9 flex-1 rounded-[var(--r-md)] bg-[var(--action)] px-4 text-[length:var(--t-ui)] font-semibold text-[var(--action-ink)] disabled:bg-[var(--s2)] disabled:text-[var(--fg3)]"
              >
                대화 열기
              </button>
              {onDisconnectBot ? (
                <button
                  type="button"
                  data-testid="external-bot-disconnect-btn"
                  onClick={() => setConfirmDisconnectId(selectedPaired.botId)}
                  className="min-h-9 rounded-[var(--r-md)] px-3 text-[length:var(--t-ui)] font-medium text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
                >
                  연결 끊기
                </button>
              ) : null}
            </div>
          )}
        </aside>
      ) : selectedCatalog ? (
        <aside
          aria-label={selectedCatalog.displayName}
          data-testid="external-bot-detail-panel"
          className="flex h-fit flex-col gap-5 rounded-[var(--r-lg)] bg-[var(--s1)] p-5"
        >
          <div className="flex items-center justify-between gap-2">
            <div className="flex min-w-0 items-center gap-2.5">
              <span className="grid size-7 shrink-0 place-items-center rounded-[var(--r-pill)] bg-[var(--s3)] text-[var(--fg2)]">
                <Bot className="size-3.5" aria-hidden="true" />
              </span>
              <h4 className="truncate text-[length:var(--t-title)] font-semibold text-[var(--fg)]">
                {selectedCatalog.displayName}
              </h4>
            </div>
            <button
              type="button"
              aria-label="상세 닫기"
              onClick={() => setSelection("closed")}
              className="grid size-8 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
            >
              <X className="size-4" aria-hidden="true" />
            </button>
          </div>
          <dl className="grid grid-cols-[72px_minmax(0,1fr)] gap-x-3 gap-y-2 text-[length:var(--t-ui)]">
            <dt className="text-[var(--fg3)]">상태</dt>
            <dd className="text-[var(--fg2)]">{selectedCatalog.statusLabel}</dd>
            <dt className="text-[var(--fg3)]">제공 서비스</dt>
            <dd className="text-[var(--fg)]">{selectedCatalog.providerLabel}</dd>
            <dt className="text-[var(--fg3)]">권한</dt>
            <dd className="text-[var(--fg)]">{EXTERNAL_BOT_SECURITY_TITLE}</dd>
          </dl>
          <p className="text-[length:var(--t-ui)] leading-relaxed text-[var(--fg2)]">
            {selectedCatalog.summary}
          </p>
          <p className="rounded-[var(--r-md)] bg-[var(--s2)] px-3 py-2.5 text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg3)]">
            {EXTERNAL_BOT_ROOM_BEHAVIOR_COPY}
          </p>
        </aside>
      ) : null}
    </div>
  );
}
