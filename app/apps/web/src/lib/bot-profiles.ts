import names from "../../../../../design/ui/agentflow/assets/profiles/names.json";

const artwork = import.meta.glob<string>(
  "../../../../../design/ui/agentflow/assets/profiles/preset-*.svg",
  { import: "default", eager: true, query: "?url&no-inline" },
);

const FNV1A_64_OFFSET = 0xcbf29ce484222325n;
const FNV1A_64_PRIME = 0x100000001b3n;
const MASK_64 = 0xffffffffffffffffn;
const PRESET_SEED_PREFIX = "preset:";
const PRESET_INDEX_RE = /^\+?\d+$/;
const textEncoder = new TextEncoder();

const BOT_PROFILE_PALETTE_LEN = 7;

export const botProfiles = names.map((name, index) => {
  const prefix = `../../../../../design/ui/agentflow/assets/profiles/preset-${index}`;
  return {
    name,
    seed: `${PRESET_SEED_PREFIX}${index}`,
    light: artwork[`${prefix}.svg`],
    dark: artwork[`${prefix}-dark.svg`],
  };
});

function fnv1a64(input: string): bigint {
  let hash = FNV1A_64_OFFSET;
  for (const byte of textEncoder.encode(input)) {
    hash ^= BigInt(byte);
    hash = (hash * FNV1A_64_PRIME) & MASK_64;
  }
  return hash;
}

function fallbackPresetIndex(
  fallbackKey: string,
  paletteLen = BOT_PROFILE_PALETTE_LEN,
): number {
  if (paletteLen <= 0) return 0;
  return Number(fnv1a64(fallbackKey) % BigInt(paletteLen));
}

function resolveBotPresetIndex(
  avatarSeed: string | null | undefined,
  fallbackKey: string,
  paletteLen = BOT_PROFILE_PALETTE_LEN,
): number {
  const len = Math.max(1, paletteLen);
  const trimmed = avatarSeed?.trim() ?? "";
  if (trimmed.startsWith(PRESET_SEED_PREFIX)) {
    const rawIndex = trimmed.slice(PRESET_SEED_PREFIX.length).trim();
    if (PRESET_INDEX_RE.test(rawIndex)) {
      const parsed = BigInt(rawIndex);
      if (parsed <= MASK_64) {
        return Number(parsed < BigInt(botProfiles.length) ? parsed : parsed % BigInt(len));
      }
    }
  }
  return fallbackPresetIndex(fallbackKey, len);
}

export function botProfile(seed: string | null | undefined) {
  return botProfiles.find((profile) => profile.seed === seed);
}

export function resolveBotProfile(
  avatarSeed: string | null | undefined,
  fallbackKey = "",
  paletteLen = BOT_PROFILE_PALETTE_LEN,
) {
  const idx = resolveBotPresetIndex(avatarSeed, fallbackKey, paletteLen);
  const profile = botProfiles[idx % botProfiles.length] ?? botProfiles[0];
  if (!profile) {
    throw new Error("bot profiles missing");
  }
  return profile;
}
