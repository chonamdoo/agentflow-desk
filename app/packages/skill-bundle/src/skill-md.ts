import { type SkillLockBody, SkillLockBodySchema } from "@codeden/contracts";
import { P45_SKILL_LIMITS, SkillIdSchema } from "@codeden/contracts/bots";
import { sha256Hex } from "./tree";

export type DeskSkillDocumentErrorCode =
  | "E_SKILL_ENCODING"
  | "E_SKILL_CRLF"
  | "E_SKILL_HIDDEN_UNICODE"
  | "E_FRONTMATTER_MISSING"
  | "E_FRONTMATTER_OVERSIZE"
  | "E_FRONTMATTER_UNSAFE_YAML"
  | "E_FRONTMATTER_ALLOWED_TOOLS_FORBIDDEN"
  | "E_FRONTMATTER_SCHEMA"
  | "E_INSTRUCTIONS_EMPTY"
  | "E_INSTRUCTIONS_OVERSIZE"
  | "E_INSTRUCTIONS_DYNAMIC_SYNTAX";

export class DeskSkillDocumentError extends Error {
  readonly code: DeskSkillDocumentErrorCode;

  constructor(code: DeskSkillDocumentErrorCode, message: string) {
    super(message);
    this.name = "DeskSkillDocumentError";
    this.code = code;
  }
}

export interface DeskSkillFrontmatter {
  readonly name: string;
  readonly description: string;
  readonly license: string;
  readonly metadata: Readonly<Record<string, string>>;
}

export interface ValidatedDeskSkillDocument {
  readonly metadata: DeskSkillFrontmatter;
  readonly instructionsMd: string;
  readonly frontmatterBytes: number;
  readonly instructionsBytes: number;
  readonly body: SkillLockBody;
}

const PORTABLE_KEYS = new Set(["name", "description", "license", "metadata"]);
const DYNAMIC_SYNTAX_CHECKS: ReadonlyArray<{ readonly label: string; readonly re: RegExp }> = [
  { label: "$ARGUMENTS substitution", re: /(?:^|[^\\])\$ARGUMENTS(?:\[\d+\])?(?![A-Za-z0-9_])/ },
  { label: "positional argument substitution", re: /(?:^|[^\\])\$\d+(?![A-Za-z0-9_])/ },
  { label: "template/shell variable interpolation", re: /(?:^|[^\\])\$\{[^}\n]+\}/ },
  { label: "command substitution", re: /(?:^|[^\\])\$\([^)\n]+\)/ },
  { label: "inline command execution", re: /!`[^`\n]+`/ },
  { label: "hook declaration", re: /^[ \t]*hooks[ \t]*:/m },
];

function isHiddenOrControlCodePoint(cp: number): boolean {
  if (cp <= 0x08 || cp === 0x0b || cp === 0x0c || (cp >= 0x0e && cp <= 0x1f)) return true;
  if (cp >= 0x7f && cp <= 0x9f) return true;
  if (cp === 0x00ad || cp === 0x034f || cp === 0x061c || cp === 0x180e || cp === 0xfeff) {
    return true;
  }
  if (cp >= 0x200b && cp <= 0x200f) return true;
  if (cp >= 0x202a && cp <= 0x202e) return true;
  if (cp >= 0x2060 && cp <= 0x2069) return true;
  if (cp >= 0xe0000 && cp <= 0xe007f) return true;
  return false;
}

function assertCleanUtf8LfText(bytes: Buffer | Uint8Array): string {
  const buf = Buffer.isBuffer(bytes) ? bytes : Buffer.from(bytes);
  if (buf.length >= 3 && buf[0] === 0xef && buf[1] === 0xbb && buf[2] === 0xbf) {
    throw new DeskSkillDocumentError("E_SKILL_ENCODING", "UTF-8 BOM is forbidden in SKILL.md");
  }
  if (buf.includes(0)) {
    throw new DeskSkillDocumentError("E_SKILL_ENCODING", "NUL byte is forbidden in SKILL.md");
  }
  let text: string;
  try {
    text = new TextDecoder("utf-8", { fatal: true }).decode(buf);
  } catch {
    throw new DeskSkillDocumentError("E_SKILL_ENCODING", "Invalid UTF-8 byte sequence in SKILL.md");
  }
  if (text.includes("\r")) {
    throw new DeskSkillDocumentError("E_SKILL_CRLF", "SKILL.md must use LF-only line endings");
  }
  for (let i = 0; i < text.length; ) {
    const cp = text.codePointAt(i);
    if (cp === undefined) break;
    if (isHiddenOrControlCodePoint(cp)) {
      throw new DeskSkillDocumentError(
        "E_SKILL_HIDDEN_UNICODE",
        `Hidden or control unicode U+${cp.toString(16).toUpperCase()} is forbidden in SKILL.md`,
      );
    }
    i += cp > 0xffff ? 2 : 1;
  }
  return text;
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
    throw new DeskSkillDocumentError(
      "E_FRONTMATTER_UNSAFE_YAML",
      "YAML anchors and aliases are forbidden",
    );
  }
  if (/(?:^|\s)![A-Za-z0-9_!/:.-]+/.test(trimmed)) {
    throw new DeskSkillDocumentError("E_FRONTMATTER_UNSAFE_YAML", "YAML tags are forbidden");
  }
  if (/^<<\s*:/.test(trimmed)) {
    throw new DeskSkillDocumentError("E_FRONTMATTER_UNSAFE_YAML", "YAML merge keys are forbidden");
  }
}

function parsePortableDeskFrontmatter(yamlText: string): DeskSkillFrontmatter {
  const lines = yamlText.split("\n");
  const topScalars: Record<string, string> = {};
  const metadataMap: Record<string, string> = {};
  const seenTopKeys = new Set<string>();
  const seenMetaKeys = new Set<string>();
  let inMetadata = false;

  for (const rawLine of lines) {
    const trimmed = rawLine.trim();
    if (trimmed.length === 0 || trimmed.startsWith("#")) continue;
    assertSafeYamlLine(rawLine);

    const indent = rawLine.length - rawLine.trimStart().length;
    if (indent > 4) {
      throw new DeskSkillDocumentError(
        "E_FRONTMATTER_UNSAFE_YAML",
        "Frontmatter indentation exceeds safe depth limit",
      );
    }

    if (indent > 0) {
      if (!inMetadata) {
        throw new DeskSkillDocumentError(
          "E_FRONTMATTER_UNSAFE_YAML",
          "Nested YAML keys are only allowed under metadata",
        );
      }
      if (trimmed.startsWith("- ")) {
        throw new DeskSkillDocumentError(
          "E_FRONTMATTER_SCHEMA",
          "metadata entries must be key-value string pairs",
        );
      }
      const colonIdx = trimmed.indexOf(":");
      if (colonIdx <= 0) {
        throw new DeskSkillDocumentError(
          "E_FRONTMATTER_UNSAFE_YAML",
          "Malformed metadata entry in frontmatter",
        );
      }
      const metaKey = trimmed.slice(0, colonIdx).trim();
      const metaValRaw = trimmed.slice(colonIdx + 1).trim();
      if (!/^[A-Za-z0-9_.-]{1,64}$/.test(metaKey) || metaValRaw.length === 0) {
        throw new DeskSkillDocumentError(
          "E_FRONTMATTER_SCHEMA",
          `Invalid metadata entry '${metaKey}'`,
        );
      }
      if (seenMetaKeys.has(metaKey)) {
        throw new DeskSkillDocumentError(
          "E_FRONTMATTER_UNSAFE_YAML",
          `Duplicate metadata key '${metaKey}'`,
        );
      }
      seenMetaKeys.add(metaKey);
      metadataMap[metaKey] = stripScalarQuotes(metaValRaw);
      continue;
    }

    inMetadata = false;
    const colonIdx = trimmed.indexOf(":");
    if (colonIdx <= 0) {
      throw new DeskSkillDocumentError(
        "E_FRONTMATTER_UNSAFE_YAML",
        "Malformed key-value line in frontmatter",
      );
    }
    const key = trimmed.slice(0, colonIdx).trim();
    const rest = trimmed.slice(colonIdx + 1).trim();
    if (!/^[A-Za-z0-9_-]{1,64}$/.test(key)) {
      throw new DeskSkillDocumentError("E_FRONTMATTER_UNSAFE_YAML", `Unsafe key '${key}'`);
    }
    if (seenTopKeys.has(key)) {
      throw new DeskSkillDocumentError(
        "E_FRONTMATTER_UNSAFE_YAML",
        `Duplicate frontmatter key '${key}'`,
      );
    }
    seenTopKeys.add(key);

    if (key === "allowed-tools" || key === "allowedTools") {
      throw new DeskSkillDocumentError(
        "E_FRONTMATTER_ALLOWED_TOOLS_FORBIDDEN",
        "allowed-tools is forbidden in desk tier SKILL.md",
      );
    }
    if (!PORTABLE_KEYS.has(key)) {
      throw new DeskSkillDocumentError(
        "E_FRONTMATTER_SCHEMA",
        `Unsupported frontmatter key '${key}' in desk tier SKILL.md`,
      );
    }

    if (key === "metadata") {
      if (rest.length > 0) {
        throw new DeskSkillDocumentError(
          "E_FRONTMATTER_SCHEMA",
          "metadata must be a one-level YAML map",
        );
      }
      inMetadata = true;
      continue;
    }

    if (rest.length === 0 || rest.startsWith("[") || /^[|>][+-]?$/.test(rest)) {
      throw new DeskSkillDocumentError(
        "E_FRONTMATTER_SCHEMA",
        `Frontmatter field '${key}' must be a non-empty scalar string`,
      );
    }
    topScalars[key] = stripScalarQuotes(rest);
  }

  const name = topScalars.name ?? "";
  const description = topScalars.description ?? "";
  const license = topScalars.license ?? "";

  if (
    !SkillIdSchema.safeParse(name).success ||
    Buffer.byteLength(name, "utf8") > P45_SKILL_LIMITS.maxNameBytes
  ) {
    throw new DeskSkillDocumentError("E_FRONTMATTER_SCHEMA", `Invalid desk skill name '${name}'`);
  }
  if (
    description.trim().length === 0 ||
    Buffer.byteLength(description, "utf8") > P45_SKILL_LIMITS.maxDescriptionBytes
  ) {
    throw new DeskSkillDocumentError(
      "E_FRONTMATTER_SCHEMA",
      `Invalid description length (max ${P45_SKILL_LIMITS.maxDescriptionBytes} bytes)`,
    );
  }
  if (license.trim().length === 0) {
    throw new DeskSkillDocumentError("E_FRONTMATTER_SCHEMA", "license is required in frontmatter");
  }
  if (!metadataMap.version || metadataMap.version.trim().length === 0) {
    throw new DeskSkillDocumentError(
      "E_FRONTMATTER_SCHEMA",
      "metadata.version is required in frontmatter",
    );
  }

  return {
    name,
    description,
    license,
    metadata: metadataMap,
  };
}

function assertStaticText(text: string): void {
  for (const check of DYNAMIC_SYNTAX_CHECKS) {
    if (check.re.test(text)) {
      throw new DeskSkillDocumentError(
        "E_INSTRUCTIONS_DYNAMIC_SYNTAX",
        `Forbidden dynamic syntax (${check.label}) in desk SKILL.md`,
      );
    }
  }
}

export function deskBodyDigest(instructionsMd: string): SkillLockBody {
  const normalized = instructionsMd.trim();
  const bytes = Buffer.byteLength(normalized, "utf8");
  return SkillLockBodySchema.parse({
    algo: "desk-body-v1",
    sha256: sha256Hex(Buffer.from(normalized, "utf8")),
    bytes,
  });
}

export function validateDeskSkillDocument(
  rawBytes: Buffer | Uint8Array,
  expectedId?: string,
  expectedVersion?: string,
): ValidatedDeskSkillDocument {
  const text = assertCleanUtf8LfText(rawBytes);
  if (!text.startsWith("---\n")) {
    throw new DeskSkillDocumentError(
      "E_FRONTMATTER_MISSING",
      "SKILL.md must start with YAML frontmatter delimiter",
    );
  }
  const endIdx = text.indexOf("\n---\n", 4);
  const eofEndIdx = endIdx === -1 && text.endsWith("\n---") ? text.length - 4 : endIdx;
  if (eofEndIdx === -1) {
    throw new DeskSkillDocumentError(
      "E_FRONTMATTER_MISSING",
      "SKILL.md missing closing YAML frontmatter delimiter",
    );
  }

  const frontmatterRaw = text.slice(4, eofEndIdx);
  const frontmatterBytes = Buffer.byteLength(frontmatterRaw, "utf8");
  if (frontmatterBytes > P45_SKILL_LIMITS.maxFrontmatterBytes) {
    throw new DeskSkillDocumentError(
      "E_FRONTMATTER_OVERSIZE",
      `Frontmatter ${frontmatterBytes} bytes exceeds ${P45_SKILL_LIMITS.maxFrontmatterBytes}`,
    );
  }

  const instructionsMd = text.slice(eofEndIdx + 5).trim();
  const instructionsBytes = Buffer.byteLength(instructionsMd, "utf8");
  if (instructionsBytes === 0) {
    throw new DeskSkillDocumentError(
      "E_INSTRUCTIONS_EMPTY",
      "SKILL.md instructions body must be non-empty",
    );
  }
  if (instructionsBytes > P45_SKILL_LIMITS.maxInstructionsBytes) {
    throw new DeskSkillDocumentError(
      "E_INSTRUCTIONS_OVERSIZE",
      `Instructions ${instructionsBytes} bytes exceeds ${P45_SKILL_LIMITS.maxInstructionsBytes}`,
    );
  }

  const metadata = parsePortableDeskFrontmatter(frontmatterRaw);
  if (expectedId !== undefined && metadata.name !== expectedId) {
    throw new DeskSkillDocumentError(
      "E_FRONTMATTER_SCHEMA",
      `Frontmatter name '${metadata.name}' does not match skill id '${expectedId}'`,
    );
  }
  if (expectedVersion !== undefined && metadata.metadata.version !== expectedVersion) {
    throw new DeskSkillDocumentError(
      "E_FRONTMATTER_SCHEMA",
      `Frontmatter metadata.version '${metadata.metadata.version ?? ""}' does not match release '${expectedVersion}'`,
    );
  }

  assertStaticText(metadata.name);
  assertStaticText(metadata.description);
  assertStaticText(instructionsMd);

  return {
    metadata,
    instructionsMd,
    frontmatterBytes,
    instructionsBytes,
    body: deskBodyDigest(instructionsMd),
  };
}
