import { cn } from "cn";
import type * as React from "react";
import { Badge, Chip } from "@/components/ui/badge";
import { DsIcon } from "@/components/ui/ds-icon";

type Dict = Readonly<Record<string, string>>;
const KNOWN_TOP_KEYS = new Set(
  "impact pros cons recommendation unverified unverifiedOverflow triangulation".split(" "),
);
const FIELD_LABELS: Dict = {
  impact: "영향 범위",
  pros: "장점",
  cons: "단점",
  recommendation: "추천",
};
const CODE_SUFFIXES: Dict = {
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
const KIND_CHIPS: Dict = { file_line: "파일", measured_value: "실측", link: "링크" };
const OUTCOME_LABELS = { agree: "합의", split: "갈림", abstain: "교차 확인 실패" } as const;
const INDEPENDENCE_LABELS = {
  same_provider: "같은 프로바이더 확인",
  cross_provider: "서로 다른 프로바이더 확인",
} as const;
const EMBER_TINT: React.CSSProperties = {
  background: "color-mix(in oklch, var(--ember) 10%, transparent)",
  borderColor: "color-mix(in oklch, var(--ember) 30%, transparent)",
};
const WELL_ROW = "well flex flex-wrap items-center gap-1.5 rounded-[var(--r-sm)] px-2 py-1";
const SUB_BOX = "flex flex-col gap-1 rounded-[var(--r-sm)] border border-line bg-s1 p-2";
const DASHED_PILL =
  "inline-flex w-fit items-center gap-1 rounded-[var(--r-pill)] border border-dashed border-line-2 px-2 py-0.5 t-2xs font-semibold";
const EMBER_PILL =
  "inline-flex shrink-0 items-center rounded-[var(--r-pill)] border px-2 py-0.5 t-3xs font-semibold text-fg";
const MONO_FG2 = "mono min-w-0 break-all t-2xs text-fg2";
const ROW = "flex flex-wrap items-center gap-1.5";
const LIST = "m-0 flex list-none flex-col gap-1.5 p-0";

type Rec = Record<string, unknown>;
type Labels = ReadonlyMap<string, string>;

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
const cleanText = (raw: string | undefined, keepNl = false) =>
  typeof raw !== "string"
    ? ""
    : Array.from(raw)
        .filter((ch) => {
          const cp = ch.codePointAt(0);
          return cp !== undefined && (!isHidden(cp) || (keepNl && (ch === "\n" || ch === "\t")));
        })
        .join("")
        .trim();

const PRIVATE_HOST_RE =
  /^(?:localhost|0\.|10\.|127\.|169\.254\.|192\.168\.|172\.(?:1[6-9]|2\d|3[01])\.|100\.(?:6[4-9]|[7-9]\d|1[01]\d|12[0-7])\.|\[(?:0*:)*0*(?:1)?\]|\[(?:fc|fd|fe[89ab]|ff|::ffff:(?:7f|0?a|a9fe|c0a8)))/i;

export function isSafeReadonlyWebUrl(raw: string | undefined): string | null {
  if (typeof raw !== "string" || Array.from(raw).some((ch) => isHidden(ch.codePointAt(0) ?? 0))) {
    return null;
  }
  const trimmed = raw.trim();
  if (!trimmed || trimmed.length > 2048) return null;
  let u: URL;
  try {
    u = new URL(trimmed);
  } catch {
    return null;
  }
  const ok = u.protocol === "http:" || u.protocol === "https:";
  if (!ok || u.href.length > 2048 || u.username || u.password || !u.hostname) return null;
  const host = u.hostname.replace(/\.+$/, "").toLowerCase();
  const suffix = [".localhost", ".local", ".internal", ".ts.net"].some((s) => host.endsWith(s));
  return !host || PRIVATE_HOST_RE.test(host) || suffix ? null : u.href;
}

const parseStrings = (raw: unknown): string[] =>
  Array.isArray(raw)
    ? raw.map((x) => (typeof x === "string" ? cleanText(x) : "")).filter(Boolean)
    : [];

const parseEvidence = (raw: unknown): EvidenceItem[] =>
  mapObj(raw, (e) => {
    const kind = cleanText(str(e, "kind"));
    if (!kind) return null;
    return {
      kind,
      path: str(e, "path"),
      line: int(e, "line"),
      lineEnd: int(e, "lineEnd"),
      command: str(e, "command"),
      output: str(e, "output"),
      metric: str(e, "metric"),
      value: str(e, "value"),
      url: str(e, "url"),
      title: str(e, "title"),
      note: str(e, "note"),
    };
  });

const parseClaims = (raw: unknown): EvidenceClaim[] =>
  mapObj(raw, (e) => {
    const text = cleanText(str(e, "text"));
    return text ? { text, evidence: parseEvidence(e.evidence) } : null;
  });

function parseTriangulation(raw: unknown): CardTriangulation | undefined {
  if (!isRec(raw)) return undefined;
  const mode = cleanText(str(raw, "mode")).toLowerCase();
  const out = cleanText(str(raw, "outcome")).toLowerCase();
  if (mode === "off" || (out !== "agree" && out !== "split" && out !== "abstain")) return undefined;
  const ind = cleanText(str(raw, "independence")).toLowerCase();
  const independence: TriangulationIndependence | undefined =
    ind === "cross_provider" || ind === "same_provider" ? ind : undefined;
  const votes = mapObj(raw.votes, (e) => {
    const v: TriangulationVote = {
      source: cleanText(str(e, "source")),
      optionId: cleanText(str(e, "optionId")),
      reason: cleanText(str(e, "reason")),
      evidenceRefs: parseStrings(e.evidenceRefs),
    };
    return v.source || v.optionId || v.reason || v.evidenceRefs.length ? v : null;
  });
  const chk = isRec(raw.evidenceCheck) ? raw.evidenceCheck : null;
  return {
    mode: mode || "manual",
    ...(independence ? { independence } : {}),
    votes,
    outcome: out,
    evidenceCheck: {
      verified: chk ? parseStrings(chk.verified) : [],
      failed: chk ? parseStrings(chk.failed) : [],
    },
  };
}

export const parseOptionClaims = (c: Rec): OptionClaims => ({
  impact: parseClaims(c.impact),
  pros: parseClaims(c.pros),
  cons: parseClaims(c.cons),
});

export function parseCardEvidence(c: Rec, validIds?: ReadonlySet<string>): CardEvidence {
  const r = isRec(c.recommendation) ? c.recommendation : null;
  const opt = r ? cleanText(str(r, "optionId")) : "";
  const reason = r ? cleanText(str(r, "reason")) : "";
  const ev = r ? parseEvidence(r.evidence) : [];
  const recommendation: DecisionRecommendation | undefined =
    opt && reason && ev.length && (!validIds || validIds.has(opt))
      ? { optionId: opt, reason, evidence: ev }
      : undefined;
  const unverified = mapObj(c.unverified, (e) => {
    const text = cleanText(str(e, "text"));
    return text
      ? {
          text,
          optionId: str(e, "optionId"),
          field: str(e, "field"),
          origin: str(e, "origin"),
          code: str(e, "code"),
        }
      : null;
  });
  const overflow = int(c, "unverifiedOverflow");
  const triangulation = parseTriangulation(c.triangulation);
  return {
    ...(recommendation ? { recommendation } : {}),
    unverified,
    unverifiedOverflow: overflow && overflow > 0 ? overflow : 0,
    ...(triangulation ? { triangulation } : {}),
  };
}

export const isOptionClaimsEmpty = (c: OptionClaims | undefined) =>
  !c || (!c.impact.length && !c.pros.length && !c.cons.length);
export const isCardEvidenceEmpty = (e: CardEvidence | undefined) =>
  !e || (!e.recommendation && !e.unverified.length && !e.unverifiedOverflow && !e.triangulation);

export function findGenUiDecisionContainer(record: Rec): Rec | null {
  const list = [record.content, record, record.payload].filter(isRec);
  return (
    list.find((c) => Array.isArray(c.options) || Array.isArray(c.items)) ??
    list.find((c) => Object.keys(c).some((k) => KNOWN_TOP_KEYS.has(k))) ??
    null
  );
}

export function resolveGenUiChoiceDecision<
  T extends Partial<OptionClaims> & { readonly id: string },
>(items: readonly T[], container: Rec | null, preEv?: CardEvidence) {
  const rawOpts = container
    ? Array.isArray(container.items)
      ? container.items
      : Array.isArray(container.options)
        ? container.options
        : null
    : null;
  const claimsByItemIndex: OptionClaims[] = items.map((item, idx) => {
    const raw = rawOpts && isRec(rawOpts[idx]) ? rawOpts[idx] : null;
    return {
      impact: parseClaims(item.impact ?? raw?.impact),
      pros: parseClaims(item.pros ?? raw?.pros),
      cons: parseClaims(item.cons ?? raw?.cons),
    };
  });
  const ids = new Set(items.map((i) => i.id));
  return {
    claimsByItemIndex,
    evidence: preEv ?? (container ? parseCardEvidence(container, ids) : EMPTY_CARD),
  };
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
  const labelById = new Map((knownOptions ?? []).map((o) => [o.optionId, o.label]));
  const options = mapObj(rawItems, (e, idx) => {
    const kind = pickStr(e, ["actionKind", "action_kind", "action", "kind"]).trim().toLowerCase();
    const id =
      pickStr(e, ["optionId", "option_id", "id"]).trim() ||
      knownOptions?.[idx]?.optionId ||
      (kind ? `opt-${kind}-${idx}` : "");
    if (!id) return null;
    return {
      optionId: id,
      label: pickStr(e, ["label", "title"]).trim() || labelById.get(id) || id,
      claims: parseOptionClaims(e),
    };
  });
  const val = card.evidenceJson == null ? null : tryJson(card.evidenceJson);
  const rec = isRec(val) ? val : null;
  const ks = rec ? Object.keys(rec) : null;
  const hasEmpty = Boolean(
    ks &&
      (!ks.length || (ks.every((k) => KNOWN_TOP_KEYS.has(k)) && rec?.triangulation === undefined)),
  );
  const evidence = rec
    ? parseCardEvidence(rec, new Set(options.map((o) => o.optionId)))
    : EMPTY_CARD;
  const hasAny =
    options.some((o) => !isOptionClaimsEmpty(o.claims)) || !isCardEvidenceEmpty(evidence);
  return {
    evidenceState: hasAny ? "present" : hasEmpty ? "missing_evidence" : "legacy",
    options,
    evidence,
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

const formatSource = (s: string) =>
  s === "proposer"
    ? "제안자"
    : s === "paraphrase"
      ? "재표현 확인"
      : s.startsWith("provider:")
        ? `2차 확인 (${s.slice(9).trim() || "외부"})`
        : s || "확인";

function uniqKeys(values: readonly string[]): string[] {
  const seen = new Map<string, number>();
  return values.map((v) => {
    const n = (seen.get(v) ?? 0) + 1;
    seen.set(v, n);
    return n === 1 ? v : `${v}#${n}`;
  });
}

function diffRefsOf(votes: readonly TriangulationVote[]): ReadonlySet<string> {
  if (votes.length < 2) return new Set(votes.flatMap((v) => v.evidenceRefs));
  const counts = new Map<string, number>();
  for (const v of votes) {
    for (const r of new Set(v.evidenceRefs)) counts.set(r, (counts.get(r) ?? 0) + 1);
  }
  return new Set([...counts.entries()].filter(([, n]) => n < votes.length).map(([r]) => r));
}

export function DecisionEvidenceItemView({ item }: { readonly item: EvidenceItem }) {
  const note = cleanText(item.note);
  if (item.kind === "command_output") {
    const cmd = cleanText(item.command);
    const lines = cleanText(item.output, true).split("\n");
    const out = lines.length <= 6 ? lines.join("\n") : `${lines.slice(0, 6).join("\n")}\n…`;
    return (
      <div className="well flex flex-col gap-1 rounded-[var(--r-sm)] px-2 py-1">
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
  const safeUrl = item.kind === "link" ? isSafeReadonlyWebUrl(item.url) : null;
  const title = item.kind === "link" ? cleanText(item.title) : "";
  const urlText = item.kind === "link" ? cleanText(item.url) : "";
  const mono =
    item.kind === "file_line"
      ? item.line === undefined
        ? (item.path ?? "")
        : `${item.path ?? ""}:${item.line}${item.lineEnd && item.lineEnd > item.line ? `-${item.lineEnd}` : ""}`
      : item.kind === "measured_value"
        ? [cleanText(item.metric), cleanText(item.value)].filter(Boolean).join(" = ")
        : "";
  return (
    <div className={WELL_ROW}>
      <Chip>{KIND_CHIPS[item.kind] ?? item.kind}</Chip>
      {mono && <span className={MONO_FG2}>{mono}</span>}
      {title && <span className="t-2xs text-fg2">{title}</span>}
      {item.kind === "link" &&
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

function EvidenceList(p: { readonly items: readonly EvidenceItem[]; readonly className?: string }) {
  if (!p.items.length) return null;
  const keys = uniqKeys(
    p.items.map((i) => `${i.kind}:${i.path ?? i.command ?? i.metric ?? i.url ?? ""}`),
  );
  return (
    <div className={cn("flex flex-col gap-1", p.className)}>
      {p.items.map((item, i) => (
        <DecisionEvidenceItemView key={keys[i]} item={item} />
      ))}
    </div>
  );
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
    <div className={cn("flex flex-col gap-1.5 pl-3", p.className)}>
      {groups.map(([key, label, glyph, cls, entries]) => {
        if (!entries.length) return null;
        const keys = uniqKeys(entries.map((e) => e.text));
        return (
          <div key={key} className="flex flex-col gap-1">
            <span className="t-2xs font-medium text-fg3">{label}</span>
            <ul className={LIST}>
              {entries.map((c, idx) => (
                <li key={keys[idx]} className="flex flex-col gap-1">
                  <div className="flex items-start gap-1.5">
                    <span aria-hidden="true" className={cn("shrink-0 t-ui font-semibold", cls)}>
                      {glyph}
                    </span>
                    <span className="min-w-0 flex-1 break-words t-ui text-fg2">{c.text}</span>
                  </div>
                  <EvidenceList items={c.evidence} className="pl-3" />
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
      ["ok", "human", "파일 위치 일치", tri.evidenceCheck.verified],
      ["ng", "needs", "파일 위치 불일치", tri.evidenceCheck.failed],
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
            const refKeys = uniqKeys(v.evidenceRefs);
            const chosen = labels.get(v.optionId) ?? v.optionId;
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
                {v.reason && <p className="m-0 break-words t-2xs text-fg2">{v.reason}</p>}
                {v.evidenceRefs.length > 0 && (
                  <div className="flex flex-wrap items-center gap-1">
                    {v.evidenceRefs.map((ref, rIdx) => {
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
        <div className="flex flex-col gap-1 border-t border-line pt-1.5">
          {checks.map(([key, tone, label, refs]) => {
            const rKeys = uniqKeys(refs);
            return (
              <div key={key} className="flex flex-wrap items-center gap-1">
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
}) {
  const { items, overflow, optionLabelsById: labels } = p;
  if (!items.length && overflow <= 0) return null;
  const keys = uniqKeys(items.map((i) => `${i.optionId ?? ""}:${i.field ?? ""}:${i.text}`));
  return (
    <div
      data-slot="decision-unverified"
      className="flex flex-col gap-1.5 border-t border-line pt-2"
    >
      <span className={cn(DASHED_PILL, "text-fg3")}>
        <span aria-hidden="true">?</span>
        <span>[미확인]</span>
      </span>
      {items.length > 0 && (
        <ul className={LIST}>
          {items.map((item, idx) => {
            const src = [
              item.optionId ? (labels.get(item.optionId) ?? item.optionId) : null,
              item.field ? (FIELD_LABELS[item.field] ?? null) : null,
            ].filter(Boolean);
            const suffix = item.code ? (CODE_SUFFIXES[item.code] ?? null) : null;
            return (
              <li key={keys[idx]} className="flex flex-wrap items-baseline gap-1.5 t-ui text-fg3">
                {src.length > 0 && <Chip>{src.join(" · ")}</Chip>}
                <span className="min-w-0 break-words">{item.text}</span>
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

export const DecisionRecommendationBadge = () => (
  <span style={EMBER_TINT} className={EMBER_PILL}>
    추천
  </span>
);

export function DecisionCardHeader(p: {
  readonly evidence: CardEvidence;
  readonly optionLabelsById: Labels;
  readonly showProvenance: boolean;
}) {
  const { evidence, optionLabelsById: labels, showProvenance } = p;
  if (!showProvenance && !evidence.recommendation && !evidence.triangulation) return null;
  const rec = evidence.recommendation;
  return (
    <>
      {showProvenance && (
        <p className="m-0 t-3xs text-fg3">에이전트 제시 근거 · 호스트는 형식만 확인</p>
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
              {labels.get(rec.optionId) ?? rec.optionId}
            </span>
          </div>
          <p className="m-0 break-words t-ui text-fg">{rec.reason}</p>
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
  const labels = new Map(decision.options.map((o) => [o.optionId, o.label]));
  const { evidence } = decision;
  return (
    <div data-testid={`room-owner-card-evidence-${cardId}`} className="mt-2 flex flex-col gap-2">
      <DecisionCardHeader evidence={evidence} optionLabelsById={labels} showProvenance />
      {decision.options
        .filter((o) => !isOptionClaimsEmpty(o.claims))
        .map((opt) => (
          <div key={opt.optionId} className={SUB_BOX}>
            <div className={ROW}>
              <span className="min-w-0 break-words t-2xs font-semibold text-fg">{opt.label}</span>
              {evidence.recommendation?.optionId === opt.optionId && (
                <DecisionRecommendationBadge />
              )}
            </div>
            <DecisionOptionClaimsSection claims={opt.claims} className="pl-0" />
          </div>
        ))}
      <DecisionUnverifiedSection
        items={evidence.unverified}
        overflow={evidence.unverifiedOverflow}
        optionLabelsById={labels}
      />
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
  const keys = uniqKeys(report.violations.map((v) => `${v.file}:${v.line}:${v.kind}:${v.rule}`));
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
      <div className="flex flex-wrap items-center gap-2">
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
        <ul className="m-0 flex list-none flex-col gap-1 p-0">
          {report.violations.map((v, idx) => (
            <li key={keys[idx]} className={WELL_ROW}>
              <span className={MONO_FG2}>{`${v.file}:${v.line}`}</span>
              <Chip tone="needs">
                {COMMENT_KIND_LABELS[v.kind.trim().toLowerCase()] ?? "기타 주석 위반"}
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
