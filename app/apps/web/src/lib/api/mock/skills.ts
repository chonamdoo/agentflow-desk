import type { AgentConfigProvider, AgentSkill, SkillVisibility } from "@codeden/contracts";
import type { AgentConfigApi } from "../feature-apis";
import { configFiles } from "./fixtures/config";

const HOME = "C:\\Users\\you";
const CLAUDE_SETTINGS = `${HOME}\\.claude\\settings.json`;
const CODEX_CONFIG = `${HOME}\\.codex\\config.toml`;

const delay = <T>(value: T, ms = 120): Promise<T> =>
  new Promise((resolve) => setTimeout(() => resolve(structuredClone(value)), ms));

type State = { value: "off" | SkillVisibility };

export function mockSkillsApi(): Pick<AgentConfigApi, "listSkills"> & {
  skills: () => AgentSkill[];
} {
  const states = new Map<string, State>([["frontend-design", { value: "name-only" }]]);
  const skills = (): AgentSkill[] =>
    configFiles
      .filter(
        (f): f is (typeof configFiles)[number] & { provider: AgentConfigProvider } =>
          f.kind === "skill" && f.provider !== "all",
      )
      .map((f) => {
        const state = states.get(f.name);
        const visibility = state && state.value !== "off" ? state.value : undefined;
        return {
          provider: f.provider,
          scope: f.scope,
          name: f.name,
          description: f.description,
          file: f,
          enabled: state?.value !== "off",
          ...(visibility ? { visibility } : {}),
          setIn: state ? (f.provider === "codex" ? CODEX_CONFIG : CLAUDE_SETTINGS) : null,
        };
      });

  return {
    skills,
    listSkills: () => delay({ skills: skills() }),
  };
}
