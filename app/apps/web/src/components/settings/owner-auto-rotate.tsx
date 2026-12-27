import type { ProviderAccountWithStatus } from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { NaraNote } from "@/components/nara";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { earliestAccountReset, hasNoUsableAccount } from "@/lib/account-rotation";
import { ApiRequestError, useClient } from "@/lib/api";
import {
  type AccountFailoverPatchInput,
  accountFailoverPolicy,
  failoverSettingsKey,
} from "@/lib/api/provider-accounts-api";
import { useI18n } from "@/lib/i18n";
import { useClientDisconnected } from "@/lib/offline-guard";
import { limitResetLabel } from "@/lib/usage-limit";
import { Segmented, SettingRow } from "./settings-ui";
import { useOwnerSettingsAccess } from "./use-owner-settings-access";

const PROACTIVE_PERCENTS = [10, 15, 20];
const AT_LIMIT = "limit";

export function useAccountFailoverSettings(enabled: boolean) {
  const client = useClient();
  return useQuery({
    queryKey: failoverSettingsKey,
    queryFn: () => client.providerAccounts.getFailoverSettings(),
    enabled,
    retry: false,
  });
}

export function NoUsableAccountNote({
  provider,
  providerName,
  items,
}: {
  provider: string;
  providerName: string;
  items: readonly ProviderAccountWithStatus[];
}) {
  const { lang, t } = useI18n();
  if (!hasNoUsableAccount(items)) return null;
  const resetsAt = earliestAccountReset(items);
  const kept = t("settings.autoRotate.noUsableKept");
  return (
    <NaraNote
      tone="failed"
      testId={`no-usable-account-${provider}`}
      className="m-[var(--s3u)] [&_b]:whitespace-normal"
      title={t("settings.autoRotate.noUsableTitle", { provider: providerName })}
      reason={
        resetsAt
          ? `${kept} ${t("settings.autoRotate.noUsableReset", { when: limitResetLabel(resetsAt, lang) })}`
          : kept
      }
    />
  );
}

export function OwnerAutoRotateCard({
  provider,
  providerName,
  accountCount,
}: {
  provider: string;
  providerName: string;
  accountCount: number;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const access = useOwnerSettingsAccess();
  const disconnected = useClientDisconnected();
  const settings = useAccountFailoverSettings(true);
  const save = useMutation({
    mutationFn: (patch: AccountFailoverPatchInput) =>
      client.providerAccounts.updateAccountFailover(provider, patch),
    onMutate: () => queryClient.cancelQueries({ queryKey: failoverSettingsKey }),
    onSuccess: async (saved) => {
      await queryClient.cancelQueries({ queryKey: failoverSettingsKey });
      queryClient.setQueryData(failoverSettingsKey, saved);
    },
    onError: () => {
      void queryClient.invalidateQueries({ queryKey: failoverSettingsKey });
    },
  });
  const refused = save.error instanceof ApiRequestError && save.error.status === 403;
  const locked =
    access !== "owner" || refused || disconnected || save.isPending || settings.data === undefined;
  const change = (patch: AccountFailoverPatchInput) => {
    if (!locked) save.mutate(patch);
  };
  const title = t("settings.autoRotate.title");

  if (settings.data === undefined) {
    return (
      <div
        className="flex flex-wrap items-center justify-between gap-[var(--s2u)] border-b border-[var(--line-subtle)] px-[var(--s4u)] py-[var(--s3u)] text-[length:var(--t-2xs)] text-[var(--fg3)]"
        data-testid={`owner-auto-rotate-${provider}`}
      >
        <span role={settings.isError ? "alert" : "status"}>
          {t(settings.isError ? "settings.autoRotate.loadFailed" : "settings.autoRotate.loading")}
        </span>
        {settings.isError && (
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={settings.isFetching}
            onClick={() => void settings.refetch()}
          >
            {t("settings.autoRotate.retry")}
          </Button>
        )}
      </div>
    );
  }

  const policy = accountFailoverPolicy(settings.data.accountFailover, provider);
  const percent = policy.proactiveSwitchRemainingPct;
  const percents =
    percent === null || PROACTIVE_PERCENTS.includes(percent)
      ? PROACTIVE_PERCENTS
      : [...PROACTIVE_PERCENTS, percent].sort((a, b) => a - b);
  const notes = [
    t("settings.autoRotate.terms"),
    ...(access === "device"
      ? [t("settings.autoRotate.phoneStarted"), t("settings.autoRotate.changeOnComputer")]
      : refused
        ? [t("settings.autoRotate.ownerOnly")]
        : access === "unknown"
          ? [t("settings.autoRotate.accessUnknown")]
          : []),
    accountCount === 1
      ? t("settings.autoRotate.singleAccount")
      : t("settings.autoRotate.sameProviderOnly"),
  ];

  return (
    <div
      className="border-b border-[var(--line-subtle)] pb-[var(--s3u)]"
      data-testid={`owner-auto-rotate-${provider}`}
    >
      <SettingRow label={title} help={t("settings.autoRotate.summary")}>
        <Switch
          checked={policy.ownerAutoRotate}
          aria-label={`${providerName} ${title}`}
          data-testid={`owner-auto-rotate-toggle-${provider}`}
          disabled={locked}
          onCheckedChange={(ownerAutoRotate) => change({ ownerAutoRotate })}
        />
      </SettingRow>
      {policy.ownerAutoRotate && (
        <SettingRow
          label={t("settings.autoRotate.proactiveTitle")}
          help={t("settings.autoRotate.proactiveSummary")}
        >
          <Segmented
            wrap
            testId={`proactive-switch-${provider}`}
            value={percent === null ? AT_LIMIT : String(percent)}
            options={[
              { value: AT_LIMIT, label: t("settings.autoRotate.atLimit"), disabled: locked },
              ...percents.map((value) => ({
                value: String(value),
                label: t("settings.autoRotate.remaining", { percent: value }),
                disabled: locked,
              })),
            ]}
            onChange={(value) =>
              change({ proactiveSwitchRemainingPct: value === AT_LIMIT ? null : Number(value) })
            }
          />
        </SettingRow>
      )}
      {save.isError && !refused && (
        <p
          role="alert"
          className="px-[var(--s4u)] pb-[var(--s2u)] text-[length:var(--t-2xs)] text-[var(--failed)]"
        >
          {t("settings.autoRotate.saveFailed")}
        </p>
      )}
      <div className="space-y-[var(--s1u)] px-[var(--s4u)] text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg3)]">
        {notes.map((note) => (
          <p key={note}>{note}</p>
        ))}
      </div>
    </div>
  );
}
