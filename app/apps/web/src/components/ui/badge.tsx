import { cn } from "cn";
import type * as React from "react";
import { DsIcon, type DsIconName } from "@/components/ui/ds-icon";

export type DsStatusTone =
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

export type CardState =
  | "QUEUED"
  | "WORKING"
  | "NEEDS_YOU"
  | "BLOCKED"
  | "PAUSED"
  | "READY_TO_MERGE"
  | "PR_OPEN"
  | "MERGED"
  | "ABORTING"
  | "CANCELLED"
  | "IDLE";

export type WaitingKind = "human" | "provider_backoff" | "ci" | "controller" | "none";

export const CARD_STATE_SPEC: Readonly<
  Record<
    CardState,
    {
      tone: DsStatusTone;
      icon: DsIconName;
      labelKo: string;
      labelEn: string;
    }
  >
> = {
  QUEUED: { tone: "idle", icon: "queued", labelKo: "대기 중", labelEn: "Queued" },
  WORKING: { tone: "running", icon: "working", labelKo: "실행 중", labelEn: "Working" },
  NEEDS_YOU: { tone: "needs", icon: "needs", labelKo: "사람 승인", labelEn: "Needs you" },
  BLOCKED: { tone: "failed", icon: "blocked", labelKo: "막힘", labelEn: "Blocked" },
  PAUSED: { tone: "idle", icon: "paused", labelKo: "일시정지", labelEn: "Paused" },
  READY_TO_MERGE: { tone: "done", icon: "ready", labelKo: "머지 준비", labelEn: "Ready to merge" },
  PR_OPEN: { tone: "human", icon: "pr", labelKo: "PR 열림", labelEn: "PR open" },
  MERGED: { tone: "merged", icon: "merged", labelKo: "머지됨", labelEn: "Merged" },
  ABORTING: {
    tone: "refusal",
    icon: "aborting",
    labelKo: "중단 처리 중",
    labelEn: "Aborting",
  },
  CANCELLED: { tone: "idle", icon: "cancelled", labelKo: "취소됨", labelEn: "Cancelled" },
  IDLE: { tone: "idle", icon: "idle", labelKo: "쉬는 중", labelEn: "Idle" },
};

export const WAITING_KIND_SPEC: Readonly<
  Record<
    WaitingKind,
    {
      tone: DsStatusTone;
      icon: DsIconName;
      labelKo: string;
      labelEn: string;
    }
  >
> = {
  human: { tone: "needs", icon: "needs", labelKo: "사람", labelEn: "Human" },
  provider_backoff: {
    tone: "running",
    icon: "backoff",
    labelKo: "프로바이더 한도",
    labelEn: "Provider backoff",
  },
  ci: { tone: "running", icon: "ci", labelKo: "CI", labelEn: "CI" },
  controller: { tone: "refusal", icon: "controller", labelKo: "컨트롤러", labelEn: "Controller" },
  none: { tone: "idle", icon: "idle", labelKo: "없음", labelEn: "None" },
};

export interface BadgeProps extends React.ComponentProps<"span"> {
  tone?: DsStatusTone;
  plain?: boolean;
  icon?: DsIconName;
}

export function Badge({
  tone = "idle",
  plain = false,
  icon,
  className,
  style,
  children,
  ...props
}: BadgeProps) {
  return (
    <span
      data-slot="badge"
      data-tone={tone}
      className={cn("badge", plain && "plain", className)}
      style={{ "--tone": `var(--${tone})`, ...style } as React.CSSProperties}
      {...props}
    >
      {icon && <DsIcon name={icon} />}
      <span>{children}</span>
    </span>
  );
}

export interface CardStateBadgeProps extends Omit<BadgeProps, "tone" | "icon" | "children"> {
  state: CardState;
  label?: React.ReactNode;
  locale?: "ko" | "en";
}

export function CardStateBadge({
  state,
  label,
  locale = "ko",
  className,
  ...props
}: CardStateBadgeProps) {
  const spec = CARD_STATE_SPEC[state];
  return (
    <Badge
      data-card-state={state}
      tone={spec.tone}
      icon={spec.icon}
      className={className}
      {...props}
    >
      {label ?? (locale === "en" ? spec.labelEn : spec.labelKo)}
    </Badge>
  );
}

export interface ChipProps extends React.ComponentProps<"span"> {
  tone?: DsStatusTone;
  icon?: DsIconName;
}

export function Chip({ tone, icon, className, style, children, ...props }: ChipProps) {
  return (
    <span
      data-slot="chip"
      data-tone={tone}
      className={cn("chip", className)}
      style={tone ? ({ "--tone": `var(--${tone})`, ...style } as React.CSSProperties) : style}
      {...props}
    >
      {icon && <DsIcon name={icon} />}
      <span>{children}</span>
    </span>
  );
}

export interface FilterChipProps extends React.ComponentProps<"button"> {
  pressed?: boolean;
  tone?: DsStatusTone;
  icon?: DsIconName;
}

export function FilterChip({
  pressed = false,
  tone,
  icon,
  className,
  style,
  children,
  type = "button",
  ...props
}: FilterChipProps) {
  return (
    <button
      type={type}
      data-slot="filter-chip"
      data-tone={!pressed ? tone : undefined}
      aria-pressed={pressed}
      className={cn("chip ds-press", className)}
      style={
        !pressed && tone ? ({ "--tone": `var(--${tone})`, ...style } as React.CSSProperties) : style
      }
      {...props}
    >
      {icon && <DsIcon name={icon} />}
      <span>{children}</span>
    </button>
  );
}

export interface WaitingKindChipProps extends Omit<ChipProps, "tone" | "icon" | "children"> {
  kind: WaitingKind;
  resumeAt?: string;
  locale?: "ko" | "en";
}

export function WaitingKindChip({
  kind,
  resumeAt,
  locale = "ko",
  className,
  ...props
}: WaitingKindChipProps) {
  const spec = WAITING_KIND_SPEC[kind];
  const label = locale === "en" ? spec.labelEn : spec.labelKo;
  return (
    <Chip
      data-waiting-kind={kind}
      tone={spec.tone}
      icon={spec.icon}
      className={className}
      {...props}
    >
      <span className="inline-flex items-center gap-1.5">
        <span>{label}</span>
        {resumeAt && (
          <span className="mono text-fg3">
            {locale === "en" ? `resumes ${resumeAt}` : `${resumeAt} 재개`}
          </span>
        )}
      </span>
    </Chip>
  );
}
