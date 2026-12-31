import {
  defaultSettings,
  type FeatureStatusResponse,
  type Settings,
  type SettingsPatch,
  type Snapshot,
  type UiLanguage,
} from "@codeden/contracts";
import { type QueryClient, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { usageKeys } from "@/components/usage/api";
import { useClient } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import { captureArchiveConnectionGuard, isWorktreeSaveAborted } from "@/lib/api/http-orchestration";
import { formatCompactionThresholdError } from "@/lib/compact-session";
import { t } from "@/lib/i18n";
import { snapshotKey, useSnapshotData } from "@/lib/queries";
import { invalidateLimitResumeSessions } from "@/lib/realtime";
import { clearSnapshotCoalesce } from "@/lib/snapshot-coalesce";
import { cn } from "@/lib/utils";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { getThemeRuntimeMeta, hydrateThemeFromServer } from "@/stores/theme";

const fallback = defaultSettings();

const featureStatusKey = ["settings", "feature-status"] as const;
const settingsMutationSeqByClient = new WeakMap<QueryClient, number>();

interface LanguageChange {
  seq: number;
  savedSeq: number;
  confirmed: UiLanguage;
  snapshotLanguage: UiLanguage | undefined;
  failed: boolean;
}

const languageMutationByClient = new WeakMap<QueryClient, LanguageChange>();

function snapshotLanguage(client: QueryClient) {
  return client.getQueryData<Snapshot>(snapshotKey)?.settings.appearance.language;
}

function confirmedLanguage(client: QueryClient) {
  const change = languageMutationByClient.get(client);
  const language = snapshotLanguage(client);
  if (change && change.snapshotLanguage === language) return change.confirmed;
  return language ?? useLocaleStore.getState().language;
}

function restoreLanguage(client: QueryClient, change: LanguageChange) {
  const language = confirmedLanguage(client);
  useLocaleStore.getState().setLanguage(language);
  const snapshot = client.getQueryData<Snapshot>(snapshotKey);
  change.confirmed = language;
  change.snapshotLanguage = snapshot && language;
  if (!snapshot || snapshot.settings.appearance.language === language) return;
  const { settings } = snapshot;
  client.setQueryData<Snapshot>(snapshotKey, {
    ...snapshot,
    settings: { ...settings, appearance: { ...settings.appearance, language } },
  });
}

function nextSettingsMutationSeq(queryClient: QueryClient): number {
  const next = (settingsMutationSeqByClient.get(queryClient) ?? 0) + 1;
  settingsMutationSeqByClient.set(queryClient, next);
  return next;
}

function isLatestSettingsMutationSeq(queryClient: QueryClient, seq: number): boolean {
  return settingsMutationSeqByClient.get(queryClient) === seq;
}

export function useFeatureStatus(opts: { enabled?: boolean } = {}) {
  const client = useClient();
  return useQuery<FeatureStatusResponse>({
    queryKey: featureStatusKey,
    queryFn: () => client.getFeatureStatus(),
    enabled: opts.enabled ?? true,
    retry: false,
  });
}

function formatSettingsSaveError(e: unknown): string {
  const compactionError = formatCompactionThresholdError(e);
  if (compactionError !== null) {
    return compactionError;
  }
  if (
    e instanceof ApiRequestError &&
    e.code === "capability_unavailable" &&
    (e.capability === "text_only_one_shot" || e.message.includes("text_only_one_shot"))
  ) {
    return t("settings.utility.oneShotUnavailableError");
  }
  if (e instanceof ApiRequestError && e.code === "owner_required") {
    return t("settings.sessions.ownerRequiredError");
  }
  if (e instanceof ApiRequestError && e.code === "settings_unreadable") {
    return t("settings.sessions.unreadableError");
  }
  return e instanceof Error ? e.message : String(e);
}

function sameSettingsConnection(
  captured: { hostInstanceId: string | null; connectionPeriod: number },
  current: { hostInstanceId: string | null; connectionPeriod: number },
): boolean {
  if (current.connectionPeriod !== captured.connectionPeriod) return false;
  if (captured.hostInstanceId !== null && current.hostInstanceId !== captured.hostInstanceId) {
    return false;
  }
  return true;
}

/** Current settings plus a patch function (validated server-side by re-parsing). */
export function useSettings(): {
  settings: Settings;
  update: (patch: SettingsPatch) => void;
  updateAsync: (patch: SettingsPatch) => Promise<Settings>;
  isPending: boolean;
} {
  const client = useClient();
  const queryClient = useQueryClient();
  const settings = useSnapshotData((s) => s.settings, fallback);
  function prepare(patch: SettingsPatch) {
    const seq = nextSettingsMutationSeq(queryClient);
    const language = patch.appearance?.language;
    if (language !== undefined) {
      languageMutationByClient.set(queryClient, {
        seq,
        savedSeq: languageMutationByClient.get(queryClient)?.savedSeq ?? 0,
        confirmed: confirmedLanguage(queryClient),
        snapshotLanguage: snapshotLanguage(queryClient),
        failed: false,
      });
      useLocaleStore.getState().setLanguage(language);
    }
    const worktreeScope = patch.worktrees ? captureArchiveConnectionGuard() : null;
    const conn = useConnectionStore.getState();
    return {
      patch,
      seq,
      themeGeneration: getThemeRuntimeMeta().choiceGeneration,
      worktreeScope,
      hostInstanceId: conn.hostInstanceId,
      connectionPeriod: conn.connectionPeriod,
    };
  }
  const m = useMutation({
    mutationFn: async ({
      patch,
      themeGeneration,
      seq,
      hostInstanceId,
      connectionPeriod,
    }: ReturnType<typeof prepare>) => {
      const hasThemePatch = patch.appearance?.theme !== undefined;
      const next = await client.updateSettings(patch);
      return { next, hasThemePatch, themeGeneration, seq, hostInstanceId, connectionPeriod };
    },
    onSuccess: async (
      { next, hasThemePatch, themeGeneration, seq, hostInstanceId, connectionPeriod },
      { patch, worktreeScope },
    ) => {
      if (worktreeScope && isWorktreeSaveAborted(worktreeScope)) return;
      if (
        !sameSettingsConnection(
          { hostInstanceId, connectionPeriod },
          useConnectionStore.getState(),
        )
      ) {
        return;
      }
      const change = languageMutationByClient.get(queryClient);
      if (patch.appearance?.language !== undefined && change && seq > change.savedSeq) {
        change.savedSeq = seq;
        change.confirmed = next.appearance.language;
        if (change.failed) {
          const pendingRead = queryClient.isFetching({ queryKey: snapshotKey }) > 0;
          if (pendingRead) {
            await queryClient.cancelQueries({ queryKey: snapshotKey });
            if (languageMutationByClient.get(queryClient) !== change || change.savedSeq !== seq)
              return;
            clearSnapshotCoalesce(client);
          }
          restoreLanguage(queryClient, change);
          if (pendingRead) await queryClient.refetchQueries({ queryKey: snapshotKey });
        }
      }
      if (!isLatestSettingsMutationSeq(queryClient, seq)) return;
      const staleTheme = getThemeRuntimeMeta().choiceGeneration !== themeGeneration;
      if (hasThemePatch && !staleTheme) {
        hydrateThemeFromServer(next.appearance.theme, themeGeneration);
      }
      await Promise.allSettled([
        queryClient.cancelQueries({ queryKey: snapshotKey }),
        queryClient.cancelQueries({ queryKey: featureStatusKey }),
        queryClient.cancelQueries({ queryKey: ["policy-autonomy-scope"] }),
        queryClient.cancelQueries({ queryKey: ["session-effective-autonomy-scope"] }),
        queryClient.cancelQueries({ queryKey: ["draft-policy"] }),
        queryClient.cancelQueries({ queryKey: ["draft-policy-options"] }),
      ]);
      if (worktreeScope && isWorktreeSaveAborted(worktreeScope)) return;
      clearSnapshotCoalesce(client);
      if (!isLatestSettingsMutationSeq(queryClient, seq)) return;
      if (
        change &&
        change.savedSeq === change.seq &&
        change.confirmed === next.appearance.language
      ) {
        change.snapshotLanguage = change.confirmed;
      }
      queryClient.setQueryData<Snapshot>(snapshotKey, (s) => {
        if (!s) return s;
        if (staleTheme) {
          return {
            ...s,
            settings: {
              ...next,
              appearance: {
                ...next.appearance,
                theme: s.settings.appearance.theme,
              },
            },
          };
        }
        return { ...s, settings: next };
      });
      await Promise.allSettled([
        queryClient.refetchQueries({ queryKey: snapshotKey }),
        queryClient.refetchQueries({ queryKey: featureStatusKey }),
        queryClient.invalidateQueries({ queryKey: ["lsp-status"] }),
        queryClient.invalidateQueries({ queryKey: usageKeys.sessions }),
        queryClient.invalidateQueries({ queryKey: ["policy-autonomy-scope"] }),
        queryClient.invalidateQueries({ queryKey: ["session-effective-autonomy-scope"] }),
        queryClient.invalidateQueries({ queryKey: ["draft-policy"] }),
        queryClient.invalidateQueries({ queryKey: ["draft-policy-options"] }),
      ]);
      if (
        patch.sessions?.limitResumeMode !== undefined ||
        patch.sessions?.autoRetry !== undefined
      ) {
        invalidateLimitResumeSessions(queryClient);
      }
    },
    onError: async (e, { patch, seq, worktreeScope, hostInstanceId, connectionPeriod }) => {
      if (worktreeScope && isWorktreeSaveAborted(worktreeScope)) return;
      if (
        !sameSettingsConnection(
          { hostInstanceId, connectionPeriod },
          useConnectionStore.getState(),
        )
      ) {
        return;
      }
      if (patch.appearance?.language !== undefined) {
        const change = languageMutationByClient.get(queryClient);
        if (!change || change.seq !== seq) return;
        change.failed = true;
        restoreLanguage(queryClient, change);
      }
      toast.error(t("settings.saveError"), { description: formatSettingsSaveError(e) });
      await Promise.allSettled([
        queryClient.cancelQueries({ queryKey: snapshotKey }),
        queryClient.cancelQueries({ queryKey: featureStatusKey }),
        queryClient.cancelQueries({ queryKey: ["policy-autonomy-scope"] }),
        queryClient.cancelQueries({ queryKey: ["session-effective-autonomy-scope"] }),
        queryClient.cancelQueries({ queryKey: ["draft-policy"] }),
        queryClient.cancelQueries({ queryKey: ["draft-policy-options"] }),
      ]);
      if (worktreeScope && isWorktreeSaveAborted(worktreeScope)) return;
      if (
        patch.appearance?.language !== undefined &&
        languageMutationByClient.get(queryClient)?.seq !== seq
      )
        return;
      clearSnapshotCoalesce(client);
      await Promise.allSettled([
        queryClient.refetchQueries({ queryKey: snapshotKey }),
        queryClient.refetchQueries({ queryKey: featureStatusKey }),
      ]);
    },
  });
  return {
    settings,
    update: (patch) => m.mutate(prepare(patch)),
    updateAsync: async (patch) => (await m.mutateAsync(prepare(patch))).next,
    isPending: m.isPending,
  };
}

export function SettingsSection({
  title,
  description,
  testId,
  children,
  rows = false,
}: {
  title: string;
  description?: string;
  testId?: string;
  rows?: boolean;
  children: ReactNode;
}) {
  return (
    <section className={cn("set-g", rows && "set-list")} data-testid={testId}>
      <h2 className="t-title tracking-[-0.012em]">{title}</h2>
      {description && (
        <p className="t-2xs ink3 mt-[var(--s1u)] max-w-[76ch] leading-relaxed">{description}</p>
      )}
      <div
        data-part="form"
        className={
          rows
            ? "set-rows"
            : "mt-3.5 divide-y divide-[var(--line)] overflow-hidden rounded-[var(--r-lg)] bg-[var(--card)] shadow-[var(--lift-1)]"
        }
      >
        {children}
      </div>
    </section>
  );
}

export function SettingRow({
  label,
  help,
  children,
  stacked = false,
}: {
  label: string;
  help?: ReactNode;
  children?: ReactNode;
  stacked?: boolean;
}) {
  const hasControl = children !== undefined && children !== null && children !== false;
  return (
    <div
      className={cn(
        "set-option min-h-11 gap-[var(--s3u)] px-[var(--s4u)] py-[var(--s3u)] sm:gap-[var(--s5u)]",
        stacked
          ? "space-y-[var(--s3u)]"
          : "flex flex-wrap items-center justify-between sm:flex-nowrap",
      )}
    >
      <div className="min-w-0">
        <div className="set-label text-[length:var(--t-body)] font-medium text-[var(--fg)]">
          {label}
        </div>
        {help && (
          <div className="set-help mt-[var(--s1u)] max-w-[68ch] text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg3)]">
            {help}
          </div>
        )}
      </div>
      {hasControl && <div className={cn(!stacked && "max-w-full shrink-0")}>{children}</div>}
    </div>
  );
}

export function Segmented<T extends string>({
  value,
  options,
  onChange,
  testId,
  wrap = false,
}: {
  value: T;
  options: { value: T; label: string; disabled?: boolean; title?: string }[];
  onChange: (v: T) => void;
  testId?: string;
  wrap?: boolean;
}) {
  return (
    <div
      className={cn("seg", wrap && "max-w-full flex-wrap gap-0.5 rounded-[var(--r-lg)]")}
      data-testid={testId}
    >
      {options.map((o) => (
        <Button
          key={o.value}
          type="button"
          variant="unstyled"
          size="unstyled"
          aria-pressed={value === o.value}
          disabled={o.disabled}
          title={o.title}
          onClick={() => onChange(o.value)}
          className="nara-focus-inset ds-press hover:bg-[var(--hov)] hover:text-[var(--fg)] disabled:cursor-not-allowed disabled:opacity-[var(--op-muted)] disabled:hover:text-[var(--fg3)]"
        >
          {o.label}
        </Button>
      ))}
    </div>
  );
}
