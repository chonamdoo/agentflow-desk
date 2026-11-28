import type { SkillFrontmatter } from "@modelcontextprotocol/server/ext/skills";

export class RawFrontmatterError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "RawFrontmatterError";
  }
}

interface YamlLine {
  readonly lineNo: number;
  readonly indent: number;
  readonly text: string;
}

function splitFrontmatterBlock(rawBytes: Buffer | Uint8Array): string {
  const buf = Buffer.isBuffer(rawBytes) ? rawBytes : Buffer.from(rawBytes);
  const text = new TextDecoder("utf-8", { fatal: true }).decode(buf);
  const normalized = text.startsWith("\ufeff") ? text.slice(1) : text;
  if (!normalized.startsWith("---\n")) {
    throw new RawFrontmatterError("SKILL.md must begin with YAML frontmatter");
  }
  const rest = normalized.slice(4);
  const closeMatch = /^---[\t ]*$/m.exec(rest);
  if (!closeMatch) {
    throw new RawFrontmatterError("SKILL.md missing closing frontmatter delimiter");
  }
  return rest.slice(0, closeMatch.index);
}

function unquoteScalar(raw: string): string {
  const quote = raw[0];
  if (quote === "'") {
    if (!raw.endsWith("'") || raw.length < 2) {
      throw new RawFrontmatterError("Unclosed single-quoted frontmatter scalar");
    }
    return raw.slice(1, -1).replaceAll("''", "'");
  }
  if (!raw.endsWith('"') || raw.length < 2) {
    throw new RawFrontmatterError("Unclosed double-quoted frontmatter scalar");
  }
  let out = "";
  for (let i = 1; i < raw.length - 1; i += 1) {
    const ch = raw[i];
    if (ch !== "\\") {
      out += ch;
      continue;
    }
    const next = raw[i + 1];
    if (next === undefined) {
      throw new RawFrontmatterError("Dangling escape in frontmatter string");
    }
    i += 1;
    switch (next) {
      case "n":
        out += "\n";
        break;
      case "t":
        out += "\t";
        break;
      case "r":
        out += "\r";
        break;
      case "\\":
      case '"':
      case "/":
        out += next;
        break;
      case "0":
        out += "\0";
        break;
      default:
        out += next;
        break;
    }
  }
  return out;
}

function stripInlineComment(raw: string): string {
  const idx = raw.search(/[\t ]#/);
  return (idx === -1 ? raw : raw.slice(0, idx)).trimEnd();
}

function parsePlainScalar(raw: string): unknown {
  const trimmed = stripInlineComment(raw).trim();
  if (trimmed === "" || /^(?:~|null|Null|NULL)$/.test(trimmed)) return null;
  if (/^(?:true|True|TRUE)$/.test(trimmed)) return true;
  if (/^(?:false|False|FALSE)$/.test(trimmed)) return false;
  if (
    /^[+-]?\d+$/.test(trimmed) ||
    /^[+-]?(?:\.\d+|\d+(?:\.\d*)?)(?:[Ee][+-]?\d+)?$/.test(trimmed)
  ) {
    const num = Number(trimmed);
    if (Number.isFinite(num)) return num;
  }
  return trimmed;
}

function assertSafeKey(key: string, lineNo: number): string {
  if (key === "__proto__" || key === "constructor" || key === "prototype") {
    throw new RawFrontmatterError(`Forbidden frontmatter key '${key}' at line ${lineNo}`);
  }
  return key;
}

function parseFlowSequence(raw: string, lineNo: number): unknown[] {
  const inner = raw.slice(1, -1).trim();
  if (inner === "") return [];
  const items: unknown[] = [];
  let current = "";
  let quote: string | null = null;
  for (let i = 0; i < inner.length; i += 1) {
    const ch = inner[i];
    if (quote) {
      current += ch;
      if (ch === "\\" && quote === '"' && i + 1 < inner.length) {
        current += inner[i + 1];
        i += 1;
      } else if (ch === quote) {
        quote = null;
      }
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
      current += ch;
      continue;
    }
    if (ch === ",") {
      items.push(parseInlineValue(current.trim(), lineNo));
      current = "";
      continue;
    }
    current += ch;
  }
  if (quote) {
    throw new RawFrontmatterError(`Unclosed string in flow sequence at line ${lineNo}`);
  }
  if (current.trim().length > 0) {
    items.push(parseInlineValue(current.trim(), lineNo));
  }
  return items;
}

function parseInlineValue(raw: string, lineNo: number): unknown {
  if (raw.length === 0) return null;
  const first = raw[0];
  if (first === "&" || first === "*" || first === "!") {
    throw new RawFrontmatterError(`Unsafe YAML construct at line ${lineNo}`);
  }
  if (first === '"' || first === "'") {
    return unquoteScalar(raw);
  }
  if (first === "[" && raw.endsWith("]")) {
    return parseFlowSequence(raw, lineNo);
  }
  return parsePlainScalar(raw);
}

function splitKeyAndValue(text: string, lineNo: number): { key: string; rest: string } | null {
  if (text.startsWith("-") || text.startsWith("#")) return null;
  const colonIdx = text.indexOf(":");
  if (colonIdx <= 0) return null;
  const after = text[colonIdx + 1];
  if (after !== undefined && after !== " " && after !== "\t") return null;
  const rawKey = text.slice(0, colonIdx).trim();
  const key =
    (rawKey.startsWith('"') && rawKey.endsWith('"')) ||
    (rawKey.startsWith("'") && rawKey.endsWith("'"))
      ? unquoteScalar(rawKey)
      : rawKey;
  assertSafeKey(key, lineNo);
  return {
    key,
    rest: text.slice(colonIdx + 1).trim(),
  };
}

class FrontmatterParser {
  private index = 0;

  constructor(private readonly lines: readonly YamlLine[]) {}

  parseRoot(): Record<string, unknown> {
    const first = this.peek();
    if (!first) return {};
    if (first.indent !== 0) {
      throw new RawFrontmatterError(`Unexpected indentation at line ${first.lineNo}`);
    }
    return this.parseMapping(0);
  }

  private peek(): YamlLine | undefined {
    while (this.index < this.lines.length) {
      const line = this.lines[this.index];
      if (!line || line.text === "" || line.text.startsWith("#")) {
        this.index += 1;
        continue;
      }
      return line;
    }
    return undefined;
  }

  private parseMapping(indent: number): Record<string, unknown> {
    const map: Record<string, unknown> = Object.create(null) as Record<string, unknown>;
    while (true) {
      const line = this.peek();
      if (!line || line.indent < indent) break;
      if (line.indent > indent) {
        throw new RawFrontmatterError(`Unexpected indentation at line ${line.lineNo}`);
      }
      const kv = splitKeyAndValue(line.text, line.lineNo);
      if (!kv) break;
      if (Object.hasOwn(map, kv.key)) {
        throw new RawFrontmatterError(`Duplicate key '${kv.key}' at line ${line.lineNo}`);
      }
      this.index += 1;
      if (kv.rest === "" || kv.rest.startsWith("#")) {
        const next = this.peek();
        if (next && next.indent > indent) {
          map[kv.key] = next.text.startsWith("- ")
            ? this.parseSequence(next.indent)
            : this.parseMapping(next.indent);
        } else if (next && next.indent === indent && next.text.startsWith("- ")) {
          map[kv.key] = this.parseSequence(indent);
        } else {
          map[kv.key] = null;
        }
      } else {
        map[kv.key] = parseInlineValue(kv.rest, line.lineNo);
      }
    }
    return { ...map };
  }

  private parseSequence(indent: number): unknown[] {
    const items: unknown[] = [];
    while (true) {
      const line = this.peek();
      if (!line || line.indent < indent) break;
      if (line.indent > indent) {
        throw new RawFrontmatterError(`Unexpected indentation at line ${line.lineNo}`);
      }
      if (!line.text.startsWith("- ") && line.text !== "-") break;
      this.index += 1;
      const rest = line.text === "-" ? "" : line.text.slice(2).trim();
      if (rest === "") {
        const next = this.peek();
        if (next && next.indent > indent) {
          items.push(
            next.text.startsWith("- ")
              ? this.parseSequence(next.indent)
              : this.parseMapping(next.indent),
          );
        } else {
          items.push(null);
        }
      } else {
        items.push(parseInlineValue(rest, line.lineNo));
      }
    }
    return items;
  }
}

export function parseRawSkillFrontmatter(rawBytes: Buffer | Uint8Array): SkillFrontmatter {
  const yamlBlock = splitFrontmatterBlock(rawBytes);
  const rawLines = yamlBlock.split("\n");
  if (rawLines.at(-1) === "") rawLines.pop();
  const parsedLines: YamlLine[] = rawLines.map((raw, idx) => {
    const indent = /^ */.exec(raw)?.[0].length ?? 0;
    if (raw[indent] === "\t") {
      throw new RawFrontmatterError(`Tab indentation is forbidden at line ${idx + 2}`);
    }
    return {
      lineNo: idx + 2,
      indent,
      text: raw.trim(),
    };
  });

  const frontmatter = new FrontmatterParser(parsedLines).parseRoot();
  if (typeof frontmatter.name !== "string" || frontmatter.name.length === 0) {
    throw new RawFrontmatterError("Frontmatter must include non-empty string 'name'");
  }
  if (typeof frontmatter.description !== "string" || frontmatter.description.length === 0) {
    throw new RawFrontmatterError("Frontmatter must include non-empty string 'description'");
  }
  return frontmatter as SkillFrontmatter;
}
