import { isBotEnvelope } from "@codeden/contracts";
import type { ScenarioPackV1 } from "@codeden/contracts/bots";
import { useCallback, useEffect, useState } from "react";
import { onBotEvent, onLiveEvent } from "@/lib/realtime";
import { BotCharacter } from "./bot-character";
import { AF_BTN_ACTION, AF_BTN_SECONDARY, AF_SURFACE_CARD, ToneBadge } from "./bot-design-tokens";
import {
  type BotTemplateInstallSelection,
  type BotTemplatesResponse,
  fetchBotTemplates,
} from "./bot-templates-api";
import { BotTemplatesModal } from "./bot-templates-modal";
import { approveAndCommitPackInstall } from "./bots-api";
import { BotPackInstallerModal } from "./p45-pages/BotPackInstallerModal";

export interface BotPackGalleryProps {
  readonly packs: readonly ScenarioPackV1[];
  readonly selectedBotId?: string | null;
  readonly installingPackId?: string | null;
  readonly estopActive?: boolean;
  readonly onPreviewPack: (pack: ScenarioPackV1) => void;
  readonly onOpenCreateBot?: () => void;
  readonly onTemplateCommitted?: (botId?: string) => void;
  readonly initialTemplatesData?: BotTemplatesResponse | null;
}

export function BotPackGallery({
  packs,
  selectedBotId = null,
  installingPackId = null,
  estopActive = false,
  onPreviewPack,
  onOpenCreateBot,
  onTemplateCommitted,
  initialTemplatesData = null,
}: BotPackGalleryProps) {
  const [templatesOpen, setTemplatesOpen] = useState(false);
  const [templatesData, setTemplatesData] = useState<BotTemplatesResponse | null>(
    initialTemplatesData,
  );
  const [loadingTemplates, setLoadingTemplates] = useState(false);
  const [templateSelection, setTemplateSelection] = useState<BotTemplateInstallSelection | null>(
    null,
  );
  const [galleryError, setGalleryError] = useState<string | null>(null);

  const refreshTemplates = useCallback(
    async (openModalOnSuccess: boolean) => {
      setLoadingTemplates(true);
      try {
        const loaded = await fetchBotTemplates(selectedBotId ?? undefined);
        setTemplatesData(loaded);
        if (openModalOnSuccess) {
          setTemplatesOpen(true);
        }
      } catch (err) {
        if (initialTemplatesData && openModalOnSuccess) {
          setTemplatesData(initialTemplatesData);
          setTemplatesOpen(true);
        } else {
          setGalleryError(
            err instanceof Error ? err.message : "템플릿 목록을 불러오지 못했습니다.",
          );
        }
      } finally {
        setLoadingTemplates(false);
      }
    },
    [initialTemplatesData, selectedBotId],
  );

  useEffect(() => {
    if (!templatesOpen) return;
    const unsubBot = onBotEvent((evt) => {
      if (evt.type === "bot.updated" || evt.type === "bot.approval_resolved") {
        void refreshTemplates(false);
      }
    });
    const unsubLive = onLiveEvent((env) => {
      if (isBotEnvelope(env)) {
        void refreshTemplates(false);
      }
    });
    return () => {
      unsubBot();
      unsubLive();
    };
  }, [templatesOpen, refreshTemplates]);

  const handleOpenTemplatesModal = async () => {
    setGalleryError(null);
    await refreshTemplates(true);
  };

  const handleConfirmTemplateInstall = async (intentId: string) => {
    if (!templateSelection) return;
    const committed = await approveAndCommitPackInstall({
      intentId,
      previewSha256: templateSelection.preview.previewSha256,
      files: templateSelection.files,
      ...(typeof templateSelection.policyEpoch === "number"
        ? { policyEpoch: templateSelection.policyEpoch }
        : {}),
    });
    if (!committed.ok) {
      setGalleryError(committed.error);
      return;
    }
    setTemplateSelection(null);
    onTemplateCommitted?.(committed.botId);
  };

  if (packs.length === 0 && !initialTemplatesData) return null;

  return (
    <section
      data-testid="bot-pack-gallery"
      className={`flex flex-col gap-3 p-4 ${AF_SURFACE_CARD}`}
    >
      <header className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="text-[15px] font-semibold tracking-tight text-foreground">
            추천 봇 팩 ({packs.length})
          </h2>
          <p className="text-xs text-muted-foreground">
            안전 모드로 추가되며 예약 작업은 일시정지 상태로 시작합니다.
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            data-testid="open-templates-gallery-btn"
            disabled={estopActive || loadingTemplates}
            onClick={() => {
              void handleOpenTemplatesModal();
            }}
            className={AF_BTN_ACTION}
          >
            {loadingTemplates ? "불러오는 중..." : "17개 템플릿 갤러리"}
          </button>
          <ToneBadge tone="needs" glyph="shield">
            안전 모드 추가
          </ToneBadge>
        </div>
      </header>

      {galleryError ? (
        <p role="alert" className="text-xs text-[var(--failed,var(--status-failed))]">
          {galleryError}
        </p>
      ) : null}

      <div className="grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-4">
        {packs.map((pack) => {
          const isLoading = installingPackId === pack.packId;
          return (
            <article
              key={pack.packId}
              data-testid={`scenario-pack-card-${pack.packId}`}
              className="flex flex-col justify-between gap-3 rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-3.5 shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%))]"
            >
              <div className="flex flex-col gap-1.5">
                <div className="flex items-center gap-2">
                  <BotCharacter
                    seed={`${pack.packId}:${pack.title}`}
                    state="PAUSED"
                    size={24}
                    ground="var(--s2, var(--secondary))"
                  />
                  <span className="min-w-0 flex-1 truncate text-[12.5px] font-semibold text-foreground">
                    {pack.title}
                  </span>
                </div>
                <p className="line-clamp-3 text-[11.5px] leading-[1.5] text-muted-foreground">
                  {pack.summary}
                </p>
              </div>
              <div className="flex items-center justify-end gap-2 border-t border-[var(--line,var(--border))] pt-2.5">
                <button
                  type="button"
                  data-testid={`install-pack-btn-${pack.packId}`}
                  disabled={estopActive || installingPackId !== null}
                  onClick={() => onPreviewPack(pack)}
                  className={`${AF_BTN_SECONDARY} shrink-0 px-2.5 py-1 text-[11px]`}
                >
                  {isLoading ? "준비 중..." : "추가"}
                </button>
              </div>
            </article>
          );
        })}
      </div>

      <BotTemplatesModal
        open={templatesOpen}
        data={templatesData}
        onClose={() => setTemplatesOpen(false)}
        onOpenBlankBot={() => {
          setTemplatesOpen(false);
          onOpenCreateBot?.();
        }}
        onPreviewReady={(selection) => {
          setTemplatesOpen(false);
          setTemplateSelection(selection);
        }}
      />

      {templateSelection ? (
        <BotPackInstallerModal
          preview={templateSelection.preview}
          onConfirmInstall={(intentId) => {
            void handleConfirmTemplateInstall(intentId);
          }}
          onCancel={() => setTemplateSelection(null)}
        />
      ) : null}
    </section>
  );
}
