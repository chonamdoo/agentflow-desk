import { isAlias, isMap, isPair, isScalar, isSeq, parseDocument } from "yaml";

export interface OpenBotSkillYamlEntry {
  readonly slug: string;
  readonly title: string;
  readonly summary: string;
  readonly instructions: string;
  readonly tools: readonly string[];
}

export interface OpenBotAgentYamlEntry {
  readonly id: string;
  readonly name: string;
  readonly title: string;
  readonly roleDescription: string;
  readonly systemPrompt: string;
  readonly skills: readonly string[];
  readonly unknownKeys: readonly string[];
  readonly strippedModel: boolean;
  readonly forcedAutonomy: boolean;
}

export interface ParsedOpenBotYamlBundle {
  readonly agents: readonly OpenBotAgentYamlEntry[];
  readonly skillsBySlug: ReadonlyMap<string, OpenBotSkillYamlEntry>;
  readonly topUnknownKeys: readonly string[];
  readonly isMultiAgentFile: boolean;
}

const KNOWN_AGENT_KEYS = new Set([
  "id",
  "name",
  "title",
  "role_description",
  "roleDescription",
  "description",
  "summary",
  "avatar_seed",
  "type",
  "system_prompt",
  "systemPrompt",
  "instructions",
  "skills",
  "model",
  "provider",
  "autonomyLevel",
  "autonomy_level",
  "channels",
]);

export class OpenBotYamlError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "OpenBotYamlError";
  }
}

function assertSafeYamlSyntax(text: string): void {
  if (text.includes("\0")) {
    throw new OpenBotYamlError("NUL byte forbidden in YAML");
  }
  const lines = text.split(/\r?\n/);
  for (const line of lines) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith("#")) continue;
    if (/^\s*<<\s*:/.test(line)) {
      throw new OpenBotYamlError("YAML merge keys are forbidden");
    }
    if (/(?:^|\s)[&*][A-Za-z0-9_-]+/.test(trimmed)) {
      throw new OpenBotYamlError("YAML anchors and aliases are forbidden");
    }
    if (/(?:^|\s)![A-Za-z0-9_!/:.-]+/.test(trimmed)) {
      throw new OpenBotYamlError("YAML tags are forbidden");
    }
  }
}

function assertSafeYamlAst(node: unknown, depth: number): void {
  if (depth > 16) {
    throw new OpenBotYamlError("YAML nesting depth exceeds limit");
  }
  if (!node || typeof node !== "object") return;
  if (isAlias(node)) {
    throw new OpenBotYamlError("YAML aliases are forbidden");
  }
  if (isScalar(node)) {
    if (node.tag && !node.tag.startsWith("tag:yaml.org,2002:")) {
      throw new OpenBotYamlError(`Forbidden YAML tag '${node.tag}'`);
    }
    return;
  }
  if (isSeq(node)) {
    if (node.tag && !node.tag.startsWith("tag:yaml.org,2002:")) {
      throw new OpenBotYamlError(`Forbidden YAML tag '${node.tag}'`);
    }
    for (const item of node.items) {
      assertSafeYamlAst(item, depth + 1);
    }
    return;
  }
  if (isMap(node)) {
    if (node.tag && !node.tag.startsWith("tag:yaml.org,2002:")) {
      throw new OpenBotYamlError(`Forbidden YAML tag '${node.tag}'`);
    }
    for (const item of node.items) {
      if (isPair(item)) {
        const keyVal = isScalar(item.key) ? String(item.key.value ?? "") : "";
        if (keyVal === "<<") {
          throw new OpenBotYamlError("YAML merge key is forbidden");
        }
        assertSafeYamlAst(item.key, depth + 1);
        assertSafeYamlAst(item.value, depth + 1);
      }
    }
  }
}

function parseSafeYamlDocument(yamlText: string): Record<string, unknown> {
  assertSafeYamlSyntax(yamlText);
  const doc = parseDocument(yamlText, {
    merge: false,
    uniqueKeys: true,
    strict: true,
  });
  if (doc.errors.length > 0) {
    throw new OpenBotYamlError(doc.errors[0]?.message ?? "Invalid YAML");
  }
  assertSafeYamlAst(doc.contents, 0);
  const value: unknown = doc.toJS({ maxAliasCount: 0 });
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    throw new OpenBotYamlError("YAML root must be a mapping object");
  }
  return value as Record<string, unknown>;
}

function readStringField(obj: Record<string, unknown>, keys: readonly string[]): string {
  for (const key of keys) {
    const val = obj[key];
    if (typeof val === "string" && val.trim().length > 0) {
      return val.trim();
    }
  }
  return "";
}

function readStringArrayField(obj: Record<string, unknown>, keys: readonly string[]): string[] {
  for (const key of keys) {
    const val = obj[key];
    if (Array.isArray(val)) {
      return val.filter(
        (item): item is string => typeof item === "string" && item.trim().length > 0,
      );
    }
  }
  return [];
}

function parseAgentObject(
  raw: Record<string, unknown>,
  fallbackIdx: number,
): OpenBotAgentYamlEntry {
  const unknownKeys: string[] = [];
  for (const key of Object.keys(raw)) {
    if (!KNOWN_AGENT_KEYS.has(key)) {
      unknownKeys.push(key);
    }
  }
  const id = readStringField(raw, ["id", "name"]) || `imported-bot-${fallbackIdx + 1}`;
  const name = readStringField(raw, ["name", "title", "id"]) || id;
  const title = readStringField(raw, ["title", "name", "id"]) || name;
  const roleDescription =
    readStringField(raw, ["role_description", "roleDescription", "description", "summary"]) ||
    title;
  const systemPrompt = readStringField(raw, ["system_prompt", "systemPrompt", "instructions"]);
  const skills = readStringArrayField(raw, ["skills"]);
  const strippedModel = raw.model !== undefined || raw.provider !== undefined;
  const forcedAutonomy = raw.autonomyLevel !== undefined || raw.autonomy_level !== undefined;
  return {
    id,
    name,
    title,
    roleDescription,
    systemPrompt,
    skills,
    unknownKeys,
    strippedModel,
    forcedAutonomy,
  };
}

function parseSkillsList(rawSkills: unknown, out: Map<string, OpenBotSkillYamlEntry>): void {
  if (!Array.isArray(rawSkills)) return;
  for (const item of rawSkills) {
    if (typeof item !== "object" || item === null || Array.isArray(item)) continue;
    const obj = item as Record<string, unknown>;
    const slug = readStringField(obj, ["slug", "id", "name"]);
    if (!slug) continue;
    const title = readStringField(obj, ["title", "name"]) || slug;
    const summary = readStringField(obj, ["summary", "description"]) || title;
    const instructions = readStringField(obj, ["instructions"]);
    const tools = readStringArrayField(obj, ["tools"]);
    out.set(slug, { slug, title, summary, instructions, tools });
  }
}

export function parseOpenBotYamlBundle(
  yamlDocs: ReadonlyArray<{ readonly relPath: string; readonly text: string }>,
): ParsedOpenBotYamlBundle {
  const agents: OpenBotAgentYamlEntry[] = [];
  const skillsBySlug = new Map<string, OpenBotSkillYamlEntry>();
  const topUnknownKeys: string[] = [];
  let isMultiAgentFile = false;

  for (const doc of yamlDocs) {
    const parsed = parseSafeYamlDocument(doc.text);
    const baseName = doc.relPath.toLowerCase().split("/").pop() ?? "";

    if (
      Array.isArray(parsed.skills) &&
      (baseName === "skills.yaml" || baseName === "skills.yml" || !parsed.agents)
    ) {
      parseSkillsList(parsed.skills, skillsBySlug);
      if (baseName === "skills.yaml" || baseName === "skills.yml") {
        continue;
      }
    }

    if (Array.isArray(parsed.agents)) {
      isMultiAgentFile = true;
      for (let i = 0; i < parsed.agents.length; i += 1) {
        const entry = parsed.agents[i];
        if (typeof entry !== "object" || entry === null || Array.isArray(entry)) {
          throw new OpenBotYamlError(`agents[${i}] must be a mapping object`);
        }
        agents.push(parseAgentObject(entry as Record<string, unknown>, i));
      }
      for (const k of Object.keys(parsed)) {
        if (k !== "agents" && k !== "skills") {
          topUnknownKeys.push(k);
        }
      }
      continue;
    }

    agents.push(parseAgentObject(parsed, agents.length));
  }

  if (agents.length === 0) {
    throw new OpenBotYamlError("No bot definitions found in YAML bundle");
  }

  return {
    agents,
    skillsBySlug,
    topUnknownKeys,
    isMultiAgentFile,
  };
}
