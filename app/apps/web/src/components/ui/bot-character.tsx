import { cn } from "cn";
import type * as React from "react";
import { resolveBotProfile } from "@/lib/bot-profiles";

export type BotCharacterState =
  | "WORKING"
  | "NEEDS_YOU"
  | "BLOCKED"
  | "HUMAN_CONTROL"
  | "PAUSED"
  | "READY_TO_MERGE"
  | "CANCELLED"
  | "ESTOPPED"
  | "IDLE";

export type BotGroundToken = "bg" | "s1" | "s2" | "s3" | "sunk" | "ember" | "fg";

export const BOT_STATE_META: Readonly<
  Record<BotCharacterState, { pip: string; labelKo: string; labelEn: string }>
> = {
  WORKING: { pip: "var(--running)", labelKo: "실행 중", labelEn: "Working" },
  NEEDS_YOU: { pip: "var(--needs)", labelKo: "확인 필요", labelEn: "Needs you" },
  BLOCKED: { pip: "var(--failed)", labelKo: "막힘", labelEn: "Blocked" },
  HUMAN_CONTROL: {
    pip: "var(--human)",
    labelKo: "사람이 조작 중 · 봇 관측 차단",
    labelEn: "Human control",
  },
  PAUSED: { pip: "var(--idle)", labelKo: "멈춤", labelEn: "Paused" },
  READY_TO_MERGE: { pip: "var(--done)", labelKo: "머지 준비", labelEn: "Ready to merge" },
  CANCELLED: { pip: "var(--idle)", labelKo: "종료됨", labelEn: "Cancelled" },
  ESTOPPED: { pip: "var(--failed)", labelKo: "전체 봇 멈춤", labelEn: "E-Stopped" },
  IDLE: { pip: "var(--idle)", labelKo: "쉬는 중", labelEn: "Idle" },
};

export interface BotCharacterProps extends Omit<React.ComponentProps<"span">, "children"> {
  seed?: string | null;
  fallbackKey?: string;
  state?: BotCharacterState;
  size?: number;
  ground?: BotGroundToken | (string & {});
  showPip?: boolean;
  label?: string;
}

export function BotCharacter({
  seed,
  fallbackKey,
  state = "WORKING",
  size = 32,
  ground = "s1",
  showPip = true,
  label,
  className,
  style,
  ...props
}: BotCharacterProps) {
  const profile = resolveBotProfile(seed, fallbackKey ?? seed ?? "");
  const resolvedGround =
    ground === "bg" ||
    ground === "s1" ||
    ground === "s2" ||
    ground === "s3" ||
    ground === "sunk" ||
    ground === "ember" ||
    ground === "fg"
      ? `var(--${ground})`
      : ground;
  const meta = BOT_STATE_META[state];
  const compact = size <= 22;
  const decorative = label === undefined;
  const notchRadius = compact ? 23 : 20;
  const pipRadius = compact ? 16 : 13;

  const inner = (
    <svg
      viewBox="0 0 100 100"
      aria-hidden="true"
      overflow="visible"
      focusable="false"
      data-master={compact ? "small" : "standard"}
    >
      <image href={profile.light} width="100" height="100" className="dark:hidden" />
      <image href={profile.dark} width="100" height="100" className="hidden dark:inline" />
      {showPip && (
        <>
          <circle className="af-bot-notch" cx="78" cy="78" r={notchRadius} />
          <circle
            data-slot="bot-character-pip"
            className="af-bot-pip"
            cx="78"
            cy="78"
            r={pipRadius}
          />
        </>
      )}
    </svg>
  );

  const sharedStyle = {
    "--af-bot-size": `${size}px`,
    "--af-bot-ground": resolvedGround,
    "--pip": meta.pip,
    ...style,
  } as React.CSSProperties;

  if (!decorative) {
    return (
      <span
        data-slot="bot-character"
        data-state={state}
        data-preset={profile.seed}
        data-compact={compact ? "true" : undefined}
        role="img"
        aria-label={label}
        className={cn("af-bot", className)}
        style={sharedStyle}
        {...props}
      >
        {inner}
      </span>
    );
  }

  return (
    <span
      data-slot="bot-character"
      data-state={state}
      data-preset={profile.seed}
      data-compact={compact ? "true" : undefined}
      aria-hidden="true"
      className={cn("af-bot", className)}
      style={sharedStyle}
      {...props}
    >
      {inner}
    </span>
  );
}
