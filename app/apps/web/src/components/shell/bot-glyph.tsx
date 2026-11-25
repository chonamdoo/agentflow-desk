import {
  BotCharacter,
  type BotCharacterState,
  type BotSilhouette as CanonicalBotSilhouette,
} from "@/components/ui/bot-character";

export type BotSilhouette = "circle" | "hex" | "shield" | "drop" | "egg" | "cloud" | "triangle";
export type BotEyeState = "working" | "needs" | "idle" | "done" | "failed" | "human";

const SILHOUETTE_MAP: Record<BotSilhouette, CanonicalBotSilhouette> = {
  circle: "circle",
  hex: "hex",
  shield: "shield",
  drop: "drop",
  egg: "egg",
  cloud: "cloud",
  triangle: "tri",
};

const STATE_MAP: Record<BotEyeState, BotCharacterState> = {
  working: "WORKING",
  needs: "NEEDS_YOU",
  idle: "IDLE",
  done: "READY_TO_MERGE",
  failed: "BLOCKED",
  human: "HUMAN_CONTROL",
};

export function BotGlyph({
  silhouette = "circle",
  eyeState = "working",
  hue = "var(--agent-1)",
  ground = "var(--s1)",
  size = 32,
  showPip = false,
  className,
}: {
  silhouette?: BotSilhouette;
  eyeState?: BotEyeState;
  hue?: string;
  ground?: string;
  size?: number;
  showPip?: boolean;
  className?: string;
}) {
  return (
    <BotCharacter
      silhouette={SILHOUETTE_MAP[silhouette]}
      state={STATE_MAP[eyeState]}
      hue={hue}
      ground={ground}
      size={size}
      showPip={showPip}
      className={className}
    />
  );
}
