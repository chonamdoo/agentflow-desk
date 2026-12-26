import {
  BOT_SILHOUETTE_PATHS,
  BOT_SILHOUETTES,
  type BotCharacterState,
  type BotSilhouette,
  BotCharacter as UiBotCharacter,
} from "@/components/ui/bot-character";
import { botProfile } from "@/lib/bot-profiles";

export { BOT_SILHOUETTE_PATHS, BOT_SILHOUETTES, type BotCharacterState, type BotSilhouette };

const AGENT_HUE_TOKENS: readonly string[] = [
  "var(--agent-1)",
  "var(--agent-2)",
  "var(--agent-3)",
  "var(--agent-4)",
  "var(--agent-5)",
  "var(--agent-6)",
  "var(--agent-7)",
];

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

function hashSeed(seed: string): number {
  let h = 2166136261;
  for (let i = 0; i < seed.length; i += 1) {
    h ^= seed.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return Math.abs(h);
}

export function resolveBotIdentity(seed: string): {
  silhouette: BotSilhouette;
  hue: string;
} {
  const lower = seed.toLowerCase();
  if (lower.includes("chief")) {
    return { silhouette: "shield", hue: AGENT_HUE_TOKENS[6] as string };
  }
  if (lower.includes("finance") || lower.includes("recon")) {
    return { silhouette: "drop", hue: AGENT_HUE_TOKENS[2] as string };
  }
  if (lower.includes("coder") || lower.includes("bridge")) {
    return { silhouette: "hex", hue: AGENT_HUE_TOKENS[1] as string };
  }
  if (lower.includes("shorts") || lower.includes("media") || lower.includes("producer")) {
    return { silhouette: "egg", hue: AGENT_HUE_TOKENS[3] as string };
  }
  if (lower.includes("research") || lower.includes("watch")) {
    return { silhouette: "cloud", hue: AGENT_HUE_TOKENS[5] as string };
  }
  const idx = hashSeed(seed || "agentflow-bot") % BOT_SILHOUETTES.length;
  return {
    silhouette: BOT_SILHOUETTES[idx] as BotSilhouette,
    hue: AGENT_HUE_TOKENS[idx] as string,
  };
}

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
  readonly seed: string;
  readonly state: BotCharacterState;
  readonly size?: number;
  readonly ground?: string;
  readonly silhouette?: BotSilhouette;
  readonly hue?: string;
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
  if (custom) return custom;
  const label = (bot.name ?? bot.displayName ?? "").trim();
  return label ? `${bot.botId}:${label}` : bot.botId;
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
      seed={resolveBotAvatarSeed(bot)}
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
  state,
  size = 24,
  ground = "var(--s1, var(--card))",
  silhouette,
  hue,
  showPip = true,
  decorative = false,
  className,
  testId,
}: BotCharacterProps) {
  const identity = resolveBotIdentity(seed);
  const resolvedSilhouette = silhouette ?? identity.silhouette;
  const resolvedHue = hue ?? identity.hue;

  return (
    <UiBotCharacter
      seed={seed}
      silhouette={resolvedSilhouette}
      hue={resolvedHue}
      state={state}
      size={size}
      ground={ground}
      showPip={showPip}
      label={decorative ? undefined : `AgentFlow bot — ${STATE_ARIA_LABELS[state]}`}
      className={className}
      data-testid={testId}
      data-bot-state={state}
      data-bot-silhouette={botProfile(seed) ? undefined : resolvedSilhouette}
    />
  );
}
