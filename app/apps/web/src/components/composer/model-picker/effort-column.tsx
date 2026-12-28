import type { ReasoningEffort, ServiceTierInfo } from "@codeden/contracts";
import { Check } from "lucide-react";
import { type KeyboardEvent, useId, useRef } from "react";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { EffortGlyph } from "./effort-glyph";
import { localizeModelLabel, STANDARD_SERVICE_TIER, speedTierLabel } from "./logic";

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
    e.currentTarget
      .closest("[data-picker-effort]")
      ?.querySelectorAll<HTMLInputElement>("[data-effort] input, [data-speed-tier] input") ??
      e.currentTarget.querySelectorAll<HTMLInputElement>(
        "[data-effort] input, [data-speed-tier] input",
      ),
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
  serviceTiers = [],
  serviceTier = null,
  onPickServiceTier,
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
  serviceTiers?: readonly ServiceTierInfo[];
  serviceTier?: string | null;
  onPickServiceTier?: (tier: string | null) => void;
}) {
  const { lang, t } = useI18n();
  const displayModelLabel =
    lang === "ko" && (modelLabel === "Default (recommended)" || modelLabel === "Default")
      ? "기본값"
      : localizeModelLabel(modelLabel, lang, t);
  const name = useId();
  const speedName = useId();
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
  const showSpeed = serviceTiers.length > 0 && onPickServiceTier !== undefined;
  const extraTiers = serviceTiers.filter((tier) => tier.id !== STANDARD_SERVICE_TIER);
  return (
    <div
      data-picker-effort
      className="flex min-h-0 w-[168px] shrink-0 flex-col overflow-y-auto bg-[var(--hov)]"
    >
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
          className="flex shrink-0 flex-col gap-0.5 p-1.5"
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
      {showSpeed && (
        <div
          data-picker-speed=""
          className="mt-1 flex shrink-0 flex-col border-t border-[var(--line)] pt-2"
        >
          <div className="px-3 pb-1 text-xs font-medium text-muted-foreground">
            {t("composer.speed.heading")}
          </div>
          <div
            role="radiogroup"
            aria-label={t("composer.speed.heading")}
            className="flex flex-col gap-0.5 p-1.5"
            onKeyDown={onKeyDown}
            onKeyUp={onKeyUp}
          >
            {[
              { id: STANDARD_SERVICE_TIER, value: null as string | null, description: undefined },
              ...extraTiers.map((tier) => ({
                id: tier.id,
                value: tier.id as string | null,
                description: tier.description,
              })),
            ].map((option) => {
              const selected =
                option.value === null
                  ? !serviceTier || serviceTier === STANDARD_SERVICE_TIER
                  : serviceTier === option.value;
              const label = speedTierLabel(option.value, serviceTiers, lang);
              return (
                <label
                  key={option.id}
                  data-speed-tier={option.id}
                  data-touch-target="true"
                  className={cn(
                    "relative flex w-full shrink-0 cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-left text-[length:var(--t-ui)] hover:bg-accent has-focus-visible:bg-accent",
                    selected && "text-foreground",
                  )}
                >
                  <input
                    type="radio"
                    name={speedName}
                    checked={selected}
                    readOnly
                    onClick={() => onPickServiceTier(option.value)}
                    className="sr-only"
                  />
                  <span className="min-w-0 flex-1">
                    <span className="block truncate">{label}</span>
                    {option.description && (
                      <span className="block truncate text-2xs text-muted-foreground">
                        {option.description}
                      </span>
                    )}
                  </span>
                  {selected && <Check className="size-3.5 shrink-0" aria-hidden />}
                </label>
              );
            })}
          </div>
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
    column?.querySelector<HTMLElement>("[data-speed-tier] input:checked") ??
    column?.querySelector<HTMLElement>("[data-speed-tier] input") ??
    root?.querySelector<HTMLElement>("[data-picker-effort-row]") ??
    root?.querySelector<HTMLElement>("[data-picker-speed-row]");
  row?.focus();
  return Boolean(row);
}
