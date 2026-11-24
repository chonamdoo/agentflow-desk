import {
  P45_SKILL_LIMITS,
  type SkillFrontmatterMetadata,
  SkillFrontmatterMetadataSchema,
} from "../../../../../packages/contracts/src/p45-skills";

export class SkillFrontmatterError extends Error {
  readonly code:
    | "E_SKILL_ENCODING"
    | "E_FRONTMATTER_MISSING"
    | "E_FRONTMATTER_OVERSIZE"
    | "E_FRONTMATTER_UNSAFE_YAML"
    | "E_FRONTMATTER_SCHEMA"
    | "E_INSTRUCTIONS_EMPTY"
    | "E_INSTRUCTIONS_OVERSIZE";

  constructor(
    code:
      | "E_SKILL_ENCODING"
      | "E_FRONTMATTER_MISSING"
      | "E_FRONTMATTER_OVERSIZE"
      | "E_FRONTMATTER_UNSAFE_YAML"
      | "E_FRONTMATTER_SCHEMA"
      | "E_INSTRUCTIONS_EMPTY"
      | "E_INSTRUCTIONS_OVERSIZE",
    message: string,
  ) {
    super(message);
    this.name = "SkillFrontmatterError";
    this.code = code;
  }
}

export interface ParsedSkillDocument {
  readonly metadata: SkillFrontmatterMetadata;
  readonly instructionsMd: string;
  readonly frontmatterBytes: number;
  readonly instructionsBytes: number;
  readonly unknownKeys: readonly string[];
  readonly strippedHiddenUnicodeCount: number;
}

const BIDI_AND_HIDDEN_RE = /[\u200B-\u200F\u202A-\u202E\u2060-\u2069\uFEFF]/g;

export function stripHiddenUnicode(input: string): {
  readonly cleaned: string;
  readonly removedCount: number;
} {
  let removedCount = 0;
  const cleaned = input.replace(BIDI_AND_HIDDEN_RE, () => {
    removedCount += 1;
    return "";
  });
  return { cleaned, removedCount };
}

export function assertPlainUtf8Text(bytes: Buffer | Uint8Array): string {
  const buf = Buffer.isBuffer(bytes) ? bytes : Buffer.from(bytes);
  if (buf.length >= 3 && buf[0] === 0xef && buf[1] === 0xbb && buf[2] === 0xbf) {
    throw new SkillFrontmatterError("E_SKILL_ENCODING", "UTF-8 BOM is forbidden in SKILL.md");
  }
  if (buf.includes(0)) {
    throw new SkillFrontmatterError("E_SKILL_ENCODING", "NUL byte is forbidden in SKILL.md");
  }
  const decoder = new TextDecoder("utf-8", { fatal: true });
  try {
    return decoder.decode(buf);
  } catch {
    throw new SkillFrontmatterError("E_SKILL_ENCODING", "Invalid UTF-8 byte sequence in SKILL.md");
  }
}

function stripScalarQuotes(raw: string): string {
  const trimmed = raw.trim();
  if (
    (trimmed.startsWith('"') && trimmed.endsWith('"') && trimmed.length >= 2) ||
    (trimmed.startsWith("'") && trimmed.endsWith("'") && trimmed.length >= 2)
  ) {
    return trimmed.slice(1, -1);
  }
  return trimmed;
}

function assertSafeYamlLine(line: string): void {
  const trimmed = line.trim();
  if (trimmed.length === 0) return;
  if (/(?:^|\s)[&*][A-Za-z0-9_-]+/.test(trimmed)) {
    throw new SkillFrontmatterError(
      "E_FRONTMATTER_UNSAFE_YAML",
      "YAML anchors and aliases are forbidden",
    );
  }
  if (/(?:^|\s)![A-Za-z0-9_!/:.-]+/.test(trimmed)) {
    throw new SkillFrontmatterError("E_FRONTMATTER_UNSAFE_YAML", "YAML tags are forbidden");
  }
  if (/^<<\s*:/.test(trimmed)) {
    throw new SkillFrontmatterError("E_FRONTMATTER_UNSAFE_YAML", "YAML merge keys are forbidden");
  }
}

export interface ParsedSafeYamlMap {
  readonly values: Record<string, string | string[]>;
  readonly unknownKeys: string[];
}

export function parseSafeFrontmatterYaml(
  yamlText: string,
  allowedKeys?: ReadonlySet<string>,
): ParsedSafeYamlMap {
  const lines = yamlText.split(/\r?\n/);
  const values: Record<string, string | string[]> = {};
  const unknownKeys: string[] = [];
  let activeListKey: string | null = null;

  for (const rawLine of lines) {
    const trimmed = rawLine.trim();
    if (trimmed.length === 0 || trimmed.startsWith("#")) {
      continue;
    }
    assertSafeYamlLine(rawLine);

    const indent = rawLine.length - rawLine.trimStart().length;
    if (indent > 4) {
      throw new SkillFrontmatterError(
        "E_FRONTMATTER_UNSAFE_YAML",
        "Frontmatter indentation exceeds safe depth limit",
      );
    }

    if (trimmed.startsWith("- ")) {
      if (!activeListKey) {
        throw new SkillFrontmatterError(
          "E_FRONTMATTER_UNSAFE_YAML",
          "List item without parent key in frontmatter",
        );
      }
      const itemVal = stripScalarQuotes(trimmed.slice(2));
      const existing = values[activeListKey];
      if (Array.isArray(existing)) {
        existing.push(itemVal);
      } else {
        values[activeListKey] = [itemVal];
      }
      continue;
    }

    const colonIdx = trimmed.indexOf(":");
    if (colonIdx <= 0) {
      throw new SkillFrontmatterError(
        "E_FRONTMATTER_UNSAFE_YAML",
        "Malformed key-value line in frontmatter",
      );
    }
    const key = trimmed.slice(0, colonIdx).trim();
    const rest = trimmed.slice(colonIdx + 1).trim();
    if (!/^[A-Za-z0-9_-]{1,64}$/.test(key)) {
      throw new SkillFrontmatterError(
        "E_FRONTMATTER_UNSAFE_YAML",
        `Unsafe frontmatter key '${key}'`,
      );
    }
    if (allowedKeys && !allowedKeys.has(key)) {
      unknownKeys.push(key);
      activeListKey = null;
      continue;
    }

    if (rest.length === 0) {
      values[key] = [];
      activeListKey = key;
      continue;
    }
    activeListKey = null;

    if (rest.startsWith("[") && rest.endsWith("]")) {
      const inner = rest.slice(1, -1).trim();
      values[key] =
        inner.length === 0
          ? []
          : inner
              .split(",")
              .map((part) => stripScalarQuotes(part))
              .filter((part) => part.length > 0);
      continue;
    }

    values[key] = stripScalarQuotes(rest);
  }

  return { values, unknownKeys };
}

const SKILL_FRONTMATTER_KEYS = new Set([
  "name",
  "description",
  "triggers",
  "allowedTools",
  "allowed-tools",
  "version",
]);

function normalizeSingleLine(text: string): string {
  return text.replace(/[\r\n\t]+/g, " ").trim();
}

export function parseSkillMarkdown(rawInput: string | Buffer): ParsedSkillDocument {
  const decoded = typeof rawInput === "string" ? rawInput : assertPlainUtf8Text(rawInput);
  if (decoded.includes("\0")) {
    throw new SkillFrontmatterError("E_SKILL_ENCODING", "NUL byte is forbidden in SKILL.md");
  }
  const { cleaned, removedCount } = stripHiddenUnicode(decoded);
  const normalized = cleaned.replace(/\r\n/g, "\n");
  if (!normalized.startsWith("---\n")) {
    throw new SkillFrontmatterError(
      "E_FRONTMATTER_MISSING",
      "SKILL.md must start with YAML frontmatter delimiter",
    );
  }
  const endIdx = normalized.indexOf("\n---\n", 4);
  const eofEndIdx = endIdx === -1 && normalized.endsWith("\n---") ? normalized.length - 4 : endIdx;
  if (eofEndIdx === -1) {
    throw new SkillFrontmatterError(
      "E_FRONTMATTER_MISSING",
      "SKILL.md missing closing YAML frontmatter delimiter",
    );
  }

  const frontmatterRaw = normalized.slice(4, eofEndIdx);
  const frontmatterBytes = Buffer.byteLength(frontmatterRaw, "utf8");
  if (frontmatterBytes > P45_SKILL_LIMITS.maxFrontmatterBytes) {
    throw new SkillFrontmatterError(
      "E_FRONTMATTER_OVERSIZE",
      `Frontmatter ${frontmatterBytes} bytes exceeds ${P45_SKILL_LIMITS.maxFrontmatterBytes}`,
    );
  }

  const instructionsRaw = normalized.slice(eofEndIdx + 5).trim();
  const instructionsBytes = Buffer.byteLength(instructionsRaw, "utf8");
  if (instructionsBytes === 0) {
    throw new SkillFrontmatterError(
      "E_INSTRUCTIONS_EMPTY",
      "SKILL.md Markdown instructions body must be non-empty",
    );
  }
  if (instructionsBytes > P45_SKILL_LIMITS.maxInstructionsBytes) {
    throw new SkillFrontmatterError(
      "E_INSTRUCTIONS_OVERSIZE",
      `Instructions ${instructionsBytes} bytes exceeds ${P45_SKILL_LIMITS.maxInstructionsBytes}`,
    );
  }

  const parsedYaml = parseSafeFrontmatterYaml(frontmatterRaw, SKILL_FRONTMATTER_KEYS);
  const rawName = typeof parsedYaml.values.name === "string" ? parsedYaml.values.name : "";
  const rawDesc =
    typeof parsedYaml.values.description === "string" ? parsedYaml.values.description : "";
  const rawTriggers = Array.isArray(parsedYaml.values.triggers)
    ? parsedYaml.values.triggers.map(normalizeSingleLine)
    : [];
  const rawTools = Array.isArray(parsedYaml.values.allowedTools)
    ? parsedYaml.values.allowedTools
    : Array.isArray(parsedYaml.values["allowed-tools"])
      ? parsedYaml.values["allowed-tools"]
      : [];
  const rawVersion =
    typeof parsedYaml.values.version === "string"
      ? normalizeSingleLine(parsedYaml.values.version)
      : undefined;

  const validated = SkillFrontmatterMetadataSchema.safeParse({
    name: normalizeSingleLine(rawName),
    description: normalizeSingleLine(rawDesc),
    triggers: rawTriggers,
    allowedTools: rawTools,
    ...(rawVersion ? { version: rawVersion } : {}),
  });
  if (!validated.success) {
    throw new SkillFrontmatterError(
      "E_FRONTMATTER_SCHEMA",
      `Invalid SKILL.md frontmatter: ${validated.error.issues.map((i) => i.message).join("; ")}`,
    );
  }

  return {
    metadata: validated.data,
    instructionsMd: instructionsRaw,
    frontmatterBytes,
    instructionsBytes,
    unknownKeys: parsedYaml.unknownKeys,
    strippedHiddenUnicodeCount: removedCount,
  };
}
