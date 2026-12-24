import { type BrowserDecisionModel, BrowserDecisionModels } from "@codeden/contracts";
import { QueryClient, QueryClientContext, useQuery } from "@tanstack/react-query";
import { useContext, useState } from "react";
import type { ResolvedModel } from "@/components/composer/model-picker/logic";
import { PickerTrigger } from "@/components/composer/model-picker/trigger";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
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

const EMPTY_RESOLVED: ResolvedModel = { model: undefined, followsDefault: false, missing: null };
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
  const { lang, t } = useI18n();
  const ko = lang === "ko";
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

  const fallback = ko ? "모델 목록을 불러오지 못했습니다." : "Failed to load models.";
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
  const baseDefault = ko ? "봇 기본값" : "Bot default";
  const defaultItemText =
    trimmedDefault && trimmedDefault.toLowerCase() !== "default"
      ? `${baseDefault} (${trimmedDefault})`
      : baseDefault;

  const labelCounts = new Map<string, number>();
  for (const option of models) {
    const label = option.label.trim() || option.model;
    labelCounts.set(label, (labelCounts.get(label) ?? 0) + 1);
  }
  const labelOrdinals = new Map<string, number>();

  return (
    <DropdownMenu
      open={open && !disabled}
      onOpenChange={(next) => {
        if (disabled && next) return;
        if (next) {
          setOpenSeq((seq) => seq + 1);
          setOpen(true);
          return;
        }
        setOpen(false);
        void activeClient.cancelQueries({ queryKey });
      }}
    >
      <DropdownMenuTrigger asChild disabled={disabled}>
        <PickerTrigger
          type="button"
          disabled={disabled}
          providerId={value?.provider ?? null}
          accountLabel={selectedAccount}
          provider={undefined}
          resolved={EMPTY_RESOLVED}
          modelId={value ? value.model : null}
          effort={null}
          levels={[]}
          placeholder={trimmedDefault || t("composer.model.defaultShort")}
          ready
          className="max-w-full"
        />
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="end"
        sideOffset={6}
        collisionPadding={8}
        className="max-h-80 w-72 max-w-[calc(100vw-1rem)]"
        data-testid="bot-model-picker-menu"
      >
        {allowDefault ? (
          <>
            <DropdownMenuItem
              onSelect={() => {
                setRememberedAccount(null);
                onChange(null);
              }}
              title={defaultItemText}
              className={value === null ? "font-medium" : undefined}
            >
              <span className="min-w-0 flex-1 truncate">{defaultItemText}</span>
            </DropdownMenuItem>
            <DropdownMenuSeparator />
          </>
        ) : null}
        {isLoading || errorMessage !== null ? (
          <div
            role={errorMessage !== null && !isLoading ? "alert" : "status"}
            className={`px-2 py-2 text-xs ${errorMessage !== null && !isLoading ? "text-destructive" : "text-muted-foreground"}`}
          >
            {errorMessage !== null && !isLoading
              ? errorMessage
              : ko
                ? "모델 목록 불러오는 중..."
                : "Loading models..."}
          </div>
        ) : models.length === 0 ? (
          <div className="px-2 py-2 text-xs text-muted-foreground">
            {ko ? "사용할 수 있는 모델이 없습니다." : "No models available."}
          </div>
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
              <DropdownMenuItem
                key={key}
                disabled={blocked !== null}
                onSelect={() => {
                  setRememberedAccount(
                    accountLabel ? { botId, authEpoch, tupleKey: key, accountLabel } : null,
                  );
                  onChange({ provider, accountId, model });
                }}
                title={`${label} (${[provider, model].filter(Boolean).join(" · ")})`}
                className={selectedKey === key ? "font-medium" : undefined}
              >
                <span className="min-w-0 flex-1">
                  <span className="block truncate">{displayLabel}</span>
                  {blocked ? (
                    <span className="block text-2xs text-muted-foreground">{blocked}</span>
                  ) : null}
                </span>
              </DropdownMenuItem>
            );
          })
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
