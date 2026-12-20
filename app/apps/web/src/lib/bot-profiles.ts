import names from "../../../../../design/ui/agentflow/assets/profiles/names.json";

const artwork = import.meta.glob<string>(
  "../../../../../design/ui/agentflow/assets/profiles/preset-*.svg",
  { import: "default", eager: true, query: "?url&no-inline" },
);

export const botProfiles = names.map((name, index) => {
  const prefix = `../../../../../design/ui/agentflow/assets/profiles/preset-${index}`;
  return {
    name,
    seed: `preset:${index}`,
    light: artwork[`${prefix}.svg`],
    dark: artwork[`${prefix}-dark.svg`],
  };
});

export function botProfile(seed: string | null | undefined) {
  return botProfiles.find((profile) => profile.seed === seed);
}
