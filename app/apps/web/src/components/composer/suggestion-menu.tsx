import { Bot, Box, File, Folder, Lock, SquareSlash } from "lucide-react";
import { useEffect, useMemo, useRef } from "react";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import type { Trigger } from "./trigger";

export interface Suggestion {
  id: string;
  label: string;
  description?: string;
  argumentHint?: string;
  group?: "command" | "skill";
  icon: "bot" | "file" | "dir" | "command" | "skill";
  insert: string;
  disabledReason?: string;
}

const isSlashSuggestion = (item: Suggestion): boolean =>
  item.group === "command" ||
  item.group === "skill" ||
  item.icon === "command" ||
  item.icon === "skill";

const resolveSlashGroup = (item: Suggestion): "command" | "skill" =>
  item.group ?? (item.icon === "skill" ? "skill" : "command");

export function orderSuggestions(items: readonly Suggestion[]): Suggestion[] {
  if (!items.some(isSlashSuggestion)) {
    return items.slice();
  }
  const commands: Suggestion[] = [];
  const skills: Suggestion[] = [];
  for (const item of items) {
    if (resolveSlashGroup(item) === "skill") {
      skills.push(item);
    } else {
      commands.push(item);
    }
  }
  return [...commands, ...skills];
}

const icons = { bot: Bot, file: File, dir: Folder, command: SquareSlash, skill: Box };
/** What a screen reader hears after an option's label. */
const kinds = { bot: "bot", file: "file", dir: "folder", command: "command", skill: "skill" };

/**
 * The DOM id of an option in the list `listId`, which the composer box names as its active
 * descendant. It comes from the item alone (its kind and id, never its position), so an option
 * keeps its id while typing narrows or reorders the list, and moving to a different item
 * always changes the id and is announced.
 */
export const suggestionOptionId = (listId: string, s: Suggestion) =>
  `${listId}-${s.icon}-${encodeURIComponent(s.id)}`;

/**
 * What the composer's live region says about the open menu: the number of results, or that
 * nothing matches, for the filter as typed (`/re`, `@src`). Naming the filter changes the text
 * with every change of filter, so it is announced again even when the count stays the same.
 * Silent while the menu is closed or its results are loading, so an empty list on the way to
 * results is not announced as "No matches".
 */
export function suggestionStatus(
  open: boolean,
  loading: boolean,
  count: number,
  trigger: Trigger | null,
): string {
  if (!open || loading) return "";
  const results = count === 0 ? "No matches" : count === 1 ? "1 result" : `${count} results`;
  if (!trigger?.query) return results;
  return `${results} for ${trigger.kind === "command" ? "/" : "@"}${trigger.query}`;
}

/**
 * Floating list above the composer for `@` mentions and `/` commands. It is the listbox of the
 * composer box's combobox: the box keeps focus and points at the highlighted option by its id.
 */
export function SuggestionMenu({
  id,
  title,
  items,
  active,
  isSlash = false,
  commandGroupLabel,
  skillGroupLabel,
  onHover,
  onPick,
}: {
  id: string;
  title: string;
  items: Suggestion[];
  active: number;
  isSlash?: boolean;
  commandGroupLabel?: string;
  skillGroupLabel?: string;
  onHover: (i: number) => void;
  onPick: (s: Suggestion) => void;
}) {
  const { t } = useI18n();
  const commandsHeading = commandGroupLabel ?? t("composer.commandsGroup");
  const skillsHeading = skillGroupLabel ?? t("composer.skillsGroup");
  const orderedItems = useMemo(() => orderSuggestions(items), [items]);
  const listRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    listRef.current
      ?.querySelector(`[data-index="${active}"]`)
      ?.scrollIntoView({ block: "nearest" });
  }, [active]);

  return (
    <div className="absolute inset-x-0 bottom-full z-30 mb-2 overflow-hidden rounded-[var(--r-xl,14px)] border border-[var(--line-2,var(--border))] bg-[var(--s2,var(--popover))] shadow-[var(--lift-3,0_12px_36px_-8px_oklch(0_0_0/58%))] animate-rise">
      <div
        id={`${id}-title`}
        className="border-b border-[var(--line,var(--border))] px-3 py-1.5 text-3xs font-medium tracking-wider text-[var(--fg3,var(--muted-foreground))] uppercase"
      >
        {title}
      </div>
      <div
        ref={listRef}
        id={id}
        role="listbox"
        aria-labelledby={`${id}-title`}
        className="max-h-[min(18rem,32dvh)] overflow-y-auto overscroll-contain p-1.5 scroll-thin"
      >
        {orderedItems.length === 0 && (
          <div className="space-y-0.5 px-2.5 py-2 text-xs text-[var(--fg3,var(--muted-foreground))]">
            <p>{t("composer.noMatches")}</p>
            {isSlash && (
              <p className="text-3xs text-[var(--fg4,var(--muted-foreground))]">
                {t("composer.manageSkillsHint")}
              </p>
            )}
          </div>
        )}
        {(() => {
          const indexed = orderedItems.map((item, index) => ({ item, index }));
          const hasSlashEntries = indexed.some(({ item }) => isSlashSuggestion(item));

          const renderRow = (s: Suggestion, i: number) => {
            const Icon = icons[s.icon];
            const optionId = suggestionOptionId(id, s);
            const isSlashEntry =
              s.group === "command" ||
              s.group === "skill" ||
              s.icon === "command" ||
              s.icon === "skill";
            const accessibleLabel = `${isSlashEntry ? s.insert : s.label}, ${kinds[s.icon]}`;
            const detailText = s.disabledReason ?? s.description;

            if (isSlashEntry) {
              const disabled = Boolean(s.disabledReason);
              return (
                <div
                  key={`${s.icon}:${s.id}`}
                  id={optionId}
                  role="option"
                  tabIndex={-1}
                  aria-selected={i === active}
                  aria-disabled={disabled || undefined}
                  aria-label={accessibleLabel}
                  aria-describedby={detailText ? `${optionId}-description` : undefined}
                  data-index={i}
                  onMouseEnter={() => onHover(i)}
                  onMouseDown={(e) => {
                    e.preventDefault();
                    if (!disabled) onPick(s);
                  }}
                  className={cn(
                    "flex flex-col gap-0.5 rounded-[var(--r-md,8px)] px-2.5 py-2 text-[13px] transition-colors",
                    disabled ? "cursor-not-allowed opacity-60" : "cursor-pointer",
                    i === active && "bg-[var(--s3,var(--accent))]",
                  )}
                >
                  <div className="flex min-w-0 items-center gap-1.5">
                    {disabled ? (
                      <Lock className="size-3.5 shrink-0 text-[var(--needs,var(--status-waiting))]" />
                    ) : (
                      <Icon
                        className={cn(
                          "size-3.5 shrink-0",
                          s.icon === "skill"
                            ? "text-[var(--fg2,var(--foreground))]"
                            : "text-[var(--fg3,var(--muted-foreground))]",
                        )}
                      />
                    )}
                    <span className="truncate font-mono text-[12.5px] font-medium text-[var(--fg,var(--foreground))]">
                      {s.label}
                    </span>
                    {s.argumentHint && (
                      <span className="shrink-0 truncate font-mono text-2xs text-[var(--fg4,var(--muted-foreground))]">
                        {s.argumentHint}
                      </span>
                    )}
                  </div>
                  {detailText && (
                    <span
                      id={`${optionId}-description`}
                      title={detailText}
                      className={cn(
                        "line-clamp-2 pl-5 text-xs leading-[1.45]",
                        disabled
                          ? "text-[var(--needs,var(--status-waiting))]"
                          : "text-[var(--fg3,var(--muted-foreground))]",
                      )}
                    >
                      {detailText}
                    </span>
                  )}
                </div>
              );
            }

            return (
              <div
                key={`${s.icon}:${s.id}`}
                id={optionId}
                role="option"
                tabIndex={-1}
                aria-selected={i === active}
                aria-label={accessibleLabel}
                aria-describedby={s.description ? `${optionId}-description` : undefined}
                data-index={i}
                onMouseEnter={() => onHover(i)}
                onMouseDown={(e) => {
                  e.preventDefault();
                  onPick(s);
                }}
                className={cn(
                  "flex min-h-[var(--sz-control-lg)] cursor-pointer items-center gap-2.5 rounded-md px-2.5 py-1.5 text-[length:var(--t-body)]",
                  i === active && "bg-accent",
                )}
              >
                <Icon className="size-3.5 shrink-0 text-muted-foreground" />
                {/* The name keeps its width (up to most of the row); a long description is cut. */}
                <span
                  className={cn(
                    "max-w-[70%] shrink-0 truncate",
                    (s.icon === "file" || s.icon === "dir") && "font-mono text-[12px]",
                  )}
                >
                  {s.label}
                </span>
                {s.description && (
                  <span
                    id={`${optionId}-description`}
                    title={s.description}
                    className="ml-auto min-w-0 truncate pl-3 text-2xs text-muted-foreground"
                  >
                    {s.description}
                  </span>
                )}
              </div>
            );
          };

          if (!hasSlashEntries) {
            return indexed.map(({ item, index }) => renderRow(item, index));
          }

          const commandEntries = indexed.filter(
            ({ item }) => resolveSlashGroup(item) === "command",
          );
          const skillEntries = indexed.filter(({ item }) => resolveSlashGroup(item) === "skill");

          return (
            <>
              {commandEntries.length > 0 && (
                <fieldset
                  aria-label={commandsHeading}
                  className="m-0 flex min-w-0 flex-col gap-0.5 border-0 p-0"
                >
                  <div
                    aria-hidden="true"
                    className="px-2.5 pt-1.5 pb-1 text-[11px] font-semibold tracking-wide text-muted-foreground"
                  >
                    {commandsHeading}
                  </div>
                  {commandEntries.map(({ item, index }) => renderRow(item, index))}
                </fieldset>
              )}
              {skillEntries.length > 0 && (
                <fieldset
                  aria-label={skillsHeading}
                  className="m-0 flex min-w-0 flex-col gap-0.5 border-0 p-0"
                >
                  <div
                    aria-hidden="true"
                    className={cn(
                      "px-2.5 pb-1 text-[11px] font-semibold tracking-wide text-muted-foreground",
                      commandEntries.length > 0 ? "pt-2.5" : "pt-1.5",
                    )}
                  >
                    {skillsHeading}
                  </div>
                  {skillEntries.map(({ item, index }) => renderRow(item, index))}
                </fieldset>
              )}
            </>
          );
        })()}
      </div>
    </div>
  );
}
