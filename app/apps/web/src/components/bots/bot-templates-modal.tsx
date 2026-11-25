import type { BotTemplateListingV1 } from "@codeden/contracts";
import { useState } from "react";
import { BotCharacter } from "./bot-character";
import { AF_BTN_ACTION, AF_BTN_SECONDARY, AF_INPUT_CLASS, ToneBadge } from "./bot-design-tokens";
import { BotTemplateLinkImport } from "./bot-template-link-import";
import {
  type BotTemplateCategory,
  type BotTemplateInstallSelection,
  type BotTemplatesResponse,
  fetchBotTemplatePreview,
} from "./bot-templates-api";

export interface BotTemplatesModalProps {
  readonly open: boolean;
  readonly data: BotTemplatesResponse | null;
  readonly selectedBotId?: string | null;
  readonly busy?: boolean;
  readonly onClose: () => void;
  readonly onOpenBlankBot: () => void;
  readonly onPreviewReady: (selection: BotTemplateInstallSelection) => void;
}

const REQUIREMENT_LABELS: Record<"required" | "any_of" | "optional", string> = {
  required: "필수",
  any_of: "하나 선택",
  optional: "선택",
};

export function BotTemplatesModal({
  open,
  data,
  selectedBotId = null,
  busy = false,
  onClose,
  onOpenBlankBot,
  onPreviewReady,
}: BotTemplatesModalProps) {
  const [selectedCategory, setSelectedCategory] = useState<BotTemplateCategory>("all");
  const [search, setSearch] = useState("");
  const [selectedTemplateId, setSelectedTemplateId] = useState<string | null>(null);
  const [linkImportOpen, setLinkImportOpen] = useState(false);
  const [previewBusy, setPreviewBusy] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  if (!open || !data) return null;

  const q = search.trim().toLowerCase();
  const filteredTemplates = data.templates.filter((tpl) => {
    if (selectedCategory !== "all" && tpl.galleryCategory !== selectedCategory) return false;
    if (q) {
      return (
        tpl.titleKo.toLowerCase().includes(q) ||
        tpl.summaryKo.toLowerCase().includes(q) ||
        tpl.templateId.toLowerCase().includes(q)
      );
    }
    return true;
  });

  const activeTemplate: BotTemplateListingV1 | null =
    filteredTemplates.find((t) => t.templateId === selectedTemplateId) ??
    filteredTemplates[0] ??
    null;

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

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 backdrop-blur-[2px]">
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Bot templates gallery"
        data-testid="bot-templates-modal"
        className="flex max-h-[88vh] w-full max-w-[960px] flex-col gap-3 overflow-hidden rounded-[16px] border border-[var(--line-2,var(--border))] bg-[var(--s1,var(--card))] p-5 text-foreground shadow-[inset_0_1px_0_var(--hl-2,oklch(1_0_0/10%)),0_24px_60px_-16px_oklch(0_0_0/72%)]"
      >
        <header className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--line,var(--border))] pb-3">
          <div>
            <h2 className="text-[16px] font-semibold tracking-tight">
              봇 템플릿 갤러리 ({data.templates.length})
            </h2>
            <p className="text-xs text-muted-foreground">
              모든 템플릿은 항상 확인 모드로 안전하게 추가되며 예약 작업은 일시정지 상태로
              시작합니다.
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              data-testid="templates-from-link-toggle"
              onClick={() => setLinkImportOpen((v) => !v)}
              className={AF_BTN_SECONDARY}
            >
              From a link
            </button>
            <button
              type="button"
              data-testid="templates-blank-bot-btn"
              onClick={onOpenBlankBot}
              className={AF_BTN_SECONDARY}
            >
              + Blank bot
            </button>
            <button type="button" onClick={onClose} className={AF_BTN_SECONDARY}>
              닫기
            </button>
          </div>
        </header>

        <BotTemplateLinkImport
          open={linkImportOpen}
          onPreviewReady={handleLinkPreviewReady}
          onClose={() => setLinkImportOpen(false)}
        />

        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap gap-1.5">
            {data.categories.map((cat) => (
              <button
                key={cat.id}
                type="button"
                data-testid={`template-category-${cat.id}`}
                onClick={() => setSelectedCategory(cat.id)}
                className={`${AF_BTN_SECONDARY} px-2.5 py-1 text-[11px] ${selectedCategory === cat.id ? "border-[var(--accent)] text-foreground" : ""}`}
              >
                {cat.labelKo} ({cat.count})
              </button>
            ))}
          </div>
          <input
            type="search"
            aria-label="템플릿 검색"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder="템플릿 검색..."
            className={`${AF_INPUT_CLASS} max-w-[220px]`}
          />
        </div>

        <div className="grid min-h-0 flex-1 grid-cols-1 gap-3 overflow-hidden md:grid-cols-[1.05fr_1.2fr]">
          <div className="flex flex-col gap-2 overflow-y-auto pr-1">
            {filteredTemplates.length === 0 ? (
              <div
                data-testid="template-category-empty"
                className="flex flex-col items-center justify-center gap-2 rounded-[12px] border border-dashed border-[var(--line,var(--border))] px-4 py-10 text-center text-xs text-muted-foreground"
              >
                <p>이 분류에는 아직 기본 템플릿이 없습니다.</p>
                <button type="button" onClick={onOpenBlankBot} className={AF_BTN_SECONDARY}>
                  + Blank bot으로 직접 만들기
                </button>
              </div>
            ) : (
              filteredTemplates.map((tpl) => {
                const selected = activeTemplate?.templateId === tpl.templateId;
                return (
                  <button
                    key={tpl.templateId}
                    type="button"
                    data-testid={`template-list-item-${tpl.templateId}`}
                    onClick={() => setSelectedTemplateId(tpl.templateId)}
                    className={`flex items-start gap-2.5 rounded-[12px] border p-3 text-left transition ${
                      selected
                        ? "border-[var(--accent)] bg-[var(--s2,var(--secondary))]"
                        : "border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] hover:border-[var(--line-2,var(--border))]"
                    }`}
                  >
                    <BotCharacter
                      seed={`${tpl.templateId}:${tpl.titleKo}`}
                      state="PAUSED"
                      size={28}
                      ground="var(--s2, var(--secondary))"
                    />
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center justify-between gap-1.5">
                        <span className="truncate text-xs font-semibold text-foreground">
                          {tpl.titleKo}
                        </span>
                        {tpl.needsSetup ? (
                          <ToneBadge tone="needs" glyph="alert">
                            Needs setup
                          </ToneBadge>
                        ) : (
                          <ToneBadge tone="done" glyph="done">
                            바로 시작
                          </ToneBadge>
                        )}
                      </div>
                      <p className="mt-1 line-clamp-2 text-[11px] leading-[1.45] text-muted-foreground">
                        {tpl.summaryKo}
                      </p>
                    </div>
                  </button>
                );
              })
            )}
          </div>

          <div className="flex flex-col justify-between gap-3 overflow-y-auto rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-4 text-xs">
            {activeTemplate ? (
              <>
                <div className="flex flex-col gap-3">
                  <div className="flex items-start justify-between gap-2">
                    <div>
                      <h3 className="text-[14px] font-semibold text-foreground">
                        {activeTemplate.titleKo}
                      </h3>
                      <p className="mt-0.5 text-[11.5px] text-muted-foreground">
                        {activeTemplate.summaryKo}
                      </p>
                    </div>
                    {activeTemplate.needsSetup ? (
                      <ToneBadge tone="needs" glyph="alert">
                        Needs setup
                      </ToneBadge>
                    ) : null}
                  </div>

                  <div
                    data-testid="template-first-message-preview"
                    className="rounded-[10px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-[10.5px] font-semibold tracking-wider text-muted-foreground uppercase">
                        대화 미리보기 · 첫 메시지는 이렇게 옵니다
                      </span>
                      <ToneBadge tone="idle" glyph="idle">
                        설치 전 미리보기
                      </ToneBadge>
                    </div>
                    <pre className="mt-1.5 whitespace-pre-wrap font-sans text-[11.5px] leading-[1.55] text-foreground">
                      {activeTemplate.sampleChatMd}
                    </pre>
                  </div>

                  <div>
                    <div className="text-[10.5px] font-semibold uppercase tracking-wider text-muted-foreground">
                      첫 단계
                    </div>
                    <ol className="mt-1.5 flex flex-col gap-1 text-[11.5px] text-foreground">
                      {activeTemplate.firstStepsKo.map((step, idx) => (
                        <li key={step}>
                          {idx + 1}. {step}
                        </li>
                      ))}
                    </ol>
                  </div>

                  <div
                    data-testid="template-bundle-disclosure"
                    className="rounded-[10px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-[10.5px] font-semibold tracking-wider text-muted-foreground uppercase">
                        함께 설치됩니다 · Comes with
                      </span>
                      <span className="font-mono text-[10px] text-muted-foreground">
                        예약 작업은 일시정지 상태로 추가
                      </span>
                    </div>
                    <div className="mt-2 flex flex-wrap gap-1.5 text-[11px]">
                      {activeTemplate.integrations.map((conn) => {
                        const connected = conn.state === "connected";
                        return (
                          <ToneBadge
                            key={conn.slot}
                            tone={connected ? "done" : "needs"}
                            glyph={connected ? "done" : "branch"}
                          >
                            {conn.displayName} ({REQUIREMENT_LABELS[conn.requirement]}
                            {connected ? " · 연결됨" : " · 미연결"})
                          </ToneBadge>
                        );
                      })}
                      {activeTemplate.bundledSkills.map((skill) => (
                        <ToneBadge key={skill.skillId} tone="idle" glyph="idle">
                          {skill.nameKo}
                        </ToneBadge>
                      ))}
                      {activeTemplate.defaultTriggers.map((tr) => (
                        <ToneBadge key={`${tr.label}:${tr.whenKo}`} tone="idle" glyph="paused">
                          {tr.whenKo} (일시정지)
                        </ToneBadge>
                      ))}
                    </div>
                  </div>
                </div>

                <div className="flex flex-col gap-2 border-t border-[var(--line,var(--border))] pt-3">
                  {errorMsg ? (
                    <p
                      role="alert"
                      className="text-[11px] text-[var(--failed,var(--status-failed))]"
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
                      {previewBusy ? "안전 검토 준비 중..." : "Use template..."}
                    </button>
                  </div>
                </div>
              </>
            ) : (
              <p className="text-center text-muted-foreground">왼쪽에서 템플릿을 선택해 주세요.</p>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
