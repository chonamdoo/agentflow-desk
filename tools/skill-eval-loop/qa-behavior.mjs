import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const lock = JSON.parse(readFileSync(new URL("../../skills/skills.lock.json", import.meta.url)));
const releases = lock.skills.find(skill => skill.id === "qa").releases;
export const nonempty = value => typeof value === "string" && value.trim().length > 0;
const actions = new Set(["redirect", "approval", "choice", "recovery"]);

const mcpLoads = new Set([
  "mcp_receipt:tools/call:skills_get", "mcp_receipt:skills/get", "mcp_receipt:resources/read"
]);
const hostLoads = new Set(["owner_pin", "host_pre_turn_injection"]);

export function verifiedRelease(version) {
  const release = releases.find(r => r.version === version && !r.revoked);
  if (!release) throw Error(`unverified_version:${version}`);
  return release;
}

export function claimRun(seen, run) {
  if (!nonempty(run?.id) || seen.has(run.id)) throw Error("duplicate_or_missing_run");
  seen.add(run.id);
}

export const ranCheck = (check, id, build) => Boolean(check && check.runId === id && check.build === build &&
  nonempty(check.command) && Number.isInteger(check.exit) && Number.isSafeInteger(check.executed) &&
  check.executed > 0 && nonempty(check.artifact));

export const countRedirects = history => Array.isArray(history) && history.every(a => actions.has(a))
  ? history.filter(a => a === "redirect").length : null;

export function sameConditions(baseline, candidate, arms = {}) {
  const expected = [arms.baseline?.policy, arms.candidate?.policy];
  const policies = expected.every(p => p === undefined)
    ? baseline.policy === candidate.policy
    : baseline.policy === expected[0] && candidate.policy === expected[1];
  return policies && ["task", "build", "input", "tools", "model"].every(key =>
    nonempty(baseline[key]) && baseline[key] === candidate[key]);
}

export function loadedQa(run, version) {
  const digest = verifiedRelease(version).tree.sha256;
  const receipts = Array.isArray(run.loadedReceipt) ? run.loadedReceipt.filter(r => r?.slug === "qa") : [];
  return Boolean(receipts.length && receipts.every(receipt => {
    const mcp = mcpLoads.has(receipt.source);
    const matchesVersion = receipt.version === version || (mcp && receipt.version === "");
    return (mcp || hostLoads.has(receipt.source)) && matchesVersion &&
      receipt.sha256 === digest && receipt.pinnedRef === `qa@sha256:${digest}`;
  }));
}

function observe(run, version) {
  return { loaded: loadedQa(run, version), executed: ranCheck(run.execution, run.id, run.build),
    redirects: countRedirects(run.humanActions) };
}

function armSides(declared) {
  const arms = declared ?? {};
  const sides = { baseline: arms.baseline ?? {}, candidate: arms.candidate ?? {} };
  if ([arms, ...Object.values(sides)].some(value => typeof value !== "object" || Array.isArray(value))) {
    throw Error("invalid_arms");
  }
  return sides;
}

function checkSides(sides) {
  for (const { version, policy } of Object.values(sides)) {
    if (version !== undefined) verifiedRelease(version);
    if (policy !== undefined && !nonempty(policy)) throw Error("invalid_policy");
  }
  const { baseline, candidate } = sides;
  if ((baseline.version ?? baseline.policy) !== undefined && baseline.version === candidate.version &&
    baseline.policy === candidate.policy) throw Error("identical_arms");
  return sides;
}

export const declaredArms = declared => checkSides(armSides(declared));

function resolveArms(declared) {
  const { baseline, candidate } = armSides(declared);
  const sides = { baseline: { version: "1.0.0", ...baseline }, candidate: { version: "1.1.0", ...candidate } };
  for (const { version } of Object.values(sides)) verifiedRelease(version);
  return checkSides(sides);
}

export function compareQa(pairs, options) {
  const arms = resolveArms(options);
  const seen = new Set();
  let before = 0, after = 0, compared = 0;
  const cases = pairs.map(({ baseline, candidate }) => {
    for (const run of [baseline, candidate]) claimRun(seen, run);
    const matches = sameConditions(baseline, candidate, arms);
    const a = observe(baseline, arms.baseline.version);
    const b = observe(candidate, arms.candidate.version);
    const comparable = matches && [a, b].every(r => r.loaded && r.executed && r.redirects !== null);
    if (comparable) {
      compared++;
      before += a.redirects;
      after += b.redirects;
    }
    return { baselineId: baseline.id, candidateId: candidate.id, matches, comparable, baseline: a, candidate: b };
  });
  return { arms, cases, compared, excluded: cases.length - compared,
    before: compared ? before : null, after: compared ? after : null,
    reduction: before ? (before - after) / before : null };
}

export function runCli(url, evaluate) {
  if (process.argv[1] && url === pathToFileURL(process.argv[1]).href) {
    console.log(JSON.stringify(evaluate(JSON.parse(readFileSync(process.argv[2], "utf8"))), null, 2));
  }
}

runCli(import.meta.url, input => compareQa(input.pairs ?? input, input.arms));
