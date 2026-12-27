import { isBotEnvelope } from "@codeden/contracts";
import type { ScenarioPackV1 } from "@codeden/contracts/bots";
import { QueryClientContext, useQuery } from "@tanstack/react-query";
import { useCallback, useContext, useEffect, useState } from "react";
import { Button } from "@/components/ui/design-system";
import { useI18n } from "@/lib/i18n";
import { onBotEvent, onLiveEvent } from "@/lib/realtime";
import { BotCharacter } from "./bot-character";
import { resolveLocalizedPackCopy } from "./bot-pack-copy";
import { sanitizeBotSummaryDisplay } from "./bot-summary-format";
import {
  type BotRolePack,
  type BotTemplateInstallSelection,
  type BotTemplatesResponse,
  fetchBotRolePacks,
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

function BotRolePacksSection({
  providedRolePacks,
}: {
  readonly providedRolePacks?: readonly BotRolePack[];
}) {
  const { t } = useI18n();
  const hasProvided = Boolean(providedRolePacks && providedRolePacks.length > 0);
  const rolePacksQuery = useQuery<readonly BotRolePack[]>({
    queryKey: ["bots", "role-packs"],
    queryFn: ({ signal }) => fetchBotRolePacks(undefined, signal),
    enabled: !hasProvided,
    retry: false,
  });
  if (!hasProvided && rolePacksQuery.isPending) {
    return (
      <p
        data-testid="bot-role-packs-loading"
        className="px-[var(--s2u)] text-[length:var(--t-2xs)] text-fg3"
      >
        {t("bots.gallery.rolePacks.loading")}
      </p>
    );
  }
  if (!hasProvided && rolePacksQuery.isError) {
    return (
      <div
        role="alert"
        data-testid="bot-role-packs-error"
        className="flex flex-wrap items-center justify-between gap-[var(--s2u)] px-[var(--s2u)] text-[length:var(--t-2xs)] text-failed"
      >
        <span>
          {rolePacksQuery.error instanceof Error && rolePacksQuery.error.message
            ? rolePacksQuery.error.message
            : t("bots.gallery.rolePacks.loadError")}
        </span>
        <Button
          type="button"
          variant="outline"
          size="sm"
          data-testid="bot-role-packs-retry-btn"
          onClick={() => {
            void rolePacksQuery.refetch();
          }}
        >
          {t("bots.gallery.rolePacks.retry")}
        </Button>
      </div>
    );
  }
  const rolePacks = hasProvided ? (providedRolePacks ?? []) : (rolePacksQuery.data ?? []);
  if (rolePacks.length === 0) return null;
  return (
    <div
      data-testid="bot-role-packs-section"
      className="flex flex-col gap-[var(--s2u)] rounded-[var(--r-lg)] border border-border bg-[var(--card)] p-[var(--s3u)]"
    >
      <div className="flex flex-wrap items-baseline justify-between gap-[var(--s2u)]">
        <h3 className="text-[length:var(--t-ui)] font-semibold text-fg">
          {t("bots.gallery.rolePacks.title", { count: rolePacks.length })}
        </h3>
        <span className="text-[length:var(--t-3xs)] text-fg3">
          {t("bots.gallery.rolePacks.subtitle")}
        </span>
      </div>
      <ul className="grid gap-[var(--s2u)] sm:grid-cols-2">
        {rolePacks.map((rolePack) => (
          <li
            key={rolePack.packId}
            data-testid={`bot-role-pack-${rolePack.packId}`}
            className="flex min-w-0 flex-col gap-[var(--s1u)] rounded-[var(--r-md)] border border-border bg-[var(--sunk)] px-[var(--s3u)] py-[var(--s2u)]"
          >
            <div className="flex items-center justify-between gap-[var(--s2u)]">
              <span className="truncate text-[length:var(--t-ui)] font-medium text-fg">
                {rolePack.title}
              </span>
              <span className="shrink-0 font-mono text-[length:var(--t-3xs)] text-fg3">
                {t("bots.gallery.rolePacks.counts", {
                  skills: rolePack.skills.length,
                  routines: rolePack.routinesCount,
                })}
              </span>
            </div>
            {rolePack.summary ? (
              <p className="line-clamp-2 text-[length:var(--t-2xs)] text-fg3">
                {sanitizeBotSummaryDisplay(rolePack.summary)}
              </p>
            ) : null}
          </li>
        ))}
      </ul>
    </div>
  );
}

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
  const providedRolePacks = effectiveTemplatesData?.rolePacks;
  const queryClient = useContext(QueryClientContext);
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
    <section data-testid="bot-pack-gallery" className="flex flex-col gap-[var(--s2_5u)]">
      <header className="flex flex-wrap items-center justify-between gap-[var(--s2u)] px-[var(--s2u)]">
        <div className="min-w-0">
          <h2 className="text-[length:var(--t-body)] font-semibold text-fg">
            {t("bots.gallery.title", { count: packs.length })}
          </h2>
          <p className="text-[length:var(--t-2xs)] text-fg3">{t("bots.gallery.subtitle")}</p>
        </div>
        <Button
          type="button"
          variant="outline"
          size="sm"
          data-testid="open-templates-gallery-btn"
          disabled={estopActive || loadingTemplates}
          pending={loadingTemplates}
          onClick={() => {
            void handleOpenTemplatesModal();
          }}
          className="shrink-0 max-md:min-h-[var(--sz-control-lg)]"
        >
          {loadingTemplates
            ? t("bots.gallery.loading")
            : t("bots.gallery.templatesBtn", { count: templateCount })}
        </Button>
      </header>

      {galleryError ? (
        <p role="alert" className="px-[var(--s2u)] text-[length:var(--t-2xs)] text-failed">
          {galleryError}
        </p>
      ) : null}

      <div
        data-testid="bot-pack-onboarding-steps"
        className="flex flex-wrap items-center gap-x-[var(--s3u)] gap-y-[var(--s1u)] rounded-[var(--r-lg)] border border-border bg-[var(--card)] px-[var(--s3u)] py-[var(--s2u)] text-[length:var(--t-2xs)] text-fg3"
      >
        <span className="font-semibold text-fg">{t("bots.gallery.onboarding.title")}</span>
        <span className="break-keep">{t("bots.gallery.onboarding.step1")}</span>
        <span className="break-keep">{t("bots.gallery.onboarding.step2")}</span>
        <span className="break-keep">{t("bots.gallery.onboarding.step3")}</span>
      </div>

      {packs.length > 0 ? (
        <ul className="flex flex-col divide-y divide-line">
          {packs.map((pack) => {
            const isLoading = installingPackId === pack.packId;
            const localizedCopy = resolveLocalizedPackCopy(pack, lang);
            return (
              <li
                key={pack.packId}
                data-testid={`scenario-pack-card-${pack.packId}`}
                className="flex min-h-[var(--sz-control-lg)] items-center gap-[var(--s3u)] rounded-[var(--r-md)] px-[var(--s2u)] py-[var(--s2u)] transition-colors hover:bg-[var(--hov)]"
              >
                <BotCharacter
                  seed={`${pack.packId}:${pack.title}`}
                  state="PAUSED"
                  size={28}
                  ground="var(--bg)"
                />
                <div className="min-w-0 flex-1">
                  <div className="truncate text-[length:var(--t-body)] font-medium text-fg">
                    {localizedCopy.title}
                  </div>
                  <p className="truncate text-[length:var(--t-ui)] text-fg3">
                    {sanitizeBotSummaryDisplay(localizedCopy.summary)}
                  </p>
                </div>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  data-testid={`install-pack-btn-${pack.packId}`}
                  disabled={estopActive || installingPackId !== null}
                  pending={isLoading}
                  onClick={() => onPreviewPack(pack)}
                  className="shrink-0 max-md:min-h-[var(--sz-control-lg)]"
                >
                  {isLoading ? t("bots.gallery.preparing") : t("bots.gallery.addBtn")}
                </Button>
              </li>
            );
          })}
        </ul>
      ) : null}

      {queryClient ? <BotRolePacksSection providedRolePacks={providedRolePacks} /> : null}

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
