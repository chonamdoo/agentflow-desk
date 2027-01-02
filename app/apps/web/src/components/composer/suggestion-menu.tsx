import { Bot, Box, File, Folder, Lock, SquareSlash } from "lucide-react";
import { useMemo } from "react";
import { useI18n } from "@/lib/i18n";
import { useVisibleSelection } from "@/lib/use-visible-selection";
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
  withdrawn?: {
    readonly reason: string;
    readonly replacement: string | null;
  } | null;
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

const candidateClass =
  "flex min-h-[var(--sz-control-lg)] rounded-[var(--r-md)] px-[var(--s3u)] py-[var(--s2u)] text-[length:var(--t-body)] aria-selected:bg-[var(--s3)] aria-selected:font-semibold";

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
  loading = false,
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
  loading?: boolean;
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
  const { viewportRef, innerRef, selectedRef } = useVisibleSelection<HTMLDivElement>();

  return (
    <div className="candidate-menu absolute inset-x-0 bottom-full z-30 mb-[var(--s2u)] overflow-hidden rounded-[var(--r-lg)] bg-popover shadow-[var(--lift-2)] px-[var(--s1u)] pt-[var(--s1u)] animate-rise">
      <div
        id={`${id}-title`}
        className="candidate-title border-b border-[var(--line)] px-[var(--s3u)] py-[var(--s1_5u)] text-[length:var(--t-ui)] leading-[var(--lh-ui)] font-semibold text-[var(--fg2)]"
      >
        {title}
      </div>
      <div
        ref={viewportRef}
        id={id}
        role="listbox"
        aria-labelledby={`${id}-title`}
        className="max-h-[min(18rem,32dvh)] overflow-y-auto overscroll-contain pb-[var(--s1u)] scroll-thin"
      >
        <div ref={innerRef} role="presentation">
          {orderedItems.length === 0 && (
            <div className="space-y-0.5 px-2.5 py-2 text-xs text-[var(--fg3,var(--muted-foreground))]">
              {loading ? (
                <p>{t("stopAll.loading")}</p>
              ) : (
                <>
                  <p>{t("composer.noMatches")}</p>
                  {isSlash && (
                    <p className="text-3xs text-[var(--fg4,var(--muted-foreground))]">
                      {t("composer.manageSkillsHint")}
                    </p>
                  )}
                </>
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
                const disabled = Boolean(s.disabledReason || s.withdrawn);
                return (
                  <div
                    key={`${s.icon}:${s.id}`}
                    id={optionId}
                    ref={i === active ? selectedRef : undefined}
                    role="option"
                    tabIndex={-1}
                    aria-selected={i === active}
                    aria-disabled={disabled || undefined}
                    aria-label={accessibleLabel}
                    aria-describedby={
                      s.withdrawn
                        ? `${optionId}-withdrawn`
                        : detailText
                          ? `${optionId}-description`
                          : undefined
                    }
                    data-index={i}
                    onMouseEnter={() => onHover(i)}
                    onMouseDown={(e) => {
                      e.preventDefault();
                      if (!disabled) onPick(s);
                    }}
                    className={cn(
                      candidateClass,
                      "flex-col justify-center gap-[var(--s0_5u)]",
                      disabled ? "cursor-not-allowed opacity-60" : "cursor-pointer",
                    )}
                  >
                    <div className="flex min-w-0 items-center gap-[var(--s2_5u)]">
                      {disabled ? (
                        <Lock
                          className={cn(
                            "size-3.5 shrink-0",
                            s.withdrawn
                              ? "text-[var(--failed)]"
                              : "text-[var(--needs,var(--status-waiting))]",
                          )}
                        />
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
                      <span className="truncate font-mono text-[var(--fg)]">{s.label}</span>
                      {s.withdrawn ? (
                        <span
                          data-testid={`slash-skill-withdrawn-badge-${s.id}`}
                          className="shrink-0 rounded-sm border border-[var(--failed)]/40 bg-[var(--failed)]/10 px-1.5 py-0.5 font-mono text-3xs font-semibold text-[var(--failed)]"
                        >
                          철회됨
                        </span>
                      ) : null}
                      {s.argumentHint && (
                        <span className="shrink-0 truncate font-mono text-2xs text-[var(--fg4,var(--muted-foreground))]">
                          {s.argumentHint}
                        </span>
                      )}
                    </div>
                    {s.withdrawn ? (
                      <span
                        id={`${optionId}-withdrawn`}
                        data-testid={`slash-skill-withdrawn-notice-${s.id}`}
                        className="line-clamp-2 pl-[var(--s6u)] text-xs font-normal leading-[1.45] text-[var(--failed)]"
                      >
                        철회됨 · 사유: {s.withdrawn.reason}
                        {s.withdrawn.replacement ? ` · 대체 스킬: ${s.withdrawn.replacement}` : ""}
                      </span>
                    ) : detailText ? (
                      <span
                        id={`${optionId}-description`}
                        title={detailText}
                        className={cn(
                          "line-clamp-2 pl-[var(--s6u)] text-xs font-normal leading-[1.45]",
                          disabled
                            ? "text-[var(--needs,var(--status-waiting))]"
                            : "text-[var(--fg3,var(--muted-foreground))]",
                        )}
                      >
                        {detailText}
                      </span>
                    ) : null}
                  </div>
                );
              }

              return (
                <div
                  key={`${s.icon}:${s.id}`}
                  id={optionId}
                  ref={i === active ? selectedRef : undefined}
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
                  className={cn(candidateClass, "cursor-pointer items-center gap-[var(--s2_5u)]")}
                >
                  <Icon className="size-3.5 shrink-0 text-muted-foreground" />
                  <span
                    className={cn(
                      "max-w-[70%] shrink-0 truncate",
                      (s.icon === "file" || s.icon === "dir") && "font-mono",
                    )}
                  >
                    {s.label}
                  </span>
                  {s.description && (
                    <span
                      id={`${optionId}-description`}
                      title={s.description}
                      className="ml-auto min-w-0 truncate text-[length:var(--t-ui)] font-normal text-[var(--fg3)]"
                    >
                      {s.description}
                    </span>
                  )}
                </div>
              );
            };

            const sections: { heading: string; rows: typeof indexed; key: string }[] = [];
            for (const row of indexed) {
              const heading = hasSlashEntries
                ? resolveSlashGroup(row.item) === "command"
                  ? commandsHeading
                  : skillsHeading
                : row.item.icon === "bot"
                  ? t("nav.bots")
                  : t("composer.filesTitle");
              const previous = sections.at(-1);
              if (previous?.heading === heading) previous.rows.push(row);
              else sections.push({ heading, rows: [row], key: suggestionOptionId(id, row.item) });
            }
            return sections.map(({ heading, rows, key }, sectionIndex) => (
              <fieldset
                key={key}
                aria-label={heading}
                className="m-0 flex min-w-0 flex-col border-0 p-0"
              >
                {(hasSlashEntries || heading !== title) && (
                  <div
                    aria-hidden="true"
                    className={cn(
                      "px-2.5 pb-1 text-[length:var(--t-2xs)] font-semibold tracking-wide text-muted-foreground",
                      sectionIndex > 0 ? "pt-2.5" : "pt-1.5",
                    )}
                  >
                    {heading}
                  </div>
                )}
                {rows.map(({ item, index }) => renderRow(item, index))}
              </fieldset>
            ));
          })()}
        </div>
      </div>
    </div>
  );
}
