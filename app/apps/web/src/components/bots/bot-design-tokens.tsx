import type { CSSProperties, ReactNode } from "react";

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
  running: "var(--running, var(--status-running))",
  needs: "var(--needs, var(--status-waiting))",
  done: "var(--done, var(--status-done))",
  failed: "var(--failed, var(--status-failed))",
  idle: "var(--idle, var(--status-idle))",
  refusal: "var(--refusal, oklch(0.705 0.050 250))",
  sealed: "var(--sealed, oklch(0.720 0.170 278))",
  human: "var(--human, oklch(0.735 0.145 212))",
  merged: "var(--merged, oklch(0.745 0.140 302))",
  taint: "var(--taint, oklch(0.715 0.180 332))",
};

export const AF_SURFACE_CARD =
  "rounded-[16px] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),0_1px_2px_oklch(0_0_0/22%)]";

export const AF_SURFACE_WELL =
  "rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))]";

export const AF_SURFACE_LIST =
  "overflow-hidden rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%))]";

export const AF_BTN_ACTION =
  "inline-flex items-center justify-center gap-1.5 rounded-[9px] border-0 bg-[var(--action,var(--foreground))] px-3 py-1.5 text-[12px] font-semibold text-[var(--action-ink,var(--background))] shadow-[0_1px_2px_oklch(0_0_0/30%)] transition-opacity hover:opacity-90 disabled:cursor-not-allowed disabled:opacity-40";

export const AF_BTN_SECONDARY =
  "inline-flex items-center justify-center gap-1.5 rounded-[9px] border border-[var(--line-2,var(--input))] bg-[var(--s2,var(--secondary))] px-3 py-1.5 text-[12px] font-semibold text-foreground shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%))] transition-colors hover:bg-[var(--s3,var(--accent))] disabled:cursor-not-allowed disabled:opacity-40";

export const AF_BTN_DANGER =
  "inline-flex items-center justify-center gap-1.5 rounded-[9px] border border-[color-mix(in_oklch,var(--failed,var(--status-failed))_38%,transparent)] bg-[color-mix(in_oklch,var(--failed,var(--status-failed))_14%,transparent)] px-3 py-1.5 text-[12px] font-semibold text-[var(--failed,var(--status-failed))] transition-colors hover:bg-[color-mix(in_oklch,var(--failed,var(--status-failed))_22%,transparent)] disabled:cursor-not-allowed disabled:opacity-40";

export const AF_INPUT_CLASS =
  "rounded-[9px] border border-[var(--line-2,var(--input))] bg-[var(--sunk,var(--panel))] px-2.5 py-1.5 text-xs text-foreground placeholder:text-muted-foreground/70 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--ring)] disabled:opacity-45";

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
    boxShadow: `inset 0 1px 0 var(--hl, oklch(1 0 0 / 7%)), inset 0 0 0 1px color-mix(in oklch, ${color} 42%, transparent)`,
  };
}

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
    <span
      data-testid={testId}
      {...dataAttr}
      style={tonePillStyle(tone)}
      className={`inline-flex shrink-0 items-center gap-1.5 rounded-full px-2.5 py-0.5 text-[11px] leading-[15px] font-semibold whitespace-nowrap ${className ?? ""}`}
    >
      {glyph ? <StatusGlyph kind={glyph} className="size-3 shrink-0" /> : null}
      <span>{children}</span>
    </span>
  );
}
