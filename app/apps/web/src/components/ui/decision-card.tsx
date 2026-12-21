import { cn } from "cn";
import * as React from "react";
import { Badge, Chip } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { DsIcon } from "@/components/ui/ds-icon";
import { useI18n } from "@/lib/i18n";
import { useDecisionMetricsContext } from "./decision-metrics-summary";

type Rec = Record<string, unknown>;
type Dict = Readonly<Record<string, string>>;
type Labels = ReadonlyMap<string, string>;

const MAX_UNVERIFIED_ITEMS = 24;
const MAX_EVIDENCE_LINE = 1_000_000;
const MAX_EVIDENCE_PATH_CHARS = 256;
const FORBIDDEN_TITLE_PHRASES = ["agentflow 검증 요약", "actiondescriptor"] as const;
const KNOWN_TOP_KEYS = new Set(
  "impact pros cons recommendation unverified unverifiedOverflow triangulation groundingSkipped".split(
    " ",
  ),
);
const ROOM_ACTION_LABELS: Dict = {
  save_research_artifact: "시장조사 문서 저장",
  generate_wireframe_preview: "와이어프레임 프리뷰 생성",
  start_coding_new_branch: "기존 프로젝트 새 브랜치로 코딩 시작",
  create_new_project: "새 프로젝트 만들기",
  continue_with_bot: "담당 봇 1:1로 이어가기",
  dismiss: "닫기",
};
const FIELD_LABELS: Dict = {
  impact: "영향 범위",
  pros: "장점",
  cons: "단점",
  recommendation: "추천",
};
const CODE_SUFFIXES: Dict = {
  no_evidence: "(근거 없음)",
  file_not_found: "(파일 없음)",
  line_out_of_range: "(줄 범위 밖)",
  quote_not_found: "(대화에 없음)",
  invalid_evidence: "(근거 형식 오류)",
  option_mismatch: "(추천 대상 옵션 없음)",
  evidence_rejected: "(근거 구조 오류로 전체 제외)",
};
const COMMENT_KIND_LABELS: Dict = {
  lint_suppression: "린트 억제 주석",
  explanatory_comment: "설명 주석",
  doc_in_body: "함수 본문 문서 주석",
  inner_doc_in_private_mod: "비공개 모듈 내부 문서 주석",
  dangling_doc: "대상 없는 문서 주석",
  non_public_doc: "비공개 문서 주석",
};
const KIND_CHIPS: Dict = {
  file_line: "파일",
  measured_value: "실측",
  link: "링크",
  conversation_ref: "대화",
};
const QUOTE_CHIP_MAX_SCALARS = 80;
const HOST_PROVENANCE_NOTICE = "에이전트 제시 근거 · 호스트는 형식과 원본 존재만 확인";
const OUTCOME_LABELS = { agree: "합의", split: "갈림", abstain: "교차 확인 실패" } as const;
const INDEPENDENCE_LABELS = {
  same_provider: "같은 프로바이더 확인",
  cross_provider: "서로 다른 프로바이더 확인",
} as const;
const EMBER_TINT: React.CSSProperties = {
  background: "color-mix(in oklch, var(--ember) 10%, transparent)",
  borderColor: "color-mix(in oklch, var(--ember) 30%, transparent)",
};
const WELL_ROW =
  "well flex flex-wrap items-center gap-1.5 rounded-[var(--r-sm)] px-[var(--s2u)] py-[var(--s1u)]";
const SUB_BOX =
  "flex flex-col gap-[var(--s1u)] rounded-[var(--r-sm)] border border-line bg-s1 p-[var(--s2u)]";
const DASHED_PILL =
  "inline-flex w-fit items-center gap-[var(--s1u)] rounded-[var(--r-pill)] border border-dashed border-line-2 px-[var(--s2u)] py-0.5 t-2xs font-semibold";
const EMBER_PILL =
  "inline-flex shrink-0 items-center rounded-[var(--r-pill)] border px-[var(--s2u)] py-0.5 t-3xs font-semibold text-fg";
const MONO_FG2 = "mono min-w-0 break-all t-2xs text-fg2";
const ROW = "flex flex-wrap items-center gap-1.5";
const LIST = "m-0 flex list-none flex-col gap-1.5 p-0";

export interface EvidenceItem {
  readonly kind: string;
  readonly path?: string;
  readonly line?: number;
  readonly lineEnd?: number;
  readonly command?: string;
  readonly output?: string;
  readonly metric?: string;
  readonly value?: string;
  readonly url?: string;
  readonly title?: string;
  readonly note?: string;
  readonly messageId?: string;
  readonly quote?: string;
}
export interface EvidenceClaim {
  readonly text: string;
  readonly evidence: readonly EvidenceItem[];
}
export interface OptionClaims {
  readonly impact: readonly EvidenceClaim[];
  readonly pros: readonly EvidenceClaim[];
  readonly cons: readonly EvidenceClaim[];
}
export interface DecisionRecommendation {
  readonly optionId: string;
  readonly reason: string;
  readonly evidence: readonly EvidenceItem[];
}
export interface UnverifiedItem {
  readonly text: string;
  readonly optionId?: string;
  readonly field?: string;
  readonly origin?: string;
  readonly code?: string;
}
export type TriangulationOutcome = "agree" | "split" | "abstain";
export type TriangulationIndependence = "cross_provider" | "same_provider";
export interface TriangulationVote {
  readonly source: string;
  readonly optionId: string;
  readonly reason: string;
  readonly evidenceRefs: readonly string[];
}
export interface CardTriangulation {
  readonly mode: string;
  readonly independence?: TriangulationIndependence;
  readonly votes: readonly TriangulationVote[];
  readonly outcome: TriangulationOutcome;
  readonly evidenceCheck: {
    readonly verified: readonly string[];
    readonly failed: readonly string[];
  };
}
export interface CardEvidence {
  readonly recommendation?: DecisionRecommendation;
  readonly unverified: readonly UnverifiedItem[];
  readonly unverifiedOverflow: number;
  readonly triangulation?: CardTriangulation;
  readonly groundingSkipped?: number;
}
export interface ParsedRoomCardDecision {
  readonly evidenceState: "legacy" | "missing_evidence" | "present";
  readonly options: readonly {
    readonly optionId: string;
    readonly label: string;
    readonly claims: OptionClaims;
  }[];
  readonly evidence: CardEvidence;
}
export interface CommentPolicyReport {
  readonly checked: true;
  readonly violations: readonly {
    readonly file: string;
    readonly line: number;
    readonly kind: string;
    readonly rule: string;
    readonly message: string;
  }[];
  readonly totalCount: number;
  readonly truncated: boolean;
  readonly partialContext: boolean;
}

export const EMPTY_OPTION_CLAIMS: OptionClaims = { impact: [], pros: [], cons: [] };
const EMPTY_CARD: CardEvidence = { unverified: [], unverifiedOverflow: 0 };

const isRec = (v: unknown): v is Rec => typeof v === "object" && v !== null && !Array.isArray(v);
const str = (o: Rec, k: string) => (typeof o[k] === "string" ? (o[k] as string) : undefined);
const pickStr = (o: Rec, ks: readonly string[]) =>
  ks.map((k) => str(o, k)).find((v): v is string => v !== undefined) ?? "";
const int = (o: Rec, k: string) =>
  typeof o[k] === "number" && Number.isInteger(o[k]) && Number.isFinite(o[k])
    ? (o[k] as number)
    : undefined;
const parseOptionalInt = (o: Rec, k: string, rejectMalformed: boolean) => {
  const v = o[k];
  if (v === undefined || v === null) return undefined;
  if (typeof v === "number" && Number.isInteger(v) && Number.isFinite(v)) return v;
  return rejectMalformed ? -1 : undefined;
};
const mapObj = <T,>(raw: unknown, fn: (o: Rec, i: number) => T | null): T[] =>
  Array.isArray(raw)
    ? raw.flatMap((e, i) => {
        const v = isRec(e) ? fn(e, i) : null;
        return v === null ? [] : [v];
      })
    : [];

const isHidden = (c: number) =>
  c <= 0x1f ||
  (c >= 0x7f && c <= 0x9f) ||
  c === 0x061c ||
  (c >= 0x200b && c <= 0x200f) ||
  (c >= 0x2028 && c <= 0x202e) ||
  c === 0x2060 ||
  (c >= 0x2066 && c <= 0x2069) ||
  c === 0xfeff ||
  (c >= 0xe0000 && c <= 0xe007f);
const hasHidden = (raw: string) => Array.from(raw).some((ch) => isHidden(ch.codePointAt(0) ?? 0));
export const cleanText = (raw: string | undefined, keepNl = false) =>
  typeof raw !== "string"
    ? ""
    : Array.from(raw)
        .filter((ch) => {
          const cp = ch.codePointAt(0);
          return cp !== undefined && (!isHidden(cp) || (keepNl && (ch === "\n" || ch === "\t")));
        })
        .join("")
        .trim();
const isCanonicalVoteSource = (s: string) =>
  s === "proposer" || s === "paraphrase" || s.startsWith("provider:");

function sanitizeVoteSource(raw: string | undefined): string {
  if (typeof raw !== "string") return "";
  if (raw === "proposer" || raw === "paraphrase") return raw;
  if (!hasHidden(raw) && raw.startsWith("provider:")) {
    const rawProvider = raw.slice(9);
    const provider = cleanText(rawProvider);
    return provider && provider === rawProvider ? `provider:${provider}` : "";
  }
  const cleaned = cleanText(raw);
  return isCanonicalVoteSource(cleaned) ? "" : cleaned;
}

const containsForbiddenTitlePhrase = (text: string) => {
  const lower = text.trim().toLowerCase();
  return FORBIDDEN_TITLE_PHRASES.some((p) => lower.includes(p));
};

function parseIPv4Octets(host: string): readonly [number, number, number, number] | null {
  const m = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(host);
  if (!m) return null;
  const nums = [Number(m[1]), Number(m[2]), Number(m[3]), Number(m[4])] as const;
  return nums.every((n) => n >= 0 && n <= 255) ? nums : null;
}

function isForbiddenIPv4([a, b, c]: readonly [number, number, number, number]): boolean {
  return (
    a === 0 ||
    a === 10 ||
    a === 127 ||
    a >= 224 ||
    (a === 169 && b === 254) ||
    (a === 172 && b >= 16 && b <= 31) ||
    (a === 192 && b === 168) ||
    (a === 100 && (b & 0xc0) === 64) ||
    (a === 192 && b === 0 && (c === 0 || c === 2)) ||
    (a === 198 && (b === 18 || b === 19)) ||
    (a === 198 && b === 51 && c === 100) ||
    (a === 203 && b === 0 && c === 113)
  );
}

function parseIPv6Hextets(raw: string): number[] | null {
  if (!raw || raw.includes("%")) return null;
  const parts = raw.split("::");
  if (parts.length > 2) return null;
  const parseSide = (side: string, allowV4: boolean): number[] | null => {
    if (!side) return [];
    const tokens = side.split(":");
    const out: number[] = [];
    for (let i = 0; i < tokens.length; i += 1) {
      const tok = tokens[i] ?? "";
      if (allowV4 && i === tokens.length - 1 && tok.includes(".")) {
        const v4 = parseIPv4Octets(tok);
        if (!v4) return null;
        out.push((v4[0] << 8) | v4[1], (v4[2] << 8) | v4[3]);
      } else {
        if (!/^[0-9a-fA-F]{1,4}$/.test(tok)) return null;
        out.push(Number.parseInt(tok, 16));
      }
    }
    return out;
  };
  const left = parseSide(parts[0] ?? "", parts.length === 1);
  if (!left) return null;
  if (parts.length === 1) return left.length === 8 ? left : null;
  const right = parseSide(parts[1] ?? "", true);
  if (!right || left.length + right.length >= 8) return null;
  return [...left, ...new Array<number>(8 - left.length - right.length).fill(0), ...right];
}

function isForbiddenIPv6(s: readonly number[]): boolean {
  const zero0to4 = s[0] === 0 && s[1] === 0 && s[2] === 0 && s[3] === 0 && s[4] === 0;
  if (zero0to4 && s[5] === 0xffff) {
    return isForbiddenIPv4([
      (s[6] ?? 0) >> 8,
      (s[6] ?? 0) & 0xff,
      (s[7] ?? 0) >> 8,
      (s[7] ?? 0) & 0xff,
    ]);
  }
  const s0 = s[0] ?? 0;
  const s1 = s[1] ?? 0;
  const s2 = s[2] ?? 0;
  return (
    (zero0to4 && s[5] === 0) ||
    (s0 & 0xff00) === 0xff00 ||
    (s0 === 0x0064 && s1 === 0xff9b && s2 === 0 && s[3] === 0 && s[4] === 0 && s[5] === 0) ||
    (s0 === 0x0064 && s1 === 0xff9b && s2 === 0x0001) ||
    s0 === 0x2002 ||
    (s0 === 0x2001 && s1 === 0x0000) ||
    (s0 & 0xfe00) === 0xfc00 ||
    (s0 & 0xffc0) === 0xfe80 ||
    (s0 & 0xffc0) === 0xfec0 ||
    (s0 === 0x2001 && s1 === 0x0db8)
  );
}

export function isSafeReadonlyWebUrl(raw: string | undefined): string | null {
  if (typeof raw !== "string" || hasHidden(raw)) return null;
  const trimmed = raw.trim();
  if (!trimmed || trimmed.length > 2048) return null;
  const schemeSep = trimmed.indexOf("://");
  if (schemeSep < 0) return null;
  const rawAuth = trimmed.slice(schemeSep + 3).split(/[/?#\\]/, 1)[0] ?? "";
  if (rawAuth.includes("@")) return null;
  let u: URL;
  try {
    u = new URL(trimmed);
  } catch {
    return null;
  }
  const ok = u.protocol === "http:" || u.protocol === "https:";
  if (!ok || u.href.length > 2048 || u.username || u.password || !u.hostname) return null;
  if (u.hostname.startsWith("[") && u.hostname.endsWith("]")) {
    const segs = parseIPv6Hextets(u.hostname.slice(1, -1));
    return segs && !isForbiddenIPv6(segs) ? u.href : null;
  }
  const host = u.hostname.replace(/\.+$/, "").toLowerCase();
  if (!host || host.includes("%")) return null;
  const v4 = parseIPv4Octets(host);
  if (v4) return isForbiddenIPv4(v4) ? null : u.href;
  const blockedSuffix = [".localhost", ".local", ".internal", ".ts.net"].some((s) =>
    host.endsWith(s),
  );
  return host === "localhost" || !host.includes(".") || blockedSuffix ? null : u.href;
}

export function validateFileLinePath(raw: string | undefined): string | null {
  if (typeof raw !== "string" || hasHidden(raw)) return null;
  const trimmed = raw.trim();
  if (!trimmed || Array.from(trimmed).length > MAX_EVIDENCE_PATH_CHARS) return null;
  if (
    trimmed.startsWith("/") ||
    trimmed.startsWith("~") ||
    trimmed.startsWith("\\") ||
    trimmed.includes("://") ||
    /^[A-Za-z]:/.test(trimmed) ||
    trimmed.split(/[/\\]/).some((seg) => seg === "..")
  ) {
    return null;
  }
  return trimmed;
}

function isValidStoredEvidenceItem(item: EvidenceItem): boolean {
  if (typeof item.kind !== "string" || hasHidden(item.kind)) return false;
  const kind = item.kind.trim();
  if (!kind) return false;
  if (kind === "file_line") {
    const validLine =
      typeof item.line === "number" &&
      Number.isInteger(item.line) &&
      item.line >= 1 &&
      item.line <= MAX_EVIDENCE_LINE;
    const validEnd =
      item.lineEnd === undefined ||
      item.lineEnd === null ||
      (validLine &&
        typeof item.lineEnd === "number" &&
        Number.isInteger(item.lineEnd) &&
        item.lineEnd >= (item.line ?? 0) &&
        item.lineEnd <= MAX_EVIDENCE_LINE);
    return validateFileLinePath(item.path) !== null && validLine && validEnd;
  }
  if (kind === "command_output") {
    return cleanText(item.command).length > 0 && cleanText(item.output, true).length > 0;
  }
  if (kind === "measured_value") {
    return cleanText(item.metric).length > 0 && cleanText(item.value).length > 0;
  }
  if (kind === "link") return isSafeReadonlyWebUrl(item.url) !== null;
  if (kind === "conversation_ref") return cleanText(item.quote) !== "";
  return true;
}

const parseStrings = (raw: unknown): string[] =>
  Array.isArray(raw)
    ? raw.map((x) => (typeof x === "string" ? cleanText(x) : "")).filter(Boolean)
    : [];

const parseEvidence = (raw: unknown): EvidenceItem[] =>
  mapObj(raw, (e) => {
    const rawKind = str(e, "kind");
    if (!rawKind?.trim()) return null;
    const isFileLine = rawKind.trim() === "file_line";
    return {
      kind: rawKind,
      path: str(e, "path"),
      line: parseOptionalInt(e, "line", isFileLine),
      lineEnd: parseOptionalInt(e, "lineEnd", isFileLine),
      command: str(e, "command"),
      output: str(e, "output"),
      metric: str(e, "metric"),
      value: str(e, "value"),
      url: str(e, "url"),
      title: str(e, "title"),
      note: str(e, "note"),
      messageId: str(e, "messageId"),
      quote: str(e, "quote"),
    };
  });

const parseClaims = (raw: unknown): EvidenceClaim[] =>
  mapObj(raw, (e) => {
    const text = cleanText(str(e, "text"));
    return text ? { text, evidence: parseEvidence(e.evidence) } : null;
  });

function parseTriangulation(raw: unknown): CardTriangulation | undefined {
  if (!isRec(raw)) return undefined;
  const mode = str(raw, "mode");
  if (mode === "off" || (mode !== "auto" && mode !== "manual")) return undefined;
  const out = str(raw, "outcome");
  if (out !== "agree" && out !== "split" && out !== "abstain") return undefined;
  const rawInd = str(raw, "independence");
  const independence: TriangulationIndependence | undefined =
    rawInd === "cross_provider" || rawInd === "same_provider" ? rawInd : undefined;
  const votes = mapObj(raw.votes, (e) => {
    const v: TriangulationVote = {
      source: sanitizeVoteSource(str(e, "source")),
      optionId: cleanText(str(e, "optionId")),
      reason: cleanText(str(e, "reason")),
      evidenceRefs: parseStrings(e.evidenceRefs),
    };
    return v.source || v.optionId || v.reason || v.evidenceRefs.length ? v : null;
  });
  const chk = isRec(raw.evidenceCheck) ? raw.evidenceCheck : null;
  return {
    mode,
    ...(independence ? { independence } : {}),
    votes,
    outcome: out,
    evidenceCheck: {
      verified: chk ? parseStrings(chk.verified) : [],
      failed: chk ? parseStrings(chk.failed) : [],
    },
  };
}

const parseOptionClaims = (c: Rec): OptionClaims => ({
  impact: parseClaims(c.impact),
  pros: parseClaims(c.pros),
  cons: parseClaims(c.cons),
});

function parseRawCardEvidence(c: Rec): CardEvidence {
  const r = isRec(c.recommendation) ? c.recommendation : null;
  const recommendation: DecisionRecommendation | undefined = r
    ? {
        optionId: cleanText(str(r, "optionId")),
        reason: cleanText(str(r, "reason")),
        evidence: parseEvidence(r.evidence),
      }
    : undefined;
  const unverified = mapObj(c.unverified, (e) => {
    const text = cleanText(str(e, "text"));
    if (!text) return null;
    const optionId = cleanText(str(e, "optionId")) || undefined;
    const field = cleanText(str(e, "field")) || undefined;
    const origin = cleanText(str(e, "origin")) || undefined;
    const code = cleanText(str(e, "code")) || undefined;
    return { text, optionId, field, origin, code };
  });
  const overflow = int(c, "unverifiedOverflow");
  const triangulation = parseTriangulation(c.triangulation);
  const groundingSkipped = groundingSkippedOf(c);
  return {
    ...(recommendation ? { recommendation } : {}),
    unverified,
    unverifiedOverflow: overflow && overflow > 0 ? overflow : 0,
    ...(triangulation ? { triangulation } : {}),
    ...(groundingSkipped > 0 ? { groundingSkipped } : {}),
  };
}

function filterStoredClaims(
  claims: readonly EvidenceClaim[],
  optionId: string | undefined,
  field: string,
  moved: UnverifiedItem[],
): EvidenceClaim[] {
  const kept: EvidenceClaim[] = [];
  for (const claim of claims) {
    const text = cleanText(claim.text);
    if (!text || containsForbiddenTitlePhrase(text)) continue;
    const hadRaw = claim.evidence.length > 0;
    const validEv = claim.evidence.filter(isValidStoredEvidenceItem);
    if (!validEv.length) {
      moved.push({
        text,
        ...(optionId ? { optionId } : {}),
        field,
        origin: "host",
        code: hadRaw ? "invalid_evidence" : "no_evidence",
      });
    } else {
      kept.push({ text, evidence: validEv });
    }
  }
  return kept;
}

function normalizeStoredDecision(
  optionEntries: readonly (readonly [string, OptionClaims])[],
  blockClaims: OptionClaims,
  rawEvidence: CardEvidence,
): {
  readonly optionClaims: readonly OptionClaims[];
  readonly blockClaims: OptionClaims;
  readonly evidence: CardEvidence;
} {
  const validIds = new Set(optionEntries.map(([id]) => cleanText(id)).filter(Boolean));
  const moved: UnverifiedItem[] = [];
  const optionClaims = optionEntries.map(([rawId, c]) => {
    const optId = cleanText(rawId) || undefined;
    return {
      impact: filterStoredClaims(c.impact, optId, "impact", moved),
      pros: filterStoredClaims(c.pros, optId, "pros", moved),
      cons: filterStoredClaims(c.cons, optId, "cons", moved),
    };
  });
  const guardedBlock: OptionClaims = {
    impact: filterStoredClaims(blockClaims.impact, undefined, "impact", moved),
    pros: filterStoredClaims(blockClaims.pros, undefined, "pros", moved),
    cons: filterStoredClaims(blockClaims.cons, undefined, "cons", moved),
  };

  let recommendation: DecisionRecommendation | undefined;
  if (rawEvidence.recommendation) {
    const r = rawEvidence.recommendation;
    const reason = cleanText(r.reason);
    const optId = cleanText(r.optionId);
    const hadRaw = r.evidence.length > 0;
    const validEv = r.evidence.filter(isValidStoredEvidenceItem);
    if (reason && !containsForbiddenTitlePhrase(reason)) {
      if (!optId || !validIds.has(optId)) {
        moved.push({
          text: reason,
          field: "recommendation",
          origin: "host",
          code: "option_mismatch",
        });
      } else if (!validEv.length) {
        moved.push({
          text: reason,
          optionId: optId,
          field: "recommendation",
          origin: "host",
          code: hadRaw ? "invalid_evidence" : "no_evidence",
        });
      } else {
        recommendation = { optionId: optId, reason, evidence: validEv };
      }
    }
  }

  const unverified: UnverifiedItem[] = [];
  for (const item of rawEvidence.unverified) {
    const text = cleanText(item.text);
    if (!text || containsForbiddenTitlePhrase(text)) continue;
    const origin = cleanText(item.origin) || "agent";
    unverified.push({
      text,
      optionId: cleanText(item.optionId) || undefined,
      field: cleanText(item.field) || undefined,
      origin,
      code: cleanText(item.code) || undefined,
    });
  }
  unverified.push(...moved);

  let overflow = Math.max(0, rawEvidence.unverifiedOverflow);
  if (unverified.length > MAX_UNVERIFIED_ITEMS) {
    overflow = Math.min(
      Number.MAX_SAFE_INTEGER,
      overflow + (unverified.length - MAX_UNVERIFIED_ITEMS),
    );
    unverified.length = MAX_UNVERIFIED_ITEMS;
  }

  return {
    optionClaims,
    blockClaims: guardedBlock,
    evidence: {
      ...(recommendation ? { recommendation } : {}),
      unverified,
      unverifiedOverflow: overflow,
      ...(rawEvidence.triangulation ? { triangulation: rawEvidence.triangulation } : {}),
      ...(rawEvidence.groundingSkipped ? { groundingSkipped: rawEvidence.groundingSkipped } : {}),
    },
  };
}

export const isOptionClaimsEmpty = (c: OptionClaims | undefined) =>
  !c || (!c.impact.length && !c.pros.length && !c.cons.length);
export const isCardEvidenceEmpty = (e: CardEvidence | undefined) =>
  !e ||
  (!e.recommendation &&
    !e.unverified.length &&
    !e.unverifiedOverflow &&
    !e.triangulation &&
    !e.groundingSkipped);

function genUiContainerOrder(record: Rec): Rec[] {
  const content = isRec(record.content) ? record.content : null;
  const contentPayload = content && isRec(content.payload) ? content.payload : null;
  const payload = isRec(record.payload) ? record.payload : null;
  return [contentPayload, content, payload, record].filter(isRec);
}

export function firstGenUiArray(record: Rec, keys: readonly string[]): unknown[] {
  const containers = genUiContainerOrder(record);
  for (const nonEmpty of [true, false]) {
    for (const c of containers) {
      for (const k of keys) {
        const v = c[k];
        if (Array.isArray(v) && (!nonEmpty || v.length > 0)) return v;
      }
    }
  }
  return [];
}

export function findGenUiDecisionContainer(record: Rec, allowOptions = true): Rec | null {
  const list = genUiContainerOrder(record);
  if (!allowOptions) {
    return (
      list.find((c) => Array.isArray(c.fields) && c.fields.length > 0) ??
      list.find((c) => Array.isArray(c.fields)) ??
      list.find((c) => Object.keys(c).some((k) => KNOWN_TOP_KEYS.has(k))) ??
      null
    );
  }
  return (
    list.find(
      (c) =>
        (Array.isArray(c.options) && c.options.length > 0) ||
        (Array.isArray(c.items) && c.items.length > 0),
    ) ??
    list.find((c) => Array.isArray(c.options) || Array.isArray(c.items)) ??
    list.find((c) => Object.keys(c).some((k) => KNOWN_TOP_KEYS.has(k))) ??
    null
  );
}

export function resolveGenUiChoiceDecision<
  T extends Partial<OptionClaims> & { readonly id: string },
>(items: readonly T[], container: Rec | null, preEv?: CardEvidence) {
  const rawOpts = container
    ? Array.isArray(container.options)
      ? container.options.filter(isRec)
      : Array.isArray(container.items)
        ? container.items.filter(isRec)
        : null
    : null;
  const entries = items.map((item, idx) => {
    const raw = rawOpts ? (rawOpts[idx] ?? null) : null;
    const claims: OptionClaims = {
      impact: parseClaims(item.impact ?? raw?.impact),
      pros: parseClaims(item.pros ?? raw?.pros),
      cons: parseClaims(item.cons ?? raw?.cons),
    };
    return [cleanText(item.id), claims] as const;
  });
  const rawEv = preEv ?? (container ? parseRawCardEvidence(container) : EMPTY_CARD);
  const normalized = normalizeStoredDecision(entries, EMPTY_OPTION_CLAIMS, rawEv);
  return { claimsByItemIndex: normalized.optionClaims, evidence: normalized.evidence };
}

export function resolveGenUiFormDecision(
  container: Rec | null,
  preClaims?: OptionClaims,
  preEv?: CardEvidence,
) {
  const rawClaims = preClaims ?? (container ? parseOptionClaims(container) : EMPTY_OPTION_CLAIMS);
  const rawEv = preEv ?? (container ? parseRawCardEvidence(container) : EMPTY_CARD);
  const normalized = normalizeStoredDecision([], rawClaims, rawEv);
  return { blockClaims: normalized.blockClaims, evidence: normalized.evidence };
}

function tryJson(raw: unknown): unknown {
  if (typeof raw !== "string") return raw;
  try {
    return raw.trim() ? JSON.parse(raw) : undefined;
  } catch {
    return undefined;
  }
}

export function parseRoomOwnerCardDecision(
  card: {
    readonly optionsJson?: string | unknown | null;
    readonly evidenceJson?: string | Rec | null;
  },
  knownOptions?: readonly { readonly optionId: string; readonly label: string }[],
): ParsedRoomCardDecision {
  const dec = tryJson(card.optionsJson);
  const rawItems = Array.isArray(dec)
    ? dec
    : isRec(dec) && Array.isArray(dec.options)
      ? dec.options
      : [];
  const labelById = new Map(
    (knownOptions ?? []).map((o) => [cleanText(o.optionId), cleanText(o.label)]),
  );
  const parsedOpts = mapObj(rawItems, (e, idx) => {
    const kind = pickStr(e, ["actionKind", "action_kind", "action", "kind"]).trim().toLowerCase();
    const fallbackLabel = ROOM_ACTION_LABELS[kind];
    if (!fallbackLabel) return null;
    const optionId = cleanText(pickStr(e, ["optionId", "option_id", "id"])) || `opt-${kind}-${idx}`;
    const label =
      cleanText(pickStr(e, ["label", "title"])) || labelById.get(optionId) || fallbackLabel;
    return { optionId, label, claims: parseOptionClaims(e) };
  });
  const val = card.evidenceJson == null ? null : tryJson(card.evidenceJson);
  const rec = isRec(val) ? val : null;
  const ks = rec ? Object.keys(rec) : null;
  const hasEmpty = Boolean(
    ks &&
      (!ks.length || (ks.every((k) => KNOWN_TOP_KEYS.has(k)) && rec?.triangulation === undefined)),
  );
  const rawEv = rec ? parseRawCardEvidence(rec) : EMPTY_CARD;
  const normalized = normalizeStoredDecision(
    parsedOpts.map((o) => [o.optionId, o.claims] as const),
    EMPTY_OPTION_CLAIMS,
    rawEv,
  );
  const options = parsedOpts.map((o, i) => ({
    optionId: o.optionId,
    label: o.label,
    claims: normalized.optionClaims[i] ?? EMPTY_OPTION_CLAIMS,
  }));
  const hasAny =
    options.some((o) => !isOptionClaimsEmpty(o.claims)) ||
    !isCardEvidenceEmpty(normalized.evidence);
  return {
    evidenceState: hasAny ? "present" : hasEmpty ? "missing_evidence" : "legacy",
    options,
    evidence: normalized.evidence,
  };
}

export function parseCommentPolicyReport(raw: unknown): CommentPolicyReport | undefined {
  if (!isRec(raw) || raw.checked !== true) return undefined;
  const violations = mapObj(raw.violations, (e) => {
    const file = cleanText(str(e, "file"));
    const line = int(e, "line");
    const kind = cleanText(str(e, "kind"));
    return file && line !== undefined && line >= 1 && kind
      ? { file, line, kind, rule: cleanText(str(e, "rule")), message: cleanText(str(e, "message")) }
      : null;
  });
  const total = int(raw, "totalCount");
  return {
    checked: true,
    violations,
    totalCount:
      total !== undefined && total >= 0 ? Math.max(total, violations.length) : violations.length,
    truncated: raw.truncated === true,
    partialContext: raw.partialContext === true,
  };
}

const formatSource = (s: string) => {
  const safe = sanitizeVoteSource(s);
  return safe === "proposer"
    ? "제안자"
    : safe === "paraphrase"
      ? "재표현 확인"
      : safe.startsWith("provider:")
        ? `2차 확인 (${safe.slice(9) || "외부"})`
        : safe || "확인";
};

export function uniqKeys(values: readonly string[]): string[] {
  const seen = new Map<string, number>();
  return values.map((v) => {
    const n = (seen.get(v) ?? 0) + 1;
    seen.set(v, n);
    return n === 1 ? v : `${v}#${n}`;
  });
}

export function voteRefLabel(raw: string): string {
  const ref = cleanText(raw);
  return ref === "conv:purged" ? "삭제된 인용" : ref.startsWith("conv:") ? "대화 인용" : ref;
}

export function voteRefLabels(refs: readonly string[]): string[] {
  return [...new Set(refs.map(voteRefLabel).filter(Boolean))];
}

function diffRefsOf(votes: readonly TriangulationVote[]): ReadonlySet<string> {
  if (votes.length < 2) return new Set(votes.flatMap((v) => voteRefLabels(v.evidenceRefs)));
  const counts = new Map<string, number>();
  for (const v of votes) {
    for (const r of voteRefLabels(v.evidenceRefs)) {
      counts.set(r, (counts.get(r) ?? 0) + 1);
    }
  }
  return new Set([...counts.entries()].filter(([, n]) => n < votes.length).map(([r]) => r));
}

function quoteChipText(raw: string | undefined): string {
  const scalars = Array.from(cleanText(raw));
  const text =
    scalars.length > QUOTE_CHIP_MAX_SCALARS
      ? `${scalars.slice(0, QUOTE_CHIP_MAX_SCALARS - 1).join("")}…`
      : scalars.join("");
  return text ? `“${text}”` : "";
}

export const OriginalMessageContext = React.createContext<{
  readonly open: (messageId: string) => void;
  readonly pending: boolean;
} | null>(null);

export function DecisionEvidenceItemView({ item }: { readonly item: EvidenceItem }) {
  const original = React.use(OriginalMessageContext);
  const kind = cleanText(item.kind);
  const note = cleanText(item.note);
  if (kind === "command_output") {
    const cmd = cleanText(item.command);
    const lines = cleanText(item.output, true).split("\n");
    const out = lines.length <= 6 ? lines.join("\n") : `${lines.slice(0, 6).join("\n")}\n…`;
    return (
      <div className="well flex flex-col gap-[var(--s1u)] rounded-[var(--r-sm)] px-[var(--s2u)] py-[var(--s1u)]">
        <div className={ROW}>
          <Chip>명령</Chip>
          {cmd && <span className={MONO_FG2}>{`$ ${cmd}`}</span>}
        </div>
        {out && (
          <pre className="mono m-0 whitespace-pre-wrap break-words t-3xs text-fg3">{out}</pre>
        )}
        {note && <span className="t-2xs text-fg3">{note}</span>}
      </div>
    );
  }
  const safeUrl = kind === "link" ? isSafeReadonlyWebUrl(item.url) : null;
  const title = kind === "link" ? cleanText(item.title) : "";
  const urlText = kind === "link" ? cleanText(item.url) : "";
  const cleanPath = cleanText(item.path);
  const hasValidLine =
    typeof item.line === "number" &&
    Number.isInteger(item.line) &&
    item.line >= 1 &&
    item.line <= MAX_EVIDENCE_LINE;
  const hasValidLineEnd =
    hasValidLine &&
    typeof item.lineEnd === "number" &&
    Number.isInteger(item.lineEnd) &&
    item.lineEnd > (item.line as number) &&
    item.lineEnd <= MAX_EVIDENCE_LINE;
  const mono =
    kind === "file_line"
      ? !hasValidLine
        ? cleanPath
        : `${cleanPath}:${item.line}${hasValidLineEnd ? `-${item.lineEnd}` : ""}`
      : kind === "measured_value"
        ? [cleanText(item.metric), cleanText(item.value)].filter(Boolean).join(" = ")
        : kind === "conversation_ref"
          ? quoteChipText(item.quote)
          : "";
  const originalId = kind === "conversation_ref" ? cleanText(item.messageId) : "";
  return (
    <div className={WELL_ROW}>
      <Chip>{KIND_CHIPS[kind] ?? kind}</Chip>
      {mono && originalId && original ? (
        <Button
          type="button"
          variant="link"
          title="원래 메시지로 이동"
          disabled={original.pending}
          onClick={() => original.open(originalId)}
          className="h-auto min-w-0 shrink justify-start p-0 text-left t-2xs font-normal break-words whitespace-normal underline"
        >
          {mono}
        </Button>
      ) : mono ? (
        <span
          className={kind === "conversation_ref" ? "min-w-0 break-words t-2xs text-fg2" : MONO_FG2}
        >
          {mono}
        </span>
      ) : null}
      {title && <span className="t-2xs text-fg2">{title}</span>}
      {kind === "link" &&
        (safeUrl ? (
          <a
            href={safeUrl}
            target="_blank"
            rel="noopener noreferrer"
            className="mono min-w-0 break-all t-2xs text-human underline underline-offset-2"
          >
            {urlText}
          </a>
        ) : (
          <span className="mono min-w-0 break-all t-2xs text-fg3">{urlText}</span>
        ))}
      {note && <span className="t-2xs text-fg3">{note}</span>}
    </div>
  );
}

export function EvidenceList(p: {
  readonly items: readonly EvidenceItem[];
  readonly className?: string;
}) {
  if (!p.items.length) return null;
  const keys = uniqKeys(
    p.items.map((i) => `${i.kind}:${i.path ?? i.command ?? i.metric ?? i.url ?? i.quote ?? ""}`),
  );
  return (
    <div className={cn("flex flex-col gap-[var(--s1u)]", p.className)}>
      {p.items.map((item, i) => (
        <DecisionEvidenceItemView key={keys[i]} item={item} />
      ))}
    </div>
  );
}

export function claimsEvidenceOf(claims: OptionClaims): readonly EvidenceItem[] {
  return [...claims.impact, ...claims.pros, ...claims.cons].flatMap((claim) => claim.evidence);
}

export function DecisionOptionClaimsSection(p: {
  readonly claims: OptionClaims;
  readonly className?: string;
}) {
  if (isOptionClaimsEmpty(p.claims)) return null;
  const groups = [
    ["impact", "영향 범위", "◇", "text-fg3", p.claims.impact],
    ["pros", "장점", "+", "text-diff-add", p.claims.pros],
    ["cons", "단점", "−", "text-diff-del", p.claims.cons],
  ] as const;
  return (
    <div className={cn("flex flex-col gap-1.5 pl-[var(--s3u)]", p.className)}>
      {groups.map(([key, label, glyph, cls, entries]) => {
        if (!entries.length) return null;
        const keys = uniqKeys(entries.map((e) => cleanText(e.text)));
        return (
          <div key={key} className="flex flex-col gap-[var(--s1u)]">
            <span className="t-2xs font-medium text-fg3">{label}</span>
            <ul className={LIST}>
              {entries.map((c, idx) => (
                <li key={keys[idx]} className="flex flex-col gap-[var(--s1u)]">
                  <div className="flex items-start gap-1.5">
                    <span aria-hidden="true" className={cn("shrink-0 t-ui font-semibold", cls)}>
                      {glyph}
                    </span>
                    <span className="min-w-0 flex-1 break-words t-ui text-fg2">
                      {cleanText(c.text)}
                    </span>
                  </div>
                  <EvidenceList items={c.evidence} className="pl-[var(--s3u)]" />
                </li>
              ))}
            </ul>
          </div>
        );
      })}
    </div>
  );
}

export function DecisionTriangulationSummary(p: {
  readonly triangulation: CardTriangulation;
  readonly optionLabelsById: Labels;
}) {
  const { triangulation: tri, optionLabelsById: labels } = p;
  const isSplit = tri.outcome === "split";
  const diffRefs = isSplit ? diffRefsOf(tri.votes) : new Set<string>();
  const voteKeys = uniqKeys(tri.votes.map((v) => `${v.source}:${v.optionId}:${v.reason}`));
  const checks = (
    [
      [
        "ok",
        "human",
        "파일 위치 일치",
        tri.evidenceCheck.verified.map((r) => cleanText(r)).filter(Boolean),
      ],
      [
        "ng",
        "needs",
        "파일 위치 불일치",
        tri.evidenceCheck.failed.map((r) => cleanText(r)).filter(Boolean),
      ],
    ] as const
  ).filter(([, , , refs]) => refs.length > 0);
  return (
    <div
      data-slot="decision-triangulation"
      className="flex flex-col gap-1.5 rounded-[var(--r-md)] border border-line bg-s2/60 p-2.5"
    >
      <div className={ROW}>
        {tri.outcome === "abstain" ? (
          <span data-slot="decision-triangulation-outcome" className={cn(DASHED_PILL, "text-fg2")}>
            <DsIcon name="warn" size={12} />
            {OUTCOME_LABELS.abstain}
          </span>
        ) : (
          <Badge
            tone={tri.outcome === "agree" ? "human" : "needs"}
            icon={isSplit ? "warn" : undefined}
            data-slot="decision-triangulation-outcome"
          >
            {OUTCOME_LABELS[tri.outcome]}
          </Badge>
        )}
        {tri.independence && (
          <Chip data-slot="decision-triangulation-independence">
            {INDEPENDENCE_LABELS[tri.independence]}
          </Chip>
        )}
      </div>
      {isSplit && tri.votes.length > 0 && (
        <ul className={LIST}>
          {tri.votes.map((v, idx) => {
            const cleanRefs = voteRefLabels(v.evidenceRefs);
            const refKeys = uniqKeys(cleanRefs);
            const optId = cleanText(v.optionId);
            const chosen = cleanText(labels.get(optId) ?? optId);
            const reason = cleanText(v.reason);
            return (
              <li key={voteKeys[idx]} className={SUB_BOX}>
                <div className={ROW}>
                  <Chip>{formatSource(v.source)}</Chip>
                  {chosen && (
                    <Badge tone="needs" plain>
                      {chosen}
                    </Badge>
                  )}
                </div>
                {reason && <p className="m-0 break-words t-2xs text-fg2">{reason}</p>}
                {cleanRefs.length > 0 && (
                  <div className="flex flex-wrap items-center gap-[var(--s1u)]">
                    {cleanRefs.map((ref, rIdx) => {
                      const diff = diffRefs.has(ref);
                      return (
                        <Chip
                          key={refKeys[rIdx]}
                          tone={diff ? "needs" : undefined}
                          data-split-diff={String(diff)}
                          className="mono"
                        >
                          {ref}
                        </Chip>
                      );
                    })}
                  </div>
                )}
              </li>
            );
          })}
        </ul>
      )}
      {checks.length > 0 && (
        <div className="flex flex-col gap-[var(--s1u)] border-t border-line pt-1.5">
          {checks.map(([key, tone, label, refs]) => {
            const rKeys = uniqKeys(refs);
            return (
              <div key={key} className="flex flex-wrap items-center gap-[var(--s1u)]">
                <Chip tone={tone}>{`${label} ${refs.length}건`}</Chip>
                {refs.map((ref, i) => (
                  <span key={rKeys[i]} className="mono break-all t-3xs text-fg3">
                    {ref}
                  </span>
                ))}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}

export function DecisionUnverifiedSection(p: {
  readonly items: readonly UnverifiedItem[];
  readonly overflow: number;
  readonly optionLabelsById: Labels;
  readonly heading?: string;
}) {
  const { items, overflow, optionLabelsById: labels, heading = "[미확인]" } = p;
  if (!items.length && overflow <= 0) return null;
  const keys = uniqKeys(items.map((i) => `${i.optionId ?? ""}:${i.field ?? ""}:${i.text}`));
  return (
    <div
      data-slot="decision-unverified"
      className="flex flex-col gap-1.5 border-t border-line pt-[var(--s2u)]"
    >
      {heading && (
        <span className={cn(DASHED_PILL, "text-fg3")}>
          <span aria-hidden="true">?</span>
          <span>{heading}</span>
        </span>
      )}
      {items.length > 0 && (
        <ul className={LIST}>
          {items.map((item, idx) => {
            const optId = cleanText(item.optionId);
            const src = [
              optId ? cleanText(labels.get(optId) ?? optId) : null,
              item.field ? (FIELD_LABELS[cleanText(item.field)] ?? null) : null,
            ].filter(Boolean);
            const suffix = item.code ? (CODE_SUFFIXES[cleanText(item.code)] ?? null) : null;
            return (
              <li key={keys[idx]} className="flex flex-wrap items-baseline gap-1.5 t-ui text-fg3">
                {src.length > 0 && <Chip>{src.join(" · ")}</Chip>}
                <span className="min-w-0 break-words">{cleanText(item.text)}</span>
                {suffix && <span className="t-2xs text-fg4">{suffix}</span>}
              </li>
            );
          })}
        </ul>
      )}
      {overflow > 0 && <p className="m-0 t-2xs text-fg4">{`외 ${overflow}건`}</p>}
    </div>
  );
}

export function groundingSkippedOf(container: Rec | null | undefined): number {
  const skipped = container?.groundingSkipped;
  return typeof skipped === "number" && Number.isInteger(skipped) && skipped > 0 ? skipped : 0;
}

export function DecisionGroundingSkipped({ count }: { readonly count: number }) {
  if (count <= 0) return null;
  return (
    <p data-slot="decision-grounding-skipped" className="m-0 t-3xs text-fg3">
      검사 생략 {count}건
    </p>
  );
}

export const DecisionRecommendationBadge = () => (
  <span data-slot="decision-recommended-badge" style={EMBER_TINT} className={EMBER_PILL}>
    추천
  </span>
);

export function DecisionCardHeader(p: {
  readonly evidence: CardEvidence;
  readonly optionLabelsById: Labels;
  readonly showProvenance: boolean;
  readonly onOpenMetrics?: () => void;
}) {
  const { evidence, optionLabelsById: labels, showProvenance, onOpenMetrics } = p;
  const { t } = useI18n();
  const metricsCtx = useDecisionMetricsContext();
  const handleOpenMetrics =
    onOpenMetrics ??
    (metricsCtx && !metricsCtx.disabled ? () => metricsCtx.openMetrics() : undefined);
  if (!showProvenance && !evidence.recommendation && !evidence.triangulation && !handleOpenMetrics)
    return null;
  const rec = evidence.recommendation;
  const recId = rec ? cleanText(rec.optionId) : "";
  return (
    <>
      {(showProvenance || handleOpenMetrics) && (
        <div className="flex items-center justify-between gap-2">
          {showProvenance ? (
            <p className="m-0 t-3xs text-fg3">{HOST_PROVENANCE_NOTICE}</p>
          ) : (
            <span />
          )}
          {handleOpenMetrics && (
            <button
              type="button"
              data-slot="decision-metrics-trigger"
              data-testid="decision-metrics-trigger"
              onClick={handleOpenMetrics}
              className="shrink-0 rounded-[var(--r-sm)] border border-[var(--line)] bg-[var(--s1)] px-2 py-0.5 t-3xs text-fg3 transition-colors hover:text-fg"
            >
              {t("decision.metrics.open")}
            </button>
          )}
        </div>
      )}
      {rec && (
        <div
          data-slot="decision-recommendation"
          style={EMBER_TINT}
          className="flex flex-col gap-1.5 rounded-[var(--r-md)] border p-2.5"
        >
          <div className={ROW}>
            <DecisionRecommendationBadge />
            <span className="min-w-0 break-words t-ui font-semibold text-fg">
              {cleanText(labels.get(recId) ?? recId)}
            </span>
          </div>
          <p className="m-0 break-words t-ui text-fg">{cleanText(rec.reason)}</p>
          <EvidenceList items={rec.evidence} />
        </div>
      )}
      {evidence.triangulation && (
        <DecisionTriangulationSummary
          triangulation={evidence.triangulation}
          optionLabelsById={labels}
        />
      )}
    </>
  );
}

export function DecisionRoomCardEvidence({
  cardId,
  decision,
}: {
  readonly cardId: string;
  readonly decision: ParsedRoomCardDecision;
}) {
  if (decision.evidenceState === "legacy") return null;
  if (decision.evidenceState === "missing_evidence") {
    return (
      <p
        data-testid={`room-owner-card-missing-evidence-${cardId}`}
        className="mt-1.5 mb-0 t-2xs text-fg3"
      >
        근거 미제시
      </p>
    );
  }
  const labels = new Map(decision.options.map((o) => [cleanText(o.optionId), cleanText(o.label)]));
  const { evidence } = decision;
  const claimed = decision.options.filter((o) => !isOptionClaimsEmpty(o.claims));
  const claimedKeys = uniqKeys(claimed.map((o) => cleanText(o.optionId)));
  return (
    <div
      data-testid={`room-owner-card-evidence-${cardId}`}
      className="mt-[var(--s2u)] flex flex-col gap-[var(--s2u)]"
    >
      <DecisionCardHeader evidence={evidence} optionLabelsById={labels} showProvenance />
      {claimed.map((opt, idx) => (
        <div key={claimedKeys[idx]} className={SUB_BOX}>
          <div className={ROW}>
            <span className="min-w-0 break-words t-2xs font-semibold text-fg">
              {cleanText(opt.label)}
            </span>
            {evidence.recommendation?.optionId === opt.optionId && <DecisionRecommendationBadge />}
          </div>
          <DecisionOptionClaimsSection claims={opt.claims} className="pl-0" />
        </div>
      ))}
      <DecisionUnverifiedSection
        items={evidence.unverified}
        overflow={evidence.unverifiedOverflow}
        optionLabelsById={labels}
      />
      <DecisionGroundingSkipped count={evidence.groundingSkipped ?? 0} />
    </div>
  );
}

export function CommentPolicyCard({
  report,
  className,
}: {
  readonly report: CommentPolicyReport;
  readonly className?: string;
}) {
  const total = Math.max(report.totalCount, report.violations.length);
  const keys = uniqKeys(
    report.violations.map(
      (v) => `${cleanText(v.file)}:${v.line}:${cleanText(v.kind)}:${cleanText(v.rule)}`,
    ),
  );
  const truncMsg =
    report.violations.length < total
      ? `상위 ${report.violations.length}건만 표시했습니다 (전체 ${total}건)`
      : report.truncated
        ? "일부 변경·파일 상한으로 확인 범위가 제한되었습니다"
        : null;
  const cls = cn(
    "flex flex-col gap-1.5 rounded-[var(--r-md)] border border-line bg-s1 p-2.5",
    className,
  );
  return (
    <section data-testid="comment-policy-card" aria-label="주석 규칙 확인 결과" className={cls}>
      <div className="flex flex-wrap items-center gap-[var(--s2u)]">
        {total > 0 ? (
          <Badge tone="needs" icon="warn">{`주석 규칙 확인 ${total}건`}</Badge>
        ) : (
          <Badge tone="done">주석 규칙 통과</Badge>
        )}
        <span className="min-w-0 flex-1 break-words t-2xs text-fg3">
          {total > 0
            ? "표시 전용 · 완료를 막지 않으며 자동 수정하지 않습니다"
            : "새로 추가된 주석 위반 없음 (주석 기반 규칙 기준)"}
        </span>
      </div>
      {report.violations.length > 0 && (
        <ul className="m-0 flex list-none flex-col gap-[var(--s1u)] p-0">
          {report.violations.map((v, idx) => (
            <li key={keys[idx]} className={WELL_ROW}>
              <span className={MONO_FG2}>{`${cleanText(v.file)}:${v.line}`}</span>
              <Chip tone="needs">
                {COMMENT_KIND_LABELS[cleanText(v.kind).toLowerCase()] ?? "기타 주석 위반"}
              </Chip>
            </li>
          ))}
        </ul>
      )}
      {truncMsg && <p className="m-0 t-3xs text-fg4">{truncMsg}</p>}
      {report.partialContext && (
        <p className="m-0 t-3xs text-fg4">
          일부 파일은 변경 구간만 확인해 문서 주석 위치 판정이 제한될 수 있습니다
        </p>
      )}
    </section>
  );
}
