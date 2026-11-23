import type { AfBoardAllSnapshot } from "./projection-db";

const SUMMARY_BYTE_LIMIT = 4096;
const FORBIDDEN_DIAGNOSTIC_KEYS = /\b(attempt|leaves|leaf|lock|flow|node|gate)\b/gi;

function sanitizeSummaryText(value: string): string {
  return value
    .replace(FORBIDDEN_DIAGNOSTIC_KEYS, "")
    .replace(/\s{2,}/g, " ")
    .trim();
}

function waitingLabel(kind: string | null | undefined): string {
  return kind || "none";
}

function sliceUtf8ToBytes(text: string, maxBytes: number): string {
  if (Buffer.byteLength(text, "utf8") <= maxBytes) return text;
  const suffix = "\n...(truncated)";
  const suffixBytes = Buffer.byteLength(suffix, "utf8");
  const budget = Math.max(0, maxBytes - suffixBytes);
  let out = "";
  let used = 0;
  for (const ch of text) {
    const chBytes = Buffer.byteLength(ch, "utf8");
    if (used + chBytes > budget) break;
    out += ch;
    used += chBytes;
  }
  const lastNewline = out.lastIndexOf("\n");
  if (lastNewline > 0) out = out.slice(0, lastNewline);
  return `${out}${suffix}`;
}

export function renderAfStatusBoardSummary(
  snapshot: AfBoardAllSnapshot,
  afProjectId: string,
): string {
  const entry =
    snapshot.projects.find((p) => p.id === afProjectId) ??
    (snapshot.projects.length === 1 ? snapshot.projects[0] : undefined);
  if (!entry) return `Project ${afProjectId}: no active cards.`;
  const runById = new Map(entry.board.runs.map((r) => [r.run, r]));
  const lines: string[] = [`Project ${entry.id}: ${entry.board.cards.length} cards`];
  for (const card of entry.board.cards) {
    const run = card.run ? runById.get(card.run) : undefined;
    const waitKind = run?.waiting?.kind ?? null;
    const title = sanitizeSummaryText(card.title ?? card.key) || card.key;
    const state = sanitizeSummaryText(card.card_state) || "UNKNOWN";
    const waiting = sanitizeSummaryText(waitingLabel(waitKind));
    lines.push(`- ${title} | state=${state} | waiting=${waiting}`);
  }
  if (entry.board.cards.length === 0) lines.push("- none");
  return sliceUtf8ToBytes(lines.join("\n"), SUMMARY_BYTE_LIMIT);
}
