import type { ReasoningEffort } from "@codeden/contracts";
import { Check } from "lucide-react";
import { type KeyboardEvent, useId, useRef } from "react";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { EffortGlyph } from "./effort-glyph";
import { localizeModelLabel } from "./logic";

const ROW =
  "relative flex h-8 w-full shrink-0 cursor-pointer items-center gap-2 rounded-md px-2 text-left text-[length:var(--t-ui)] hover:bg-accent has-focus-visible:bg-accent";

/** Up and Down move between levels; Left goes back to the search box. */
function onColumnKeyDown(e: KeyboardEvent<HTMLDivElement>, onBack: () => void) {
  if (e.altKey || e.ctrlKey || e.metaKey) return;
  if (e.key === "ArrowLeft") {
    e.preventDefault();
    onBack();
    return;
  }
  if (e.key === "ArrowRight") {
    e.preventDefault();
    return;
  }
  if (e.key === "Enter") {
    e.preventDefault();
    if (e.target instanceof HTMLInputElement) e.target.click();
    return;
  }
  if (e.key !== "ArrowDown" && e.key !== "ArrowUp" && e.key !== "Home" && e.key !== "End") return;
  const rows = Array.from(
    e.currentTarget.querySelectorAll<HTMLInputElement>("[data-effort] input"),
  );
  const index = rows.indexOf(document.activeElement as HTMLInputElement);
  const next =
    e.key === "Home"
      ? rows[0]
      : e.key === "End"
        ? rows.at(-1)
        : rows[Math.min(rows.length - 1, Math.max(0, index + (e.key === "ArrowDown" ? 1 : -1)))];
  if (!next) return;
  e.preventDefault();
  next.focus();
}

/**
 * The selected model's effort levels, docked beside the model list. Lists nothing but a note
 * when the model has no levels, so switching models never resizes the popover.
 */
export function EffortColumn({
  modelLabel,
  missing,
  levels,
  value,
  defaultEffort,
  onPick,
  onBack,
}: {
  modelLabel: string;
  /** The chosen model is no longer in the provider's list. */
  missing?: boolean;
  levels: ReasoningEffort[];
  /** The effort that will run (already resolved against the model's default). */
  value: ReasoningEffort | null;
  defaultEffort?: ReasoningEffort;
  onPick: (effort: ReasoningEffort) => void;
  onBack: () => void;
}) {
  const { lang, t } = useI18n();
  const displayModelLabel =
    lang === "ko" && (modelLabel === "Default (recommended)" || modelLabel === "Default")
      ? "기본값"
      : localizeModelLabel(modelLabel, lang, t);
  const name = useId();
  const spaceTarget = useRef<EventTarget | null>(null);
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key !== " ") return onColumnKeyDown(e, onBack);
    e.preventDefault();
    spaceTarget.current = e.target;
  };
  const onKeyUp = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key !== " ") return;
    e.preventDefault();
    if (e.target === spaceTarget.current && e.target instanceof HTMLInputElement) e.target.click();
    spaceTarget.current = null;
  };
  return (
    <div data-picker-effort className="flex min-h-0 w-[168px] shrink-0 flex-col bg-[var(--hov)]">
      <div className="flex h-11 shrink-0 items-center gap-2 px-3 text-xs">
        <span className="shrink-0 whitespace-nowrap font-medium text-muted-foreground">
          {t("composer.effort.heading")}
        </span>
        <span
          title={displayModelLabel}
          className="ml-auto min-w-0 max-w-[10ch] truncate text-right text-2xs text-muted-foreground/80"
        >
          {displayModelLabel}
        </span>
      </div>
      {levels.length === 0 ? (
        <p className="px-3 py-2.5 text-xs text-muted-foreground">
          {missing
            ? "This model isn't in the provider's list any more. Pick another to set its effort."
            : "This model has no effort levels."}
        </p>
      ) : (
        <div
          role="radiogroup"
          aria-label="Reasoning effort"
          className="flex min-h-0 flex-1 flex-col gap-0.5 overflow-y-auto p-1.5"
          onKeyDown={onKeyDown}
          onKeyUp={onKeyUp}
        >
          {levels.map((level, i) => {
            const selected = level === value;
            return (
              <label
                key={level}
                data-effort={level}
                data-touch-target="true"
                className={cn(ROW, selected && "text-foreground")}
              >
                <input
                  type="radio"
                  name={name}
                  checked={selected}
                  readOnly
                  onClick={() => onPick(level)}
                  className="sr-only"
                />
                <EffortGlyph level={i + 1} of={levels.length} />
                <span className="min-w-0 flex-1 truncate">{t(`composer.effort.${level}`)}</span>
                {level === defaultEffort && !selected && (
                  <span className="text-2xs text-muted-foreground/80">
                    {t("composer.effort.default")}
                  </span>
                )}
                {selected && <Check className="size-3.5" aria-hidden />}
              </label>
            );
          })}
        </div>
      )}
    </div>
  );
}

/** Focus the checked level (or the first) inside a picker popover. */
export function focusEffort(root: HTMLElement | null): boolean {
  const column = root?.querySelector("[data-picker-effort]");
  const row =
    column?.querySelector<HTMLElement>("[data-effort] input:checked") ??
    column?.querySelector<HTMLElement>("[data-effort] input") ??
    root?.querySelector<HTMLElement>("[data-picker-effort-row]");
  row?.focus();
  return Boolean(row);
}
