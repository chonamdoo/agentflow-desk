import type { Snapshot } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { AlertCircle, Layers, RefreshCw } from "lucide-react";
import { useMemo, useState } from "react";
import { adaptStudioRecipes, adaptStudiosData } from "@/components/studios/studio-adapters";
import { StudioBackupDialog } from "@/components/studios/studio-backup-dialog";
import { StudioCommandDialog } from "@/components/studios/studio-command-dialog";
import { StudioHub, type StudioHubTab } from "@/components/studios/studio-hub";
import { StudioRecipeImportDialog } from "@/components/studios/studio-recipe-import-dialog";
import type { StudioSignOffPayload } from "@/components/studios/studio-session-view";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import {
  MAX_BOT_NOTE_BYTES,
  type StudioRecipeWire,
  type StudioWire,
  utf8ByteLength,
} from "@/lib/api/studios-wire";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { PageHeader } from "./page-header";

export interface StudiosPageProps {
  initialTab?: StudioHubTab;
}

interface StudiosWorkspaceData {
  readonly studios: StudioWire[];
  readonly recipes: StudioRecipeWire[];
  readonly storedRecipeIds: string[];
}

const EMPTY_PROVIDERS: Snapshot["runner"]["providers"] = [];

export function StudiosPage({ initialTab = "studios" }: StudiosPageProps) {
  const client = useClient();
  const navigate = useNavigate();
  const capabilities = useSnapshotData((s) => s.capabilities, undefined);
  const runnerProviders = useSnapshotData((s) => s.runner.providers, EMPTY_PROVIDERS);
  const { t } = useI18n();

  const availableModels = runnerProviders.flatMap((p) =>
    p.models.map((m) => ({ id: m.id, label: m.label, provider: p.id })),
  );
  const canVerifyBackup = isCapabilityAvailable(capabilities, "studios.backup_verify");
  const canRunBotCommand = isCapabilityAvailable(capabilities, "studios.bot_command");

  const [backupOpen, setBackupOpen] = useState(false);
  const [commandOpen, setCommandOpen] = useState(false);
  const [commandPrefill, setCommandPrefill] = useState("");
  const [commandExpectedSha, setCommandExpectedSha] = useState("");
  const [importOpen, setImportOpen] = useState(false);

  const studiosQuery = useQuery<StudiosWorkspaceData>({
    queryKey: ["studios", "workspace", canRunBotCommand],
    queryFn: async ({ signal }) => {
      const [studiosRes, storedRecipesRes] = await Promise.all([
        client.studios.listStudios(signal),
        client.studios.listStudioRecipes(signal),
      ]);
      let mergedRecipes = storedRecipesRes.recipes;
      if (canRunBotCommand) {
        try {
          const cmdRes = await client.studios.executeStudioBotCommand(
            { command: "/bot recipes" },
            signal,
          );
          if (cmdRes.verb === "recipes") {
            mergedRecipes = cmdRes.recipes;
          }
        } catch {
          mergedRecipes = storedRecipesRes.recipes;
        }
      }
      const storedRecipeIds = storedRecipesRes.recipes
        .map((r) => (r.recipeId ?? r.id ?? "").trim())
        .filter((id) => id.length > 0);
      return {
        studios: studiosRes.studios,
        recipes: mergedRecipes,
        storedRecipeIds,
      };
    },
    retry: false,
    staleTime: 10_000,
  });

  const studiosRaw = studiosQuery.data?.studios ?? [];
  const recipesRaw = studiosQuery.data?.recipes ?? [];
  const storedRecipeIds = studiosQuery.data?.storedRecipeIds;
  const adapted = useMemo(() => adaptStudiosData(studiosRaw), [studiosRaw]);
  const recipes = useMemo(
    () => adaptStudioRecipes(recipesRaw, storedRecipeIds ? new Set(storedRecipeIds) : undefined),
    [recipesRaw, storedRecipeIds],
  );

  const reloadWorkspace = async () => {
    await studiosQuery.refetch();
  };

  const openCommandWith = (template: string, sha256 = "") => {
    setCommandPrefill(template);
    setCommandExpectedSha(sha256);
    setCommandOpen(true);
  };

  const handleSignOff = async (
    studioId: string,
    artifactId: string,
    payload: StudioSignOffPayload,
  ) => {
    if (payload.decision !== "approved") {
      return;
    }
    if (!canRunBotCommand) {
      throw new Error(t("studios.command.unavailable"));
    }
    const trimmedNote = payload.note?.trim();
    if (trimmedNote && utf8ByteLength(trimmedNote) > MAX_BOT_NOTE_BYTES) {
      throw new Error(t("studios.command.failed"));
    }
    try {
      await client.studios.executeStudioBotCommand({
        command: `/bot approve ${studioId} ${artifactId}`,
        confirmedHuman: true,
        expectedSha256: payload.expectedSha256,
        ...(trimmedNote ? { note: trimmedNote } : {}),
      });
      await reloadWorkspace();
    } catch (error) {
      if (
        error instanceof ApiRequestError &&
        error.status === 409 &&
        error.code === "sha256_mismatch"
      ) {
        await reloadWorkspace();
        throw new Error(t("studios.command.digestChanged"));
      }
      throw error;
    }
  };

  const handleSendMessage = (studioId: string, _sessionId: string, payload: { text: string }) => {
    const trimmed = payload.text.trim();
    if (!trimmed) return;
    if (trimmed.startsWith("/bot")) {
      openCommandWith(trimmed);
      return;
    }
    openCommandWith(`/bot run ${studioId} ${trimmed}`);
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden" data-testid="studios-page">
      <PageHeader
        icon={<Layers className="size-4 text-[var(--fg3)]" />}
        title={t("nav.studios")}
        meta={t("studios.page.subtitle")}
        actions={
          <Button
            type="button"
            size="sm"
            variant="outline"
            aria-label={t("studios.page.refresh")}
            className="shrink-0 whitespace-nowrap max-sm:size-11 max-sm:px-0"
            data-testid="studios-refresh-btn"
            disabled={studiosQuery.isFetching}
            onClick={() => void reloadWorkspace()}
          >
            <RefreshCw className="size-3.5" aria-hidden="true" />
            <span className="max-sm:sr-only">{t("studios.page.refresh")}</span>
          </Button>
        }
      />

      <div className="min-h-0 flex-1 overflow-y-auto px-[var(--s4u)] py-[var(--s3u)] sm:px-[var(--s6u)] sm:py-[var(--s5u)]">
        <div className="mx-auto flex max-w-7xl flex-col gap-[var(--s4u)]">
          {studiosQuery.isError && (
            <div
              role="alert"
              data-testid="studios-load-error"
              className="flex flex-wrap items-center justify-between gap-[var(--s3u)] rounded-[var(--r-lg)] border border-status-failed/40 bg-status-failed/10 px-[var(--s4u)] py-[var(--s3u)] text-xs text-status-failed"
            >
              <div className="flex items-center gap-[var(--s2u)]">
                <AlertCircle className="size-4 shrink-0" />
                <span>{t("studios.page.loadError")}</span>
              </div>
              <Button
                type="button"
                size="xs"
                variant="outline"
                onClick={() => void reloadWorkspace()}
              >
                {t("studios.page.retry")}
              </Button>
            </div>
          )}

          {studiosQuery.isLoading && studiosRaw.length === 0 ? (
            <p className="text-xs text-muted-foreground">{t("studios.page.loading")}</p>
          ) : (
            <StudioHub
              studios={adapted.cards}
              recipes={recipes}
              sessionsByStudio={adapted.sessionsByStudio}
              deliverables={adapted.deliverables}
              activeTab={initialTab}
              onTabChange={(nextTab) => {
                void navigate({
                  to: "/studios",
                  search: nextTab === "studios" ? {} : { tab: nextTab },
                });
              }}
              allowRecheck={false}
              canRunBotCommand={canRunBotCommand}
              availableModels={availableModels}
              onOpenBackup={() => setBackupOpen(true)}
              onOpenBotCommand={() => openCommandWith("")}
              onImportRecipe={() => setImportOpen(true)}
              onCreateStudio={
                canRunBotCommand
                  ? () =>
                      openCommandWith(`/bot create ${recipes[0]?.id ?? "youtube-shorts-factory"} `)
                  : undefined
              }
              onCreateFromRecipe={
                canRunBotCommand
                  ? (recipeId) => openCommandWith(`/bot create ${recipeId} `)
                  : undefined
              }
              onSendMessage={canRunBotCommand ? handleSendMessage : undefined}
              onSignOff={canRunBotCommand ? handleSignOff : undefined}
            />
          )}
        </div>
      </div>

      <StudioBackupDialog
        open={backupOpen}
        onOpenChange={setBackupOpen}
        studiosApi={client.studios}
        canVerifyBackup={canVerifyBackup}
      />

      <StudioCommandDialog
        open={commandOpen}
        onOpenChange={setCommandOpen}
        studiosApi={client.studios}
        canRunBotCommand={canRunBotCommand}
        initialCommand={commandPrefill}
        initialExpectedSha256={commandExpectedSha}
        onMutated={reloadWorkspace}
      />

      <StudioRecipeImportDialog
        open={importOpen}
        onOpenChange={setImportOpen}
        studiosApi={client.studios}
        existingRecipes={recipes}
        onImported={reloadWorkspace}
      />
    </div>
  );
}
