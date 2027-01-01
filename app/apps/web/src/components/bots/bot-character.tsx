import {
  type BotCharacterState,
  BotCharacter as UiBotCharacter,
} from "@/components/ui/bot-character";

export type { BotCharacterState };

const STATE_ARIA_LABELS: Record<BotCharacterState, string> = {
  WORKING: "working",
  NEEDS_YOU: "needs you",
  BLOCKED: "blocked",
  HUMAN_CONTROL: "human control — bot observation blocked",
  PAUSED: "paused",
  READY_TO_MERGE: "ready to merge",
  CANCELLED: "cancelled",
  ESTOPPED: "emergency stopped",
  IDLE: "idle",
};

export function deriveBotCharacterState(
  status?: string,
  computerState?: string,
): BotCharacterState {
  if (computerState === "human_control") return "HUMAN_CONTROL";
  if (computerState === "wall_wait") return "NEEDS_YOU";
  if (status === "estopped") return "ESTOPPED";
  if (status === "blocked") return "BLOCKED";
  if (status === "paused") return "PAUSED";
  if (status === "waiting") return "NEEDS_YOU";
  if (
    status === "thinking" ||
    status === "browsing" ||
    status === "delegating" ||
    computerState === "bot_control"
  ) {
    return "WORKING";
  }
  return "IDLE";
}

export interface BotCharacterProps {
  readonly seed?: string | null;
  readonly fallbackKey?: string;
  readonly state: BotCharacterState;
  readonly size?: number;
  readonly ground?: string;
  readonly showPip?: boolean;
  readonly decorative?: boolean;
  readonly className?: string;
  readonly testId?: string;
}

export interface BotFaceSource {
  readonly botId: string;
  readonly name?: string | null;
  readonly displayName?: string | null;
  readonly avatarSeed?: string | null;
}

export function resolveBotAvatarSeed(bot: BotFaceSource): string {
  const custom = bot.avatarSeed?.trim();
  return custom || bot.botId;
}

export interface BotAvatarProps {
  readonly bot: BotFaceSource;
  readonly state: BotCharacterState;
  readonly size?: number;
  readonly ground?: string;
  readonly showPip?: boolean;
  readonly decorative?: boolean;
  readonly className?: string;
  readonly testId?: string;
}

export function BotAvatar({
  bot,
  state,
  size = 24,
  ground = "var(--s1, var(--card))",
  showPip = true,
  decorative = false,
  className,
  testId,
}: BotAvatarProps) {
  return (
    <BotCharacter
      seed={bot.avatarSeed}
      fallbackKey={bot.botId}
      state={state}
      size={size}
      ground={ground}
      showPip={showPip}
      decorative={decorative}
      className={className}
      testId={testId}
    />
  );
}

export function BotCharacter({
  seed,
  fallbackKey,
  state,
  size = 24,
  ground = "var(--s1, var(--card))",
  showPip = true,
  decorative = false,
  className,
  testId,
}: BotCharacterProps) {
  return (
    <UiBotCharacter
      seed={seed}
      fallbackKey={fallbackKey}
      state={state}
      size={size}
      ground={ground}
      showPip={showPip}
      label={decorative ? undefined : `Nara bot — ${STATE_ARIA_LABELS[state]}`}
      className={className}
      data-testid={testId}
      data-bot-state={state}
    />
  );
}
