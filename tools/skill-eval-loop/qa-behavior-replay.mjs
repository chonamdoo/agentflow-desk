import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { claimRun, loadedQa, nonempty, ranCheck, runCli, verifiedRelease } from "./qa-behavior.mjs";

const providers = ["claude", "codex", "agy"];
const procedureFiles = ["SKILL.md", "references/behavior-verification.md"];

export function procedureParts(version) {
  const release = verifiedRelease(version);
  return release.files.filter(file => procedureFiles.includes(file.relPath)).map(file => {
    const body = readFileSync(new URL(`../../${release.source.path}/${file.relPath}`, import.meta.url));
    if (createHash("sha256").update(body).digest("hex") !== file.sha256) throw Error(`release_drift:${file.relPath}`);
    return body.toString("utf8");
  });
}

const executions = run => Array.isArray(run.executions) ? run.executions : [];

function checkProblem(id, run, head) {
  const all = executions(run).filter(e => e?.check === id);
  const current = all.filter(e => e.build === head);
  if (!current.length) return all.length ? "other_head" : "missing_evidence";
  const ran = current.filter(e => !nonempty(e.unavailable));
  if (!ran.length) return "unavailable";
  if (ran.some(e => Number.isInteger(e.exit) && e.exit !== 0)) return "failed";
  if (ran.some(e => e.executed === 0)) return "zero_executed";
  return ran.every(e => ranCheck(e, run.id, head)) ? null : "invalid_evidence";
}

const providerFields = ["selected", "loadedReceipt", "delivered", "reported", "turn"];

function liveProblem(run) {
  if (typeof run.live === "boolean") return null;
  const claimsProvider = ["live", ...providerFields].some(field => run[field] !== undefined);
  return claimsProvider ? "invalid_live" : null;
}

function turnProblem({ live, turn }) {
  if (turn === undefined || turn === null) return live === true ? "missing_turn" : null;
  const hasError = [turn.reasonCode, turn.statusCode].some(code => code !== undefined && code !== null);
  if (turn.phase === "failed" || hasError) return "failed_turn";
  return turn.phase === "done" && turn.isFinal === true ? null : "incomplete_turn";
}

function replayRun(run, { wantsQa, version = "1.1.0", head, required }) {
  const touchedQa = run.loadedReceipt?.some?.(r => r?.slug === "qa") || nonempty(run.delivered);
  const selection = typeof run.selected !== "boolean" ? null
    : wantsQa ? run.selected : !run.selected && !touchedQa;
  const digest = wantsQa ? loadedQa(run, version) : null;
  const procedure = wantsQa
    ? nonempty(run.delivered) && procedureParts(version).every(part => run.delivered.includes(part)) : null;
  const checks = required.map(id => ({ id, problem: checkProblem(id, run, head) }));
  const undelivered = Object.entries({ selection, digest, procedure })
    .filter(([, ok]) => wantsQa && !ok).map(([stage]) => `qa_${stage}`);
  const turnIssue = turnProblem(run);
  const providerIssues = [liveProblem(run), turnIssue].filter(Boolean);
  const reasons = [...undelivered, ...providerIssues, ...checks.filter(c => c.problem).map(c => `${c.problem}:${c.id}`)];
  if (!required.length) reasons.push("no_required_checks");
  const verdict = checks.some(c => c.problem && c.problem !== "unavailable") ? "request-changes"
    : reasons.length ? "blocked" : "green";
  return { id: run.id, live: typeof run.live === "boolean" ? run.live : null,
    selection, digest, procedure, turn: run.live === true || run.turn ? !turnIssue : null,
    execution: required.length > 0 && checks.every(c => !c.problem),
    executed: [...new Set(executions(run).map(e => e?.check))].sort(), reasons, verdict,
    reported: run.reported ?? null, reportMatches: nonempty(run.reported) ? run.reported === verdict : null };
}

export function replayQa(cases) {
  const seen = new Set();
  return cases.map(item => {
    if (![item.id, item.request, item.head].every(nonempty) || typeof item.wantsQa !== "boolean" ||
      !Array.isArray(item.required) || !item.required.every(nonempty)) throw Error("invalid_case");
    const runs = Object.fromEntries(providers.map(provider => {
      const run = item.runs?.[provider];
      if (!run) return [provider, null];
      claimRun(seen, run);
      return [provider, replayRun(run, item)];
    }));
    const outcomes = new Set(Object.values(runs).map(r => r && JSON.stringify(
      [r.selection, r.digest, r.procedure, r.executed, r.reasons, r.verdict])));
    return { id: item.id, missingProviders: providers.filter(p => !runs[p]),
      agree: outcomes.size === 1 && !outcomes.has(null), runs };
  });
}

runCli(import.meta.url, replayQa);
