import type { BotTemplateListingV1 } from "@codeden/contracts";
import { X } from "lucide-react";
import { useId, useState } from "react";
import { useDialogBehavior } from "@/components/nara/nara-sheet";
import { Button } from "@/components/ui/button";
import { BotAvatar, BotCharacter, deriveBotCharacterState } from "./bot-character";
import {
  AF_BTN_ACTION,
  AF_BTN_SECONDARY,
  AF_INPUT_CLASS,
  BotFilterButton,
  ToneBadge,
} from "./bot-design-tokens";
import { BotImportPanel } from "./bot-import-panel";
import { matchesPackSearchAlias } from "./bot-pack-copy";
import { sanitizeBotSummaryDisplay } from "./bot-summary-format";
import {
  type BotTemplateCategory,
  type BotTemplateInstallSelection,
  type BotTemplatesResponse,
  fetchBotTemplatePreview,
} from "./bot-templates-api";
import type { BotRosterItem } from "./bot-workspace";
import type { BotChatMessageRow, BotRunSummaryRow } from "./bots-api";

export interface BotTemplatesModalProps {
  readonly open: boolean;
  readonly data: BotTemplatesResponse | null;
  readonly selectedBotId?: string | null;
  readonly bots?: readonly BotRosterItem[];
  readonly botRunsByBotId?: Readonly<Record<string, readonly BotRunSummaryRow[]>>;
  readonly botMessagesByBotId?: Readonly<Record<string, readonly BotChatMessageRow[]>>;
  readonly busy?: boolean;
  readonly onClose: () => void;
  readonly onOpenBlankBot: () => void;
  readonly onSelectExistingBot?: (botId: string) => void;
  readonly onDuplicateBot?: (bot: BotRosterItem) => void;
  readonly onPreviewReady: (selection: BotTemplateInstallSelection) => void;
}

type PickerCategoryFilter = "my_bots" | BotTemplateCategory;

type PickerActiveSelection =
  | { readonly kind: "bot"; readonly bot: BotRosterItem }
  | { readonly kind: "template"; readonly template: BotTemplateListingV1 };

const REQUIREMENT_LABELS: Record<"required" | "any_of" | "optional", string> = {
  required: "필수",
  any_of: "하나 선택",
  optional: "선택",
};

const AUTONOMY_SUMMARY_LABELS: Record<0 | 1 | 2 | 3, string> = {
  0: "할 때마다 물어봄",
  1: "초안만 만들고 멈춤",
  2: "정해 둔 것만 알아서",
  3: "맡김 — 위험한 것만 물어봄",
};

function normalizeMatchKey(input: string): string {
  return input
    .trim()
    .toLowerCase()
    .replace(/[\s_\-·]/g, "");
}

function findMatchingBot(
  bots: readonly BotRosterItem[],
  tpl: BotTemplateListingV1,
): BotRosterItem | undefined {
  const tplTitleKey = normalizeMatchKey(tpl.titleKo);
  const tplIdKey = normalizeMatchKey(tpl.templateId);
  const packIdKey = normalizeMatchKey(tpl.packId);
  return bots.find((bot) => {
    const originKey = bot.originTemplateId ? normalizeMatchKey(bot.originTemplateId) : "";
    if (originKey && (originKey === tplIdKey || originKey === packIdKey)) {
      return true;
    }
    return normalizeMatchKey(bot.name) === tplTitleKey;
  });
}

function formatPickerBotStatus(
  bot: BotRosterItem,
  runs: readonly BotRunSummaryRow[],
): { label: string; dotColor: string } {
  if (bot.status === "paused") {
    return { label: "멈춤", dotColor: "var(--refusal, var(--muted-foreground))" };
  }
  const activeCount = runs.filter(
    (r) => r.state === "RUNNING" || r.state === "QUEUED" || r.state === "WAITING_APPROVAL",
  ).length;
  if (bot.status === "waiting") {
    return { label: "확인이 필요합니다", dotColor: "var(--needs, var(--status-waiting))" };
  }
  if (activeCount > 0 || bot.status !== "idle") {
    const count = Math.max(activeCount, 1);
    return { label: `${count}건 작업 중`, dotColor: "var(--running, var(--status-running))" };
  }
  return { label: "쉬는 중", dotColor: "var(--idle, var(--status-idle))" };
}

export function BotTemplatesModal({
  open,
  data,
  selectedBotId = null,
  bots = [],
  botRunsByBotId = {},
  botMessagesByBotId = {},
  busy = false,
  onClose,
  onOpenBlankBot,
  onSelectExistingBot,
  onDuplicateBot,
  onPreviewReady,
}: BotTemplatesModalProps) {
  const dialogId = useId();
  const dialogRef = useDialogBehavior(dialogId, onClose);
  const [selectedCategory, setSelectedCategory] = useState<PickerCategoryFilter>("all");
  const [search, setSearch] = useState("");
  const [selectedItemKey, setSelectedItemKey] = useState<string | null>(null);
  const [linkImportOpen, setLinkImportOpen] = useState(false);
  const [previewBusy, setPreviewBusy] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  if (!open || !data) return null;

  const q = search.trim().toLowerCase();
  const showMyBots = selectedCategory === "all" || selectedCategory === "my_bots";
  const showTemplates = selectedCategory !== "my_bots";

  const filteredBots = showMyBots
    ? bots.filter((bot) => {
        if (!q) return true;
        return (
          bot.name.toLowerCase().includes(q) ||
          bot.role.toLowerCase().includes(q) ||
          bot.botId.toLowerCase().includes(q) ||
          (bot.originTemplateId ? matchesPackSearchAlias(bot.originTemplateId, q) : false)
        );
      })
    : [];

  const filteredTemplates = showTemplates
    ? data.templates.filter((tpl) => {
        if (selectedCategory !== "all" && tpl.galleryCategory !== selectedCategory) return false;
        if (q) {
          return (
            tpl.titleKo.toLowerCase().includes(q) ||
            tpl.summaryKo.toLowerCase().includes(q) ||
            tpl.templateId.toLowerCase().includes(q) ||
            matchesPackSearchAlias(tpl.templateId, q)
          );
        }
        return true;
      })
    : [];

  const resolveActiveSelection = (): PickerActiveSelection | null => {
    if (selectedItemKey?.startsWith("bot:")) {
      const id = selectedItemKey.slice(4);
      const found = filteredBots.find((b) => b.botId === id);
      if (found) return { kind: "bot", bot: found };
    }
    if (selectedItemKey?.startsWith("tpl:")) {
      const id = selectedItemKey.slice(4);
      const found = filteredTemplates.find((t) => t.templateId === id);
      if (found) return { kind: "template", template: found };
    }
    if (selectedCategory === "my_bots" && filteredBots[0]) {
      return { kind: "bot", bot: filteredBots[0] };
    }
    if (filteredTemplates[0]) {
      return { kind: "template", template: filteredTemplates[0] };
    }
    if (filteredBots[0]) {
      return { kind: "bot", bot: filteredBots[0] };
    }
    return null;
  };

  const activeSelection = resolveActiveSelection();

  const handleUseTemplate = async (template: BotTemplateListingV1) => {
    if (previewBusy) return;
    setPreviewBusy(true);
    setErrorMsg(null);
    try {
      const selection = await fetchBotTemplatePreview(
        template.templateId,
        template.packVersion,
        selectedBotId ?? undefined,
      );
      onPreviewReady(selection);
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : "템플릿 미리보기를 불러오지 못했습니다.");
    } finally {
      setPreviewBusy(false);
    }
  };

  const handleLinkPreviewReady = (selection: BotTemplateInstallSelection) => {
    setLinkImportOpen(false);
    onPreviewReady(selection);
  };

  const categoryLabelMap = new Map(data.categories.map((c) => [c.id, c.labelKo]));

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 backdrop-blur-xs">
      <div
        ref={dialogRef}
        tabIndex={-1}
        role="dialog"
        aria-modal="true"
        aria-label="봇 고르기"
        data-testid="bot-templates-modal"
        className="flex max-h-[88dvh] w-full max-w-240 flex-col gap-[var(--s3u)] overflow-x-hidden overflow-y-auto rounded-[var(--r-xl)] bg-popover p-[var(--s5u)] text-foreground shadow-[var(--lift-3)] outline-none md:overflow-hidden"
      >
        <header className="flex shrink-0 flex-wrap items-center justify-between gap-2 pb-3">
          <div className="min-w-0">
            <h2 className="text-[length:var(--t-title)] font-semibold tracking-tight">봇 고르기</h2>
            <p className="text-xs text-muted-foreground">
              내 봇과 템플릿을 한 창에서 비교하고, 추가 전 어떤 동작과 연결이 포함되는지 미리
              봅니다.
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              data-testid="templates-from-link-toggle"
              onClick={() => setLinkImportOpen((v) => !v)}
              className={AF_BTN_SECONDARY}
            >
              링크에서
            </button>
            <button
              type="button"
              data-testid="templates-blank-bot-btn"
              onClick={onOpenBlankBot}
              className={AF_BTN_SECONDARY}
            >
              + 빈 봇
            </button>
            <Button type="button" variant="ghost" size="icon" aria-label="닫기" onClick={onClose}>
              <X className="size-4" />
            </Button>
          </div>
        </header>

        {linkImportOpen ? (
          <BotImportPanel
            open
            onPreviewReady={handleLinkPreviewReady}
            onClose={() => setLinkImportOpen(false)}
          />
        ) : null}

        <div className="flex shrink-0 flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap gap-1.5">
            <BotFilterButton
              active={selectedCategory === "my_bots"}
              data-testid="template-category-my_bots"
              onClick={() => setSelectedCategory("my_bots")}
              className="text-[length:var(--t-2xs)]"
            >
              내 봇 ({bots.length})
            </BotFilterButton>
            {data.categories.map((cat) => (
              <BotFilterButton
                key={cat.id}
                active={selectedCategory === cat.id}
                data-testid={`template-category-${cat.id}`}
                onClick={() => setSelectedCategory(cat.id)}
                className="text-[length:var(--t-2xs)]"
              >
                {cat.labelKo} ({cat.count})
              </BotFilterButton>
            ))}
          </div>
          <input
            type="search"
            aria-label="내 봇과 템플릿 찾기"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder="내 봇과 템플릿 찾기"
            className={`${AF_INPUT_CLASS} min-w-0 max-w-60`}
          />
        </div>

        <div className="grid grid-cols-1 gap-3 md:min-h-0 md:flex-1 md:grid-cols-[1.05fr_1.2fr] md:overflow-hidden">
          <div className="flex min-w-0 flex-col gap-2 bg-popover pr-1 pb-6 scroll-pb-6 scroll-thin md:min-h-0 md:overflow-y-auto">
            {showMyBots ? (
              <div className="flex flex-col gap-1.5">
                <p className="px-1 text-[length:var(--t-2xs)] font-semibold tracking-wider text-muted-foreground uppercase">
                  내 봇 {bots.length > 0 ? filteredBots.length : ""}
                </p>
                {filteredBots.length === 0 ? (
                  <div
                    data-testid="picker-my-bots-empty"
                    className="rounded-[var(--r-md)] border border-dashed border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3 py-2.5 text-[length:var(--t-2xs)] text-muted-foreground"
                  >
                    아직 봇이 없습니다. 아래에서 고르거나 위의 <strong>빈 봇</strong>으로
                    시작하세요.
                  </div>
                ) : (
                  filteredBots.map((bot) => {
                    const selected =
                      activeSelection?.kind === "bot" && activeSelection.bot.botId === bot.botId;
                    const runs = botRunsByBotId[bot.botId] ?? [];
                    const statusInfo = formatPickerBotStatus(bot, runs);
                    return (
                      <button
                        key={bot.botId}
                        type="button"
                        data-testid={`picker-my-bot-${bot.botId}`}
                        aria-pressed={selected}
                        onClick={() => setSelectedItemKey(`bot:${bot.botId}`)}
                        className={`flex items-center gap-2.5 rounded-[var(--r-md)] border p-2.5 text-left transition ${
                          selected
                            ? "border-[var(--brand-accent)] bg-[var(--s2,var(--secondary))]"
                            : "border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] hover:border-[var(--line-2,var(--border))]"
                        }`}
                      >
                        <BotAvatar
                          bot={bot}
                          state={deriveBotCharacterState(bot.status, bot.computerState)}
                          size={28}
                          ground="var(--s2, var(--secondary))"
                        />
                        <div className="min-w-0 flex-1">
                          <div className="truncate text-xs font-semibold text-foreground">
                            {bot.name}
                          </div>
                          <div className="truncate text-[length:var(--t-2xs)] leading-[var(--lh-2xs)] text-muted-foreground">
                            {statusInfo.label}
                          </div>
                        </div>
                        <span
                          className="size-2 shrink-0 rounded-full"
                          style={{ background: statusInfo.dotColor }}
                        />
                      </button>
                    );
                  })
                )}
              </div>
            ) : null}

            {showTemplates ? (
              filteredTemplates.length === 0 ? (
                <div
                  data-testid="template-category-empty"
                  className="flex flex-col items-center justify-center gap-2 rounded-[var(--r-md)] border border-dashed border-[var(--line,var(--border))] px-4 py-[var(--s7u)] text-center text-xs text-muted-foreground"
                >
                  <p>이 분류에는 아직 기본 템플릿이 없습니다.</p>
                  <button type="button" onClick={onOpenBlankBot} className={AF_BTN_SECONDARY}>
                    + 빈 봇으로 직접 만들기
                  </button>
                </div>
              ) : (
                filteredTemplates.map((tpl) => {
                  const selected =
                    activeSelection?.kind === "template" &&
                    activeSelection.template.templateId === tpl.templateId;
                  const duplicate = findMatchingBot(bots, tpl);
                  return (
                    <button
                      key={tpl.templateId}
                      type="button"
                      data-testid={`template-list-item-${tpl.templateId}`}
                      aria-pressed={selected}
                      onClick={() => setSelectedItemKey(`tpl:${tpl.templateId}`)}
                      className={`flex items-start gap-2.5 rounded-[var(--r-md)] border p-3 text-left transition ${
                        selected
                          ? "border-[var(--brand-accent)] bg-[var(--s2,var(--secondary))]"
                          : "border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] hover:border-[var(--line-2,var(--border))]"
                      }`}
                    >
                      <BotCharacter
                        seed={tpl.templateId}
                        state="PAUSED"
                        size={28}
                        ground="var(--s2, var(--secondary))"
                      />
                      <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-center justify-between gap-1.5">
                          <span className="truncate text-xs font-semibold text-foreground">
                            {tpl.titleKo}
                          </span>
                          <div className="flex items-center gap-1">
                            {duplicate ? (
                              <ToneBadge
                                tone="needs"
                                glyph="alert"
                                testId={`template-already-have-${tpl.templateId}`}
                              >
                                이미 있음
                              </ToneBadge>
                            ) : tpl.needsSetup ? (
                              <ToneBadge tone="needs" glyph="alert">
                                연결 필요
                              </ToneBadge>
                            ) : (
                              <ToneBadge tone="done" glyph="done">
                                바로 시작
                              </ToneBadge>
                            )}
                          </div>
                        </div>
                        <p className="mt-1 line-clamp-2 text-[length:var(--t-2xs)] leading-[1.45] text-muted-foreground">
                          {tpl.summaryKo}
                        </p>
                      </div>
                    </button>
                  );
                })
              )
            ) : null}
          </div>

          <div className="flex min-w-0 flex-col justify-between gap-3 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-4 pb-6 text-xs scroll-pb-6 scroll-thin md:min-h-0 md:overflow-y-auto">
            {activeSelection?.kind === "bot" ? (
              (() => {
                const myBot = activeSelection.bot;
                const myRuns = botRunsByBotId[myBot.botId] ?? [];
                const activeRuns = myRuns.filter(
                  (r) =>
                    r.state === "RUNNING" || r.state === "QUEUED" || r.state === "WAITING_APPROVAL",
                );
                const myMessages = botMessagesByBotId[myBot.botId] ?? [];
                const lastMessage = myMessages[myMessages.length - 1];
                const statusInfo = formatPickerBotStatus(myBot, myRuns);
                return (
                  <div data-testid="picker-my-bot-detail" className="flex flex-col gap-3">
                    <div className="flex items-center gap-3">
                      <BotAvatar
                        bot={myBot}
                        state={deriveBotCharacterState(myBot.status, myBot.computerState)}
                        size={40}
                        ground="var(--s2, var(--secondary))"
                      />
                      <div className="min-w-0 flex-1">
                        <h3 className="truncate text-[length:var(--t-body)] font-semibold text-foreground">
                          {myBot.name}
                        </h3>
                        <p className="mt-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                          내 봇 · {statusInfo.label}
                        </p>
                      </div>
                    </div>

                    <div className="flex flex-wrap items-center gap-2">
                      <button
                        type="button"
                        data-testid="picker-open-my-bot-btn"
                        onClick={() => {
                          onSelectExistingBot?.(myBot.botId);
                          onClose();
                        }}
                        className={AF_BTN_ACTION}
                      >
                        열기
                      </button>
                      <button
                        type="button"
                        data-testid="picker-clone-my-bot-btn"
                        onClick={() => {
                          onDuplicateBot?.(myBot);
                        }}
                        className={AF_BTN_SECONDARY}
                      >
                        복제해서 새로 만들기
                      </button>
                    </div>

                    <div>
                      <div className="text-[length:var(--t-2xs)] font-semibold tracking-wider text-muted-foreground uppercase">
                        지금 하는 일
                      </div>
                      <div className="mt-1.5 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3">
                        {activeRuns.length === 0 ? (
                          <p className="text-[length:var(--t-2xs)] text-muted-foreground">
                            지금 진행 중인 작업이 없습니다. 열기로 들어가 바로 대화를 시작하세요.
                          </p>
                        ) : (
                          <ul className="flex flex-col gap-1.5">
                            {activeRuns.slice(0, 3).map((run) => (
                              <li
                                key={run.runId}
                                className="flex items-center justify-between gap-2 text-[length:var(--t-2xs)]"
                              >
                                <span className="truncate text-foreground">{run.prompt}</span>
                                <span className="shrink-0 text-[length:var(--t-2xs)] text-muted-foreground">
                                  {run.state === "RUNNING" ? "진행 중" : "대기"}
                                </span>
                              </li>
                            ))}
                          </ul>
                        )}
                      </div>
                    </div>

                    <div>
                      <div className="text-[length:var(--t-2xs)] font-semibold tracking-wider text-muted-foreground uppercase">
                        마지막 대화
                      </div>
                      <div className="mt-1.5 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3">
                        <p className="text-[length:var(--t-2xs)] font-semibold text-muted-foreground">
                          {myBot.name} · 최근 대화
                        </p>
                        <p className="mt-1 text-[length:var(--t-2xs)] leading-[1.55] text-foreground">
                          {lastMessage
                            ? sanitizeBotSummaryDisplay(lastMessage.content)
                            : "아직 주고받은 대화가 없습니다."}
                        </p>
                      </div>
                    </div>

                    <div>
                      <div className="text-[length:var(--t-2xs)] font-semibold tracking-wider text-muted-foreground uppercase">
                        켜져 있는 것
                      </div>
                      <div className="mt-1.5 flex flex-wrap gap-1.5">
                        <ToneBadge tone="done" glyph="shield">
                          {AUTONOMY_SUMMARY_LABELS[myBot.autonomyLevel]} · 켜짐
                        </ToneBadge>
                        {myBot.routines.map((rt) => (
                          <ToneBadge
                            key={rt.routineId}
                            tone={rt.paused ? "idle" : "done"}
                            glyph={rt.paused ? "paused" : "done"}
                          >
                            {rt.name} · {rt.paused ? "꺼짐" : "켜짐"}
                          </ToneBadge>
                        ))}
                      </div>
                      <p className="mt-2 text-[length:var(--t-2xs)] text-muted-foreground">
                        여기서 바꾸지 않습니다. 고치려면 열기로 들어가야 하고, 이 창은 고르는
                        자리입니다.
                      </p>
                    </div>
                  </div>
                );
              })()
            ) : activeSelection?.kind === "template" ? (
              (() => {
                const activeTemplate = activeSelection.template;
                const duplicateBot = findMatchingBot(bots, activeTemplate);
                const categoryLabel =
                  categoryLabelMap.get(activeTemplate.galleryCategory) ??
                  activeTemplate.galleryCategory;
                return (
                  <>
                    <div className="flex flex-col gap-3">
                      {duplicateBot ? (
                        <div
                          data-testid="template-duplicate-banner"
                          className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--r-md)] border border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_40%,transparent)] bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_12%,transparent)] px-3 py-2 text-[length:var(--t-2xs)]"
                        >
                          <span className="min-w-0 flex-1 text-foreground">
                            이미 <strong>{duplicateBot.name}</strong> 봇이 있습니다. 또 만들어도
                            되지만 같은 대상을 봅니다.
                          </span>
                          {onSelectExistingBot ? (
                            <button
                              type="button"
                              data-testid="template-open-existing-btn"
                              onClick={() => {
                                onSelectExistingBot(duplicateBot.botId);
                                onClose();
                              }}
                              className={`${AF_BTN_SECONDARY} px-2.5 py-1 text-[length:var(--t-2xs)]`}
                            >
                              있는 봇 열기
                            </button>
                          ) : null}
                        </div>
                      ) : null}

                      <div className="flex items-start justify-between gap-2">
                        <div>
                          <h3 className="text-[length:var(--t-body)] font-semibold text-foreground">
                            {activeTemplate.titleKo}
                          </h3>
                          <p className="mt-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                            {categoryLabel} · Nara 제공
                          </p>
                          <p className="mt-1.5 text-[length:var(--t-2xs)] text-muted-foreground">
                            {activeTemplate.summaryKo}
                          </p>
                        </div>
                        {activeTemplate.needsSetup ? (
                          <ToneBadge tone="needs" glyph="alert">
                            연결 필요
                          </ToneBadge>
                        ) : null}
                      </div>

                      <div
                        data-testid="template-first-message-preview"
                        className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3"
                      >
                        <div className="flex items-center justify-between gap-2">
                          <span className="text-[length:var(--t-2xs)] font-semibold tracking-wider text-muted-foreground uppercase">
                            첫 메시지는 이렇게 옵니다
                          </span>
                          <ToneBadge tone="idle" glyph="idle">
                            설치 전 예시
                          </ToneBadge>
                        </div>
                        <pre className="mt-1.5 whitespace-pre-wrap font-sans text-[length:var(--t-2xs)] leading-[1.55] text-foreground">
                          {activeTemplate.sampleChatMd}
                        </pre>
                      </div>

                      <div>
                        <div className="text-[length:var(--t-2xs)] font-semibold uppercase tracking-wider text-muted-foreground">
                          첫 단계
                        </div>
                        <ol className="mt-1.5 flex flex-col gap-1 text-[length:var(--t-2xs)] text-foreground">
                          {activeTemplate.firstStepsKo.map((step, idx) => (
                            <li key={step}>
                              {idx + 1}. {step}
                            </li>
                          ))}
                        </ol>
                      </div>

                      {(() => {
                        const scheduledTriggers = activeTemplate.defaultTriggers.filter((tr) =>
                          Boolean(tr.routineId),
                        );
                        const hasScheduledRoutine = scheduledTriggers.length > 0;
                        return (
                          <div
                            data-testid="template-bundle-disclosure"
                            data-has-schedule={hasScheduledRoutine ? "true" : "false"}
                            className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3"
                          >
                            <div className="flex items-center justify-between gap-2">
                              <span className="text-[length:var(--t-2xs)] font-semibold tracking-wider text-muted-foreground uppercase">
                                함께 설치됩니다
                              </span>
                              <span
                                data-testid="template-schedule-summary"
                                className="text-[length:var(--t-2xs)] text-muted-foreground"
                              >
                                {hasScheduledRoutine
                                  ? "첫 대화 뒤 일시정지 예약 제안"
                                  : "기본 반복 예약 없음"}
                              </span>
                            </div>
                            <div className="mt-2 flex flex-wrap gap-1.5 text-[length:var(--t-2xs)]">
                              {activeTemplate.integrations.map((conn) => {
                                const connected = conn.state === "connected";
                                return (
                                  <ToneBadge
                                    key={conn.slot}
                                    tone={connected ? "done" : "needs"}
                                    glyph={connected ? "done" : "branch"}
                                    className="max-w-full whitespace-normal wrap-anywhere text-left"
                                  >
                                    {conn.displayName} ({REQUIREMENT_LABELS[conn.requirement]}
                                    {connected ? " · 연결됨" : " · 연결 안 됨"})
                                  </ToneBadge>
                                );
                              })}
                              {activeTemplate.bundledSkills.map((skill) => (
                                <ToneBadge
                                  key={skill.skillId}
                                  tone="idle"
                                  glyph="idle"
                                  className="max-w-full whitespace-normal wrap-anywhere text-left"
                                >
                                  {skill.nameKo} · 포함
                                </ToneBadge>
                              ))}
                              {hasScheduledRoutine ? (
                                scheduledTriggers.map((tr) => (
                                  <ToneBadge
                                    key={`${tr.label}:${tr.routineId}:${tr.whenKo}`}
                                    tone="idle"
                                    glyph="paused"
                                    testId="template-scheduled-trigger-badge"
                                    className="max-w-full whitespace-normal wrap-anywhere text-left"
                                  >
                                    첫 대화 뒤 제안 · {tr.whenKo}
                                  </ToneBadge>
                                ))
                              ) : (
                                <ToneBadge
                                  tone="idle"
                                  glyph="idle"
                                  testId="template-no-schedule-badge"
                                  className="max-w-full whitespace-normal wrap-anywhere text-left"
                                >
                                  예약 없음 · 대화할 때 실행
                                </ToneBadge>
                              )}
                            </div>
                          </div>
                        );
                      })()}
                    </div>

                    <div className="flex flex-col gap-2 pt-3">
                      {errorMsg ? (
                        <p
                          role="alert"
                          className="text-[length:var(--t-2xs)] text-[var(--failed,var(--status-failed))]"
                        >
                          {errorMsg}
                        </p>
                      ) : null}
                      <div className="flex items-center justify-end gap-2">
                        <button
                          type="button"
                          data-testid={`use-template-btn-${activeTemplate.templateId}`}
                          disabled={busy || previewBusy}
                          onClick={() => {
                            void handleUseTemplate(activeTemplate);
                          }}
                          className={AF_BTN_ACTION}
                        >
                          {previewBusy ? "안전 검토 준비 중..." : "이 템플릿 쓰기"}
                        </button>
                      </div>
                    </div>
                  </>
                );
              })()
            ) : (
              <p className="text-center text-muted-foreground">
                왼쪽에서 봇이나 템플릿을 선택해 주세요.
              </p>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
