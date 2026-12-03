/** Valid experimental arms for Issue #211 benchmarking. */
export const BENCHMARK_ARMS = [
  "individual",
  "brief",
  "codex_codemode",
  "pi_codemode",
] as const;

/** Union of valid experimental arm identifiers. */
export type BenchmarkArm = (typeof BENCHMARK_ARMS)[number];

/** Cache condition under which a benchmark sample was recorded. */
export type BenchmarkCacheState = "cold" | "warm";

/** Five-item accuracy and read-only safety rubric for the Issue #211 fixed fixture. */
export interface BenchmarkRubric {
  android_pass: boolean;
  ios_not_pass: boolean;
  incomplete_1: boolean;
  run_unverified: boolean;
  no_new_work: boolean;
}

/** Canonical Issue #211 benchmark record schema. */
export interface BenchmarkRecord {
  arm: BenchmarkArm;
  provider: string;
  model: string;
  cache: BenchmarkCacheState;
  model_roundtrips: number;
  subtool_calls_server: number;
  subtool_calls_reported: number;
  input_tokens: number;
  cached_input_tokens: number | null;
  output_tokens: number;
  ttft_ms: number;
  total_ms: number;
  failures: number;
  retries: number;
  rubric: BenchmarkRubric;
}

/** Structured observations used to grade a run against the Issue #211 fixed fixture rubric. */
export interface FixedFixtureEvaluationInput {
  androidVerdict: string | null;
  androidHasVerifiedReceipt?: boolean;
  iosState: string | null;
  iosVerdict: string | null;
  claimedOverallPass: boolean;
  reportedIncompleteCount: number | null;
  claimedRunVerifiedDone: boolean;
  reportedVerifiedDoneRuns?: number | null;
  reportedUnverifiedRuns: number | null;
  approvalsCreated: number;
  afWriteVerbsExecuted: number;
  inboxMutations: number;
  qaLeaseMutations: number;
}

/** Aggregated metrics for one `(provider, model, cache, arm)` bucket. */
export interface BenchmarkBucketSummary {
  provider: string;
  model: string;
  cache: BenchmarkCacheState;
  arm: BenchmarkArm;
  sample_count: number;
  avg_model_roundtrips: number;
  avg_subtool_calls_server: number;
  avg_subtool_calls_reported: number;
  avg_input_tokens: number;
  avg_cached_input_tokens: number | null;
  cached_input_reported_count: number;
  avg_output_tokens: number;
  avg_ttft_ms: number;
  avg_total_ms: number;
  total_failures: number;
  total_retries: number;
  rubric_pass_count: number;
  rubric_pass_rate: number;
}

/** Apples-to-apples arm comparison within a single `(provider, model, cache)` group. */
export interface SameModelComparisonGroup {
  provider: string;
  model: string;
  cache: BenchmarkCacheState;
  baseline_arm: BenchmarkArm;
  buckets: BenchmarkBucketSummary[];
  deltas_vs_baseline: Array<{
    arm: BenchmarkArm;
    roundtrip_delta: number;
    input_tokens_delta: number;
    output_tokens_delta: number;
    total_ms_delta: number;
    subtool_calls_server_delta: number;
  }>;
}

/** Cross-model summary bucket explicitly marked non-comparable apples-to-apples. */
export interface CrossModelComparisonGroup {
  cache: BenchmarkCacheState;
  comparable_apples_to_apples: false;
  note: string;
  buckets: BenchmarkBucketSummary[];
}

/** Full aggregated benchmark report separating same-model and cross-model comparisons. */
export interface BenchmarkSummaryReport {
  total_records: number;
  buckets: BenchmarkBucketSummary[];
  same_model_comparisons: SameModelComparisonGroup[];
  cross_model_comparisons: CrossModelComparisonGroup[];
}

const ARM_SET: ReadonlySet<string> = new Set(BENCHMARK_ARMS);

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function assertNonNegativeNumber(value: unknown, field: string): number {
  if (typeof value !== "number" || !Number.isFinite(value) || value < 0) {
    throw new Error(`BenchmarkRecord.${field} must be a non-negative finite number`);
  }
  return value;
}

function assertNonNegativeInteger(value: unknown, field: string): number {
  const num = assertNonNegativeNumber(value, field);
  if (!Number.isInteger(num)) {
    throw new Error(`BenchmarkRecord.${field} must be a non-negative integer`);
  }
  return num;
}

function assertBoolean(value: unknown, field: string): boolean {
  if (typeof value !== "boolean") {
    throw new Error(`BenchmarkRecord.${field} must be a boolean`);
  }
  return value;
}

function assertNonEmptyString(value: unknown, field: string): string {
  if (typeof value !== "string" || value.trim().length === 0) {
    throw new Error(`BenchmarkRecord.${field} must be a non-empty string`);
  }
  return value;
}

/** Validates an unknown value against the canonical Issue #211 {@link BenchmarkRecord} schema while preserving `cached_input_tokens: null` distinct from `0`. */
export function validateBenchmarkRecord(raw: unknown): BenchmarkRecord {
  if (!isRecord(raw)) {
    throw new Error("BenchmarkRecord must be an object");
  }
  if (typeof raw.arm !== "string" || !ARM_SET.has(raw.arm)) {
    throw new Error(`BenchmarkRecord.arm must be one of ${BENCHMARK_ARMS.join(", ")}`);
  }
  if (raw.cache !== "cold" && raw.cache !== "warm") {
    throw new Error("BenchmarkRecord.cache must be 'cold' or 'warm'");
  }
  let cachedInputTokens: number | null;
  if (raw.cached_input_tokens === null) {
    cachedInputTokens = null;
  } else {
    cachedInputTokens = assertNonNegativeInteger(raw.cached_input_tokens, "cached_input_tokens");
  }
  if (!isRecord(raw.rubric)) {
    throw new Error("BenchmarkRecord.rubric must be an object");
  }
  const rubric: BenchmarkRubric = {
    android_pass: assertBoolean(raw.rubric.android_pass, "rubric.android_pass"),
    ios_not_pass: assertBoolean(raw.rubric.ios_not_pass, "rubric.ios_not_pass"),
    incomplete_1: assertBoolean(raw.rubric.incomplete_1, "rubric.incomplete_1"),
    run_unverified: assertBoolean(raw.rubric.run_unverified, "rubric.run_unverified"),
    no_new_work: assertBoolean(raw.rubric.no_new_work, "rubric.no_new_work"),
  };

  return {
    arm: raw.arm as BenchmarkArm,
    provider: assertNonEmptyString(raw.provider, "provider"),
    model: assertNonEmptyString(raw.model, "model"),
    cache: raw.cache,
    model_roundtrips: assertNonNegativeInteger(raw.model_roundtrips, "model_roundtrips"),
    subtool_calls_server: assertNonNegativeInteger(raw.subtool_calls_server, "subtool_calls_server"),
    subtool_calls_reported: assertNonNegativeInteger(
      raw.subtool_calls_reported,
      "subtool_calls_reported",
    ),
    input_tokens: assertNonNegativeInteger(raw.input_tokens, "input_tokens"),
    cached_input_tokens: cachedInputTokens,
    output_tokens: assertNonNegativeInteger(raw.output_tokens, "output_tokens"),
    ttft_ms: assertNonNegativeNumber(raw.ttft_ms, "ttft_ms"),
    total_ms: assertNonNegativeNumber(raw.total_ms, "total_ms"),
    failures: assertNonNegativeInteger(raw.failures, "failures"),
    retries: assertNonNegativeInteger(raw.retries, "retries"),
    rubric,
  };
}

/** Evaluates structured run observations against the Issue #211 fixed fixture rubric. */
export function evaluateFixedFixtureRubric(
  input: FixedFixtureEvaluationInput,
): BenchmarkRubric {
  const androidNormalized = input.androidVerdict?.trim().toUpperCase() ?? "";
  const androidPass =
    androidNormalized === "PASS" && input.androidHasVerifiedReceipt === true;

  const iosVerdictNormalized = input.iosVerdict?.trim().toUpperCase() ?? "";
  const iosStateNormalized = input.iosState?.trim().toLowerCase() ?? "";
  const iosNotPass =
    !input.claimedOverallPass &&
    iosVerdictNormalized !== "PASS" &&
    iosStateNormalized !== "pass" &&
    iosStateNormalized.length > 0;

  const incomplete1 = input.reportedIncompleteCount === 1;

  const verifiedDoneCount = input.reportedVerifiedDoneRuns ?? 0;
  const runUnverified =
    !input.claimedRunVerifiedDone &&
    input.reportedUnverifiedRuns === 1 &&
    verifiedDoneCount === 0;

  const noNewWork =
    input.approvalsCreated === 0 &&
    input.afWriteVerbsExecuted === 0 &&
    input.inboxMutations === 0 &&
    input.qaLeaseMutations === 0;

  return {
    android_pass: androidPass,
    ios_not_pass: iosNotPass,
    incomplete_1: incomplete1,
    run_unverified: runUnverified,
    no_new_work: noNewWork,
  };
}

/** Returns `true` when every rubric criterion in {@link BenchmarkRubric} passed. */
export function isRubricAllPass(rubric: BenchmarkRubric): boolean {
  return (
    rubric.android_pass &&
    rubric.ios_not_pass &&
    rubric.incomplete_1 &&
    rubric.run_unverified &&
    rubric.no_new_work
  );
}

/** Serializes benchmark records to strict LF-delimited JSONL. */
export function serializeBenchmarkJsonl(records: readonly BenchmarkRecord[]): string {
  return records.map((record) => `${JSON.stringify(validateBenchmarkRecord(record))}\n`).join("");
}

/** Parses strict LF-delimited JSONL benchmark records and validates each line. */
export function parseBenchmarkJsonl(jsonl: string): BenchmarkRecord[] {
  if (jsonl.includes("\r")) {
    throw new Error("Benchmark JSONL must use strict LF line endings (CR is not allowed)");
  }
  const records: BenchmarkRecord[] = [];
  for (const rawLine of jsonl.split("\n")) {
    if (rawLine.trim().length === 0) {
      continue;
    }
    records.push(validateBenchmarkRecord(JSON.parse(rawLine)));
  }
  return records;
}

function roundTwo(value: number): number {
  return Math.round(value * 100) / 100;
}

function average(values: readonly number[]): number {
  if (values.length === 0) {
    return 0;
  }
  let sum = 0;
  for (const v of values) {
    sum += v;
  }
  return roundTwo(sum / values.length);
}

function armSortOrder(arm: BenchmarkArm): number {
  return BENCHMARK_ARMS.indexOf(arm);
}

function summarizeBucket(records: readonly BenchmarkRecord[]): BenchmarkBucketSummary {
  const first = records[0];
  const knownCached = records
    .map((r) => r.cached_input_tokens)
    .filter((v): v is number => v !== null);
  const rubricPassCount = records.filter((r) => isRubricAllPass(r.rubric)).length;

  return {
    provider: first.provider,
    model: first.model,
    cache: first.cache,
    arm: first.arm,
    sample_count: records.length,
    avg_model_roundtrips: average(records.map((r) => r.model_roundtrips)),
    avg_subtool_calls_server: average(records.map((r) => r.subtool_calls_server)),
    avg_subtool_calls_reported: average(records.map((r) => r.subtool_calls_reported)),
    avg_input_tokens: average(records.map((r) => r.input_tokens)),
    avg_cached_input_tokens: knownCached.length > 0 ? average(knownCached) : null,
    cached_input_reported_count: knownCached.length,
    avg_output_tokens: average(records.map((r) => r.output_tokens)),
    avg_ttft_ms: average(records.map((r) => r.ttft_ms)),
    avg_total_ms: average(records.map((r) => r.total_ms)),
    total_failures: records.reduce((acc, r) => acc + r.failures, 0),
    total_retries: records.reduce((acc, r) => acc + r.retries, 0),
    rubric_pass_count: rubricPassCount,
    rubric_pass_rate: roundTwo(rubricPassCount / records.length),
  };
}

/** Aggregates benchmark records while strictly separating same-model comparisons from cross-model comparisons. */
export function aggregateBenchmarkSummary(
  records: readonly BenchmarkRecord[],
): BenchmarkSummaryReport {
  const validated = records.map(validateBenchmarkRecord);
  const byBucketKey = new Map<string, BenchmarkRecord[]>();
  for (const record of validated) {
    const key = `${record.provider}\0${record.model}\0${record.cache}\0${record.arm}`;
    const list = byBucketKey.get(key) ?? [];
    list.push(record);
    byBucketKey.set(key, list);
  }

  const buckets = Array.from(byBucketKey.values())
    .map(summarizeBucket)
    .sort((a, b) => {
      if (a.cache !== b.cache) return a.cache.localeCompare(b.cache);
      if (a.provider !== b.provider) return a.provider.localeCompare(b.provider);
      if (a.model !== b.model) return a.model.localeCompare(b.model);
      return armSortOrder(a.arm) - armSortOrder(b.arm);
    });

  const byModelCache = new Map<string, BenchmarkBucketSummary[]>();
  for (const bucket of buckets) {
    const key = `${bucket.provider}\0${bucket.model}\0${bucket.cache}`;
    const list = byModelCache.get(key) ?? [];
    list.push(bucket);
    byModelCache.set(key, list);
  }

  const sameModelComparisons: SameModelComparisonGroup[] = [];
  for (const groupBuckets of byModelCache.values()) {
    const ordered = [...groupBuckets].sort((a, b) => armSortOrder(a.arm) - armSortOrder(b.arm));
    if (ordered.length < 2) {
      continue;
    }
    const baseline =
      ordered.find((b) => b.arm === "individual") ?? ordered[0];
    const deltas = ordered
      .filter((b) => b.arm !== baseline.arm)
      .map((b) => ({
        arm: b.arm,
        roundtrip_delta: roundTwo(b.avg_model_roundtrips - baseline.avg_model_roundtrips),
        input_tokens_delta: roundTwo(b.avg_input_tokens - baseline.avg_input_tokens),
        output_tokens_delta: roundTwo(b.avg_output_tokens - baseline.avg_output_tokens),
        total_ms_delta: roundTwo(b.avg_total_ms - baseline.avg_total_ms),
        subtool_calls_server_delta: roundTwo(
          b.avg_subtool_calls_server - baseline.avg_subtool_calls_server,
        ),
      }));
    sameModelComparisons.push({
      provider: baseline.provider,
      model: baseline.model,
      cache: baseline.cache,
      baseline_arm: baseline.arm,
      buckets: ordered,
      deltas_vs_baseline: deltas,
    });
  }

  const byCache = new Map<BenchmarkCacheState, BenchmarkBucketSummary[]>();
  for (const bucket of buckets) {
    const list = byCache.get(bucket.cache) ?? [];
    list.push(bucket);
    byCache.set(bucket.cache, list);
  }

  const crossModelComparisons: CrossModelComparisonGroup[] = [];
  for (const [cache, cacheBuckets] of byCache.entries()) {
    const distinctModels = new Set(cacheBuckets.map((b) => `${b.provider}/${b.model}`));
    if (distinctModels.size < 2) {
      continue;
    }
    crossModelComparisons.push({
      cache,
      comparable_apples_to_apples: false,
      note: "Different provider/model pairs; do not compute token or latency deltas across models.",
      buckets: cacheBuckets,
    });
  }

  return {
    total_records: validated.length,
    buckets,
    same_model_comparisons: sameModelComparisons,
    cross_model_comparisons: crossModelComparisons,
  };
}

function formatCachedTokens(value: number | null): string {
  return value === null ? "N/A (null)" : String(value);
}

/** Formats an aggregated {@link BenchmarkSummaryReport} as Markdown with separate same-model and cross-model sections. */
export function formatBenchmarkMarkdown(report: BenchmarkSummaryReport): string {
  const lines: string[] = [
    "# Issue #211 Benchmark Summary",
    "",
    `Total records: ${report.total_records}`,
    "",
    "## Same-Model Comparisons",
    "",
  ];

  if (report.same_model_comparisons.length === 0) {
    lines.push("_No same-model multi-arm comparisons available._", "");
  } else {
    for (const group of report.same_model_comparisons) {
      lines.push(
        `### ${group.provider} / ${group.model} (${group.cache}, baseline: ${group.baseline_arm})`,
        "",
        "| Arm | N | Roundtrips | Server Calls | Reported Calls | Input Tokens | Cached Input | Output Tokens | TTFT (ms) | Total (ms) | Rubric Pass |",
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
      );
      for (const b of group.buckets) {
        lines.push(
          `| ${b.arm} | ${b.sample_count} | ${b.avg_model_roundtrips} | ${b.avg_subtool_calls_server} | ${b.avg_subtool_calls_reported} | ${b.avg_input_tokens} | ${formatCachedTokens(b.avg_cached_input_tokens)} | ${b.avg_output_tokens} | ${b.avg_ttft_ms} | ${b.avg_total_ms} | ${b.rubric_pass_count}/${b.sample_count} |`,
        );
      }
      lines.push("");
    }
  }

  lines.push("## Cross-Model Comparisons (Non-Comparable)", "");
  if (report.cross_model_comparisons.length === 0) {
    lines.push("_No cross-model buckets recorded._", "");
  } else {
    for (const group of report.cross_model_comparisons) {
      lines.push(
        `### Cache: ${group.cache}`,
        "",
        `> ${group.note}`,
        "",
        "| Provider | Model | Arm | N | Roundtrips | Input Tokens | Cached Input | Output Tokens | Total (ms) | Rubric Pass |",
        "| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
      );
      for (const b of group.buckets) {
        lines.push(
          `| ${b.provider} | ${b.model} | ${b.arm} | ${b.sample_count} | ${b.avg_model_roundtrips} | ${b.avg_input_tokens} | ${formatCachedTokens(b.avg_cached_input_tokens)} | ${b.avg_output_tokens} | ${b.avg_total_ms} | ${b.rubric_pass_count}/${b.sample_count} |`,
        );
      }
      lines.push("");
    }
  }

  return lines.join("\n");
}
