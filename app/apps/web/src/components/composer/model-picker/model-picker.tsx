import type { ProviderAccountWithStatus, ProviderInfo, ReasoningEffort } from "@codeden/contracts";
import { QueryClientContext } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { ArrowRight } from "lucide-react";
import {
  type KeyboardEvent,
  type ReactNode,
  type RefObject,
  useContext,
  useEffect,
  useEffectEvent,
  useRef,
  useState,
} from "react";
import { ProviderMark } from "@/components/common/bits";
import { UnsupportedCapabilityReason } from "@/components/common/unsupported-capability";
import { supportsReadOnly } from "@/components/thread/autonomy";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Sheet, SheetContent, SheetDescription, SheetTitle } from "@/components/ui/sheet";
import { isAccountConnected, isBillingInactive } from "@/lib/account-rotation";
import { useOptionalClient } from "@/lib/api";
import {
  accountPickerName,
  accountQuotaSummary,
  computeAccountBadges,
  normalizeAccountFailoverProvider,
  useProviderAccountsList,
} from "@/lib/api/provider-accounts-api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { useOptionalSnapshotData, useSetupStatus } from "@/lib/queries";
import { matchesCombo, shortcut } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { useWindowWidth } from "@/lib/viewport";
import {
  type ProviderDroppedModelsInfo,
  useSnapshotDiagnosticsStore,
} from "@/stores/snapshot-diagnostics";
import { isCustom, withCustomModels } from "./custom";
import { resolveProviderDiscoverySummary } from "./discovery-status";
import { EffortColumn, focusEffort } from "./effort-column";
import { isHidden, visibleRows } from "./hidden";
import {
  type AccountBadgeState,
  adjacentTab,
  chooseModel,
  clampServiceTier,
  effectiveEffort,
  effortLevels,
  favoriteRows,
  type HandoffState,
  localizeModelLabel,
  type ModelChoice,
  type ModelRow,
  modelName,
  openProviderTabs,
  type PickerTab,
  type ProviderConnectionTarget,
  providerAvailability,
  providerConnectionNotice,
  providerTabs,
  resolvedEfforts,
  resolveModel,
  rowKey,
  searchRows,
  speedTiers,
  tabRows,
} from "./logic";
import { ModelList, SetupNotice } from "./model-list";
import { PickerOptions, type PickerPermissions } from "./option-rows";
import { ProviderRail, type RailAccountDisplay } from "./provider-rail";
import { AccountCornerBadge, PickerTrigger } from "./trigger";
import { useCustomModels, useFavoriteModels, useHiddenModels } from "./use-model-settings";
import { useRefreshModels } from "./use-refresh-models";

export interface ModelPickerProps {
  providers: ProviderInfo[];
  accounts?: readonly ProviderAccountWithStatus[];
  sessionAccount?: { disabled: boolean; select: (id: string) => void };
  trackAccountSelection?: boolean;
  hostLoginInUse?: boolean;
  defaultAccountId?: string | null;
  /** The current choice; `null` shows `placeholder` (e.g. "Auto"). */
  value: ModelChoice | null;
  onChange: (next: ModelChoice) => void;
  /** The provider is fixed (a started session): other providers show but can't be opened. */
  lockedProvider?: string;
  /**
   * With `lockedProvider`: the other providers' tiles offer to continue the session in a new
   * one on that provider (§9), opening `onHandoff`; `blocked` says why that can't run, and
   * `lasting` that it won't lift on its own.
   */
  handoff?: HandoffState & { onHandoff: (providerId: string) => void };
  /**
   * With `lockedProvider` and no `handoff`: how the provider is changed instead, shown on the
   * other providers' tiles in place of "Start a new session to switch providers."
   */
  switchHint?: string;
  /** Offer effort levels beside the list (default true). */
  effort?: boolean;
  effortShortcutLabel?: string | null;
  showServiceTier?: boolean;
  disabled?: boolean;
  placeholder?: string;
  emptyState?: { message: string; hideConnectShortcut?: boolean };
  /** Extra actions under the picker, e.g. "Use the project default". */
  footer?: (close: () => void) => ReactNode;
  openRequest?: number;
  /** Open with the model picker shortcut (one picker per screen should set this). */
  shortcut?: boolean;
  align?: "start" | "end";
  triggerVariant?: "ghost" | "field";
  requireReadOnly?: boolean;
  providerDisabledReason?: (provider: ProviderInfo) => string | null;
  permissions?: PickerPermissions;
  triggerAriaLabel?: string;
  contentTestId?: string;
  accountLabelOverride?: string | null;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  bodyContent?: ReactNode;
  hideFooterOptions?: boolean;
}

const COMPACT_WIDTH = 700;

const valueKey = (v: ModelChoice | null) =>
  v ? `${v.provider}|${v.accountId ?? ""}|${v.model}|${v.effort}|${v.serviceTier ?? ""}` : "";

/**
 * Provider, model and effort in one control. The trigger names all three; the popover has a
 * provider rail, a searchable model list and, docked beside it, the selected model's effort
 * levels. Picking a model moves focus to its levels; picking a level closes the picker.
 */
export function ModelPicker(props: ModelPickerProps) {
  const client = useOptionalClient();
  const queryClient = useContext(QueryClientContext);
  if (!client || !queryClient) {
    return <StandaloneModelPicker {...props} />;
  }
  return <ConnectedModelPicker {...props} />;
}

function focusFirstMenuitemOrInput(
  inputRef: RefObject<HTMLInputElement | null>,
  contentRef: RefObject<HTMLDivElement | null>,
) {
  if (inputRef.current) {
    inputRef.current.focus();
    return;
  }
  const firstItem = contentRef.current?.querySelector<HTMLElement>(
    '[role="menuitem"]:not([disabled])',
  );
  if (firstItem) {
    firstItem.focus();
    return;
  }
  const menu = contentRef.current?.querySelector<HTMLElement>('[role="menu"]');
  (menu ?? contentRef.current)?.focus();
}

function ModelPickerShell({
  compact,
  open,
  onOpenChange,
  disabled,
  align,
  contentTestId,
  triggerRef,
  contentRef,
  inputRef,
  trigger,
  pickerBody,
  onKeyDownCapture,
}: {
  compact: boolean;
  open: boolean;
  onOpenChange: (next: boolean) => void;
  disabled?: boolean;
  align: "start" | "end";
  contentTestId: string;
  triggerRef: RefObject<HTMLButtonElement | null>;
  contentRef: RefObject<HTMLDivElement | null>;
  inputRef: RefObject<HTMLInputElement | null>;
  trigger: ReactNode;
  pickerBody: ReactNode;
  onKeyDownCapture?: (e: KeyboardEvent<HTMLDivElement>) => void;
}) {
  if (compact) {
    return (
      <>
        {trigger}
        <Sheet open={open} onOpenChange={onOpenChange}>
          <SheetContent
            ref={contentRef}
            side="bottom"
            showCloseButton={false}
            data-testid={contentTestId}
            onOpenAutoFocus={(e) => {
              e.preventDefault();
              focusFirstMenuitemOrInput(inputRef, contentRef);
            }}
            onCloseAutoFocus={(e) => {
              e.preventDefault();
              triggerRef.current?.focus();
            }}
            onKeyDownCapture={onKeyDownCapture}
            className="max-h-[min(calc(100dvh-max(44px,env(safe-area-inset-top))),calc(560px+env(safe-area-inset-bottom)))] gap-0 overflow-y-auto rounded-t-[var(--r-xl)] border-t-0 bg-[var(--s1)] p-0 pb-[max(var(--s4u),env(safe-area-inset-bottom))] shadow-[var(--lift-2)]"
          >
            <div className="mx-auto mt-2 mb-1 h-1 w-9 shrink-0 rounded-full bg-[var(--fg4)]" />
            <SheetTitle className="sr-only start-[var(--s1u)]">모델 선택</SheetTitle>
            <SheetDescription className="sr-only start-[var(--s1u)]">
              프로바이더, 모델, 생각하는 정도와 실행 권한을 고릅니다.
            </SheetDescription>
            {pickerBody}
          </SheetContent>
        </Sheet>
      </>
    );
  }

  return (
    <Popover open={open} onOpenChange={onOpenChange}>
      <PopoverTrigger asChild disabled={disabled}>
        {trigger}
      </PopoverTrigger>
      <PopoverContent
        ref={contentRef}
        align={align}
        sideOffset={8}
        collisionPadding={16}
        className="w-[min(640px,calc(100vw-32px))] h-[min(456px,calc(100dvh-32px))] max-h-[calc(100dvh-32px)] gap-0 overflow-hidden rounded-[var(--r-xl)] border-0 bg-[var(--s1)] p-2 shadow-[var(--lift-3)]"
        onOpenAutoFocus={(e) => {
          e.preventDefault();
          focusFirstMenuitemOrInput(inputRef, contentRef);
        }}
        onKeyDownCapture={onKeyDownCapture}
        data-testid={contentTestId}
      >
        {pickerBody}
      </PopoverContent>
    </Popover>
  );
}

function StandaloneModelPicker({
  providers: listed,
  value,
  onChange,
  lockedProvider,
  effort: offerEffort = true,
  effortShortcutLabel,
  showServiceTier = false,
  disabled,
  placeholder = "모델 선택",
  emptyState,
  footer,
  align = "start",
  triggerVariant,
  permissions,
  triggerAriaLabel,
  contentTestId = "model-picker",
  accountLabelOverride,
  open: controlledOpen,
  onOpenChange,
  bodyContent,
  hideFooterOptions = false,
}: ModelPickerProps) {
  const compact = useWindowWidth() < COMPACT_WIDTH;
  const [internalOpen, setInternalOpen] = useState(false);
  const open = controlledOpen ?? internalOpen;
  const [query, setQuery] = useState("");
  const [highlight, setHighlight] = useState("");
  const triggerRef = useRef<HTMLButtonElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const providers = lockedProvider ? listed.filter((p) => p.id === lockedProvider) : listed;
  const provider = providers.find((p) => p.id === value?.provider);
  const resolved = resolveModel(provider, value?.model ?? null);
  const { levels, defaultEffort } = value
    ? resolvedEfforts(provider, resolved)
    : { levels: [], defaultEffort: undefined };
  const effort = value ? effectiveEffort(levels, value.effort, defaultEffort) : null;
  const tiers = showServiceTier ? speedTiers(resolved.model) : [];
  const serviceTier = clampServiceTier(tiers, value?.serviceTier);
  const selectedKey = provider && resolved.model ? rowKey(provider.id, resolved.model.id) : null;
  const allRows = query.trim()
    ? searchRows(providers, query, [])
    : providers.flatMap((p) =>
        p.models.map((model) => ({ key: rowKey(p.id, model.id), provider: p, model })),
      );
  const setOpenState = (next: boolean) => {
    if (controlledOpen === undefined) setInternalOpen(next);
    onOpenChange?.(next);
  };
  const trigger = (
    <PickerTrigger
      ref={triggerRef}
      triggerVariant={triggerVariant}
      {...(triggerAriaLabel ? { "aria-label": triggerAriaLabel } : {})}
      {...(compact
        ? { "aria-expanded": open, "aria-haspopup": bodyContent ? "menu" : "dialog" }
        : {})}
      permission={permissions ? (permissions.effective ?? permissions.value) : undefined}
      providerId={value?.provider ?? null}
      accountLabel={accountLabelOverride ?? null}
      provider={provider}
      resolved={resolved}
      modelId={value?.model ?? null}
      effort={offerEffort ? effort : null}
      levels={offerEffort ? levels : []}
      effortShortcutLabel={offerEffort ? effortShortcutLabel : null}
      serviceTier={serviceTier}
      serviceTiers={tiers}
      placeholder={placeholder}
      ready
      disabled={disabled}
      onClick={compact ? () => setOpenState(!open) : undefined}
      onKeyDown={(e) => {
        if (e.key === "ArrowDown" && !open && !disabled) {
          e.preventDefault();
          setOpenState(true);
        }
      }}
    />
  );
  const pickerBody = (
    <>
      {bodyContent ??
        (providers.length === 0 ? (
          <div className="flex w-72 flex-col items-center gap-2 px-4 py-6 text-center text-xs text-muted-foreground max-sm:w-full">
            <p data-testid="model-picker-empty-message">
              {emptyState?.message ?? "연결된 프로바이더가 없어요. 러너 상태를 확인해 주세요."}
            </p>
          </div>
        ) : (
          <div className="flex h-80 min-h-0 max-sm:h-auto max-sm:flex-col">
            <div className="flex w-88 min-w-0 flex-col max-sm:w-auto max-sm:flex-1">
              <ModelList
                inputRef={inputRef}
                query={query}
                onQueryChange={setQuery}
                rows={allRows}
                selectedKey={selectedKey}
                highlight={highlight}
                onHighlight={setHighlight}
                onPick={(row) => {
                  const current = value ?? { provider: row.provider.id, model: null, effort: null };
                  onChange(chooseModel(current, row.provider, row.model));
                  const nextHasEffort =
                    offerEffort && effortLevels(row.provider, row.model).length > 0;
                  const nextHasSpeed = showServiceTier && speedTiers(row.model).length > 0;
                  if (!nextHasEffort && !nextHasSpeed) {
                    setOpenState(false);
                  }
                }}
              />
            </div>
            {((offerEffort && levels.length > 0) || tiers.length > 0) && !compact && (
              <EffortColumn
                modelLabel={modelName(resolved) ?? ""}
                missing={Boolean(resolved.missing)}
                levels={offerEffort ? levels : []}
                value={offerEffort ? effort : null}
                defaultEffort={defaultEffort}
                onPick={(level) => {
                  if (value) onChange({ ...value, effort: level });
                  setOpenState(false);
                }}
                onBack={() => inputRef.current?.focus()}
                serviceTiers={tiers}
                serviceTier={serviceTier}
                onPickServiceTier={(nextTier) => {
                  if (value) onChange({ ...value, serviceTier: nextTier });
                  setOpenState(false);
                }}
              />
            )}
          </div>
        ))}
      {!hideFooterOptions && (
        <PickerOptions
          compact={compact}
          effort={
            compact && offerEffort && levels.length > 0
              ? {
                  levels,
                  value: effort,
                  defaultEffort,
                  onPick: (level) => {
                    if (value) onChange({ ...value, effort: level });
                  },
                }
              : undefined
          }
          speed={
            compact && tiers.length > 0
              ? {
                  tiers,
                  value: serviceTier,
                  onPick: (nextTier) => {
                    if (value) onChange({ ...value, serviceTier: nextTier });
                  },
                }
              : undefined
          }
          permissions={permissions}
        />
      )}
      {footer && (
        <div className="flex items-center gap-2 px-2 py-1.5">
          {footer(() => setOpenState(false))}
        </div>
      )}
    </>
  );
  return (
    <ModelPickerShell
      compact={compact}
      open={open}
      onOpenChange={setOpenState}
      disabled={disabled}
      align={align}
      contentTestId={contentTestId}
      triggerRef={triggerRef}
      contentRef={contentRef}
      inputRef={inputRef}
      trigger={trigger}
      pickerBody={pickerBody}
    />
  );
}

function resolveProviderDroppedInfo(
  provider: ProviderInfo | undefined,
  storeMap: Readonly<Record<string, ProviderDroppedModelsInfo>>,
): ProviderDroppedModelsInfo | null {
  if (!provider) return null;
  const fromStore = storeMap[provider.id];
  if (!fromStore || fromStore.count <= 0) return null;
  return {
    ...fromStore,
    allDropped: provider.models.length === 0 && fromStore.count > 0,
  };
}

function formatDroppedModelsLine(info: ProviderDroppedModelsInfo, lang: "ko" | "en"): string {
  const reason = lang === "ko" ? "응답 형식을 읽지 못했어요" : "unreadable response format";
  const prefix = info.allDropped
    ? lang === "ko"
      ? `서버가 보낸 모델 ${info.count}개를 모두 목록에서 뺐어요`
      : `All ${info.count} model${info.count === 1 ? "" : "s"} from the server were omitted`
    : lang === "ko"
      ? `모델 ${info.count}개를 목록에서 뺐어요`
      : `${info.count} model${info.count === 1 ? "" : "s"} omitted from this list`;
  return lang === "ko" ? `${prefix} · 사유: ${reason}` : `${prefix} · reason: ${reason}`;
}

function ConnectedModelPicker({
  providers: listed,
  accounts,
  sessionAccount,
  trackAccountSelection = false,
  hostLoginInUse = false,
  defaultAccountId = null,
  value,
  onChange,
  lockedProvider,
  handoff,
  switchHint,
  effort: offerEffort = true,
  effortShortcutLabel,
  showServiceTier = false,
  disabled,
  placeholder = "모델 선택",
  emptyState,
  footer,
  shortcut: listen,
  openRequest = 0,
  align = "start",
  triggerVariant,
  requireReadOnly,
  providerDisabledReason,
  permissions,
  triggerAriaLabel,
  contentTestId = "model-picker",
  accountLabelOverride,
  open: controlledOpen,
  onOpenChange,
  bodyContent,
  hideFooterOptions = false,
}: ModelPickerProps) {
  const { lang, t } = useI18n();
  const droppedModelsByProvider = useSnapshotDiagnosticsStore((s) => s.droppedModelsByProvider);
  const compact = useWindowWidth() < COMPACT_WIDTH;
  const navigate = useNavigate();
  const checks = useSetupStatus({ staleTime: 60_000 }).data?.checks;
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const multiAccountLoginAvailable = isCapabilityAvailable(
    capabilities,
    "providers.multi_account_login",
  );
  const accountsQuery = useProviderAccountsList({ enabled: accounts === undefined });
  const effectiveAccounts = accounts ?? accountsQuery.data?.accounts;
  const [internalOpen, setInternalOpen] = useState(false);
  const open = controlledOpen ?? internalOpen;
  const [tabId, setTabId] = useState("");
  const [query, setQuery] = useState("");
  const [highlight, setHighlight] = useState("");
  const [showHidden, setShowHidden] = useState(false);
  const [pendingAccount, setPendingAccount] = useState<{
    provider: string;
    accountId: string | null;
    choice?: ModelChoice;
  } | null>(null);
  const [pendingNotice, setPendingNotice] = useState<string | null>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);

  // What was just picked shows at once, until the owner passes the new value back.
  const [optimistic, setOptimistic] = useState<ModelChoice | null>(null);
  const [seen, setSeen] = useState(valueKey(value));
  if (seen !== valueKey(value)) {
    setSeen(valueKey(value));
    setOptimistic(null);
  }
  const shown = optimistic ?? value;

  const { favorites, toggle: toggleFavorite } = useFavoriteModels();
  const { hidden, toggle: toggleHidden } = useHiddenModels();
  // The user's custom model ids join the listed ones (§13).
  const { custom } = useCustomModels();
  const providers = withCustomModels(listed, custom);
  const roleBlock = (candidate: ProviderInfo) => {
    if (requireReadOnly && !supportsReadOnly(candidate)) {
      return t("models.needsReadOnly", { name: candidate.displayName });
    }
    return providerDisabledReason?.(candidate) ?? null;
  };
  const roleBlocked = providers.flatMap((p) => {
    const reason = roleBlock(p);
    return reason ? [{ id: p.id, reason }] : [];
  });
  const tabs = providerTabs(providers, checks, lockedProvider, {
    favorites: true,
    blocked: roleBlock,
    ...(handoff
      ? {
          handoff: {
            blocked: handoff.blocked,
            lasting: handoff.lasting,
            inThread: handoff.inThread,
          },
        }
      : {}),
    switchHint,
  });
  const openTabs = openProviderTabs(tabs);
  const tab: PickerTab | undefined =
    tabs.find((t) => t.id === tabId && !(t.kind === "provider" && roleBlock(t.provider))) ??
    openTabs[0];
  const provider = providers.find((p) => p.id === shown?.provider);
  const blockedChoice = (providerId: string) =>
    roleBlocked.some((entry) => entry.id === providerId);
  const resolved = resolveModel(provider, shown?.model ?? null);
  const model = shown ? resolved.model : undefined;
  const { levels, defaultEffort } = shown
    ? resolvedEfforts(provider, resolved)
    : { levels: [], defaultEffort: undefined };
  const effort = shown ? effectiveEffort(levels, shown.effort, defaultEffort) : null;
  const tiers = showServiceTier ? speedTiers(model) : [];
  const serviceTier = clampServiceTier(tiers, shown?.serviceTier);
  const selectedKey = provider && model ? rowKey(provider.id, model.id) : null;
  const columnOffered =
    (offerEffort && openTabs.some((t) => t.provider.capabilities.reasoningEffort)) ||
    (showServiceTier &&
      openTabs.some((t) => t.provider.models.some((m) => speedTiers(m).length > 0)));
  // "Refresh models" asks the shown provider again; on Favourites, every provider offered here.
  const models = useRefreshModels();
  const refreshIds =
    tab?.kind === "provider"
      ? [tab.id]
      : openTabs.map((t) => t.id).filter((id) => listed.some((p) => p.id === id));
  const refresh =
    refreshIds.length > 0
      ? {
          label:
            tab?.kind === "provider"
              ? t("models.refreshNamed", { name: tab.provider.displayName })
              : t("models.refreshAll"),
          busy: models.refreshing,
          onRefresh: () => void models.refresh(refreshIds),
        }
      : undefined;

  const searching = query.trim().length > 0;
  const searchable = openTabs.map((t) => t.provider);
  // Hidden models are left out everywhere unless selected, or revealed on a provider tab.
  const listFor = (q: string, t: PickerTab | undefined, reveal: boolean) =>
    visibleRows(
      q.trim() ? searchRows(searchable, q, favorites) : tabRows(t, searchable, favorites),
      hidden,
      selectedKey,
      reveal && !q.trim() && t?.kind === "provider",
    );
  const rowsFor = (q: string, t: PickerTab | undefined): ModelRow[] => listFor(q, t, false).rows;
  const list = listFor(query, tab, showHidden);
  const rows = list.rows;
  const starred = new Set(favorites.map((f) => rowKey(f.provider, f.model)));
  const navigateToConnection = (target: ProviderConnectionTarget) => {
    closePicker();
    if (target === "providers") {
      void navigate({ to: "/settings/$section", params: { section: "providers" } });
    } else {
      void navigate({ to: "/setup" });
    }
  };
  const tabDropped =
    !searching && tab?.kind === "provider"
      ? resolveProviderDroppedInfo(tab.provider, droppedModelsByProvider)
      : null;
  const tabServerDiscovery =
    !searching && tab?.kind === "provider"
      ? resolveProviderDiscoverySummary(tab.provider.capabilities, lang)
      : { kind: "none" as const };
  const shownDropped = resolveProviderDroppedInfo(provider, droppedModelsByProvider);
  const connectionNotice =
    !searching && tab?.kind === "provider"
      ? providerConnectionNotice(tab.provider, tab.availability, effectiveAccounts, {
          allModelsDropped: tabDropped?.allDropped ?? false,
        })
      : null;
  const tabServerOmittedNotice =
    tabServerDiscovery.kind === "partial_omitted" ||
    (tabServerDiscovery.kind === "all_omitted" && connectionNotice?.omittedCount === undefined)
      ? tabServerDiscovery
      : null;
  const fallbackDefaultModel = tab?.kind === "provider" ? tab.provider.models[0] : undefined;
  const tabHasExplicitDefault =
    tab?.kind === "provider" && tab.provider.models.some((entry) => entry.isDefault);
  const defaultChangedMessage =
    !searching &&
    tab?.kind === "provider" &&
    tabDropped?.defaultModelDropped &&
    !tabHasExplicitDefault &&
    fallbackDefaultModel
      ? lang === "ko"
        ? `기본 모델(${tabDropped.droppedDefaultId ?? "기본값"})을 읽지 못해 임시로 ${localizeModelLabel(fallbackDefaultModel.label, lang, t)}을(를) 기본으로 표시하고 있어요. 저장된 기본 모델 설정은 바뀌지 않았어요.`
        : `Could not read the default model (${tabDropped.droppedDefaultId ?? "default"}); showing ${fallbackDefaultModel.label} temporarily without changing your saved default.`
      : null;
  const missingSavedModelMessage =
    !searching &&
    tab?.kind === "provider" &&
    provider?.id === tab.provider.id &&
    resolved.missing !== null
      ? lang === "ko"
        ? `저장된 모델(${resolved.missing})이 현재 목록에 없어요. 다른 모델로 임의로 바꾸지 않았어요.`
        : `Saved model (${resolved.missing}) is not in the current list and was kept unchanged.`
      : null;
  const hasInlineNotice = Boolean(
    (tab?.kind === "provider" && connectionNotice) ||
      tabServerOmittedNotice ||
      tabDropped ||
      defaultChangedMessage ||
      missingSavedModelMessage,
  );
  const notice = hasInlineNotice ? (
    <>
      {tab?.kind === "provider" && connectionNotice && (
        <SetupNotice
          name={tab.provider.displayName}
          notice={connectionNotice}
          onNavigate={navigateToConnection}
        />
      )}
      {tabServerOmittedNotice && (
        <p
          role="status"
          data-testid="model-picker-omitted-models-notice"
          data-discovery-kind={tabServerOmittedNotice.kind}
          data-omitted-count={tabServerOmittedNotice.omittedCount}
          className="mb-1.5 rounded-md border border-[var(--line)] bg-[var(--s2)] px-2.5 py-1.5 text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg2)]"
        >
          {tabServerOmittedNotice.reasonsText
            ? `${tabServerOmittedNotice.title} · ${tabServerOmittedNotice.reasonsText}`
            : tabServerOmittedNotice.title}
        </p>
      )}
      {tabDropped && tabDropped.count > 0 && (
        <p
          role="status"
          data-testid="model-picker-dropped-models-notice"
          data-dropped-count={tabDropped.count}
          data-all-dropped={tabDropped.allDropped ? "true" : "false"}
          className="mb-1.5 rounded-md border border-[var(--line)] bg-[var(--s2)] px-2.5 py-1.5 text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg2)]"
        >
          {formatDroppedModelsLine(tabDropped, lang)}
        </p>
      )}
      {defaultChangedMessage && (
        <p
          role="status"
          data-testid="model-picker-default-changed-notice"
          className="mb-1.5 rounded-md border border-status-waiting/25 bg-status-waiting/[0.06] px-2.5 py-1.5 text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg)]"
        >
          {defaultChangedMessage}
        </p>
      )}
      {missingSavedModelMessage && (
        <p
          role="status"
          data-testid="model-picker-missing-default-notice"
          className="mb-1.5 rounded-md border border-[var(--line)] bg-[var(--s2)] px-2.5 py-1.5 text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg2)]"
        >
          {missingSavedModelMessage}
        </p>
      )}
    </>
  ) : undefined;

  const firstKey = (list: ModelRow[]) =>
    list.find((r) => r.key === selectedKey)?.key ?? list[0]?.key ?? "";

  const clearPendingAccount = () => {
    setPendingAccount(null);
    setPendingNotice(null);
  };

  const showTab = (id: string, focusSearch = true) => {
    const next = tabs.find((t) => t.id === id);
    setTabId(id);
    setQuery("");
    setShowHidden(false);
    const nextProvider = lockedProvider ?? (next?.kind === "provider" ? next.id : shown?.provider);
    if (
      pendingAccount &&
      (!nextProvider ||
        normalizeAccountFailoverProvider(pendingAccount.provider) !==
          normalizeAccountFailoverProvider(nextProvider))
    ) {
      clearPendingAccount();
    }
    setHighlight(firstKey(rowsFor("", next)));
    if (focusSearch) requestAnimationFrame(() => inputRef.current?.focus());
  };

  const dismissPicker = (keepOptimistic = false) => {
    clearPendingAccount();
    if (!keepOptimistic) setOptimistic(null);
    if (controlledOpen === undefined) setInternalOpen(false);
    onOpenChange?.(false);
  };

  const closePicker = () => dismissPicker(false);

  const openPicker = (next: boolean) => {
    if (next) {
      clearPendingAccount();
      // Starred models come first, except when the provider is fixed for this session.
      const start =
        (!lockedProvider &&
        visibleRows(favoriteRows(favorites, searchable), hidden, selectedKey, false).rows.length > 0
          ? tabs.find((t) => t.kind === "favorites")
          : undefined) ??
        openTabs.find((t) => t.id === shown?.provider) ??
        openTabs.find((t) => t.id === lockedProvider) ??
        openTabs[0];
      showTab(start?.id ?? "", false);
    } else {
      clearPendingAccount();
      setOptimistic(null);
    }
    if (controlledOpen === undefined) setInternalOpen(next);
    onOpenChange?.(next);
  };

  const [seenRequest, setSeenRequest] = useState(openRequest);
  if (openRequest !== seenRequest) {
    setSeenRequest(openRequest);
    if (openRequest && !disabled) openPicker(true);
  }

  const commit = (next: ModelChoice) => {
    if (blockedChoice(next.provider)) return;
    setOptimistic(next);
    onChange(next);
  };

  const pick = (row: ModelRow) => {
    if (sessionPendingLocked) {
      setPendingNotice("계정 변경을 먼저 적용하거나 취소해 주세요.");
      return;
    }
    if (pendingAccountForTarget && !sessionAccount) {
      if (normalizeAccountFailoverProvider(row.provider.id) !== normTargetProvider) {
        setPendingNotice("적용할 계정과 다른 프로바이더예요. 먼저 적용하거나 취소해 주세요.");
        return;
      }
      if (pendingAccountUnavailable) {
        setPendingNotice(null);
        return;
      }
      if (blockedChoice(row.provider.id)) return;
      const base = pendingDraftChoice ??
        shown ?? { provider: row.provider.id, model: null, effort: null };
      const next: ModelChoice = {
        ...chooseModel(base, row.provider, row.model, normalizeAccountFailoverProvider),
        accountId: pendingAccountForTarget.accountId,
      };
      if (
        row.key === draftSelectedKey &&
        normalizeAccountFailoverProvider(base.provider) ===
          normalizeAccountFailoverProvider(row.provider.id)
      ) {
        next.model = base.model;
      }
      setPendingNotice(null);
      setPendingAccount({
        ...pendingAccountForTarget,
        provider: row.provider.id,
        choice: next,
      });
      const nextHasEffort = offerEffort && effortLevels(row.provider, row.model).length > 0;
      const nextHasSpeed = showServiceTier && speedTiers(row.model).length > 0;
      if (nextHasEffort || nextHasSpeed) {
        requestAnimationFrame(() => focusEffort(contentRef.current));
      }
      return;
    }
    const current = shown ?? { provider: row.provider.id, model: null, effort: null };
    const next = chooseModel(current, row.provider, row.model, normalizeAccountFailoverProvider);
    // Picking the checked row keeps "the default" as the default rather than pinning it.
    if (row.key === selectedKey) next.model = current.model;
    commit(next);
    const nextHasEffort = offerEffort && effortLevels(row.provider, row.model).length > 0;
    const nextHasSpeed = showServiceTier && speedTiers(row.model).length > 0;
    if (nextHasEffort || nextHasSpeed) {
      requestAnimationFrame(() => focusEffort(contentRef.current));
    } else {
      closePicker();
    }
  };

  const pickOption = (change: Pick<ModelChoice, "effort"> | Pick<ModelChoice, "serviceTier">) => {
    if (sessionPendingLocked) {
      setPendingNotice("계정 변경을 먼저 적용하거나 취소해 주세요.");
      return;
    }
    if (pendingAccountForTarget && !sessionAccount) {
      if (pendingAccountUnavailable) {
        setPendingNotice(null);
        return;
      }
      const base = pendingDraftChoice ?? shown;
      if (!base) return;
      if (normalizeAccountFailoverProvider(base.provider) !== normTargetProvider) {
        setPendingNotice(
          "적용할 계정과 다른 프로바이더예요. 먼저 모델을 고르거나 적용·취소해 주세요.",
        );
        return;
      }
      setPendingNotice(null);
      setPendingAccount({
        ...pendingAccountForTarget,
        choice: {
          ...base,
          accountId: pendingAccountForTarget.accountId,
          ...change,
        },
      });
      return;
    }
    if (shown) commit({ ...shown, ...change });
    if (!compact) closePicker();
  };

  const pickEffort = (level: ReasoningEffort) => pickOption({ effort: level });
  const pickServiceTier = (nextTier: string | null) => pickOption({ serviceTier: nextTier });

  const toEffort = () => {
    const row = rows.find((r) => r.key === highlight);
    if (row && row.key !== draftSelectedKey) pick(row);
    else focusEffort(contentRef.current);
  };

  // Ctrl/Cmd+Shift+Up/Down switch provider from anywhere in the popover.
  const onContentKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (
      !matchesCombo(e.nativeEvent, "mod+shift+arrowup") &&
      !matchesCombo(e.nativeEvent, "mod+shift+arrowdown")
    )
      return;
    const next = adjacentTab(tabs, tab?.id ?? "", e.key === "ArrowDown" ? 1 : -1);
    if (!next) return;
    e.preventDefault();
    e.stopPropagation();
    showTab(next.id);
  };

  // The picker shortcut toggles it (the composer's picker listens).
  const onShortcut = useEffectEvent(() => openPicker(!open));
  useEffect(() => {
    if (!listen || disabled) return;
    const combo = shortcut("modelPicker").combo;
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.defaultPrevented || !matchesCombo(e, combo)) return;
      e.preventDefault();
      if (!e.repeat) onShortcut();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [listen, disabled]);

  const targetProvider = lockedProvider ?? (tab?.kind === "provider" ? tab.id : shown?.provider);
  const normTargetProvider = targetProvider ? normalizeAccountFailoverProvider(targetProvider) : "";
  const sameProviderAccounts = (effectiveAccounts ?? []).filter(
    (entry) =>
      normTargetProvider !== "" &&
      normalizeAccountFailoverProvider(entry.account.providerKind) === normTargetProvider,
  );
  const providerAccounts = sameProviderAccounts.filter(
    (entry) =>
      entry.account.enabled && entry.account.archivedAt === null && !isBillingInactive(entry),
  );
  const targetProviderBadges = computeAccountBadges(providerAccounts);
  const accountMatchesActiveProvider =
    shown !== null &&
    normTargetProvider !== "" &&
    normalizeAccountFailoverProvider(shown.provider) === normTargetProvider;
  const accountStatusSuffix = (entry: ProviderAccountWithStatus) => {
    if (entry.account.archivedAt !== null) return " (보관됨)";
    if (!entry.account.enabled) return " (꺼짐)";
    if (isBillingInactive(entry)) return " (결제 중단)";
    const vs = entry.status.verificationState;
    const authState = entry.status.authState;
    const failureClass = entry.status.failureClass;
    if (vs === "needs_login" || authState === "needs_login") return " (다시 로그인)";
    if (vs === "unsupported" || entry.status.isolationStatus === "unsupported") {
      return " (지원 안 함)";
    }
    if (failureClass === "cli_auth_expired") return " (로그인 만료)";
    if (failureClass === "account_org_mismatch") return " (조직 불일치)";
    if (failureClass === "workspace_permission_denied") return " (권한 없음)";
    if (authState === "missing_key" || authState === "not_connected") return " (연결 필요)";
    if (authState === "error") return " (연결 오류)";
    if (entry.status.loginExpiresAt && Date.parse(entry.status.loginExpiresAt) <= Date.now()) {
      return " (로그인 만료)";
    }
    const summary = accountQuotaSummary(entry);
    if (vs === "unverified") return " (미확인)";
    if (summary.isStaleOrExpired) return " (오래됨)";
    if (summary.isLimited && summary.remainingPercent !== 0) {
      return summary.isRestricted ? " (사용 제한)" : " (한도 도달)";
    }
    return summary.remainingPercent !== null ? ` (${summary.remainingPercent}%)` : "";
  };
  const isActiveConnectedAccount = (entry: ProviderAccountWithStatus) =>
    entry.account.enabled &&
    entry.account.archivedAt === null &&
    !isBillingInactive(entry) &&
    isAccountConnected(entry);
  const triggerAccountId = shown?.accountId;
  const effectiveTriggerAccountId = triggerAccountId ?? defaultAccountId ?? undefined;
  const normShownProvider = shown?.provider ? normalizeAccountFailoverProvider(shown.provider) : "";
  const triggerSameProviderAccounts = (effectiveAccounts ?? []).filter(
    (entry) =>
      normShownProvider !== "" &&
      normalizeAccountFailoverProvider(entry.account.providerKind) === normShownProvider,
  );
  const triggerActiveAccounts = triggerSameProviderAccounts.filter(
    (entry) =>
      entry.account.enabled && entry.account.archivedAt === null && !isBillingInactive(entry),
  );
  const foundTriggerAccount =
    effectiveTriggerAccountId && normShownProvider !== ""
      ? triggerSameProviderAccounts.find((entry) => entry.account.id === effectiveTriggerAccountId)
      : undefined;
  const triggerAccountConnected = foundTriggerAccount
    ? isActiveConnectedAccount(foundTriggerAccount)
    : false;
  const rawValueAccountId = value?.accountId;
  const rawShownAccountId = shown?.accountId;
  const sameShownAndValueProvider = Boolean(
    value !== null &&
      shown !== null &&
      normShownProvider !== "" &&
      normalizeAccountFailoverProvider(value.provider) === normShownProvider &&
      (!lockedProvider || normalizeAccountFailoverProvider(lockedProvider) === normShownProvider),
  );
  const canonicalDefaultAccountId = normShownProvider ? `default:${normShownProvider}` : "";
  const isDefaultAccountId = Boolean(
    canonicalDefaultAccountId && effectiveTriggerAccountId === canonicalDefaultAccountId,
  );
  const isExplicitDefaultAccountId = Boolean(
    canonicalDefaultAccountId &&
      sameShownAndValueProvider &&
      !foundTriggerAccount &&
      rawValueAccountId === canonicalDefaultAccountId &&
      rawShownAccountId === canonicalDefaultAccountId,
  );
  const isExplicitHostLoginFlag = Boolean(
    hostLoginInUse === true &&
      sameShownAndValueProvider &&
      (rawValueAccountId === null || rawValueAccountId === undefined) &&
      (rawShownAccountId === null || rawShownAccountId === undefined) &&
      (defaultAccountId === null || defaultAccountId === undefined),
  );
  const accountsUnavailable = accounts === undefined && accountsQuery.isError;
  const accountsLoaded = effectiveAccounts !== undefined && !accountsUnavailable;
  const triggerHasRegisteredAccounts = triggerSameProviderAccounts.length > 0;
  const triggerMulti = triggerActiveAccounts.length > 1;
  const triggerHostLoginPending = Boolean(
    trackAccountSelection &&
      accountLabelOverride === undefined &&
      !accountsLoaded &&
      (isExplicitHostLoginFlag || isExplicitDefaultAccountId),
  );
  const triggerHostLogin = Boolean(
    trackAccountSelection &&
      accountLabelOverride === undefined &&
      accountsLoaded &&
      triggerHasRegisteredAccounts &&
      (isExplicitHostLoginFlag || isExplicitDefaultAccountId),
  );
  const isLegacySingleHostLogin = Boolean(
    accountsLoaded &&
      !triggerHasRegisteredAccounts &&
      (isExplicitHostLoginFlag || isExplicitDefaultAccountId),
  );
  const triggerAccountMissing = Boolean(
    effectiveTriggerAccountId &&
      !foundTriggerAccount &&
      !triggerHostLogin &&
      !(isDefaultAccountId && accountsLoaded && !triggerHasRegisteredAccounts),
  );
  const hostLoginLabel = lang === "ko" ? "서버 기본 로그인" : "Server default login";
  const triggerAccountNeedsAttention = Boolean(
    accountLabelOverride === undefined && foundTriggerAccount && !triggerAccountConnected,
  );
  const triggerAccountAmbiguous = Boolean(
    trackAccountSelection &&
      !effectiveTriggerAccountId &&
      triggerActiveAccounts.length > 1 &&
      !triggerHostLogin,
  );
  const triggerAccountUnknown =
    accountLabelOverride === undefined &&
    (accountsLoaded || accountsUnavailable) &&
    (triggerAccountMissing || triggerAccountAmbiguous || triggerHostLoginPending);
  const triggerBadges = computeAccountBadges(triggerActiveAccounts);
  const triggerAccountBadge: AccountBadgeState | null =
    accountLabelOverride !== undefined
      ? null
      : triggerAccountUnknown
        ? { text: "?", kind: "unknown" }
        : triggerHostLogin
          ? { text: "@", kind: "host" }
          : foundTriggerAccount && triggerMulti
            ? {
                text: triggerBadges.get(foundTriggerAccount.account.id) || "?",
                kind: triggerAccountConnected ? "multi" : "unknown",
              }
            : null;
  const triggerAccountLabel: string | null =
    accountLabelOverride !== undefined
      ? accountLabelOverride
      : triggerAccountUnknown
        ? "계정 미확인"
        : triggerHostLogin
          ? hostLoginLabel
          : foundTriggerAccount
            ? triggerAccountConnected
              ? accountPickerName(foundTriggerAccount, triggerSameProviderAccounts)
              : `${accountPickerName(foundTriggerAccount, triggerSameProviderAccounts)}${accountStatusSuffix(foundTriggerAccount)}`
            : null;
  const accountId = accountMatchesActiveProvider ? shown.accountId : null;
  const selectedAccount =
    accountId && normTargetProvider !== ""
      ? sameProviderAccounts.find((entry) => entry.account.id === accountId)
      : undefined;
  const hasConnectedSelectedAccount = Boolean(
    accountId &&
      providerAccounts.some((entry) => entry.account.id === accountId && isAccountConnected(entry)),
  );
  const hasListedSelectedAccount = Boolean(
    accountId && providerAccounts.some((entry) => entry.account.id === accountId),
  );
  const activeAccountIdForTarget =
    value && normalizeAccountFailoverProvider(value.provider) === normTargetProvider
      ? (value.accountId ?? defaultAccountId ?? null)
      : null;
  const pendingAccountForTarget =
    pendingAccount &&
    normTargetProvider !== "" &&
    normalizeAccountFailoverProvider(pendingAccount.provider) === normTargetProvider
      ? pendingAccount
      : null;
  const pendingAccountEntry = pendingAccountForTarget
    ? providerAccounts.find((entry) => entry.account.id === pendingAccountForTarget.accountId)
    : undefined;
  const pendingAccountAnyEntry = pendingAccountForTarget
    ? sameProviderAccounts.find((entry) => entry.account.id === pendingAccountForTarget.accountId)
    : undefined;
  const pendingAccountConnected = Boolean(
    (!sessionAccount && pendingAccountForTarget?.accountId === null) ||
      (pendingAccountEntry && isAccountConnected(pendingAccountEntry)),
  );
  const pendingAccountUnavailable = Boolean(pendingAccountForTarget && !pendingAccountConnected);
  const pendingDraftChoice =
    !sessionAccount && pendingAccountForTarget?.choice ? pendingAccountForTarget.choice : null;
  const draftShown = pendingDraftChoice ?? shown;
  const draftProvider = pendingDraftChoice
    ? providers.find((p) => p.id === pendingDraftChoice.provider)
    : provider;
  const draftResolved = pendingDraftChoice
    ? resolveModel(draftProvider, pendingDraftChoice.model)
    : resolved;
  const draftModel = pendingDraftChoice ? draftResolved.model : model;
  const { levels: draftLevels, defaultEffort: draftDefaultEffort } = pendingDraftChoice
    ? resolvedEfforts(draftProvider, draftResolved)
    : { levels, defaultEffort };
  const draftEffort = pendingDraftChoice
    ? effectiveEffort(draftLevels, pendingDraftChoice.effort, draftDefaultEffort)
    : effort;
  const draftTiers = pendingDraftChoice ? (showServiceTier ? speedTiers(draftModel) : []) : tiers;
  const draftServiceTier = pendingDraftChoice
    ? clampServiceTier(draftTiers, pendingDraftChoice.serviceTier)
    : serviceTier;
  const draftSelectedKey =
    draftProvider && draftModel ? rowKey(draftProvider.id, draftModel.id) : null;
  const draftShowColumn = columnOffered && !(draftShown && blockedChoice(draftShown.provider));
  const sameChoiceValue = (a: ModelChoice | null, b: ModelChoice | null) =>
    a !== null &&
    b !== null &&
    normalizeAccountFailoverProvider(a.provider) === normalizeAccountFailoverProvider(b.provider) &&
    a.model === b.model &&
    (a.effort ?? null) === (b.effort ?? null) &&
    (a.serviceTier ?? null) === (b.serviceTier ?? null);
  const isPendingAccountDirty = Boolean(
    pendingAccountForTarget &&
      !(
        value &&
        normalizeAccountFailoverProvider(value.provider) === normTargetProvider &&
        pendingAccountForTarget.accountId === activeAccountIdForTarget
      ),
  );
  const isPendingDraftDirty = Boolean(
    isPendingAccountDirty || (pendingDraftChoice && !sameChoiceValue(value, pendingDraftChoice)),
  );
  const isPendingProviderMatched = Boolean(
    pendingAccountForTarget &&
      (!pendingDraftChoice ||
        normalizeAccountFailoverProvider(pendingDraftChoice.provider) === normTargetProvider),
  );
  const sessionPendingLocked = Boolean(sessionAccount && isPendingAccountDirty);
  const canApplyPendingAccount = Boolean(
    pendingAccountForTarget &&
      pendingAccountConnected &&
      isPendingProviderMatched &&
      !sessionAccount?.disabled &&
      !blockedChoice(pendingAccountForTarget.provider) &&
      (!pendingDraftChoice || !blockedChoice(pendingDraftChoice.provider)) &&
      isPendingDraftDirty,
  );
  const pendingStatusIsAlert = Boolean(pendingNotice || pendingAccountUnavailable);
  const pendingStatusText = (() => {
    if (!pendingAccountForTarget) return "";
    if (pendingAccountUnavailable) {
      if (pendingAccountAnyEntry) {
        if (
          !pendingAccountAnyEntry.account.enabled ||
          pendingAccountAnyEntry.account.archivedAt !== null ||
          isBillingInactive(pendingAccountAnyEntry)
        ) {
          return "선택한 계정은 사용할 수 없어요. 다른 계정을 골라 주세요.";
        }
        return `${accountPickerName(pendingAccountAnyEntry, sameProviderAccounts)}${accountStatusSuffix(pendingAccountAnyEntry)} · 사용할 수 없는 계정이에요. 다른 계정을 골라 주세요.`;
      }
      return "선택한 계정을 찾을 수 없어요. 다른 계정을 골라 주세요.";
    }
    if (sessionAccount?.disabled) {
      return "지금은 계정을 바꿀 수 없어요. 현재 작업이 끝난 뒤 다시 시도해 주세요.";
    }
    if (pendingNotice) return pendingNotice;
    if (isPendingDraftDirty && pendingAccountConnected) {
      const providerName =
        providers.find((p) => p.id === targetProvider)?.displayName ?? targetProvider;
      const acctName = pendingAccountEntry
        ? accountPickerName(pendingAccountEntry, sameProviderAccounts)
        : "프로젝트 기본 계정";
      if (sessionAccount) {
        return `적용할 계정 · ${providerName} · ${acctName} (모델·추론·속도 변경 전 적용 또는 취소)`;
      }
      const draftModelName = pendingDraftChoice ? modelName(draftResolved) : null;
      const localizedDraftModel = draftModelName
        ? localizeModelLabel(draftModelName, lang, t)
        : null;
      const summary = [providerName, localizedDraftModel, acctName].filter(Boolean).join(" · ");
      return pendingDraftChoice ? `적용할 선택 · ${summary}` : `적용할 계정 · ${summary}`;
    }
    return "현재 사용 중인 계정이에요.";
  })();
  const railAccountDisplays: Record<string, RailAccountDisplay> = {};
  for (const item of tabs) {
    if (item.kind !== "provider") continue;
    const normId = normalizeAccountFailoverProvider(item.id);
    if (normId === normShownProvider && (triggerAccountBadge || triggerAccountLabel)) {
      railAccountDisplays[item.id] = {
        badge: triggerAccountBadge,
        label: triggerAccountLabel,
      };
    } else if (effectiveAccounts) {
      const count = effectiveAccounts.filter(
        (entry) =>
          normalizeAccountFailoverProvider(entry.account.providerKind) === normId &&
          entry.account.enabled &&
          entry.account.archivedAt === null &&
          !isBillingInactive(entry),
      ).length;
      if (count > 1) {
        railAccountDisplays[item.id] = {
          badge: null,
          label: `${count}개 계정`,
        };
      }
    }
  }
  const showAccountSummary =
    accountLabelOverride === undefined &&
    provider !== undefined &&
    ((trackAccountSelection && triggerMulti) ||
      triggerHostLogin ||
      triggerAccountUnknown ||
      triggerAccountNeedsAttention);
  const resolvedModelText = modelName(resolved);
  const localizedSummaryModel = resolvedModelText
    ? localizeModelLabel(resolvedModelText, lang, t)
    : null;
  const selectAccount = (nextAccountId: string | null) => {
    if (sessionAccount) {
      if (nextAccountId) sessionAccount.select(nextAccountId);
      return;
    }
    if (accountMatchesActiveProvider) {
      commit({ ...shown, accountId: nextAccountId });
    } else if (shown && blockedChoice(shown.provider)) {
      return;
    } else if (targetProvider) {
      commit({
        provider: targetProvider,
        accountId: nextAccountId,
        model: null,
        effort: null,
      });
    }
  };
  const stageAccount = (nextAccountId: string | null) => {
    if (!targetProvider || sessionAccount?.disabled) return;
    if (sessionAccount && (!nextAccountId || nextAccountId === activeAccountIdForTarget)) {
      clearPendingAccount();
      return;
    }
    setPendingNotice(null);
    setPendingAccount({
      provider: targetProvider,
      accountId: nextAccountId,
      ...(pendingDraftChoice
        ? { choice: { ...pendingDraftChoice, accountId: nextAccountId } }
        : {}),
    });
  };
  const applyPendingAccount = () => {
    if (!canApplyPendingAccount || !pendingAccountForTarget) return;
    const nextId = pendingAccountForTarget.accountId;
    const nextChoice = pendingDraftChoice ? { ...pendingDraftChoice, accountId: nextId } : null;
    clearPendingAccount();
    if (nextChoice && !sessionAccount) {
      commit(nextChoice);
    } else {
      selectAccount(nextId);
    }
    dismissPicker(false);
  };
  const triggerReady =
    !provider ||
    providerConnectionNotice(
      provider,
      providerAvailability(provider.id, checks),
      effectiveAccounts,
      {
        allModelsDropped: shownDropped?.allDropped ?? false,
      },
    ) === null;

  const trigger = (
    <PickerTrigger
      ref={triggerRef}
      triggerVariant={triggerVariant}
      {...(triggerAriaLabel ? { "aria-label": triggerAriaLabel } : {})}
      {...(compact
        ? { "aria-expanded": open, "aria-haspopup": bodyContent ? "menu" : "dialog" }
        : {})}
      permission={permissions ? (permissions.effective ?? permissions.value) : undefined}
      providerId={shown?.provider ?? null}
      accountLabel={triggerAccountLabel}
      accountBadge={triggerAccountBadge}
      provider={provider}
      resolved={resolved}
      modelId={shown?.model ?? null}
      effort={offerEffort ? effort : null}
      levels={offerEffort ? levels : []}
      effortShortcutLabel={offerEffort ? effortShortcutLabel : null}
      serviceTier={serviceTier}
      serviceTiers={tiers}
      placeholder={placeholder}
      ready={triggerReady}
      disabled={disabled}
      onClick={compact ? () => openPicker(!open) : undefined}
      onKeyDown={(e) => {
        if (e.key === "ArrowDown" && !open && !disabled) {
          e.preventDefault();
          openPicker(true);
        }
      }}
    />
  );

  const pickerBody = (
    <>
      {showAccountSummary && provider && (
        <div
          data-testid="model-picker-current-account"
          className="flex min-w-0 items-center gap-[var(--s2u)] border-b border-[var(--line)] px-[var(--s3u)] py-[var(--s2u)] text-xs text-[var(--fg2)]"
        >
          <strong className="shrink-0 font-medium text-[var(--fg3)]">사용 중</strong>
          <span className="relative flex shrink-0">
            <ProviderMark provider={provider.id} className="size-4" />
            {triggerAccountBadge && <AccountCornerBadge badge={triggerAccountBadge} surface="s1" />}
          </span>
          <span
            className={cn(
              "min-w-0 flex-1 [overflow-wrap:anywhere]",
              (triggerAccountUnknown || triggerAccountNeedsAttention) && "text-[var(--amb)]",
            )}
          >
            {[provider.displayName, localizedSummaryModel, triggerAccountLabel]
              .filter(Boolean)
              .join(" · ")}
          </span>
        </div>
      )}
      {showAccountSummary && triggerAccountUnknown && (
        <div
          role="status"
          data-testid="model-picker-account-unknown"
          className="border-b border-[var(--line)] bg-[var(--ambs)]/50 px-[var(--s3u)] py-[var(--s1_5u)] text-xs text-[var(--amb)]"
        >
          계정을 확인할 수 없어요. 사용할 계정을 골라 주세요.
        </div>
      )}
      {showAccountSummary && !triggerAccountUnknown && triggerHostLogin && (
        <div
          role="status"
          data-testid="model-picker-account-host"
          className="border-b border-[var(--line)] px-[var(--s3u)] py-[var(--s1_5u)] text-xs text-[var(--fg3)]"
        >
          {lang === "ko"
            ? "서버 기본 로그인으로 대화 중이에요. 프로젝트 기본 계정과는 별개예요."
            : "Using Server default login. Separate from the project default account."}
        </div>
      )}
      {showAccountSummary &&
        !triggerAccountUnknown &&
        triggerAccountNeedsAttention &&
        foundTriggerAccount && (
          <div
            role="status"
            data-testid="model-picker-account-status"
            className="border-b border-[var(--line)] bg-[var(--ambs)]/50 px-[var(--s3u)] py-[var(--s1_5u)] text-xs text-[var(--amb)]"
          >
            {!foundTriggerAccount.account.enabled ||
            foundTriggerAccount.account.archivedAt !== null ||
            isBillingInactive(foundTriggerAccount)
              ? "이 계정은 사용할 수 없어요. 다른 계정을 골라 주세요."
              : `${accountPickerName(foundTriggerAccount, triggerSameProviderAccounts)}${accountStatusSuffix(foundTriggerAccount)}`}
          </div>
        )}
      {roleBlocked.length > 0 && (
        <UnsupportedCapabilityReason
          variant="list"
          testId="model-picker-blocked"
          reasons={roleBlocked.map((entry) => entry.reason)}
          className="mx-1 mb-1.5 w-auto max-sm:w-auto"
        />
      )}
      {bodyContent ??
        (providers.length === 0 ? (
          <div className="flex w-72 flex-col items-center gap-2 px-4 py-6 text-center text-xs text-muted-foreground max-sm:w-full">
            <p data-testid="model-picker-empty-message">
              {emptyState?.message ?? "연결된 프로바이더가 없어요. 러너 상태를 확인해 주세요."}
            </p>
            {!emptyState?.hideConnectShortcut && (
              <button
                type="button"
                data-testid="model-picker-connect-shortcut"
                onClick={() => navigateToConnection("setup")}
                className="nara-focus-inset inline-flex items-center gap-1 rounded-[var(--r-md)] px-2 py-1 font-medium text-[var(--fg)] outline-none hover:bg-[var(--hov)]"
              >
                프로바이더 연결 <ArrowRight className="size-3" aria-hidden />
              </button>
            )}
          </div>
        ) : openTabs.length === 0 ? (
          <div className="grid min-h-0 flex-1 grid-cols-[53px_minmax(0,1fr)] max-sm:flex max-sm:flex-col">
            <div className="contents max-sm:flex max-sm:min-h-0 max-sm:flex-1">
              <ProviderRail
                tabs={tabs.filter((item) => item.kind === "provider")}
                selectedId=""
                onSelect={() => {}}
                onFocusSearch={() => {}}
                onHandoff={
                  handoff
                    ? (id) => {
                        openPicker(false);
                        handoff.onHandoff(id);
                      }
                    : undefined
                }
                accountDisplays={railAccountDisplays}
              />
              <div className="flex min-w-0 flex-1 flex-col items-center justify-center gap-2 px-4 py-6 text-center text-xs text-muted-foreground">
                {(emptyState?.message || roleBlocked.length === 0) && (
                  <p data-testid="model-picker-empty-message">
                    {emptyState?.message ??
                      "연결된 프로바이더가 없어요. 러너 상태를 확인해 주세요."}
                  </p>
                )}
                {!emptyState?.hideConnectShortcut && (
                  <button
                    type="button"
                    data-testid="model-picker-connect-shortcut"
                    onClick={() => navigateToConnection("setup")}
                    className="nara-focus-inset inline-flex items-center gap-1 rounded-[var(--r-md)] px-2 py-1 font-medium text-[var(--fg)] outline-none hover:bg-[var(--hov)]"
                  >
                    프로바이더 연결 <ArrowRight className="size-3" aria-hidden />
                  </button>
                )}
              </div>
            </div>
          </div>
        ) : (
          <div
            className={cn(
              "grid min-h-0 flex-1 max-sm:flex max-sm:flex-col",
              searching
                ? "grid-cols-[minmax(0,1fr)_168px]"
                : "grid-cols-[53px_minmax(0,1fr)_168px]",
            )}
          >
            <div className="contents max-sm:flex max-sm:min-h-0 max-sm:flex-1">
              {!searching && (
                <ProviderRail
                  tabs={tabs}
                  selectedId={tab?.id ?? ""}
                  onSelect={(id) => showTab(id, false)}
                  onFocusSearch={() => inputRef.current?.focus()}
                  onHandoff={
                    handoff
                      ? (id) => {
                          openPicker(false);
                          handoff.onHandoff(id);
                        }
                      : undefined
                  }
                  refresh={refresh}
                  accountDisplays={railAccountDisplays}
                />
              )}
              <div
                aria-disabled={sessionPendingLocked || undefined}
                className={cn(
                  "flex min-h-0 min-w-0 flex-col max-sm:w-auto max-sm:flex-1",
                  sessionPendingLocked && "opacity-60",
                )}
              >
                <ModelList
                  inputRef={inputRef}
                  query={query}
                  onQueryChange={(q) => {
                    setQuery(q);
                    setHighlight(rowsFor(q, tab)[0]?.key ?? "");
                  }}
                  rows={rows}
                  selectedKey={draftSelectedKey}
                  highlight={highlight}
                  onHighlight={setHighlight}
                  notice={notice}
                  empty={
                    tab?.kind === "favorites"
                      ? "즐겨찾기한 모델이 아직 없어요. 별을 눌러 고정해 보세요."
                      : notice
                        ? ""
                        : undefined
                  }
                  isFavorite={(row) => starred.has(row.key)}
                  isHidden={(row) => isHidden(hidden, row.provider.id, row.model.id)}
                  isCustom={(row) =>
                    isCustom(
                      custom,
                      listed.find((p) => p.id === row.provider.id),
                      row.provider.id,
                      row.model.id,
                    )
                  }
                  hiddenToggle={
                    !searching && tab?.kind === "provider"
                      ? {
                          count: list.hiddenCount,
                          shown: showHidden,
                          onToggle: () => setShowHidden((v) => !v),
                        }
                      : undefined
                  }
                  onToggleHidden={(row) => toggleHidden(row.provider.id, row.model.id)}
                  onToggleFavorite={(row) =>
                    toggleFavorite({ provider: row.provider.id, model: row.model.id })
                  }
                  onPick={pick}
                  onFocusRail={() =>
                    contentRef.current
                      ?.querySelector<HTMLElement>('[data-picker-tab][aria-pressed="true"]')
                      ?.focus()
                  }
                  onFocusEffort={draftShowColumn ? toEffort : undefined}
                />
              </div>
            </div>
            {draftShowColumn && !compact && (
              <div
                aria-disabled={sessionPendingLocked || undefined}
                className={cn(
                  "flex min-h-0 w-[168px] shrink-0",
                  sessionPendingLocked && "opacity-60",
                )}
              >
                <EffortColumn
                  modelLabel={modelName(draftResolved) ?? ""}
                  missing={Boolean(draftResolved.missing)}
                  levels={offerEffort ? draftLevels : []}
                  value={offerEffort ? draftEffort : null}
                  defaultEffort={draftDefaultEffort}
                  onPick={pickEffort}
                  onBack={() => inputRef.current?.focus()}
                  serviceTiers={draftTiers}
                  serviceTier={draftServiceTier}
                  onPickServiceTier={pickServiceTier}
                />
              </div>
            )}
          </div>
        ))}
      {!hideFooterOptions &&
        (providerAccounts.length > 1 ||
          Boolean(accountId && !hasConnectedSelectedAccount && !isLegacySingleHostLogin) ||
          Boolean(pendingAccountForTarget) ||
          (triggerHostLogin && accountMatchesActiveProvider) ||
          (sessionAccount &&
            ((accountId && !isLegacySingleHostLogin) || providerAccounts.length > 0))) && (
          <div className="space-y-[var(--s1_5u)] border-t border-[var(--line)] px-[var(--s3u)] py-[var(--s2u)] text-xs">
            <div className="flex items-center gap-[var(--s2u)]">
              <span className="shrink-0 text-muted-foreground">계정</span>
              <select
                aria-label="프로바이더 계정 선택"
                value={
                  (pendingAccountForTarget ? pendingAccountForTarget.accountId : accountId) ?? ""
                }
                disabled={sessionAccount?.disabled}
                onChange={(e) => {
                  const nextId = e.target.value || null;
                  if (pendingAccountForTarget) stageAccount(nextId);
                  else selectAccount(nextId);
                }}
                className="h-7 min-w-0 flex-1 rounded bg-[var(--s2)] px-[var(--s2u)] text-xs text-foreground"
              >
                {triggerHostLogin && accountMatchesActiveProvider ? (
                  <option disabled value={accountId ?? ""}>
                    {hostLoginLabel}
                  </option>
                ) : triggerHostLoginPending && accountMatchesActiveProvider && !accountId ? (
                  <option disabled value="">
                    계정 미확인
                  </option>
                ) : (
                  (!sessionAccount || !accountId) && <option value="">프로젝트 기본 계정</option>
                )}
                {accountId &&
                  !hasListedSelectedAccount &&
                  !(triggerHostLogin && accountMatchesActiveProvider) && (
                    <option disabled value={accountId}>
                      {selectedAccount
                        ? `${accountPickerName(selectedAccount, sameProviderAccounts)}${accountStatusSuffix(selectedAccount)}`
                        : "계정 미확인"}
                    </option>
                  )}
                {providerAccounts.map((entry) => {
                  const displayName = accountPickerName(entry, sameProviderAccounts);
                  return (
                    <option
                      key={entry.account.id}
                      value={entry.account.id}
                      disabled={!isAccountConnected(entry)}
                    >
                      {displayName}
                      {accountStatusSuffix(entry)}
                    </option>
                  );
                })}
              </select>
            </div>
            {trackAccountSelection && targetProvider && (
              <>
                {(providerAccounts.length > 1 ||
                  (triggerHostLogin &&
                    accountMatchesActiveProvider &&
                    providerAccounts.length > 0)) && (
                  <fieldset
                    aria-label="계정 목록"
                    className="flex max-h-28 flex-col gap-[var(--s1u)] overflow-y-auto"
                  >
                    {providerAccounts.map((entry) => {
                      const displayName = accountPickerName(entry, sameProviderAccounts);
                      const rawBadgeText = targetProviderBadges.get(entry.account.id);
                      const statusText = accountStatusSuffix(entry).trim();
                      const connected = isAccountConnected(entry);
                      const rowBadge: AccountBadgeState | null = !connected
                        ? { text: rawBadgeText || "?", kind: "unknown" }
                        : rawBadgeText
                          ? { text: rawBadgeText, kind: "multi" }
                          : providerAccounts.length > 1
                            ? { text: "?", kind: "unknown" }
                            : null;
                      const isSelected = pendingAccountForTarget
                        ? pendingAccountForTarget.accountId === entry.account.id
                        : (accountId ??
                            (accountMatchesActiveProvider ? defaultAccountId : null)) ===
                          entry.account.id;
                      const isCurrentActive =
                        activeAccountIdForTarget === entry.account.id && connected;
                      return (
                        <button
                          key={entry.account.id}
                          type="button"
                          disabled={Boolean(sessionAccount?.disabled) || !connected}
                          aria-pressed={isSelected}
                          data-testid={`model-picker-account-${entry.account.id}`}
                          onClick={() => {
                            if (connected) stageAccount(entry.account.id);
                          }}
                          className={cn(
                            "nara-focus-inset flex min-w-0 items-center gap-[var(--s2u)] rounded-[var(--r-md)] px-[var(--s2u)] py-[var(--s1_5u)] text-left text-xs text-[var(--fg2)] transition-colors outline-none hover:bg-[var(--hov)] disabled:cursor-not-allowed disabled:opacity-50 pointer-coarse:min-h-[var(--sz-control-lg)]",
                            isSelected && "bg-[var(--sel)] font-medium text-[var(--fg)]",
                          )}
                        >
                          <span className="relative flex shrink-0">
                            <ProviderMark
                              provider={entry.account.providerKind}
                              className="size-4"
                            />
                            {rowBadge && <AccountCornerBadge badge={rowBadge} surface="s1" />}
                          </span>
                          <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">
                            {displayName}
                          </span>
                          {statusText && (
                            <span className="shrink-0 text-[var(--fg3)]">{statusText}</span>
                          )}
                          {isCurrentActive && (
                            <span className="shrink-0 rounded-[var(--r-xs)] bg-[var(--s3)] px-[var(--s1_5u)] py-[var(--box-stroke)] text-[length:var(--t-2xs)] font-medium text-[var(--fg)]">
                              사용 중
                            </span>
                          )}
                        </button>
                      );
                    })}
                  </fieldset>
                )}
                {pendingAccountForTarget && (
                  <div className="flex flex-wrap items-center gap-[var(--s2u)] border-t border-[var(--line)] pt-[var(--s1_5u)]">
                    <span
                      role={pendingStatusIsAlert ? "alert" : "status"}
                      data-testid="model-picker-pending-account"
                      className={cn(
                        "min-w-0 flex-1 [overflow-wrap:anywhere]",
                        pendingStatusIsAlert ? "text-[var(--amb)]" : "text-[var(--fg2)]",
                      )}
                    >
                      {pendingStatusText}
                    </span>
                    <button
                      type="button"
                      data-testid="model-picker-account-cancel"
                      onClick={closePicker}
                      className="nara-focus-inset shrink-0 rounded-[var(--r-md)] border border-[var(--line-2)] px-[var(--s2_5u)] py-[var(--s1u)] text-xs font-medium text-[var(--fg2)] outline-none hover:bg-[var(--hov)] hover:text-[var(--fg)]"
                    >
                      취소
                    </button>
                    <button
                      type="button"
                      data-testid="model-picker-account-apply"
                      disabled={!canApplyPendingAccount}
                      onClick={applyPendingAccount}
                      className="nara-focus-inset shrink-0 rounded-[var(--r-md)] bg-[var(--action)] px-[var(--s2_5u)] py-[var(--s1u)] text-xs font-medium text-[var(--action-ink)] outline-none disabled:cursor-not-allowed disabled:opacity-40"
                    >
                      적용
                    </button>
                  </div>
                )}
              </>
            )}
            {sessionAccount && (
              <p className="text-xs text-muted-foreground">
                {multiAccountLoginAvailable
                  ? "계정을 바꾸면 새 대화가 시작되며 이전 초안은 원래 계정에 보존됩니다."
                  : "현재 대화에 적용할 계정을 바꿉니다."}
              </p>
            )}
          </div>
        )}
      {!hideFooterOptions && (
        <PickerOptions
          compact={compact}
          effort={
            compact && draftShowColumn
              ? {
                  levels: draftLevels,
                  value: draftEffort,
                  defaultEffort: draftDefaultEffort,
                  onPick: pickEffort,
                }
              : undefined
          }
          speed={
            compact && draftTiers.length > 0
              ? { tiers: draftTiers, value: draftServiceTier, onPick: pickServiceTier }
              : undefined
          }
          permissions={permissions}
        />
      )}
      {footer && (
        <div className="flex items-center gap-2 px-2 py-1.5">{footer(() => openPicker(false))}</div>
      )}
    </>
  );

  return (
    <ModelPickerShell
      compact={compact}
      open={open}
      onOpenChange={openPicker}
      disabled={disabled}
      align={align}
      contentTestId={contentTestId}
      triggerRef={triggerRef}
      contentRef={contentRef}
      inputRef={inputRef}
      trigger={trigger}
      pickerBody={pickerBody}
      onKeyDownCapture={onContentKeyDown}
    />
  );
}
