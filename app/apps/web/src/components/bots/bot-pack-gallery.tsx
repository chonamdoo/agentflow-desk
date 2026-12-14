import { isBotEnvelope } from "@codeden/contracts";
import type { ScenarioPackV1 } from "@codeden/contracts/bots";
import { useCallback, useEffect, useState } from "react";
import { useI18n } from "@/lib/i18n";
import { onBotEvent, onLiveEvent } from "@/lib/realtime";
import { BotCharacter } from "./bot-character";
import { AF_BTN_ACTION, AF_BTN_SECONDARY, AF_SURFACE_CARD, ToneBadge } from "./bot-design-tokens";
import { resolveLocalizedPackCopy } from "./bot-pack-copy";
import { sanitizeBotSummaryDisplay } from "./bot-summary-format";
import {
  type BotTemplateInstallSelection,
  type BotTemplatesResponse,
  fetchBotTemplates,
} from "./bot-templates-api";
import { BotTemplatesModal } from "./bot-templates-modal";
import type { BotRosterItem } from "./bot-workspace";
import {
  approveAndCommitPackInstall,
  type BotChatMessageRow,
  type BotRunSummaryRow,
} from "./bots-api";
import { BotPackInstallerModal } from "./p45-pages/BotPackInstallerModal";

export interface BotPackGalleryProps {
  readonly packs: readonly ScenarioPackV1[];
  readonly selectedBotId?: string | null;
  readonly bots?: readonly BotRosterItem[];
  readonly botRunsByBotId?: Readonly<Record<string, readonly BotRunSummaryRow[]>>;
  readonly botMessagesByBotId?: Readonly<Record<string, readonly BotChatMessageRow[]>>;
  readonly installingPackId?: string | null;
  readonly estopActive?: boolean;
  readonly templatesOpen?: boolean;
  readonly onTemplatesOpenChange?: (open: boolean) => void;
  readonly externalTemplatesData?: BotTemplatesResponse | null;
  readonly onPreviewPack: (pack: ScenarioPackV1) => void;
  readonly onOpenCreateBot?: () => void;
  readonly onSelectExistingBot?: (botId: string) => void;
  readonly onDuplicateBot?: (bot: BotRosterItem) => void;
  readonly onTemplateCommitted?: (botId?: string) => void;
  readonly initialTemplatesData?: BotTemplatesResponse | null;
}

const DEFAULT_BUILTIN_TEMPLATE_COUNT = 36;

export function BotPackGallery({
  packs,
  selectedBotId = null,
  bots = [],
  botRunsByBotId = {},
  botMessagesByBotId = {},
  installingPackId = null,
  estopActive = false,
  templatesOpen: controlledTemplatesOpen,
  onTemplatesOpenChange,
  externalTemplatesData = null,
  onPreviewPack,
  onOpenCreateBot,
  onSelectExistingBot,
  onDuplicateBot,
  onTemplateCommitted,
  initialTemplatesData = null,
}: BotPackGalleryProps) {
  const { lang, t } = useI18n();
  const [internalTemplatesOpen, setInternalTemplatesOpen] = useState(false);
  const templatesOpen = controlledTemplatesOpen ?? internalTemplatesOpen;
  const setTemplatesOpen = useCallback(
    (next: boolean) => {
      if (controlledTemplatesOpen === undefined) {
        setInternalTemplatesOpen(next);
      }
      onTemplatesOpenChange?.(next);
    },
    [controlledTemplatesOpen, onTemplatesOpenChange],
  );
  const [templatesData, setTemplatesData] = useState<BotTemplatesResponse | null>(
    initialTemplatesData,
  );
  const effectiveTemplatesData = templatesData ?? externalTemplatesData ?? initialTemplatesData;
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
          setGalleryError(err instanceof Error ? err.message : t("bots.gallery.loadError"));
        }
      } finally {
        setLoadingTemplates(false);
      }
    },
    [initialTemplatesData, selectedBotId, setTemplatesOpen, t],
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

  const templateCount = effectiveTemplatesData?.templates.length || DEFAULT_BUILTIN_TEMPLATE_COUNT;

  return (
    <section
      data-testid="bot-pack-gallery"
      className={`flex flex-col gap-3 p-4 ${AF_SURFACE_CARD}`}
    >
      <header className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="text-[15px] font-semibold tracking-tight text-foreground">
            {t("bots.gallery.title", { count: packs.length })}
          </h2>
          <p className="text-xs text-muted-foreground">{t("bots.gallery.subtitle")}</p>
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
            {loadingTemplates
              ? t("bots.gallery.loading")
              : t("bots.gallery.templatesBtn", { count: templateCount })}
          </button>
          <ToneBadge tone="needs" glyph="shield">
            {t("bots.gallery.safeModeBadge")}
          </ToneBadge>
        </div>
      </header>

      {galleryError ? (
        <p role="alert" className="text-xs text-[var(--failed,var(--status-failed))]">
          {galleryError}
        </p>
      ) : null}

      {packs.length > 0 ? (
        <div className="grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-4">
          {packs.map((pack) => {
            const isLoading = installingPackId === pack.packId;
            const localizedCopy = resolveLocalizedPackCopy(pack, lang);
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
                      {localizedCopy.title}
                    </span>
                  </div>
                  <p className="line-clamp-3 text-[11.5px] leading-[1.5] text-muted-foreground">
                    {sanitizeBotSummaryDisplay(localizedCopy.summary)}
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
                    {isLoading ? t("bots.gallery.preparing") : t("bots.gallery.addBtn")}
                  </button>
                </div>
              </article>
            );
          })}
        </div>
      ) : null}

      <BotTemplatesModal
        open={templatesOpen}
        data={effectiveTemplatesData}
        selectedBotId={selectedBotId}
        bots={bots}
        botRunsByBotId={botRunsByBotId}
        botMessagesByBotId={botMessagesByBotId}
        onClose={() => setTemplatesOpen(false)}
        onOpenBlankBot={() => {
          setTemplatesOpen(false);
          onOpenCreateBot?.();
        }}
        onSelectExistingBot={(botId) => {
          setTemplatesOpen(false);
          onSelectExistingBot?.(botId);
        }}
        onDuplicateBot={(bot) => {
          setTemplatesOpen(false);
          onDuplicateBot?.(bot);
        }}
        onPreviewReady={(selection) => {
          setTemplatesOpen(false);
          setTemplateSelection(selection);
        }}
      />

      {templateSelection ? (
        <BotPackInstallerModal
          preview={templateSelection.preview}
          isBuiltinCatalog
          onConfirmInstall={(intentId) => {
            void handleConfirmTemplateInstall(intentId);
          }}
          onCancel={() => setTemplateSelection(null)}
        />
      ) : null}
    </section>
  );
}
