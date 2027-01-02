import { Command as CommandPrimitive } from "cmdk";
import { ArrowRight, Check, Eye, EyeOff, Search, Star, TriangleAlert } from "lucide-react";
import type { KeyboardEvent, ReactNode, RefObject } from "react";
import { ProviderMark } from "@/components/common/bits";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import {
  localizeModelDescription,
  localizeModelLabel,
  type ModelRow,
  type ProviderConnectionNotice,
  type ProviderConnectionTarget,
} from "./logic";

/**
 * Shown above the models of a provider that isn't set up, has no connected models, or needs
 * authentication. The models stay pickable when listed: detection can lag behind a login.
 */
export function SetupNotice({
  name,
  notice,
  onNavigate,
}: {
  name: string;
  notice: ProviderConnectionNotice;
  onNavigate: (target: ProviderConnectionTarget) => void;
}) {
  const { lang } = useI18n();
  const isKo = lang === "ko";
  return (
    <div
      className="mb-1.5 flex flex-col items-start gap-1 rounded-md border border-status-waiting/25 bg-status-waiting/[0.06] px-2.5 py-2 text-xs"
      data-picker-notice
      data-discovery-failure-kind={notice.failureKind}
      data-omitted-count={notice.omittedCount}
    >
      <p className="flex items-center gap-1.5 font-medium text-foreground">
        <TriangleAlert className="size-3.5 text-status-waiting" aria-hidden />
        {name}: {notice.reason}
      </p>
      {notice.detail && <p className="text-muted-foreground">{notice.detail}</p>}
      {notice.command && (
        <p className="text-muted-foreground">
          {isKo ? (
            <>
              터미널에서{" "}
              <code className="rounded bg-muted px-1 py-0.5 font-mono">{notice.command}</code> 실행
              후 다시 확인하세요.
            </>
          ) : (
            <>
              Run <code className="rounded bg-muted px-1 py-0.5 font-mono">{notice.command}</code>{" "}
              in a terminal, then check again.
            </>
          )}
        </p>
      )}
      <div className="mt-1 flex flex-wrap items-center gap-1.5">
        <button
          type="button"
          data-testid={
            notice.primaryAction.target === "providers"
              ? "model-picker-connect-shortcut"
              : "model-picker-setup-shortcut"
          }
          onClick={() => onNavigate(notice.primaryAction.target)}
          className="nara-focus-inset inline-flex items-center gap-1 rounded-[var(--r-md)] px-1.5 py-1 font-medium text-[var(--fg)] outline-none hover:bg-[var(--hov)]"
        >
          {notice.primaryAction.label} <ArrowRight className="size-3" aria-hidden />
        </button>
        {notice.secondaryAction ? (
          <SecondaryNoticeAction action={notice.secondaryAction} onNavigate={onNavigate} />
        ) : null}
      </div>
    </div>
  );
}

function SecondaryNoticeAction({
  action,
  onNavigate,
}: {
  action: NonNullable<ProviderConnectionNotice["secondaryAction"]>;
  onNavigate: (target: ProviderConnectionTarget) => void;
}) {
  return (
    <button
      type="button"
      data-testid={
        action.target === "providers"
          ? "model-picker-connect-shortcut"
          : "model-picker-setup-shortcut"
      }
      onClick={() => onNavigate(action.target)}
      className="nara-focus-inset inline-flex items-center gap-1 rounded-[var(--r-md)] px-1.5 py-1 font-medium text-[var(--fg3)] outline-none hover:bg-[var(--hov)] hover:text-[var(--fg)]"
    >
      {action.label} <ArrowRight className="size-3" aria-hidden />
    </button>
  );
}

/** A small button inside a row; clicking it never picks the row. */
function RowAction({
  label,
  pressed,
  focusable,
  alwaysVisible,
  onClick,
  children,
}: {
  label: string;
  pressed: boolean;
  /** Only the highlighted row's actions are in the tab order. */
  focusable: boolean;
  alwaysVisible: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      tabIndex={focusable ? 0 : -1}
      aria-pressed={pressed}
      aria-label={label}
      title={label}
      onClick={(e) => {
        e.stopPropagation();
        onClick();
      }}
      onPointerDown={(e) => e.stopPropagation()}
      className={cn(
        "nara-focus-inset flex size-5 shrink-0 items-center justify-center rounded text-[var(--fg3)] outline-none hover:text-[var(--fg)]",
        !alwaysVisible &&
          "opacity-0 group-hover:opacity-100 group-data-[selected=true]:opacity-100 focus-visible:opacity-100 pointer-coarse:opacity-100",
      )}
    >
      {children}
    </button>
  );
}

function Row({
  row,
  selected,
  highlighted,
  favorite,
  hidden,
  custom,
  onPick,
  onToggleFavorite,
  onToggleHidden,
}: {
  row: ModelRow;
  selected: boolean;
  highlighted: boolean;
  favorite: boolean;
  hidden: boolean;
  custom: boolean;
  onPick: (row: ModelRow) => void;
  onToggleFavorite?: (row: ModelRow) => void;
  onToggleHidden?: (row: ModelRow) => void;
}) {
  const { lang, t } = useI18n();
  const isKo = lang === "ko";
  const { model, provider } = row;
  const displayLabel = localizeModelLabel(model.label, lang, t);
  const displayDescription = model.description
    ? localizeModelDescription(model.description, lang)
    : undefined;
  return (
    <CommandPrimitive.Item
      value={row.key}
      onSelect={() => onPick(row)}
      title={displayDescription ? `${displayLabel}: ${displayDescription}` : displayLabel}
      data-checked={selected}
      data-hidden={hidden || undefined}
      className={cn(
        "group flex cursor-pointer items-center gap-2 rounded-[var(--r-md)] px-2 text-[length:var(--t-ui)] outline-none select-none data-[selected=true]:bg-[var(--hov)] data-[selected=true]:text-[var(--fg)] data-[checked=true]:bg-[var(--sel)] data-[checked=true]:text-[var(--fg)] max-sm:min-h-12",
        displayDescription ? "min-h-[52px]" : "min-h-10",
      )}
    >
      <ProviderMark provider={provider.id} className={cn("shrink-0", hidden && "opacity-50")} />
      <span className={cn("min-w-0 shrink truncate", hidden && "text-muted-foreground")}>
        {displayLabel}
        <span className="sr-only">, {provider.displayName}</span>
      </span>
      {model.isDefault && provider.models.length > 1 && (
        <span className="shrink-0 rounded bg-[var(--s2)] px-1 text-3xs text-muted-foreground">
          {t("composer.model.badgeDefault")}
        </span>
      )}
      {custom && (
        <span className="shrink-0 rounded bg-[var(--s2)] px-1 text-3xs text-muted-foreground">
          {t("composer.model.badgeCustom")}
        </span>
      )}
      {hidden && (
        <span className="shrink-0 rounded bg-[var(--s2)] px-1 text-3xs text-muted-foreground">
          {t("composer.model.badgeHidden")}
        </span>
      )}
      {displayDescription ? (
        <span className="min-w-0 flex-1 truncate text-2xs text-muted-foreground">
          {displayDescription}
        </span>
      ) : (
        <span className="flex-1" />
      )}
      {onToggleHidden && (
        <RowAction
          label={
            hidden
              ? isKo
                ? `${displayLabel} 목록에 다시 보이기`
                : `Show ${displayLabel} in the picker`
              : isKo
                ? `${displayLabel} 목록에서 숨기기`
                : `Hide ${displayLabel} from the picker`
          }
          pressed={hidden}
          focusable={highlighted}
          alwaysVisible={hidden}
          onClick={() => onToggleHidden(row)}
        >
          {hidden ? (
            <Eye className="size-3" aria-hidden />
          ) : (
            <EyeOff className="size-3" aria-hidden />
          )}
        </RowAction>
      )}
      {onToggleFavorite && (
        <RowAction
          label={
            favorite
              ? isKo
                ? `${displayLabel} 즐겨찾기에서 빼기`
                : `Remove ${displayLabel} from favourites`
              : isKo
                ? `${displayLabel} 즐겨찾기에 추가`
                : `Add ${displayLabel} to favourites`
          }
          pressed={favorite}
          focusable={highlighted}
          alwaysVisible={favorite}
          onClick={() => onToggleFavorite(row)}
        >
          <Star
            className={cn(
              "size-3",
              favorite ? "fill-current text-[var(--fg)]" : "text-[var(--fg3)]",
            )}
            aria-hidden
          />
        </RowAction>
      )}
      <Check className={cn("size-3.5 shrink-0", !selected && "invisible")} aria-hidden />
    </CommandPrimitive.Item>
  );
}

/** Value of the row that shows or hides a tab's hidden models. */
const HIDDEN_TOGGLE = "::hidden";

/**
 * The search box and model list. Typing searches every provider the picker offers; with an
 * empty search the list shows the selected tab. Arrow keys and Enter come from the command
 * list; Left on an empty search moves to the rail, Right at the end moves to the effort column.
 */
export function ModelList({
  inputRef,
  query,
  onQueryChange,
  rows,
  selectedKey,
  highlight,
  onHighlight,
  notice,
  empty,
  isFavorite,
  isHidden,
  isCustom,
  hiddenToggle,
  onPick,
  onToggleFavorite,
  onToggleHidden,
  onFocusRail,
  onFocusEffort,
}: {
  inputRef: RefObject<HTMLInputElement | null>;
  query: string;
  onQueryChange: (q: string) => void;
  rows: ModelRow[];
  selectedKey: string | null;
  highlight: string;
  onHighlight: (key: string) => void;
  /** Shown above the rows, e.g. setup steps for a provider that isn't ready. */
  notice?: ReactNode;
  /** Shown when the tab has no rows and nothing is searched. */
  empty?: string;
  isFavorite?: (row: ModelRow) => boolean;
  isHidden?: (row: ModelRow) => boolean;
  /** A model id the user added, not one the provider lists. */
  isCustom?: (row: ModelRow) => boolean;
  /** A trailing row that reveals (or hides again) the tab's hidden models. */
  hiddenToggle?: { count: number; shown: boolean; onToggle: () => void };
  onPick: (row: ModelRow) => void;
  /** Shows a star on each row to add or remove it from the favourites. */
  onToggleFavorite?: (row: ModelRow) => void;
  /** Shows an action on each row to hide it from the picker, or show it again. */
  onToggleHidden?: (row: ModelRow) => void;
  onFocusRail?: () => void;
  onFocusEffort?: () => void;
}) {
  const { lang, t } = useI18n();
  const isKo = lang === "ko";
  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.altKey || e.ctrlKey || e.metaKey || e.nativeEvent.isComposing) return;
    const input = e.currentTarget;
    if (onFocusRail && e.key === "ArrowLeft" && !e.shiftKey && input.value.length === 0) {
      e.preventDefault();
      onFocusRail();
    } else if (
      onFocusEffort &&
      e.key === "ArrowRight" &&
      !e.shiftKey &&
      input.selectionStart === input.value.length
    ) {
      e.preventDefault();
      onFocusEffort();
    }
  };
  return (
    <CommandPrimitive
      shouldFilter={false}
      loop
      value={highlight}
      onValueChange={onHighlight}
      label={isKo ? "모델" : "Models"}
      className="flex min-h-0 min-w-0 flex-1 flex-col"
    >
      <div className="flex h-10 shrink-0 items-center gap-2 rounded-[var(--r-pill)] bg-[var(--well)] px-3 mx-1 mb-1 max-sm:h-11">
        <Search className="size-3.5 shrink-0 text-muted-foreground" aria-hidden />
        <CommandPrimitive.Input
          ref={inputRef}
          value={query}
          onValueChange={onQueryChange}
          onKeyDown={onKeyDown}
          placeholder={t("composer.model.searchPlaceholder")}
          aria-label={t("composer.model.searchAria")}
          className="h-full w-full bg-transparent text-[length:var(--t-ui)] outline-none placeholder:text-muted-foreground/70"
        />
      </div>
      <CommandPrimitive.List
        label={isKo ? "모델" : "Models"}
        className="min-h-0 flex-1 overflow-y-auto p-1.5 pb-4 scroll-pb-4 scroll-thin"
      >
        {notice}
        {rows.length === 0 && !hiddenToggle?.count && (query || empty !== "") ? (
          <CommandPrimitive.Empty className="px-3 py-6 text-center text-xs text-muted-foreground">
            {query ? t("composer.model.noMatch", { query }) : (empty ?? t("composer.model.empty"))}
          </CommandPrimitive.Empty>
        ) : rows.length > 0 ? (
          rows.map((row) => (
            <Row
              key={row.key}
              row={row}
              selected={row.key === selectedKey}
              highlighted={row.key === highlight}
              favorite={isFavorite?.(row) ?? false}
              hidden={isHidden?.(row) ?? false}
              custom={isCustom?.(row) ?? false}
              onPick={onPick}
              onToggleFavorite={onToggleFavorite}
              onToggleHidden={onToggleHidden}
            />
          ))
        ) : null}
        {hiddenToggle && hiddenToggle.count > 0 && (
          <CommandPrimitive.Item
            value={HIDDEN_TOGGLE}
            onSelect={hiddenToggle.onToggle}
            aria-expanded={hiddenToggle.shown}
            className="flex h-8 cursor-pointer items-center gap-2 rounded-md px-2 text-xs text-muted-foreground outline-none select-none data-[selected=true]:bg-accent data-[selected=true]:text-foreground"
          >
            {hiddenToggle.shown ? (
              <EyeOff className="size-3.5" aria-hidden />
            ) : (
              <Eye className="size-3.5" aria-hidden />
            )}
            {hiddenToggle.shown
              ? isKo
                ? "숨긴 모델 다시 감추기"
                : "Hide hidden models again"
              : isKo
                ? `숨긴 모델 ${hiddenToggle.count}개 보기`
                : `Show ${hiddenToggle.count} hidden model${hiddenToggle.count === 1 ? "" : "s"}`}
          </CommandPrimitive.Item>
        )}
      </CommandPrimitive.List>
    </CommandPrimitive>
  );
}
