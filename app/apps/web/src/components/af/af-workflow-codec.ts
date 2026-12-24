import {
  AF_BUILTIN_COMPOSITION_SEEDS,
  type AfCompositionDisposition,
  type AfCompositionFinding,
  type AfStartRefusalDiagnostic,
} from "@codeden/contracts";

export const AF_MODEL_PRIORITY_SUMMARY =
  "이번 실행 선택 > 이 흐름의 기본 모델 > 프로젝트·호스트 기본값 > 프로필 리뷰어 설정 우선";

export const DEFAULT_REVIEW_MIN_APPROVALS = 2;

export type AfStageRoundsMax = number | string;

export interface AfWorkflowStage {
  name: string;
  kind: string;
  phase: string | null;
  scope: string | null;
  collector: boolean;
  roundsMax: AfStageRoundsMax | null;
  minApprovals: number | null;
  promptRef: string | null;
  disposition: AfCompositionDisposition | null;
  extraParams: Record<string, unknown>;
  routes: Record<string, string>;
}

export interface AfWorkflowDocument {
  id: string;
  version: number;
  kind: "graph";
  description: string;
  entry: string;
  stages: AfWorkflowStage[];
  extraFields: Record<string, unknown>;
}

export type AfWorkflowParseResult =
  | { ok: true; doc: AfWorkflowDocument }
  | { ok: false; error: string; line?: number };

export interface AfStageKindOption {
  readonly kind: string;
  readonly label: string;
  readonly defaultPhase: string | null;
  readonly defaultScope: string | null;
  readonly defaultRoutes: readonly string[];
}

export const AF_STAGE_KIND_OPTIONS: readonly AfStageKindOption[] = [
  {
    kind: "spec",
    label: "요구사항 정리",
    defaultPhase: "spec_pending",
    defaultScope: null,
    defaultRoutes: ["baselined"],
  },
  {
    kind: "plan",
    label: "작업 계획",
    defaultPhase: "planned",
    defaultScope: null,
    defaultRoutes: ["validated"],
  },
  {
    kind: "agent_step",
    label: "에이전트 작업",
    defaultPhase: "executing",
    defaultScope: null,
    defaultRoutes: ["exited"],
  },
  {
    kind: "test_first",
    label: "재현 테스트 확인",
    defaultPhase: "verifying",
    defaultScope: null,
    defaultRoutes: ["green", "missing"],
  },
  {
    kind: "contract",
    label: "기존 테스트 계약 확인",
    defaultPhase: "verifying",
    defaultScope: null,
    defaultRoutes: ["held", "broken", "base_red"],
  },
  {
    kind: "findings",
    label: "조사 결과 확인",
    defaultPhase: "verifying",
    defaultScope: null,
    defaultRoutes: ["bound", "unbound"],
  },
  {
    kind: "verify",
    label: "자동 검증",
    defaultPhase: "verifying",
    defaultScope: "run",
    defaultRoutes: ["green", "fail", "error"],
  },
  {
    kind: "review",
    label: "코드 리뷰",
    defaultPhase: "verifying",
    defaultScope: "run",
    defaultRoutes: ["approve", "request-changes"],
  },
  {
    kind: "spec_check",
    label: "요구사항 확인",
    defaultPhase: "verifying",
    defaultScope: null,
    defaultRoutes: ["met", "unmet"],
  },
  {
    kind: "fan_out",
    label: "병렬 분배",
    defaultPhase: "executing",
    defaultScope: null,
    defaultRoutes: ["joined"],
  },
  {
    kind: "integrate",
    label: "결과 통합",
    defaultPhase: "integrating",
    defaultScope: null,
    defaultRoutes: ["merged", "conflict"],
  },
  {
    kind: "done",
    label: "완료",
    defaultPhase: null,
    defaultScope: null,
    defaultRoutes: [],
  },
];

const EXTRA_STAGE_KIND_LABELS: Readonly<Record<string, string>> = {
  approval: "사람 승인",
  ci_watch: "CI 감시",
  exec: "명령 실행",
  subgraph: "하위 흐름",
  exit: "조건 종료",
};

const ROUTE_KEY_LABELS: Readonly<Record<string, string>> = {
  baselined: "요구사항 확정 시",
  validated: "계획 검증 시",
  exited: "작업 완료 시",
  green: "검증 통과 시",
  fail: "검증 실패 시",
  error: "검증 오류 시",
  missing: "재현 테스트 누락 시",
  held: "계약 유지 시",
  broken: "계약 위반 시",
  base_red: "기준 테스트 실패 시",
  bound: "근거 확인 시",
  unbound: "근거 부족 시",
  approve: "승인 시",
  "request-changes": "수정 요청 시",
  reject: "거절 시",
  skipped: "건너뜀 시",
  met: "요구사항 충족 시",
  unmet: "요구사항 미충족 시",
  joined: "병렬 작업 합류 시",
  merged: "통합 완료 시",
  conflict: "통합 충돌 시",
};

export const AF_OUTCOME_KEY_OPTIONS: readonly { readonly key: string; readonly label: string }[] =
  Object.entries(ROUTE_KEY_LABELS).map(([key, label]) => ({ key, label }));

const BUILTIN_LABEL_MAP: ReadonlyMap<string, string> = new Map(
  AF_BUILTIN_COMPOSITION_SEEDS.map((seed) => [seed.id, seed.label]),
);

const STAGE_KIND_OPTION_MAP: ReadonlyMap<string, AfStageKindOption> = new Map(
  AF_STAGE_KIND_OPTIONS.map((opt) => [opt.kind, opt]),
);

export function formatStageKindLabel(kind: string): string {
  return STAGE_KIND_OPTION_MAP.get(kind)?.label ?? EXTRA_STAGE_KIND_LABELS[kind] ?? kind;
}

export function formatRouteKeyLabel(key: string): string {
  return ROUTE_KEY_LABELS[key] ?? key;
}

export function formatBuiltinCompositionLabel(id: string): string {
  return BUILTIN_LABEL_MAP.get(id) ?? id;
}

export function formatDispositionLabel(
  disposition: AfCompositionDisposition | string | undefined,
): string {
  if (disposition === "report") return "보고서 완료";
  if (disposition === "pr") return "PR 완료";
  return "PR 완료";
}

export function defaultPolicyRoundsKey(kind: string): string {
  return kind === "plan" ? "policy.max_plan_revs" : "policy.review_rounds_max";
}

export function defaultStageForKind(
  kind: string,
  existingNames: readonly string[],
): AfWorkflowStage {
  const option = STAGE_KIND_OPTION_MAP.get(kind);
  const baseName = kind === "agent_step" ? "work" : kind;
  let candidate = baseName;
  let suffix = 2;
  const used = new Set(existingNames);
  while (used.has(candidate)) {
    candidate = `${baseName}_${suffix}`;
    suffix += 1;
  }
  const routes: Record<string, string> = {};
  for (const key of option?.defaultRoutes ?? []) {
    routes[key] = key === "error" || key === "base_red" ? "@blocked" : "done";
  }
  const extraParams: Record<string, unknown> = {};
  if (kind === "plan") extraParams.max_tasks = 1;
  if (kind === "agent_step") extraParams.workspace = "integration";
  if (kind === "fan_out") extraParams.each = { subgraph: "task-verify@1" };
  return {
    name: candidate,
    kind,
    phase: option?.defaultPhase ?? null,
    scope: option?.defaultScope ?? null,
    collector: kind === "plan" || kind === "agent_step",
    roundsMax: kind === "plan" || kind === "agent_step" ? defaultPolicyRoundsKey(kind) : null,
    minApprovals: kind === "review" ? DEFAULT_REVIEW_MIN_APPROVALS : null,
    promptRef: kind === "agent_step" ? "prompts/work.md" : null,
    disposition: kind === "done" ? "pr" : null,
    extraParams,
    routes,
  };
}

export function suggestClonedCompositionId(baseId: string, existingIds: readonly string[]): string {
  const used = new Set(existingIds);
  const sanitized =
    baseId
      .toLowerCase()
      .replace(/[^a-z0-9-]+/g, "-")
      .replace(/^-+|-+$/g, "") || "workflow";
  const initial = `custom-${sanitized}`.slice(0, 64).replace(/-+$/g, "");
  if (!used.has(initial)) return initial;
  for (let i = 2; i < 1000; i += 1) {
    const suffix = `-${i}`;
    const candidate = `${initial.slice(0, 64 - suffix.length)}${suffix}`;
    if (!used.has(candidate)) return candidate;
  }
  return `custom-${Date.now()}`.slice(0, 64);
}

class YamlSyntaxError extends Error {
  readonly line: number;

  constructor(message: string, line: number) {
    super(message);
    this.line = line;
  }
}

function canStartQuote(text: string, index: number): boolean {
  if (index === 0) return true;
  return /[\s:,{[-]/.test(text[index - 1] ?? "");
}

function stripInlineComment(line: string): string {
  let quote: "'" | '"' | null = null;
  for (let i = 0; i < line.length; i += 1) {
    const ch = line[i] ?? "";
    if (quote === "'") {
      if (ch === "'" && line[i + 1] === "'") {
        i += 1;
        continue;
      }
      if (ch === "'") quote = null;
      continue;
    }
    if (quote === '"') {
      if (ch === "\\") {
        i += 1;
        continue;
      }
      if (ch === '"') quote = null;
      continue;
    }
    if ((ch === "'" || ch === '"') && canStartQuote(line, i)) {
      quote = ch;
      continue;
    }
    if (ch === "#" && (i === 0 || /\s/.test(line[i - 1] ?? ""))) {
      return line.slice(0, i);
    }
  }
  if (quote !== null) {
    throw new YamlSyntaxError("닫히지 않은 따옴표가 있습니다.", 0);
  }
  return line;
}

function splitTopLevel(input: string, separator: string): string[] {
  const parts: string[] = [];
  let start = 0;
  let quote: "'" | '"' | null = null;
  let braceDepth = 0;
  let bracketDepth = 0;
  for (let i = 0; i < input.length; i += 1) {
    const ch = input[i] ?? "";
    if (quote === "'") {
      if (ch === "'" && input[i + 1] === "'") {
        i += 1;
        continue;
      }
      if (ch === "'") quote = null;
      continue;
    }
    if (quote === '"') {
      if (ch === "\\") {
        i += 1;
        continue;
      }
      if (ch === '"') quote = null;
      continue;
    }
    if ((ch === "'" || ch === '"') && canStartQuote(input, i)) {
      quote = ch;
      continue;
    }
    if (ch === "{") braceDepth += 1;
    else if (ch === "}") braceDepth -= 1;
    else if (ch === "[") bracketDepth += 1;
    else if (ch === "]") bracketDepth -= 1;
    else if (braceDepth === 0 && bracketDepth === 0 && ch === separator) {
      parts.push(input.slice(start, i));
      start = i + 1;
    }
  }
  if (quote !== null || braceDepth !== 0 || bracketDepth !== 0) {
    throw new YamlSyntaxError("괄호 또는 따옴표가 올바르게 닫히지 않았습니다.", 0);
  }
  parts.push(input.slice(start));
  return parts;
}

function findMappingColon(text: string): number {
  let quote: "'" | '"' | null = null;
  let braceDepth = 0;
  let bracketDepth = 0;
  for (let i = 0; i < text.length; i += 1) {
    const ch = text[i] ?? "";
    if (quote === "'") {
      if (ch === "'" && text[i + 1] === "'") {
        i += 1;
        continue;
      }
      if (ch === "'") quote = null;
      continue;
    }
    if (quote === '"') {
      if (ch === "\\") {
        i += 1;
        continue;
      }
      if (ch === '"') quote = null;
      continue;
    }
    if ((ch === "'" || ch === '"') && canStartQuote(text, i)) {
      quote = ch;
      continue;
    }
    if (ch === "{") braceDepth += 1;
    else if (ch === "}") braceDepth -= 1;
    else if (ch === "[") bracketDepth += 1;
    else if (ch === "]") bracketDepth -= 1;
    else if (braceDepth === 0 && bracketDepth === 0 && ch === ":") {
      const next = text[i + 1];
      if (next === undefined || /\s/.test(next)) {
        return i;
      }
    }
  }
  return -1;
}

function parseQuotedString(raw: string, line: number): string {
  if (raw.startsWith("'")) {
    if (!raw.endsWith("'") || raw.length < 2) {
      throw new YamlSyntaxError("작은따옴표가 닫히지 않았습니다.", line);
    }
    return raw.slice(1, -1).replaceAll("''", "'");
  }
  if (!raw.endsWith('"') || raw.length < 2) {
    throw new YamlSyntaxError("큰따옴표가 닫히지 않았습니다.", line);
  }
  let out = "";
  const inner = raw.slice(1, -1);
  for (let i = 0; i < inner.length; i += 1) {
    const ch = inner[i] ?? "";
    if (ch === "\\" && i + 1 < inner.length) {
      const next = inner[i + 1] ?? "";
      if (next === "n") out += "\n";
      else if (next === "r") out += "\r";
      else if (next === "t") out += "\t";
      else if (next === "\\") out += "\\";
      else if (next === '"') out += '"';
      else out += next;
      i += 1;
      continue;
    }
    out += ch;
  }
  return out;
}

function parseScalarOrFlow(raw: string, line: number): unknown {
  const trimmed = raw.trim();
  if (trimmed === "" || trimmed === "null" || trimmed === "~") return null;
  if (trimmed === "true") return true;
  if (trimmed === "false") return false;
  if (trimmed.startsWith("'") || trimmed.startsWith('"')) {
    return parseQuotedString(trimmed, line);
  }
  if (trimmed.startsWith("{")) {
    if (!trimmed.endsWith("}")) {
      throw new YamlSyntaxError("중괄호('{')가 닫히지 않았습니다.", line);
    }
    const inner = trimmed.slice(1, -1).trim();
    const obj: Record<string, unknown> = {};
    if (inner === "") return obj;
    let items: string[];
    try {
      items = splitTopLevel(inner, ",");
    } catch (err) {
      if (err instanceof YamlSyntaxError) {
        throw new YamlSyntaxError(err.message, line);
      }
      throw err;
    }
    for (let idx = 0; idx < items.length; idx += 1) {
      const part = (items[idx] ?? "").trim();
      if (part === "" && idx === items.length - 1) continue;
      if (part === "") {
        throw new YamlSyntaxError("빈 매핑 항목이 있습니다.", line);
      }
      const colonIdx = findMappingColon(part);
      if (colonIdx === -1) {
        throw new YamlSyntaxError(`매핑 항목에 ':'가 필요합니다: ${part}`, line);
      }
      const rawKey = part.slice(0, colonIdx).trim();
      const key =
        rawKey.startsWith("'") || rawKey.startsWith('"') ? parseQuotedString(rawKey, line) : rawKey;
      if (!key) {
        throw new YamlSyntaxError("빈 키 이름은 사용할 수 없습니다.", line);
      }
      if (Object.hasOwn(obj, key)) {
        throw new YamlSyntaxError(`중복된 키가 있습니다: ${key}`, line);
      }
      const valRaw = part.slice(colonIdx + 1).trim();
      if (valRaw === "") {
        throw new YamlSyntaxError(`키 '${key}'의 값이 비어 있습니다.`, line);
      }
      obj[key] = parseScalarOrFlow(valRaw, line);
    }
    return obj;
  }
  if (trimmed.startsWith("[")) {
    if (!trimmed.endsWith("]")) {
      throw new YamlSyntaxError("대괄호('[')가 닫히지 않았습니다.", line);
    }
    const inner = trimmed.slice(1, -1).trim();
    if (inner === "") return [];
    let items: string[];
    try {
      items = splitTopLevel(inner, ",");
    } catch (err) {
      if (err instanceof YamlSyntaxError) {
        throw new YamlSyntaxError(err.message, line);
      }
      throw err;
    }
    const list: unknown[] = [];
    for (let idx = 0; idx < items.length; idx += 1) {
      const part = (items[idx] ?? "").trim();
      if (part === "" && idx === items.length - 1) continue;
      if (part === "") {
        throw new YamlSyntaxError("빈 목록 항목이 있습니다.", line);
      }
      list.push(parseScalarOrFlow(part, line));
    }
    return list;
  }
  if (
    trimmed.endsWith("}") ||
    trimmed.endsWith("]") ||
    trimmed.startsWith("}") ||
    trimmed.startsWith("]")
  ) {
    throw new YamlSyntaxError("여는 괄호 없이 닫는 괄호가 있습니다.", line);
  }
  if (/^-?(?:0|[1-9]\d*)(?:\.\d+)?$/.test(trimmed)) {
    return Number(trimmed);
  }
  return trimmed;
}

interface YamlLine {
  readonly lineNumber: number;
  readonly indent: number;
  readonly text: string;
}

function tokenizeYamlLines(source: string): YamlLine[] {
  const rawLines = source.split(/\r?\n/);
  const lines: YamlLine[] = [];
  for (let idx = 0; idx < rawLines.length; idx += 1) {
    const raw = rawLines[idx] ?? "";
    const leadingMatch = /^[ \t]*/.exec(raw);
    const leading = leadingMatch?.[0] ?? "";
    if (leading.includes("\t")) {
      throw new YamlSyntaxError("들여쓰기에 탭 문자를 사용할 수 없습니다.", idx + 1);
    }
    let stripped: string;
    try {
      stripped = stripInlineComment(raw);
    } catch (err) {
      if (err instanceof YamlSyntaxError) {
        throw new YamlSyntaxError(err.message, idx + 1);
      }
      throw err;
    }
    const trimmed = stripped.trim();
    if (trimmed === "" || trimmed === "---" || trimmed === "...") continue;
    lines.push({
      lineNumber: idx + 1,
      indent: leading.length,
      text: trimmed,
    });
  }
  return lines;
}

function parseYamlBlock(
  lines: readonly YamlLine[],
  startIndex: number,
  expectedIndent: number,
): { value: unknown; nextIndex: number } {
  const first = lines[startIndex];
  if (!first) return { value: {}, nextIndex: startIndex };
  if (first.text === "-" || first.text.startsWith("- ")) {
    const items: unknown[] = [];
    let cursor = startIndex;
    while (cursor < lines.length) {
      const cur = lines[cursor];
      if (!cur || cur.indent < expectedIndent) break;
      if (cur.indent > expectedIndent) {
        throw new YamlSyntaxError("목록 들여쓰기가 일치하지 않습니다.", cur.lineNumber);
      }
      if (cur.text !== "-" && !cur.text.startsWith("- ")) break;
      const rest = cur.text === "-" ? "" : cur.text.slice(2).trim();
      if (rest === "") {
        const next = lines[cursor + 1];
        if (!next || next.indent <= expectedIndent) {
          items.push(null);
          cursor += 1;
        } else {
          const nested = parseYamlBlock(lines, cursor + 1, next.indent);
          items.push(nested.value);
          cursor = nested.nextIndex;
        }
      } else {
        const colonIdx = findMappingColon(rest);
        if (colonIdx !== -1) {
          const synthetic: YamlLine = {
            lineNumber: cur.lineNumber,
            indent: expectedIndent + 2,
            text: rest,
          };
          const combined: YamlLine[] = [synthetic];
          let lookahead = cursor + 1;
          while (lookahead < lines.length && (lines[lookahead]?.indent ?? 0) > expectedIndent) {
            combined.push(lines[lookahead] as YamlLine);
            lookahead += 1;
          }
          const nested = parseYamlBlock(combined, 0, expectedIndent + 2);
          items.push(nested.value);
          cursor = lookahead;
        } else {
          items.push(parseScalarOrFlow(rest, cur.lineNumber));
          cursor += 1;
        }
      }
    }
    return { value: items, nextIndex: cursor };
  }

  const obj: Record<string, unknown> = {};
  let cursor = startIndex;
  while (cursor < lines.length) {
    const cur = lines[cursor];
    if (!cur || cur.indent < expectedIndent) break;
    if (cur.indent > expectedIndent) {
      throw new YamlSyntaxError("매핑 들여쓰기가 일치하지 않습니다.", cur.lineNumber);
    }
    if (cur.text === "-" || cur.text.startsWith("- ")) {
      throw new YamlSyntaxError("예상치 못한 목록 항목입니다.", cur.lineNumber);
    }
    const colonIdx = findMappingColon(cur.text);
    if (colonIdx === -1) {
      throw new YamlSyntaxError(`'키: 값' 형식이 아닙니다: ${cur.text}`, cur.lineNumber);
    }
    const rawKey = cur.text.slice(0, colonIdx).trim();
    const key =
      rawKey.startsWith("'") || rawKey.startsWith('"')
        ? parseQuotedString(rawKey, cur.lineNumber)
        : rawKey;
    if (!key) {
      throw new YamlSyntaxError("빈 키 이름은 사용할 수 없습니다.", cur.lineNumber);
    }
    if (Object.hasOwn(obj, key)) {
      throw new YamlSyntaxError(`중복된 키가 있습니다: ${key}`, cur.lineNumber);
    }
    const valRaw = cur.text.slice(colonIdx + 1).trim();
    if (valRaw !== "") {
      obj[key] = parseScalarOrFlow(valRaw, cur.lineNumber);
      cursor += 1;
    } else {
      const next = lines[cursor + 1];
      if (!next || next.indent <= expectedIndent) {
        obj[key] = null;
        cursor += 1;
      } else {
        const nested = parseYamlBlock(lines, cursor + 1, next.indent);
        obj[key] = nested.value;
        cursor = nested.nextIndex;
      }
    }
  }
  return { value: obj, nextIndex: cursor };
}

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function parseAfWorkflowYaml(source: string): AfWorkflowParseResult {
  if (!source.trim()) {
    return { ok: false, error: "YAML 내용이 비어 있습니다.", line: 1 };
  }
  let lines: YamlLine[];
  try {
    lines = tokenizeYamlLines(source);
  } catch (err) {
    if (err instanceof YamlSyntaxError) {
      return { ok: false, error: err.message, line: err.line || undefined };
    }
    return { ok: false, error: "YAML 문법을 해석하지 못했습니다." };
  }
  if (lines.length === 0) {
    return { ok: false, error: "YAML 내용이 비어 있습니다.", line: 1 };
  }
  const first = lines[0] as YamlLine;
  if (first.indent !== 0) {
    return {
      ok: false,
      error: "최상위 항목은 들여쓰기 없이 시작해야 합니다.",
      line: first.lineNumber,
    };
  }
  let parsedRoot: unknown;
  try {
    const res = parseYamlBlock(lines, 0, 0);
    if (res.nextIndex < lines.length) {
      const leftover = lines[res.nextIndex];
      return {
        ok: false,
        error: "해석할 수 없는 YAML 줄이 있습니다.",
        line: leftover?.lineNumber,
      };
    }
    parsedRoot = res.value;
  } catch (err) {
    if (err instanceof YamlSyntaxError) {
      return { ok: false, error: err.message, line: err.line || undefined };
    }
    return { ok: false, error: "YAML 문법을 해석하지 못했습니다." };
  }
  if (!isPlainRecord(parsedRoot)) {
    return { ok: false, error: "최상위 YAML 구조는 키-값 매핑이어야 합니다.", line: 1 };
  }

  const rawVersion = parsedRoot.version;
  if (rawVersion !== undefined && rawVersion !== 1) {
    return { ok: false, error: "v2 작업 흐름의 version은 1이어야 합니다." };
  }
  const rawKind = parsedRoot.kind;
  if (rawKind !== undefined && rawKind !== "graph") {
    return { ok: false, error: "v2 작업 흐름의 kind는 'graph'여야 합니다." };
  }
  const rawNodes = parsedRoot.nodes;
  if (!isPlainRecord(rawNodes)) {
    return { ok: false, error: "nodes 항목은 단계 매핑이어야 합니다." };
  }
  const rawRoutes = parsedRoot.routes ?? {};
  if (!isPlainRecord(rawRoutes)) {
    return { ok: false, error: "routes 항목은 분기 경로 매핑이어야 합니다." };
  }

  const extraFields: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(parsedRoot)) {
    if (
      k !== "id" &&
      k !== "version" &&
      k !== "kind" &&
      k !== "description" &&
      k !== "entry" &&
      k !== "nodes" &&
      k !== "routes" &&
      k !== "model" &&
      k !== "effort"
    ) {
      extraFields[k] = v;
    }
  }

  const stages: AfWorkflowStage[] = [];
  for (const [nodeName, rawNodeVal] of Object.entries(rawNodes)) {
    if (!isPlainRecord(rawNodeVal)) {
      return { ok: false, error: `단계 '${nodeName}'의 정의가 올바른 객체가 아닙니다.` };
    }
    const stageKind = typeof rawNodeVal.kind === "string" ? rawNodeVal.kind : "agent_step";
    const phase = typeof rawNodeVal.phase === "string" ? rawNodeVal.phase : null;
    const scope = typeof rawNodeVal.scope === "string" ? rawNodeVal.scope : null;
    const collector = rawNodeVal.collector === true;
    const roundsMax =
      typeof rawNodeVal.rounds_max === "number" || typeof rawNodeVal.rounds_max === "string"
        ? rawNodeVal.rounds_max
        : null;
    const minApprovals =
      typeof rawNodeVal.min_approvals === "number" && Number.isInteger(rawNodeVal.min_approvals)
        ? rawNodeVal.min_approvals
        : null;
    const promptRef = typeof rawNodeVal.prompt_ref === "string" ? rawNodeVal.prompt_ref : null;
    const disposition =
      rawNodeVal.disposition === "pr" || rawNodeVal.disposition === "report"
        ? rawNodeVal.disposition
        : null;
    const extraParams: Record<string, unknown> = {};
    for (const [pk, pv] of Object.entries(rawNodeVal)) {
      if (
        pk !== "kind" &&
        pk !== "phase" &&
        pk !== "scope" &&
        pk !== "collector" &&
        pk !== "rounds_max" &&
        pk !== "min_approvals" &&
        pk !== "prompt_ref" &&
        pk !== "disposition" &&
        pk !== "model" &&
        pk !== "effort"
      ) {
        extraParams[pk] = pv;
      }
    }
    const rawStageRoutes = rawRoutes[nodeName];
    const routes: Record<string, string> = {};
    if (rawStageRoutes !== undefined) {
      if (!isPlainRecord(rawStageRoutes)) {
        return { ok: false, error: `routes.${nodeName} 항목은 객체여야 합니다.` };
      }
      for (const [rk, rv] of Object.entries(rawStageRoutes)) {
        if (typeof rv === "string") {
          routes[rk] = rv;
        } else if (rv !== null && rv !== undefined) {
          routes[rk] = String(rv);
        }
      }
    }
    stages.push({
      name: nodeName,
      kind: stageKind,
      phase,
      scope,
      collector,
      roundsMax,
      minApprovals,
      promptRef,
      disposition,
      extraParams,
      routes,
    });
  }

  return {
    ok: true,
    doc: {
      id: typeof parsedRoot.id === "string" ? parsedRoot.id : "custom-workflow",
      version: 1,
      kind: "graph",
      description: typeof parsedRoot.description === "string" ? parsedRoot.description : "",
      entry: typeof parsedRoot.entry === "string" ? parsedRoot.entry : (stages[0]?.name ?? ""),
      stages,
      extraFields,
    },
  };
}

function needsYamlQuotes(value: string): boolean {
  if (value === "") return true;
  if (value === "true" || value === "false" || value === "null" || value === "~") return true;
  if (/^-?(?:0|[1-9]\d*)(?:\.\d+)?$/.test(value)) return true;
  if (/^\s|\s$/.test(value)) return true;
  if (/^[@*&!|>%`'"{[,]/u.test(value)) return true;
  if (value.includes(": ") || value.includes(" #") || value.includes("\n")) return true;
  if (
    value.includes(",") ||
    value.includes("{") ||
    value.includes("}") ||
    value.includes("[") ||
    value.includes("]")
  ) {
    return true;
  }
  return false;
}

function formatYamlScalar(value: unknown, inlineFlow = false): string {
  if (value === null || value === undefined) return "null";
  if (typeof value === "boolean") return value ? "true" : "false";
  if (typeof value === "number") return String(value);
  if (Array.isArray(value)) {
    return `[${value.map((item) => formatYamlScalar(item, true)).join(", ")}]`;
  }
  if (typeof value === "object") {
    const entries = Object.entries(value as Record<string, unknown>)
      .filter(([k]) => k !== "model" && k !== "effort")
      .map(([k, v]) => `${formatYamlKey(k)}: ${formatYamlScalar(v, true)}`);
    return `{${entries.join(", ")}}`;
  }
  const str = String(value);
  if (str.includes("\n") || str.includes("'")) {
    const escaped = str.replaceAll("\\", "\\\\").replaceAll('"', '\\"').replaceAll("\n", "\\n");
    return `"${escaped}"`;
  }
  if (inlineFlow ? needsYamlQuotes(str) : needsYamlQuotes(str) || str.startsWith("@")) {
    return `'${str}'`;
  }
  return str;
}

function formatYamlKey(key: string): string {
  if (/^[A-Za-z0-9_.-]+$/.test(key)) return key;
  return `'${key.replaceAll("'", "''")}'`;
}

export function serializeAfWorkflowYaml(doc: AfWorkflowDocument): string {
  const lines: string[] = [];
  lines.push(`id: ${formatYamlScalar(doc.id)}`);
  lines.push("version: 1");
  lines.push("kind: graph");
  if (doc.description.trim().length > 0) {
    lines.push(`description: ${formatYamlScalar(doc.description)}`);
  }
  if (doc.entry.trim().length > 0) {
    lines.push(`entry: ${formatYamlScalar(doc.entry)}`);
  }
  for (const [k, v] of Object.entries(doc.extraFields)) {
    if (k === "model" || k === "effort") continue;
    lines.push(`${formatYamlKey(k)}: ${formatYamlScalar(v)}`);
  }

  lines.push("nodes:");
  for (const stage of doc.stages) {
    const nodeEntries: [string, unknown][] = [["kind", stage.kind]];
    if (stage.phase) nodeEntries.push(["phase", stage.phase]);
    if (stage.scope) nodeEntries.push(["scope", stage.scope]);
    for (const [pk, pv] of Object.entries(stage.extraParams)) {
      if (pk === "model" || pk === "effort") continue;
      nodeEntries.push([pk, pv]);
    }
    if (stage.promptRef) nodeEntries.push(["prompt_ref", stage.promptRef]);
    if (stage.minApprovals !== null) nodeEntries.push(["min_approvals", stage.minApprovals]);
    if (stage.disposition) nodeEntries.push(["disposition", stage.disposition]);
    if (stage.collector) {
      nodeEntries.push(["collector", true]);
      nodeEntries.push(["rounds_max", stage.roundsMax ?? defaultPolicyRoundsKey(stage.kind)]);
    }
    const body = nodeEntries
      .map(([k, v]) => `${formatYamlKey(k)}: ${formatYamlScalar(v, true)}`)
      .join(", ");
    lines.push(`  ${formatYamlKey(stage.name)}: {${body}}`);
  }

  lines.push("routes:");
  for (const stage of doc.stages) {
    const entries = Object.entries(stage.routes).filter(
      ([k, v]) => k.trim().length > 0 && v.trim().length > 0,
    );
    if (entries.length === 0) continue;
    const body = entries
      .map(([k, v]) => `${formatYamlKey(k)}: ${formatYamlScalar(v, true)}`)
      .join(", ");
    lines.push(`  ${formatYamlKey(stage.name)}: {${body}}`);
  }

  return `${lines.join("\n")}\n`;
}

export function applyCollectorToStage(
  doc: AfWorkflowDocument,
  stageName: string,
  roundsMax?: AfStageRoundsMax,
): AfWorkflowDocument {
  return {
    ...doc,
    stages: doc.stages.map((stage) => {
      if (stage.name !== stageName) return stage;
      return {
        ...stage,
        collector: true,
        roundsMax: stage.roundsMax ?? roundsMax ?? defaultPolicyRoundsKey(stage.kind),
      };
    }),
  };
}

export function pickCycleCollectorTarget(
  doc: AfWorkflowDocument,
  finding: AfCompositionFinding,
): string | null {
  const stageNames = new Set(doc.stages.map((s) => s.name));
  if (finding.cycle && finding.cycle.length > 0) {
    for (const stage of doc.stages) {
      if (finding.cycle.includes(stage.name) && !stage.collector && stage.kind !== "done") {
        return stage.name;
      }
    }
    const first = finding.cycle.find((name) => stageNames.has(name));
    if (first) return first;
  }
  if (finding.path) {
    const parts = finding.path.split(".");
    for (const part of parts) {
      if (stageNames.has(part)) return part;
    }
  }
  return doc.stages.find((stage) => !stage.collector && stage.kind !== "done")?.name ?? null;
}

export interface FormattedCompositionFinding {
  readonly summary: string;
  readonly detail: string;
  readonly isCycle: boolean;
  readonly cycleNodes: readonly string[];
}

export function formatCompositionFinding(
  finding: AfCompositionFinding,
): FormattedCompositionFinding {
  const code = finding.code.toUpperCase();
  const cycleNodes = finding.cycle ?? [];
  const isCycle = code === "V07" || cycleNodes.length > 0 || /cycle|forward/i.test(finding.message);
  let summary = finding.message;
  if (code === "V01") {
    summary = "YAML 형식이나 필수 항목이 올바르지 않습니다.";
  } else if (isCycle) {
    summary =
      cycleNodes.length > 0
        ? `반복 허용이 켜져 있지 않은 단계(${cycleNodes.join(" → ")})로 되돌아가는 경로가 있습니다.`
        : "반복 허용이 켜져 있지 않은 단계로 되돌아가는 순환 경로가 있습니다.";
  } else if (code === "V12") {
    summary = "현재 단계에서는 지원하지 않는 작업 유형이 포함되어 있습니다.";
  } else if (code === "V14") {
    summary = "반복 허용 단계의 최대 반복 횟수(1~10 또는 정책 기본)가 올바르지 않습니다.";
  } else if (code === "V21") {
    summary = "모든 경로가 완료 또는 중단 처리로 이어져야 합니다.";
  } else if (/unknown field|unsupported/i.test(finding.message)) {
    summary = "작업 흐름 YAML에서 지원하지 않는 필드가 포함되어 있습니다.";
  }
  const detailParts = [
    finding.code,
    finding.path ? `path=${finding.path}` : null,
    finding.message,
    cycleNodes.length > 0 ? `cycle=${cycleNodes.join(" -> ")}` : null,
  ].filter(Boolean);
  return {
    summary,
    detail: detailParts.join(" · "),
    isCycle,
    cycleNodes,
  };
}

export interface FormattedStartRefusal {
  readonly title: string;
  readonly summary: string;
  readonly actionKind: "edit_workflow" | "upgrade_kit" | "none";
  readonly findings: readonly FormattedCompositionFinding[];
}

const START_REFUSAL_TEXT: ReadonlyMap<string, string> = new Map([
  [
    "managed_required",
    "이 작업 흐름은 관리 모드로만 시작할 수 있습니다. 관리 모드를 쓸 수 없으면 다른 흐름을 골라 주세요.",
  ],
  ["unknown_composition", "고른 작업 흐름을 찾지 못했습니다. 작업 흐름을 다시 골라 주세요."],
  [
    "dirty_leader",
    "프로젝트에 커밋하지 않은 변경이 있어 시작하지 않았습니다. 커밋한 뒤 다시 시작해 주세요.",
  ],
  ["detached_head", "프로젝트가 브랜치를 쓰고 있지 않습니다. 브랜치로 바꾼 뒤 다시 시작해 주세요."],
  ["on_hold", "작업이 멈춰 있어 새로 시작할 수 없습니다. 멈춤을 푼 뒤 다시 시작해 주세요."],
  [
    "at_capacity",
    "동시에 실행할 수 있는 작업 수를 모두 쓰고 있습니다. 실행 중인 작업이 끝난 뒤 다시 시작해 주세요.",
  ],
]);

interface StartRefusalReport {
  readonly refused: string;
  readonly team_pin?: { readonly label?: unknown; readonly routable?: unknown } | null;
}

function readStartRefusalReport(stdout: string): StartRefusalReport | null {
  for (const line of stdout.split("\n").reverse()) {
    let report: unknown;
    try {
      report = JSON.parse(line);
    } catch {
      continue;
    }
    if (
      typeof report === "object" &&
      report !== null &&
      "refused" in report &&
      typeof report.refused === "string"
    ) {
      return report as StartRefusalReport;
    }
  }
  return null;
}

export function explainStartRefusal(stdout: string | null | undefined): string | null {
  const report = readStartRefusalReport(stdout ?? "");
  if (!report) return null;
  if (report.refused !== "composition_conflicts_team_pin") {
    return START_REFUSAL_TEXT.get(report.refused) ?? null;
  }
  const pin = report.team_pin;
  if (pin?.routable === false) {
    return "팀이 정해 둔 흐름 파일은 아직 실행할 수 없습니다. .agent-flow/team.yaml의 composition을 바꾸거나 지워 주세요.";
  }
  if (typeof pin?.label === "string") {
    return `이 프로젝트는 팀이 ${pin.label} 흐름을 쓰도록 정해 두었습니다. 그 흐름을 고르거나 .agent-flow/team.yaml의 composition을 바꿔 주세요.`;
  }
  return "이 프로젝트는 팀이 쓸 흐름을 정해 두었습니다. .agent-flow/team.yaml의 composition을 확인해 주세요.";
}

export function formatStartRefusal(
  diagnostic: AfStartRefusalDiagnostic | undefined,
  fallbackMessage?: string | null,
  refusalCode?: string | null,
  stdout?: string | null,
): FormattedStartRefusal {
  if (!diagnostic) {
    if (refusalCode === "unsupported_af_coding_provider") {
      return {
        title: "이 프로바이더로는 코딩 작업을 시작할 수 없습니다",
        summary:
          fallbackMessage ||
          "선택한 프로바이더는 `af start --provider` 코딩 위임을 지원하지 않습니다. 다른 프로바이더로 자동 대체하지 않습니다.",
        actionKind: "none",
        findings: [],
      };
    }
    if (refusalCode === "unknown_provider") {
      return {
        title: "서버 목록에 없는 프로바이더입니다",
        summary:
          fallbackMessage ||
          "선택한 프로바이더가 서버가 명시한 프로바이더 목록에 없어 시작할 수 없습니다. 다른 프로바이더로 자동 대체하지 않습니다.",
        actionKind: "none",
        findings: [],
      };
    }
    if (refusalCode === "provider_disabled") {
      return {
        title: "비활성화된 프로바이더입니다",
        summary:
          fallbackMessage ||
          "선택한 프로바이더가 설정에서 비활성화되어 있어 시작할 수 없습니다. 다른 프로바이더로 자동 대체하지 않습니다.",
        actionKind: "none",
        findings: [],
      };
    }
    if (refusalCode === "managed_cost_unobserved") {
      return {
        title: "Codex 관리 모드 시작이 거부되었습니다",
        summary:
          fallbackMessage ||
          "codex 관리 모드 워커는 비용을 관측하지 않아 시작할 수 없습니다. 모델과 관리 모드 없이 codex로 시작해 주세요.",
        actionKind: "none",
        findings: [],
      };
    }
    return {
      title: "작업을 시작하지 못했습니다",
      summary:
        explainStartRefusal(stdout) ||
        fallbackMessage ||
        "실행 조건을 확인한 뒤 다시 시도해 주세요.",
      actionKind: "none",
      findings: [],
    };
  }
  if (diagnostic.code === "composition_invalid") {
    const findings = (diagnostic.errors ?? []).map(formatCompositionFinding);
    const firstSummary = findings[0]?.summary;
    return {
      title: "작업 흐름에 오류가 있어 시작할 수 없습니다",
      summary:
        firstSummary ??
        "선택한 작업 흐름 정의가 검증을 통과하지 못했습니다. 작업 흐름 편집에서 문제를 수정해 주세요.",
      actionKind: "edit_workflow",
      findings,
    };
  }
  if (diagnostic.code === "kit_too_old") {
    return {
      title: "프로젝트 엔진 업데이트가 필요합니다",
      summary:
        "현재 프로젝트에 설치된 실행 엔진 버전이 오래되어 사용자 정의 작업 흐름을 시작할 수 없습니다.",
      actionKind: "upgrade_kit",
      findings: [],
    };
  }
  return {
    title: "진행 중인 작업이 있어 엔진을 업데이트하지 못했습니다",
    summary: "실행 중인 작업이 모두 끝난 뒤 프로젝트 엔진을 업데이트하고 다시 시작해 주세요.",
    actionKind: "none",
    findings: [],
  };
}
