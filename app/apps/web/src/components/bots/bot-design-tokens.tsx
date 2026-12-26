import type { ComponentPropsWithoutRef, CSSProperties, ReactNode } from "react";
import { Badge } from "@/components/ui/badge";
import type { DsIconName } from "@/components/ui/ds-icon";
import { cn } from "@/lib/utils";

export type ToneKey =
  | "running"
  | "needs"
  | "done"
  | "failed"
  | "idle"
  | "refusal"
  | "sealed"
  | "human"
  | "merged"
  | "taint";

export const TONE_VARS: Record<ToneKey, string> = {
  running: "var(--running)",
  needs: "var(--needs)",
  done: "var(--done)",
  failed: "var(--failed)",
  idle: "var(--idle)",
  refusal: "var(--refusal)",
  sealed: "var(--sealed)",
  human: "var(--human)",
  merged: "var(--merged)",
  taint: "var(--taint)",
};

export const AF_SURFACE_CARD = "ds-lift-1 rounded-[var(--r-xl)] bg-[var(--s1)]";

export const AF_SURFACE_WELL = "rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--sunk)]";

export const AF_SURFACE_LIST = "ds-lift-1 overflow-hidden rounded-[var(--r-lg)] bg-[var(--s1)]";

export const AF_BTN_ACTION =
  "ds-press inline-flex items-center justify-center gap-[var(--s1_5u)] rounded-[var(--r-md)] border-0 bg-[var(--action)] px-[var(--s3u)] py-[var(--s1_5u)] text-[length:var(--t-ui)] font-semibold text-[var(--action-ink)] shadow-[var(--lift-1)] hover:bg-[color-mix(in_oklch,var(--action)_90%,var(--bg))] hover:shadow-[var(--lift-2)] disabled:cursor-not-allowed disabled:opacity-[var(--op-disabled)]";

export const AF_BTN_SECONDARY =
  "ds-press inline-flex items-center justify-center gap-[var(--s1_5u)] rounded-[var(--r-md)] border border-[var(--line-2)] bg-[var(--s2)] px-[var(--s3u)] py-[var(--s1_5u)] text-[length:var(--t-ui)] font-semibold text-foreground shadow-[inset_0_1px_0_var(--hl),var(--lift-1)] hover:bg-[var(--s3)] hover:shadow-[inset_0_1px_0_var(--hl-2),var(--lift-2)] disabled:cursor-not-allowed disabled:opacity-[var(--op-disabled)]";

export function BotFilterButton({
  active,
  className,
  ...props
}: Omit<ComponentPropsWithoutRef<"button">, "type" | "aria-pressed"> & { active: boolean }) {
  return (
    <button
      {...props}
      type="button"
      aria-pressed={active}
      className={cn(
        AF_BTN_SECONDARY,
        "px-[var(--s2_5u)] py-[var(--s1u)] aria-pressed:border-[var(--brand-accent)]",
        className,
      )}
    />
  );
}

export const AF_BTN_DANGER =
  "ds-press inline-flex items-center justify-center gap-[var(--s1_5u)] rounded-[var(--r-md)] border border-[color-mix(in_oklch,var(--failed)_38%,transparent)] bg-[color-mix(in_oklch,var(--failed)_15%,transparent)] px-[var(--s3u)] py-[var(--s1_5u)] text-[length:var(--t-ui)] font-semibold text-[var(--failed)] hover:bg-[color-mix(in_oklch,var(--failed)_22%,transparent)] disabled:cursor-not-allowed disabled:opacity-[var(--op-disabled)]";

export const AF_INPUT_CLASS =
  "rounded-[var(--r-md)] border border-[var(--line-2)] bg-[var(--sunk)] px-[var(--s2_5u)] py-[var(--s1_5u)] text-xs text-foreground placeholder:text-muted-foreground/70 focus-visible:outline-[1.5px] focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[-1.5px] disabled:opacity-[var(--op-muted)]";

export type StatusGlyphKind =
  | "queued"
  | "working"
  | "needs"
  | "blocked"
  | "paused"
  | "done"
  | "branch"
  | "merged"
  | "aborting"
  | "cancelled"
  | "idle"
  | "shield"
  | "lock"
  | "alert";

export function StatusGlyph({
  kind,
  className = "size-3.5 shrink-0",
}: {
  readonly kind: StatusGlyphKind;
  readonly className?: string;
}) {
  switch (kind) {
    case "queued":
      return (
        <svg viewBox="0 0 24 24" aria-hidden="true" className={className}>
          <path
            d="M3.6 4.6a1.5 1.5 0 0 1 1.5-1.5h8a1.5 1.5 0 0 1 1.5 1.5v8a1.5 1.5 0 0 1-1.5 1.5h-8a1.5 1.5 0 0 1-1.5-1.5zm2.6 2.6v6.9a1.5 1.5 0 0 0 1.5 1.5h6.9v2.3a1.5 1.5 0 0 1-1.5 1.5h-8a1.5 1.5 0 0 1-1.5-1.5v-8a1.5 1.5 0 0 1 1.5-1.5z"
            fill="currentColor"
            fillRule="evenodd"
          />
        </svg>
      );
    case "working":
      return (
        <svg viewBox="0 0 24 24" aria-hidden="true" className={className}>
          <path
            d="M12 2.8a9.2 9.2 0 1 0 9.2 9.2 1.4 1.4 0 0 0-2.8 0A6.4 6.4 0 1 1 12 5.6Z"
            fill="currentColor"
            fillRule="evenodd"
          />
        </svg>
      );
    case "needs":
      return (
        <svg viewBox="0 0 24 24" aria-hidden="true" className={className}>
          <path
            d="M12 2.8a9.2 9.2 0 1 0 0 18.4a9.2 9.2 0 1 0 0-18.4ZM10.75 6.6h2.5l-.45 6.6h-1.6ZM12 15.2a1.5 1.5 0 1 1 0 3 1.5 1.5 0 0 1 0-3Z"
            fill="currentColor"
            fillRule="evenodd"
          />
        </svg>
      );
    case "blocked":
      return (
        <svg viewBox="0 0 24 24" aria-hidden="true" className={className}>
          <path
            d="M12 2.8a9.2 9.2 0 1 0 0 18.4a9.2 9.2 0 1 0 0-18.4ZM6.9 10.6h10.2v2.8H6.9Z"
            fill="currentColor"
            fillRule="evenodd"
          />
        </svg>
      );
    case "paused":
      return (
        <svg viewBox="0 0 24 24" aria-hidden="true" className={className}>
          <path
            d="M7 3.4h3.2a.9.9 0 0 1 .9.9v15.4a.9.9 0 0 1-.9.9H7a.9.9 0 0 1-.9-.9V4.3a.9.9 0 0 1 .9-.9Zm6.8 0H17a.9.9 0 0 1 .9.9v15.4a.9.9 0 0 1-.9.9h-3.2a.9.9 0 0 1-.9-.9V4.3a.9.9 0 0 1 .9-.9Z"
            fill="currentColor"
            fillRule="evenodd"
          />
        </svg>
      );
    case "done":
      return (
        <svg viewBox="0 0 24 24" aria-hidden="true" className={className}>
          <path
            d="M12 2.8a9.2 9.2 0 1 0 0 18.4a9.2 9.2 0 1 0 0-18.4ZM16.9 9.0l-1.95-1.95-4.35 4.35-1.55-1.55L7.1 11.8l3.5 3.5Z"
            fill="currentColor"
            fillRule="evenodd"
          />
        </svg>
      );
    case "branch":
      return (
        <svg viewBox="0 0 24 24" aria-hidden="true" className={className}>
          <path
            d="M6.6 4.4a2.6 2.6 0 1 1 0 5.2 2.6 2.6 0 0 1 0-5.2Zm0 10a2.6 2.6 0 1 1 0 5.2 2.6 2.6 0 0 1 0-5.2Zm10.8-10a2.6 2.6 0 1 1 0 5.2 2.6 2.6 0 0 1 0-5.2Z"
            fill="currentColor"
            fillRule="evenodd"
          />
          <path
            d="M6.6 9.6v4.8M14.8 7h-5.6M17.4 9.6c0 3.2-2.6 4.8-5.6 4.8"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.75"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </svg>
      );
    case "merged":
      return (
        <svg viewBox="0 0 24 24" aria-hidden="true" className={className}>
          <path
            d="M5.2 4.2v4.3a4 4 0 0 0 4 4h5.4M5.2 19.8v-4.6"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.75"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
          <path d="M13.6 8.4l4.4 4.1-4.4 4.1Z" fill="currentColor" fillRule="evenodd" />
        </svg>
      );
    case "aborting":
      return (
        <svg viewBox="0 0 24 24" aria-hidden="true" className={className}>
          <path
            d="M12 2.8a9.2 9.2 0 1 0 0 18.4a9.2 9.2 0 1 0 0-18.4Z"
            fill="none"
            stroke="currentColor"
            strokeWidth="2.4"
            strokeLinecap="round"
            strokeDasharray="3.2 3.6"
          />
        </svg>
      );
    case "cancelled":
      return (
        <svg viewBox="0 0 24 24" aria-hidden="true" className={className}>
          <path
            d="M12 2.8a9.2 9.2 0 1 0 0 18.4a9.2 9.2 0 1 0 0-18.4ZM9.1 7.1 12 10l2.9-2.9 2 2L14 12l2.9 2.9-2 2L12 14l-2.9 2.9-2-2L10 12 7.1 9.1Z"
            fill="currentColor"
            fillRule="evenodd"
          />
        </svg>
      );
    case "shield":
      return (
        <svg viewBox="0 0 24 24" aria-hidden="true" className={className}>
          <path
            d="M12 2.8 20 6v6.4c0 4.6-3.2 8-8 9.2-4.8-1.2-8-4.6-8-9.2V6z"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.75"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </svg>
      );
    case "lock":
      return (
        <svg viewBox="0 0 24 24" aria-hidden="true" className={className}>
          <path
            d="M4.8 11.4a2 2 0 0 1 2-2h10.4a2 2 0 0 1 2 2v7.2a2 2 0 0 1-2 2H6.8a2 2 0 0 1-2-2zM8.2 9.4V7.2a3.8 3.8 0 0 1 7.6 0v2.2"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.75"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </svg>
      );
    case "alert":
      return (
        <svg viewBox="0 0 24 24" aria-hidden="true" className={className}>
          <path
            d="M12 3.2 21.4 19.8H2.6zM12 9.4v4.4"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.75"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
          <path
            d="M12 15.9a1.4 1.4 0 1 1 0 2.8 1.4 1.4 0 0 1 0-2.8Z"
            fill="currentColor"
            fillRule="evenodd"
          />
        </svg>
      );
    case "idle":
      return (
        <svg viewBox="0 0 24 24" aria-hidden="true" className={className}>
          <path
            d="M12 7.2a4.8 4.8 0 1 1 0 9.6 4.8 4.8 0 0 1 0-9.6Z"
            fill="currentColor"
            fillRule="evenodd"
          />
        </svg>
      );
  }
}

export function tonePillStyle(tone: ToneKey): CSSProperties {
  const color = TONE_VARS[tone];
  return {
    color,
    background: `color-mix(in oklch, ${color} 15%, transparent)`,
    boxShadow: `inset 0 0 0 1px color-mix(in oklch, ${color} 30%, transparent)`,
  };
}

export function toneSurfaceStyle(tone: ToneKey): CSSProperties {
  const color = TONE_VARS[tone];
  return {
    background: `color-mix(in oklch, ${color} 9%, transparent)`,
    boxShadow: `inset 0 1px 0 var(--hl), inset 0 0 0 1px color-mix(in oklch, ${color} 42%, transparent)`,
  };
}

const GLYPH_TO_DS_ICON: Record<StatusGlyphKind, DsIconName> = {
  queued: "queued",
  working: "working",
  needs: "needs",
  blocked: "blocked",
  paused: "paused",
  done: "ready",
  branch: "branch",
  merged: "merged",
  aborting: "aborting",
  cancelled: "cancelled",
  idle: "idle",
  shield: "shield",
  lock: "lock",
  alert: "warn",
};

export function ToneBadge({
  tone,
  glyph,
  children,
  className,
  testId,
  dataAttr,
}: {
  readonly tone: ToneKey;
  readonly glyph?: StatusGlyphKind;
  readonly children: ReactNode;
  readonly className?: string;
  readonly testId?: string;
  readonly dataAttr?: Record<string, string>;
}) {
  return (
    <Badge
      tone={tone}
      icon={glyph ? GLYPH_TO_DS_ICON[glyph] : undefined}
      data-testid={testId}
      {...dataAttr}
      className={cn(
        "shrink-0 gap-[var(--s1_5u)] px-[var(--s2_5u)] py-[var(--s0_5u)] text-[length:var(--t-2xs)] leading-[var(--lh-2xs)] font-semibold",
        className,
      )}
    >
      {children}
    </Badge>
  );
}
