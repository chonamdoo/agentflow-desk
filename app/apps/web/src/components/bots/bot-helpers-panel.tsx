import type {
  BrowserDecisionModel,
  ProviderAccountWithStatus,
  SnapshotProviderDescriptor,
} from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { X } from "lucide-react";
import { useState } from "react";
import { Segmented } from "@/components/settings/settings-ui";
import { supportsReadOnly } from "@/components/thread/autonomy";
import { Button } from "@/components/ui/button";
import { isBillingInactive } from "@/lib/account-rotation";
import { useClient } from "@/lib/api";
import { useProviderAccountsList } from "@/lib/api/provider-accounts-api";
import { useI18n } from "@/lib/i18n";
import { useSnapshot } from "@/lib/queries";
import { AF_BTN_SECONDARY } from "./bot-design-tokens";
import {
  botHelpersKey,
  fetchBotHelpers,
  type HelperConfig,
  type HelperMode,
  type HelperSpec,
  HelpersOwnerOnlyError,
  MAX_HELPERS,
  saveBotHelpers,
} from "./bot-helpers-api";
import { BotModelPicker } from "./bot-model-picker";
import type { BotModelSelection } from "./bots-api";

const EMPTY_DESCRIPTORS: SnapshotProviderDescriptor[] = [];
const EMPTY_DISABLED: string[] = [];
const HOST_GRANT_ACCOUNT = "default";
type Grant = { provider: string; model: string; account: string };

function selectionOf(spec: HelperSpec): BotModelSelection | null {
  return spec.model
    ? { provider: spec.harness, accountId: spec.accountId ?? "", model: spec.model }
    : null;
}

function descriptorOf(descriptors: readonly SnapshotProviderDescriptor[], provider: string) {
  return descriptors.find((d) => d.id === provider || d.aliases?.includes(provider));
}

function canonicalId(descriptors: readonly SnapshotProviderDescriptor[], provider: string) {
  return descriptorOf(descriptors, provider)?.id ?? provider;
}

function runnable(descriptors: readonly SnapshotProviderDescriptor[], provider: string) {
  return descriptorOf(descriptors, provider) !== undefined;
}

function isLive({ account, status }: ProviderAccountWithStatus) {
  return (
    account.enabled &&
    account.archivedAt === null &&
    status.authState !== "missing_key" &&
    !isBillingInactive({ status })
  );
}

function accountState(
  spec: HelperSpec,
  accounts: readonly ProviderAccountWithStatus[],
  descriptors: readonly SnapshotProviderDescriptor[],
  disabled: readonly string[],
): "live" | "gone" | "billingInactive" | "unverified" | "noReadOnly" {
  const provider = canonicalId(descriptors, spec.harness);
  if (disabled.includes(provider)) return "gone";
  const own = accounts.filter(
    ({ account }) => canonicalId(descriptors, account.providerKind) === provider,
  );
  const live = spec.accountId
    ? own.some((entry) => entry.account.id === spec.accountId && isLive(entry))
    : own.length === 0 || own.some(isLive);
  if (!live) {
    const payable = own.filter(({ account }) => account.enabled && account.archivedAt === null);
    const chosen = spec.accountId
      ? payable.filter(({ account }) => account.id === spec.accountId)
      : payable;
    return chosen.length > 0 && chosen.every(isBillingInactive) ? "billingInactive" : "gone";
  }
  if (!runnable(descriptors, provider)) return "unverified";
  return supportsReadOnly(descriptorOf(descriptors, provider)) ? "live" : "noReadOnly";
}

function isAllowed(
  grants: readonly Grant[],
  descriptors: readonly SnapshotProviderDescriptor[],
  provider: string,
  account: string,
  model: string,
) {
  return grants.some(
    (grant) =>
      grant.account === account &&
      (model === "" || grant.model === model) &&
      canonicalId(descriptors, grant.provider) === provider,
  );
}

function modelsByAccount(
  models: readonly BrowserDecisionModel[],
  accounts: readonly ProviderAccountWithStatus[],
  descriptors: readonly SnapshotProviderDescriptor[],
  disabled: readonly string[],
  grants: readonly Grant[],
  defaultLabel: string,
): BrowserDecisionModel[] {
  const providerOf = (id: string) => canonicalId(descriptors, id);
  const registered = new Set(accounts.map(({ account }) => account.id));
  const managed = new Set(accounts.map(({ account }) => providerOf(account.providerKind)));
  const listed = models.filter((option) => {
    const provider = providerOf(option.provider);
    const own = registered.has(option.accountId);
    const account = own ? option.accountId : HOST_GRANT_ACCOUNT;
    return (
      (own || !managed.has(provider)) &&
      runnable(descriptors, provider) &&
      !disabled.includes(provider) &&
      isAllowed(grants, descriptors, provider, account, option.model)
    );
  });
  const added = accounts.flatMap((entry) => {
    const { account } = entry;
    const provider = providerOf(account.providerKind);
    if (
      account.authMode === "subscription_cli" ||
      !isLive(entry) ||
      disabled.includes(provider) ||
      !descriptorOf(descriptors, provider)
    )
      return [];
    const known = models
      .filter((option) => providerOf(option.provider) === provider)
      .map((option) => option.model);
    const names = [...new Set([account.defaultModel ?? "", ...known])].filter(Boolean);
    return (names.length > 0 ? names : [""])
      .filter((model) => isAllowed(grants, descriptors, provider, account.id, model))
      .map((model) => ({
        provider,
        accountId: account.id,
        model,
        label: `${account.label} · ${model || defaultLabel}`,
        efforts: [],
      }));
  });
  return [...listed, ...added];
}

export interface BotHelpersPanelProps {
  readonly botId: string;
  readonly readOnly: boolean;
  readonly onSaved?: () => void;
}

export function BotHelpersPanel(props: BotHelpersPanelProps) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  return (
    <details
      open={open}
      onToggle={(event) => setOpen(event.currentTarget.open)}
      data-testid="bot-helpers-panel"
      className="rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--sunk)] px-3 py-2"
    >
      <summary className="cursor-pointer list-none text-xs font-semibold text-foreground">
        {t("bots.helpers.title")}
      </summary>
      {open ? <HelpersBody {...props} /> : null}
    </details>
  );
}

function HelpersBody({ botId, readOnly, onSaved }: BotHelpersPanelProps) {
  const { t } = useI18n();
  const queryClient = useQueryClient();
  const queryKey = botHelpersKey(botId);
  const helpers = useQuery({
    queryKey,
    queryFn: ({ signal }) => fetchBotHelpers(botId, t("bots.helpers.loadFailed"), signal),
    retry: false,
  });
  const accounts = useProviderAccountsList();
  const client = useClient();
  const grants = useQuery({
    queryKey: ["bot-helpers-allowlist"],
    queryFn: () => {
      if (!client.sessionPolicy) throw new Error(t("bots.helpers.accountsFailed"));
      return client.sessionPolicy.candidates();
    },
    staleTime: 0,
    gcTime: 0,
    retry: false,
  });
  const snapshot = useSnapshot();
  const descriptors = snapshot.data?.providers ?? EMPTY_DESCRIPTORS;
  const disabled = snapshot.data?.settings.providers.disabled ?? EMPTY_DISABLED;
  const save = useMutation({
    mutationFn: async (config: HelperConfig | null) => {
      const latest = await fetchBotHelpers(botId, t("bots.helpers.saveFailed"));
      if (JSON.stringify(latest) !== JSON.stringify(helpers.data)) {
        queryClient.setQueryData(queryKey, latest);
        throw new Error(t("bots.helpers.changedElsewhere"));
      }
      return saveBotHelpers(botId, config, t("bots.helpers.saveFailed"));
    },
    onSuccess: (next) => {
      queryClient.setQueryData(queryKey, next);
      onSaved?.();
    },
  });

  if (helpers.isPending || accounts.isPending || grants.isPending || snapshot.isPending) {
    return (
      <p role="status" className="mt-2 text-xs text-muted-foreground">
        {t("bots.helpers.loading")}
      </p>
    );
  }
  const showSnapshotError = snapshot.isError && !snapshot.data;
  if (helpers.isError || accounts.isError || grants.isError || showSnapshotError) {
    return (
      <div role="alert" className="mt-2 flex flex-wrap items-center gap-2 text-xs">
        <p className="min-w-0 flex-1 text-destructive">
          {helpers.error?.message ??
            (showSnapshotError
              ? t("bots.helpers.providersFailed")
              : t("bots.helpers.accountsFailed"))}
        </p>
        <button
          type="button"
          className={AF_BTN_SECONDARY}
          onClick={() => {
            void helpers.refetch();
            void accounts.refetch();
            void grants.refetch();
            void snapshot.refetch();
          }}
        >
          {t("inbox.tryAgain")}
        </button>
      </div>
    );
  }

  const { config, corrupt } = helpers.data;
  const slots = config.subAgents.map((spec, at) => ({ id: `helper-${at}`, at, spec }));
  const registered = accounts.data.accounts;
  const stateNotes = {
    live: [],
    gone: ["bots.helpers.accountGone"],
    billingInactive: ["settings.autoRotate.billingBlocked"],
    unverified: ["bots.helpers.providerUnverified"],
    noReadOnly: ["composer.noReadOnly", "bots.helpers.pickAgain"],
  } as const;
  const noteOf = (spec: HelperSpec) => {
    const notes =
      descriptors.length === 0
        ? []
        : stateNotes[accountState(spec, registered, descriptors, disabled)];
    return [
      registered.find(({ account }) => account.id === spec.accountId)?.account.label,
      spec.role,
      notes.map((key) => t(key)).join(" "),
    ]
      .filter(Boolean)
      .join(" · ");
  };
  const arrange = (models: readonly BrowserDecisionModel[]) =>
    modelsByAccount(
      models,
      registered,
      descriptors,
      disabled,
      grants.data,
      t("bots.helpers.accountDefaultModel"),
    );
  const blockedReason = (model: BrowserDecisionModel) =>
    supportsReadOnly(descriptorOf(descriptors, model.provider)) ? null : t("composer.noReadOnly");
  const specOf = ({ provider, accountId, model }: BotModelSelection): HelperSpec => ({
    harness: provider,
    accountId: registered.some(({ account }) => account.id === accountId) ? accountId : null,
    model: model || null,
  });
  const locked = readOnly || save.isPending;
  const providersEmpty = descriptors.length === 0;
  const pickerLocked = locked || providersEmpty;
  const update = (patch: Partial<HelperConfig>) => save.mutate({ ...config, ...patch });
  const setHelper = (index: number, next: BotModelSelection) =>
    update({
      subAgents: config.subAgents.map((spec, at) =>
        at === index ? { ...spec, ...specOf(next), effort: null } : spec,
      ),
    });

  return (
    <div className="mt-2 flex flex-col gap-3 text-xs">
      {corrupt ? (
        <div role="alert" className="flex flex-wrap items-center gap-2">
          <p className="min-w-0 flex-1 text-destructive">{t("bots.helpers.corrupt")}</p>
          <button
            type="button"
            className={AF_BTN_SECONDARY}
            disabled={locked}
            onClick={() => save.mutate(null)}
          >
            {t("bots.helpers.reset")}
          </button>
        </div>
      ) : (
        <>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="min-w-0 flex-1">
              <p className="font-medium text-foreground">{t("bots.helpers.split")}</p>
              <p className="mt-0.5 text-muted-foreground">
                {t(config.mode === "off" ? "bots.helpers.offHint" : "bots.helpers.onHint")}
              </p>
            </div>
            <Segmented<HelperMode>
              testId="bot-helpers-mode"
              value={config.mode}
              onChange={(mode) => {
                if (mode !== config.mode) update({ mode });
              }}
              options={[
                { value: "auto", label: t("bots.helpers.auto"), disabled: locked },
                { value: "manual", label: t("bots.helpers.manual"), disabled: locked },
                { value: "off", label: t("bots.helpers.off"), disabled: locked },
              ]}
            />
          </div>
          {config.mode === "auto" ? (
            <AutoNote
              config={config}
              accounts={registered}
              descriptors={descriptors}
              disabled={disabled}
            />
          ) : null}
          {config.mode === "manual" ? (
            <ul className="flex flex-col gap-2" data-testid="bot-helpers-list">
              {providersEmpty ? (
                <li role="status" className="text-muted-foreground">
                  {t("bots.helpers.providersEmpty")}
                </li>
              ) : null}
              {slots.map(({ id, at: index, spec }) => (
                <li key={id} className="flex items-center gap-2">
                  <div className="min-w-0 flex-1">
                    <BotModelPicker
                      botId={botId}
                      defaultLabel={spec.model ?? spec.harness}
                      allowDefault={false}
                      arrange={arrange}
                      blockedReason={blockedReason}
                      value={selectionOf(spec)}
                      disabled={pickerLocked}
                      onChange={(next) => {
                        if (next) setHelper(index, next);
                      }}
                    />
                    {noteOf(spec) ? (
                      <p className="mt-0.5 break-words text-muted-foreground">{noteOf(spec)}</p>
                    ) : null}
                  </div>
                  {locked ? null : (
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon-sm"
                      aria-label={t("bots.helpers.remove", { n: index + 1 })}
                      onClick={() =>
                        update({ subAgents: config.subAgents.filter((_, at) => at !== index) })
                      }
                    >
                      <X />
                    </Button>
                  )}
                </li>
              ))}
              {config.subAgents.length < MAX_HELPERS && !readOnly ? (
                <li data-testid="bot-helpers-add">
                  <BotModelPicker
                    botId={botId}
                    defaultLabel={t("bots.helpers.add")}
                    allowDefault={false}
                    arrange={arrange}
                    blockedReason={blockedReason}
                    value={null}
                    disabled={pickerLocked}
                    onChange={(next) => {
                      if (!next) return;
                      update({
                        subAgents: [...config.subAgents, specOf(next)],
                      });
                    }}
                  />
                </li>
              ) : null}
              {config.subAgents.length === 0 ? (
                <li className="text-muted-foreground">{t("bots.helpers.manualEmpty")}</li>
              ) : null}
            </ul>
          ) : null}
          {config.mode === "off" ? null : (
            <div className="flex flex-wrap items-center justify-between gap-2">
              <p className="font-medium text-foreground">{t("bots.helpers.atOnce")}</p>
              <Segmented
                testId="bot-helpers-max"
                value={String(config.maxConcurrency)}
                onChange={(value) => {
                  const maxConcurrency = Number(value);
                  if (maxConcurrency !== config.maxConcurrency) update({ maxConcurrency });
                }}
                options={Array.from({ length: MAX_HELPERS }, (_, at) => ({
                  value: String(at + 1),
                  label: t("bots.helpers.count", { n: at + 1 }),
                  disabled: locked,
                }))}
              />
            </div>
          )}
        </>
      )}
      {save.isError ? (
        <p role="alert" className="text-destructive">
          {save.error instanceof HelpersOwnerOnlyError
            ? t("bots.helpers.ownerOnly")
            : save.error.message}
        </p>
      ) : null}
    </div>
  );
}

function AutoNote({
  config,
  accounts,
  descriptors,
  disabled,
}: {
  readonly config: HelperConfig;
  readonly accounts: readonly ProviderAccountWithStatus[];
  readonly descriptors: readonly SnapshotProviderDescriptor[];
  readonly disabled: readonly string[];
}) {
  const { t } = useI18n();
  if (descriptors.length === 0) return null;

  const splits = (provider: string) => {
    const descriptor = descriptorOf(descriptors, provider);
    return (
      descriptor?.capabilities?.autoFallback === true &&
      supportsReadOnly(descriptor) &&
      !disabled.includes(descriptor.id)
    );
  };
  const ready = accounts.filter(
    (entry) => isLive(entry) && splits(entry.account.providerKind),
  ).length;
  const chosen = config.subAgents.filter(
    (spec) =>
      splits(spec.harness) && accountState(spec, accounts, descriptors, disabled) === "live",
  ).length;
  return (
    <p data-testid="bot-helpers-auto-note" className="text-muted-foreground">
      {chosen > 0
        ? t("bots.helpers.autoChosen", { n: chosen })
        : ready >= 2
          ? t("bots.helpers.autoReady", { n: Math.min(ready, MAX_HELPERS) })
          : t("bots.helpers.autoShort", { n: ready })}
    </p>
  );
}
