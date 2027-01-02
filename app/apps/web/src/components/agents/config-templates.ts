import type {
  AgentConfigLocator,
  AgentConfigScope,
  SnapshotProviderDescriptor,
  SubagentFormat,
} from "@codeden/contracts";

export type NewConfigKind = "skill" | "subagent";

export type NewConfigProviderDescriptor = Pick<
  SnapshotProviderDescriptor,
  "id" | "skillsDir" | "projectSkillsDir" | "subagentDir" | "subagentFormat"
>;

export function supportsNewConfig(
  kind: NewConfigKind,
  descriptor: NewConfigProviderDescriptor | undefined,
  scope: Exclude<AgentConfigScope, "local">,
): boolean {
  if (!descriptor) return false;
  if (kind === "skill") {
    const dir = scope === "user" ? descriptor.skillsDir : descriptor.projectSkillsDir;
    return typeof dir === "string" && dir.length > 0;
  }
  return (
    typeof descriptor.subagentDir === "string" &&
    descriptor.subagentDir.length > 0 &&
    (descriptor.subagentFormat === "markdown_frontmatter" || descriptor.subagentFormat === "toml")
  );
}

export function unsupportedNewConfigReason(
  kind: NewConfigKind,
  descriptor: NewConfigProviderDescriptor | undefined,
  scope: Exclude<AgentConfigScope, "local">,
  displayName: string,
  lang: "ko" | "en",
): string | null {
  if (supportsNewConfig(kind, descriptor, scope)) return null;
  if (kind === "skill") {
    if (lang === "ko") {
      return scope === "project"
        ? `${displayName}: 이 범위(프로젝트)의 스킬 폴더를 지원하지 않아요.`
        : `${displayName}: 사용자 스킬 폴더를 지원하지 않아요.`;
    }
    return scope === "project"
      ? `${displayName}: doesn't declare a project skills folder.`
      : `${displayName}: doesn't declare a user skills folder.`;
  }
  if (lang === "ko") {
    return `${displayName}: 서브에이전트 파일 형식을 지원하지 않아요.`;
  }
  return `${displayName}: doesn't support subagent config files.`;
}

export function newConfigLocation(
  kind: NewConfigKind,
  descriptor: NewConfigProviderDescriptor | undefined,
  scope: Exclude<AgentConfigScope, "local">,
  name: string,
  projectId: string | null,
): AgentConfigLocator | null {
  if (!descriptor) return null;
  const root = scope === "user" ? "home" : "project";
  const projectPart = root === "project" ? { projectId: projectId ?? undefined } : {};
  if (kind === "skill") {
    const dir = scope === "user" ? descriptor.skillsDir : descriptor.projectSkillsDir;
    if (!dir) return null;
    return { root, ...projectPart, path: `${dir}/${name}/SKILL.md` };
  }
  const dir = descriptor.subagentDir;
  const format = descriptor.subagentFormat;
  if (!dir || !format || format === "none") return null;
  const ext = format === "markdown_frontmatter" ? "md" : "toml";
  return { root, ...projectPart, path: `${dir}/${name}.${ext}` };
}

export function newConfigTemplate(
  kind: NewConfigKind,
  format: SubagentFormat | undefined,
  name: string,
  description: string,
): string {
  const desc = description.trim() || `What ${name} does and when to use it`;
  if (kind === "skill") {
    return `---\nname: ${name}\ndescription: ${desc}\n---\n\n# ${name}\n\nSteps the agent should follow when this skill applies.\n`;
  }
  if (format === "markdown_frontmatter") {
    return `---\nname: ${name}\ndescription: ${desc}\ntools: Read, Grep, Glob\n---\n\nYou are ${name}. Describe how this subagent works and what it returns.\n`;
  }
  if (format === "toml") {
    return `name = "${name}"\ndescription = "${desc.replaceAll('"', '\\"')}"\ndeveloper_instructions = """\nDescribe how this agent works and what it returns.\n"""\n`;
  }
  return "";
}

export const CONFIG_NAME = /^[a-z0-9][a-z0-9_-]{0,63}$/i;
