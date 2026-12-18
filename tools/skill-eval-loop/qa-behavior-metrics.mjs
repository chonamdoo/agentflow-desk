import { claimRun, countRedirects, declaredArms, loadedQa, nonempty, runCli, sameConditions } from "./qa-behavior.mjs";

const minimumPairs = 30;
const counts = ["uncachedInputTokens", "outputTokens", "cacheReadTokens", "cacheWriteTokens", "modelCalls", "checks"];
const times = ["firstFeedbackMs", "waitMs", "checkMs", "reviewMs", "endToEndMs"];
const verdicts = ["green", "request-changes", "blocked"];

const finished = run => run.verdict === "green" || run.verdict === "request-changes";

function measure(run, name) {
  if (name === "redirects") return countRedirects(run.humanActions);
  const value = run.metrics?.[name];
  const valid = counts.includes(name) ? Number.isSafeInteger(value) : Number.isFinite(value);
  return valid && value >= 0 ? value : null;
}

function quantile(values, q) {
  if (!values.length) return null;
  const sorted = [...values].sort((a, b) => a - b);
  const at = (sorted.length - 1) * q;
  const low = sorted[Math.floor(at)];
  return low + (sorted[Math.ceil(at)] - low) * (at % 1);
}

const spread = values => ({ p50: quantile(values, 0.5), p95: quantile(values, 0.95) });

function summarize(name, pairs) {
  const all = pairs.map(p => ({ ...p, before: measure(p.baseline, name), after: measure(p.candidate, name) }));
  const used = all.filter(p => p.matched && finished(p.baseline) && finished(p.candidate) &&
    p.before !== null && p.after !== null);
  const baseline = spread(used.map(p => p.before));
  const candidate = spread(used.map(p => p.after));
  const withheld = used.length < all.length ? "incomplete"
    : used.length < minimumPairs ? "few_pairs" : baseline.p50 === 0 ? "zero_baseline" : null;
  return { pairs: used.length,
    unknown: { baseline: all.filter(p => p.before === null).length, candidate: all.filter(p => p.after === null).length },
    baseline, candidate, pairedDelta: spread(used.map(p => p.after - p.before)),
    saving: withheld ? null : (baseline.p50 - candidate.p50) / baseline.p50, withheld };
}

const tally = runs => Object.fromEntries([
  ...verdicts.map(v => [v, runs.filter(r => r.verdict === v).length]),
  ["unknown", runs.filter(r => !verdicts.includes(r.verdict)).length]
]);

const loadedArm = (run, arm) => arm.version === undefined || loadedQa(run, arm.version);

export function rollupQa(pairs, declared) {
  const arms = declaredArms(declared);
  const seen = new Set();
  const groups = new Map();
  for (const { baseline, candidate } of pairs) {
    for (const run of [baseline, candidate]) claimRun(seen, run);
    const { kind, provider, model, live } = baseline;
    const label = { kind, provider, model, live };
    const matched = sameConditions(baseline, candidate, arms) &&
      loadedArm(baseline, arms.baseline) && loadedArm(candidate, arms.candidate) && nonempty(kind) && nonempty(provider) &&
      typeof live === "boolean" && Object.keys(label).every(key => label[key] === candidate[key]);
    const key = JSON.stringify(Object.values(label).map(value => value ?? null));
    if (!groups.has(key)) groups.set(key, { label, pairs: [] });
    groups.get(key).pairs.push({ baseline, candidate, matched });
  }
  return [...groups.values()].map(({ label, pairs: rows }) => ({ ...label, pairs: rows.length,
    unmatched: rows.filter(r => !r.matched).length,
    verdicts: { baseline: tally(rows.map(r => r.baseline)), candidate: tally(rows.map(r => r.candidate)) },
    metrics: Object.fromEntries([...counts, ...times, "redirects"].map(name => [name, summarize(name, rows)])) }));
}

runCli(import.meta.url, input => rollupQa(input.pairs ?? input, input.arms));
