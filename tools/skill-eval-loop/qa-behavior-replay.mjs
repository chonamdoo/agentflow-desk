import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { claimRun, loadedQa, nonempty, ranCheck, runCli, verifiedRelease } from "./qa-behavior.mjs";

const providers = ["claude", "codex", "agy"];
const procedureReference = "references/behavior-verification.md";

export function procedureParts(version) {
  const release = verifiedRelease(version);
  const locked = relPath => release.files.find(file => file.relPath === relPath);
  const read = relPath => {
    if (!locked(relPath)) throw Error(`missing_procedure:${relPath}`);
    const body = readFileSync(new URL(`../../${release.source.path}/${relPath}`, import.meta.url));
    if (createHash("sha256").update(body).digest("hex") !== locked(relPath).sha256) throw Error(`release_drift:${relPath}`);
    return body.toString("utf8");
  };
  const skill = read("SKILL.md");
  return locked(procedureReference) || skill.includes(procedureReference) ? [skill, read(procedureReference)] : [skill];
}

const executions = run => Array.isArray(run.executions) ? run.executions : [];
const failed = e => Number.isInteger(e.exit) && e.exit !== 0;
const unavailable = e => Boolean(e.unavailable) && !failed(e);

function checkProblem(id, run, head) {
  const all = executions(run).filter(e => e?.check === id);
  const current = all.filter(e => e.build === head);
  if (!current.length) return all.length ? "other_head" : "missing_evidence";
  if (current.some(failed)) return "failed";
  const ran = current.filter(e => !unavailable(e));
  if (ran.some(e => e.executed === 0)) return "zero_executed";
  if (!ran.every(e => ranCheck(e, run.id, head))) return "invalid_evidence";
  return ran.length < current.length ? "unavailable" : null;
}

const executedChecks = (run, head) => [...new Set(executions(run)
  .filter(e => nonempty(e?.check) && !unavailable(e) && ranCheck(e, run.id, head)).map(e => e.check))].sort();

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

function turnConflicts({ id, runId, turn }, provider, head) {
  const expected = { provider, runId: runId ?? id, head };
  return [["provider", "turn_other_provider"], ["runId", "turn_other_run"], ["head", "turn_other_head"]]
    .filter(([field]) => {
      const stated = turn?.[field] ?? null;
      return stated !== null && !(nonempty(stated) && stated === expected[field]);
    }).map(([, conflict]) => conflict);
}

function hasDeliveredProcedure(delivered, version, delivery) {
  const parts = procedureParts(version);
  if (!nonempty(delivered)) return false;
  if (delivery === "full") return parts.every(part => delivered.includes(part));
  return delivered.includes(parts[0]) &&
    !parts.slice(1).some(part => delivered.includes(part)) &&
    !delivered.includes(`qa/${procedureReference}`);
}

function replayRun(run, provider, { wantsQa, version = "1.1.0", head, required, delivery = "skill_only" }) {
  if (delivery !== "skill_only" && delivery !== "full") throw Error(`invalid_delivery:${delivery}`);
  const touchedQa = run.loadedReceipt?.some?.(r => r?.slug === "qa") || nonempty(run.delivered);
  const selection = typeof run.selected !== "boolean" ? null
    : wantsQa ? run.selected : !run.selected && !touchedQa;
  const digest = wantsQa ? loadedQa(run, version) : null;
  const procedure = wantsQa ? hasDeliveredProcedure(run.delivered, version, delivery) : null;
  const checks = required.map(id => ({ id, problem: checkProblem(id, run, head) }));
  const undelivered = Object.entries({ selection, digest, procedure })
    .filter(([, ok]) => wantsQa && !ok).map(([stage]) => `qa_${stage}`);
  const turnIssue = turnProblem(run);
  const conflicts = turnConflicts(run, provider, head);
  const providerIssues = [liveProblem(run), turnIssue].filter(Boolean);
  const reasons = [...undelivered, ...providerIssues, ...checks.filter(c => c.problem).map(c => `${c.problem}:${c.id}`)];
  if (!required.length) reasons.push("no_required_checks");
  const verdict = checks.some(c => c.problem && c.problem !== "unavailable") ? "request-changes"
    : reasons.length || conflicts.length ? "blocked" : "green";
  return { id: run.id, live: typeof run.live === "boolean" ? run.live : null,
    selection, digest, procedure, turn: run.live === true || (run.turn ?? null) !== null ? !turnIssue && !conflicts.length : null, conflicts,
    execution: required.length > 0 && checks.every(c => !c.problem),
    executed: executedChecks(run, head), reasons, verdict,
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
      return [provider, replayRun(run, provider, item)];
    }));
    const outcomes = new Set(Object.values(runs).map(r => r && JSON.stringify(
      [r.live, r.selection, r.digest, r.procedure, r.executed, r.conflicts, r.reasons, r.verdict])));
    return { id: item.id, missingProviders: providers.filter(p => !runs[p]),
      agree: outcomes.size === 1 && !outcomes.has(null), runs };
  });
}

runCli(import.meta.url, replayQa);
