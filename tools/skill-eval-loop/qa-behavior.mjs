import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const lock = JSON.parse(readFileSync(new URL("../../skills/skills.lock.json", import.meta.url)));
const releases = lock.skills.find(skill => skill.id === "qa").releases;
const nonempty = value => typeof value === "string" && value.trim().length > 0;
const actions = new Set(["redirect", "approval", "choice", "recovery"]);

const mcpLoads = new Set([
  "mcp_receipt:tools/call:skills_get", "mcp_receipt:skills/get", "mcp_receipt:resources/read"
]);
const hostLoads = new Set(["owner_pin", "host_pre_turn_injection"]);

function observe(run, version) {
  const digest = releases.find(r => r.version === version && !r.revoked)?.tree.sha256;
  const receipts = Array.isArray(run.loadedReceipt) ? run.loadedReceipt.filter(r => r?.slug === "qa") : [];
  const loaded = Boolean(digest && receipts.length && receipts.every(receipt => {
    const mcp = mcpLoads.has(receipt.source);
    const matchesVersion = receipt.version === version || (mcp && receipt.version === "");
    return (mcp || hostLoads.has(receipt.source)) && matchesVersion &&
      receipt.sha256 === digest && receipt.pinnedRef === `qa@sha256:${digest}`;
  }));
  const check = run.execution;
  const executed = Boolean(check && check.runId === run.id && check.build === run.build &&
    nonempty(check.command) && Number.isInteger(check.exit) && Number.isSafeInteger(check.executed) &&
    check.executed > 0 && nonempty(check.artifact));
  const history = run.humanActions;
  const redirects = Array.isArray(history) && history.every(a => actions.has(a))
    ? history.filter(a => a === "redirect").length : null;
  return { loaded, executed, redirects };
}

export function compareQa(pairs) {
  const seen = new Set();
  let before = 0, after = 0, compared = 0;
  const cases = pairs.map(({ baseline, candidate }) => {
    for (const run of [baseline, candidate]) {
      if (!nonempty(run.id) || seen.has(run.id)) throw Error("duplicate_or_missing_run");
      seen.add(run.id);
    }
    const matches = ["task", "build", "input", "tools", "model"].every(key =>
      nonempty(baseline[key]) && baseline[key] === candidate[key]);
    const a = observe(baseline, "1.0.0");
    const b = observe(candidate, "1.1.0");
    const comparable = matches && [a, b].every(r => r.loaded && r.executed && r.redirects !== null);
    if (comparable) {
      compared++;
      before += a.redirects;
      after += b.redirects;
    }
    return { baselineId: baseline.id, candidateId: candidate.id, matches, comparable, baseline: a, candidate: b };
  });
  return { cases, compared, excluded: cases.length - compared,
    before: compared ? before : null, after: compared ? after : null,
    reduction: before ? (before - after) / before : null };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  console.log(JSON.stringify(compareQa(JSON.parse(readFileSync(process.argv[2], "utf8"))), null, 2));
}
