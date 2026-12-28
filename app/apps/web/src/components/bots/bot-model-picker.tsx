import { type BrowserDecisionModel, BrowserDecisionModels } from "@codeden/contracts";
import { QueryClient, QueryClientContext, useQuery } from "@tanstack/react-query";
import { useContext, useState } from "react";
import { ModelPicker } from "@/components/composer/model-picker/model-picker";
import { serverOrigin } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { botFetch } from "@/lib/view-only";
import {
  getComposerDraftAuthEpoch,
  useComposerDraftAuthEpoch,
} from "@/stores/composer-draft-storage";
import {
  type BotModelSelection,
  readApiErrorMessage,
  SERVER_UNREACHABLE_MESSAGE,
} from "./bots-api";

const tupleKey = (s: BotModelSelection) => `${s.provider}\0${s.accountId}\0${s.model}`;

function extractAccountLabel(label: string | undefined, model: string): string | null {
  const trimmed = label?.trim();
  if (!trimmed) return null;
  const sep = trimmed.indexOf(" · ");
  if (sep <= 0) return null;
  const account = trimmed.slice(0, sep).trim();
  if (!account || account.toLowerCase() === model.trim().toLowerCase()) return null;
  return account;
}

export function BotModelPicker({
  botId,
  defaultLabel,
  allowDefault = true,
  arrange,
  blockedReason,
  value,
  disabled,
  onChange,
}: {
  botId: string;
  defaultLabel: string;
  allowDefault?: boolean;
  arrange?: (models: readonly BrowserDecisionModel[]) => readonly BrowserDecisionModel[];
  blockedReason?: (model: BrowserDecisionModel) => string | null;
  value: BotModelSelection | null;
  disabled: boolean;
  onChange: (next: BotModelSelection | null) => void;
}) {
  const { t } = useI18n();
  const contextClient = useContext(QueryClientContext);
  const [initialClient] = useState(
    () => contextClient ?? new QueryClient({ defaultOptions: { queries: { retry: false } } }),
  );
  const activeClient = contextClient ?? initialClient;
  const authEpoch = useComposerDraftAuthEpoch();
  const [open, setOpen] = useState(false);
  const [openSeq, setOpenSeq] = useState(0);
  const [rememberedAccount, setRememberedAccount] = useState<{
    botId: string;
    authEpoch: ReturnType<typeof useComposerDraftAuthEpoch>;
    tupleKey: string;
    accountLabel: string;
  } | null>(null);

  if (open && disabled) {
    setOpen(false);
    setOpenSeq((seq) => seq + 1);
  }

  const fallback = t("botModel.loadFailed");
  const queryKey = ["bot-chat-models", botId, authEpoch, openSeq] as const;

  const modelsQuery = useQuery(
    {
      queryKey,
      enabled: open && !disabled,
      queryFn: async ({ signal }) => {
        let res: Response;
        try {
          res = await botFetch(
            `${serverOrigin}/api/bots/${encodeURIComponent(botId)}/chat-models`,
            {
              credentials: "include",
              cache: "no-store",
              signal,
            },
          );
        } catch (err) {
          if (signal.aborted) throw err;
          throw new Error(err instanceof TypeError ? SERVER_UNREACHABLE_MESSAGE : fallback);
        }
        if (!res.ok) {
          throw new Error(await readApiErrorMessage(res, fallback));
        }
        try {
          const { models } = BrowserDecisionModels.parse((await res.json()) as unknown);
          if (getComposerDraftAuthEpoch() !== authEpoch) {
            throw new Error(fallback);
          }
          return [...new Map(models.map((m) => [tupleKey(m), m])).values()];
        } catch (err) {
          if (signal.aborted) throw err;
          throw new Error(err instanceof TypeError ? SERVER_UNREACHABLE_MESSAGE : fallback);
        }
      },
      networkMode: "always",
      staleTime: 0,
      gcTime: 0,
      retry: false,
      refetchOnMount: "always",
      refetchOnWindowFocus: false,
      refetchOnReconnect: false,
      refetchInterval: false,
    },
    activeClient,
  );

  const isLoading = modelsQuery.isPending || modelsQuery.isFetching;
  const errorMessage = modelsQuery.isError
    ? modelsQuery.error instanceof Error
      ? modelsQuery.error.message
      : fallback
    : null;
  const models: readonly BrowserDecisionModel[] =
    !isLoading && !modelsQuery.isError && modelsQuery.data
      ? arrange
        ? arrange(modelsQuery.data)
        : modelsQuery.data
      : [];
  const selectedKey = value ? tupleKey(value) : null;
  const selected = selectedKey ? models.find((o) => tupleKey(o) === selectedKey) : undefined;
  const selectedAccount = value
    ? selected
      ? extractAccountLabel(selected.label, value.model)
      : rememberedAccount &&
          rememberedAccount.botId === botId &&
          rememberedAccount.authEpoch === authEpoch &&
          rememberedAccount.tupleKey === selectedKey
        ? rememberedAccount.accountLabel
        : null
    : null;
  const trimmedDefault = defaultLabel.trim();
  const baseDefault = t("botModel.default");
  const defaultItemText =
    trimmedDefault && trimmedDefault.toLowerCase() !== "default"
      ? t("botModel.defaultNamed", { base: baseDefault, name: trimmedDefault })
      : baseDefault;

  const labelCounts = new Map<string, number>();
  for (const option of models) {
    const label = option.label.trim() || option.model;
    labelCounts.set(label, (labelCounts.get(label) ?? 0) + 1);
  }
  const labelOrdinals = new Map<string, number>();

  const handleOpenChange = (next: boolean) => {
    if (disabled && next) return;
    if (next) {
      setOpenSeq((seq) => seq + 1);
      setOpen(true);
      return;
    }
    setOpen(false);
    void activeClient.cancelQueries({ queryKey });
  };

  const handleMenuKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp" && e.key !== "Home" && e.key !== "End") {
      return;
    }
    const items = Array.from(
      e.currentTarget.querySelectorAll<HTMLButtonElement>('[role="menuitem"]:not([disabled])'),
    );
    if (items.length === 0) return;
    e.preventDefault();
    const currentIndex = items.indexOf(document.activeElement as HTMLButtonElement);
    let nextIndex = 0;
    if (e.key === "ArrowDown") {
      nextIndex = currentIndex < 0 ? 0 : (currentIndex + 1) % items.length;
    } else if (e.key === "ArrowUp") {
      nextIndex = currentIndex <= 0 ? items.length - 1 : currentIndex - 1;
    } else if (e.key === "Home") {
      nextIndex = 0;
    } else if (e.key === "End") {
      nextIndex = items.length - 1;
    }
    items[nextIndex]?.focus();
  };

  return (
    <ModelPicker
      providers={[]}
      accounts={[]}
      value={
        value
          ? {
              provider: value.provider,
              accountId: value.accountId,
              model: value.model,
              effort: null,
            }
          : null
      }
      accountLabelOverride={selectedAccount}
      placeholder={trimmedDefault || t("composer.model.defaultShort")}
      disabled={disabled}
      align="end"
      effort={false}
      hideFooterOptions
      contentTestId="bot-model-picker-menu"
      open={open && !disabled}
      onOpenChange={handleOpenChange}
      onChange={() => undefined}
      bodyContent={
        <div
          role="menu"
          tabIndex={-1}
          onKeyDown={handleMenuKeyDown}
          className="max-h-80 w-72 max-w-[calc(100vw-1rem)] overflow-y-auto p-1 outline-none max-sm:w-full"
        >
          {allowDefault ? (
            <button
              type="button"
              role="menuitem"
              onClick={() => {
                setRememberedAccount(null);
                onChange(null);
                handleOpenChange(false);
              }}
              title={defaultItemText}
              className={`nara-focus-inset flex w-full items-center rounded-[var(--r-md)] px-2 py-1.5 text-left text-[length:var(--t-ui)] hover:bg-[var(--hov)] ${value === null ? "bg-[var(--sel)] font-medium" : ""}`}
            >
              <span className="min-w-0 flex-1 truncate">{defaultItemText}</span>
            </button>
          ) : null}
          {isLoading || errorMessage !== null ? (
            <div
              role={errorMessage !== null && !isLoading ? "alert" : "status"}
              className={`px-2 py-2 text-xs ${errorMessage !== null && !isLoading ? "text-destructive" : "text-muted-foreground"}`}
            >
              {errorMessage !== null && !isLoading ? errorMessage : t("botModel.loading")}
            </div>
          ) : models.length === 0 ? (
            <div className="px-2 py-2 text-xs text-muted-foreground">{t("botModel.empty")}</div>
          ) : (
            models.map((option) => {
              const key = tupleKey(option);
              const { provider, accountId, model } = option;
              const label = option.label.trim() || model;
              const duplicate = (labelCounts.get(label) ?? 0) > 1;
              const ordinal = duplicate ? (labelOrdinals.get(label) ?? 0) + 1 : 0;
              if (duplicate) labelOrdinals.set(label, ordinal);
              const displayLabel = duplicate ? `${label} (${ordinal})` : label;
              const accountLabel = extractAccountLabel(option.label, model);
              const blocked = blockedReason?.(option) ?? null;
              return (
                <button
                  key={key}
                  type="button"
                  role="menuitem"
                  disabled={blocked !== null}
                  aria-disabled={blocked !== null ? "true" : undefined}
                  onClick={() => {
                    setRememberedAccount(
                      accountLabel ? { botId, authEpoch, tupleKey: key, accountLabel } : null,
                    );
                    onChange({ provider, accountId, model });
                    handleOpenChange(false);
                  }}
                  title={`${label} (${[provider, model].filter(Boolean).join(" · ")})`}
                  className={`nara-focus-inset flex w-full items-start rounded-[var(--r-md)] px-2 py-1.5 text-left text-[length:var(--t-ui)] hover:bg-[var(--hov)] disabled:cursor-not-allowed disabled:opacity-45 ${selectedKey === key ? "bg-[var(--sel)] font-medium" : ""}`}
                >
                  <span className="min-w-0 flex-1">
                    <span className="block truncate">{displayLabel}</span>
                    {blocked ? (
                      <span className="block text-2xs text-muted-foreground">{blocked}</span>
                    ) : null}
                  </span>
                </button>
              );
            })
          )}
        </div>
      }
    />
  );
}
