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
import { supportsReadOnly } from "@/components/thread/autonomy";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Sheet, SheetContent, SheetDescription, SheetTitle } from "@/components/ui/sheet";
import { isBillingInactive } from "@/lib/account-rotation";
import { useOptionalClient } from "@/lib/api";
import {
  effectiveAccountDisplayName,
  normalizeAccountFailoverProvider,
  useProviderAccountsList,
} from "@/lib/api/provider-accounts-api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { useOptionalSnapshotData, useSetupStatus } from "@/lib/queries";
import { matchesCombo, shortcut } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { useWindowWidth } from "@/lib/viewport";
import { isCustom, withCustomModels } from "./custom";
import { EffortColumn, focusEffort } from "./effort-column";
import { isHidden, visibleRows } from "./hidden";
import {
  adjacentTab,
  chooseModel,
  clampServiceTier,
  effectiveEffort,
  effortLevels,
  favoriteRows,
  type HandoffState,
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
import { ProviderRail } from "./provider-rail";
import { PickerTrigger } from "./trigger";
import { useCustomModels, useFavoriteModels, useHiddenModels } from "./use-model-settings";
import { useRefreshModels } from "./use-refresh-models";

export interface ModelPickerProps {
  providers: ProviderInfo[];
  accounts?: readonly ProviderAccountWithStatus[];
  sessionAccount?: { disabled: boolean; select: (id: string) => void };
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
            <SheetTitle className="sr-only">모델 선택</SheetTitle>
            <SheetDescription className="sr-only">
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

function ConnectedModelPicker({
  providers: listed,
  accounts,
  sessionAccount,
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
  permissions,
  triggerAriaLabel,
  contentTestId = "model-picker",
  accountLabelOverride,
  open: controlledOpen,
  onOpenChange,
  bodyContent,
  hideFooterOptions = false,
}: ModelPickerProps) {
  const { t } = useI18n();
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
  const roleBlock = (candidate: ProviderInfo) =>
    requireReadOnly && !supportsReadOnly(candidate)
      ? t("models.needsReadOnly", { name: candidate.displayName })
      : null;
  const roleBlocked = providers.flatMap((p) => {
    const reason = roleBlock(p);
    return reason ? [{ id: p.id, reason }] : [];
  });
  const tabs = providerTabs(providers, checks, lockedProvider, {
    favorites: true,
    blocked: roleBlock,
    ...(handoff ? { handoff: { blocked: handoff.blocked, lasting: handoff.lasting } } : {}),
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
  const showColumn = columnOffered && !(shown && blockedChoice(shown.provider));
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
  const connectionNotice =
    !searching && tab?.kind === "provider"
      ? providerConnectionNotice(tab.provider, tab.availability, effectiveAccounts)
      : null;
  const notice =
    tab?.kind === "provider" && connectionNotice ? (
      <SetupNotice
        name={tab.provider.displayName}
        notice={connectionNotice}
        onNavigate={navigateToConnection}
      />
    ) : undefined;

  const firstKey = (list: ModelRow[]) =>
    list.find((r) => r.key === selectedKey)?.key ?? list[0]?.key ?? "";

  const showTab = (id: string, focusSearch = true) => {
    const next = tabs.find((t) => t.id === id);
    setTabId(id);
    setQuery("");
    setShowHidden(false);
    setHighlight(firstKey(rowsFor("", next)));
    if (focusSearch) requestAnimationFrame(() => inputRef.current?.focus());
  };

  const closePicker = () => {
    setOptimistic(null);
    if (controlledOpen === undefined) setInternalOpen(false);
    onOpenChange?.(false);
  };

  const openPicker = (next: boolean) => {
    if (next) {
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

  const pickEffort = (level: ReasoningEffort) => {
    if (shown) commit({ ...shown, effort: level });
    if (!compact) closePicker();
  };

  const pickServiceTier = (nextTier: string | null) => {
    if (shown) commit({ ...shown, serviceTier: nextTier });
    if (!compact) closePicker();
  };

  const toEffort = () => {
    const row = rows.find((r) => r.key === highlight);
    if (row && row.key !== selectedKey) pick(row);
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

  const activeAccountProvider =
    lockedProvider ?? (tab?.kind === "provider" ? tab.id : shown?.provider);
  const normalizedActiveAccountProvider = activeAccountProvider
    ? normalizeAccountFailoverProvider(activeAccountProvider)
    : null;
  const providerAccounts = (effectiveAccounts ?? []).filter(
    (entry) =>
      entry.account.enabled &&
      entry.account.archivedAt === null &&
      !isBillingInactive(entry) &&
      normalizedActiveAccountProvider !== null &&
      normalizeAccountFailoverProvider(entry.account.providerKind) ===
        normalizedActiveAccountProvider,
  );
  const accountMatchesActiveProvider =
    shown !== null &&
    normalizedActiveAccountProvider !== null &&
    normalizeAccountFailoverProvider(shown.provider) === normalizedActiveAccountProvider;
  const triggerAccountId = sessionAccount ? value?.accountId : shown?.accountId;
  const normalizedShownProvider = shown?.provider
    ? normalizeAccountFailoverProvider(shown.provider)
    : null;
  const triggerProviderAccounts = (effectiveAccounts ?? []).filter(
    (entry) =>
      entry.account.enabled &&
      entry.account.archivedAt === null &&
      !isBillingInactive(entry) &&
      normalizedShownProvider !== null &&
      normalizeAccountFailoverProvider(entry.account.providerKind) === normalizedShownProvider,
  );
  const triggerAccount = effectiveAccounts?.find((entry) => entry.account.id === triggerAccountId);
  const accountId = sessionAccount
    ? value?.accountId
    : accountMatchesActiveProvider
      ? shown.accountId
      : null;
  const selectedAccount = effectiveAccounts?.find((entry) => entry.account.id === accountId);
  const triggerReady =
    !provider ||
    providerConnectionNotice(
      provider,
      providerAvailability(provider.id, checks),
      effectiveAccounts,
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
      accountLabel={
        accountLabelOverride !== undefined
          ? accountLabelOverride
          : triggerAccount
            ? effectiveAccountDisplayName(triggerAccount, triggerProviderAccounts)
            : triggerAccountId
              ? "계정 확인 필요"
              : null
      }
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
      {roleBlocked.length > 0 && (
        <ul
          data-testid="model-picker-blocked"
          className="w-80 min-w-full space-y-[var(--s1u)] px-[var(--s3u)] py-[var(--s1_5u)] text-xs text-muted-foreground max-sm:w-auto"
        >
          {roleBlocked.map((entry) => (
            <li key={entry.id} className="break-words">
              {entry.reason}
            </li>
          ))}
        </ul>
      )}
      {bodyContent ??
        (openTabs.length === 0 ? (
          <div className="flex w-72 flex-col items-center gap-2 px-4 py-6 text-center text-xs text-muted-foreground max-sm:w-full">
            {roleBlocked.length === 0 && (
              <p data-testid="model-picker-empty-message">
                {emptyState?.message ?? "연결된 프로바이더가 없어요. 러너 상태를 확인해 주세요."}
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
                />
              )}
              <div className="flex min-h-0 min-w-0 flex-col max-sm:w-auto max-sm:flex-1">
                <ModelList
                  inputRef={inputRef}
                  query={query}
                  onQueryChange={(q) => {
                    setQuery(q);
                    setHighlight(rowsFor(q, tab)[0]?.key ?? "");
                  }}
                  rows={rows}
                  selectedKey={selectedKey}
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
                  onFocusEffort={showColumn ? toEffort : undefined}
                />
              </div>
            </div>
            {showColumn && !compact && (
              <EffortColumn
                modelLabel={modelName(resolved) ?? ""}
                missing={Boolean(resolved.missing)}
                levels={offerEffort ? levels : []}
                value={offerEffort ? effort : null}
                defaultEffort={defaultEffort}
                onPick={pickEffort}
                onBack={() => inputRef.current?.focus()}
                serviceTiers={tiers}
                serviceTier={serviceTier}
                onPickServiceTier={pickServiceTier}
              />
            )}
          </div>
        ))}
      {!hideFooterOptions &&
        (providerAccounts.length > 1 ||
          (sessionAccount && (accountId || providerAccounts.length > 0))) && (
          <div className="space-y-[var(--s1u)] px-[var(--s3u)] py-[var(--s1_5u)] text-xs">
            <div className="flex items-center gap-[var(--s2u)]">
              <span className="shrink-0 text-muted-foreground">계정</span>
              <select
                aria-label="프로바이더 계정 선택"
                value={accountId ?? ""}
                disabled={sessionAccount?.disabled}
                onChange={(e) => {
                  const nextAccountId = e.target.value || null;
                  if (sessionAccount) {
                    if (nextAccountId) sessionAccount.select(nextAccountId);
                    return;
                  }
                  if (accountMatchesActiveProvider) {
                    commit({ ...shown, accountId: nextAccountId });
                  } else if (shown && blockedChoice(shown.provider)) {
                    return;
                  } else if (activeAccountProvider) {
                    commit({
                      provider: activeAccountProvider,
                      accountId: nextAccountId,
                      model: null,
                      effort: null,
                    });
                  }
                }}
                className="h-7 min-w-0 flex-1 rounded bg-[var(--s2)] px-[var(--s2u)] text-xs text-foreground"
              >
                {(!sessionAccount || !accountId) && <option value="">프로젝트 기본 계정</option>}
                {accountId && !providerAccounts.some((entry) => entry.account.id === accountId) && (
                  <option disabled value={accountId}>
                    {selectedAccount
                      ? effectiveAccountDisplayName(selectedAccount, providerAccounts)
                      : "계정 확인 필요"}
                  </option>
                )}
                {providerAccounts.map((entry) => {
                  const displayName = effectiveAccountDisplayName(entry, providerAccounts);
                  const snap = entry.status.quotaSnapshot;
                  const hasPaired =
                    snap.limitingWindowId !== undefined ||
                    snap.limitingRemainingPercent !== undefined ||
                    snap.limitingResetsAt !== undefined;
                  const isStaleOrExpired =
                    snap.status === "stale" ||
                    snap.status === "expired" ||
                    entry.status.usage?.validity === "stale" ||
                    entry.status.usage?.validity === "expired";
                  const rawPct = isStaleOrExpired
                    ? null
                    : hasPaired
                      ? (snap.limitingRemainingPercent ?? null)
                      : snap.worstRemainingPercent;
                  const pct =
                    typeof rawPct === "number" && Number.isFinite(rawPct)
                      ? Math.max(0, Math.min(100, Math.round(rawPct)))
                      : null;
                  const restricted = !isStaleOrExpired && snap.status === "restricted";
                  const limited = !isStaleOrExpired && (snap.status === "limited" || restricted);
                  return (
                    <option key={entry.account.id} value={entry.account.id}>
                      {displayName}
                      {limited && pct !== 0
                        ? restricted
                          ? " (사용 제한)"
                          : " (한도 도달)"
                        : pct !== null
                          ? ` (${pct}%)`
                          : ""}
                    </option>
                  );
                })}
              </select>
            </div>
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
            compact && showColumn
              ? { levels, value: effort, defaultEffort, onPick: pickEffort }
              : undefined
          }
          speed={
            compact && tiers.length > 0
              ? { tiers, value: serviceTier, onPick: pickServiceTier }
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
