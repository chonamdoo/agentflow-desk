import { z } from "zod";
import { AfCompositionFinding } from "./af-diagnostics";
import { MAX_REVIEW_ROUNDS } from "./checks";
import { utf8ByteLength } from "./tool-output";

/** Maximum UTF-8 byte length accepted for a custom v2 YAML composition file. */
export const AF_COMPOSITION_MAX_BYTES = 256 * 1024;

/** Canonical IDs of the 7 built-in v2 workflow compositions shipped with `af`. */
export const AF_BUILTIN_COMPOSITION_IDS = [
  "core-stage1",
  "bugfix",
  "refactor",
  "figure-out",
  "doc-stage1",
  "parallel",
  "orchestrate",
] as const;

/** Schema matching one of the 7 built-in `af` v2 composition IDs. */
export const AfBuiltinCompositionId = z.enum(AF_BUILTIN_COMPOSITION_IDS);
export type AfBuiltinCompositionId = z.infer<typeof AfBuiltinCompositionId>;

const AF_BUILTIN_ID_SET: ReadonlySet<string> = new Set(AF_BUILTIN_COMPOSITION_IDS);
const AF_COMPOSITION_SLUG_RE = /^[a-z0-9][a-z0-9-]{0,63}$/;
const AF_PROJECT_ID_RE = /^[A-Za-z0-9][A-Za-z0-9_.-]{0,127}$/;
const SHA256_HEX_RE = /^[0-9a-f]{64}$/;

/** Returns true when `id` is one of the 7 built-in read-only workflow IDs. */
export function isBuiltinAfCompositionId(id: string): id is AfBuiltinCompositionId {
  return AF_BUILTIN_ID_SET.has(id);
}

/** Validated composition slug accepted in URL `:id` params (built-in or custom). */
export const AfCompositionIdParam = z
  .string()
  .regex(AF_COMPOSITION_SLUG_RE, "Invalid composition ID");
export type AfCompositionIdParam = z.infer<typeof AfCompositionIdParam>;

/** Validated custom composition slug (lowercase alphanumeric/hyphen, excluding built-in IDs). */
export const AfCustomCompositionId = AfCompositionIdParam.refine(
  (value) => !AF_BUILTIN_ID_SET.has(value),
  "Built-in composition IDs are read-only",
);
export type AfCustomCompositionId = z.infer<typeof AfCustomCompositionId>;

/** Validated project identifier for composition API queries and request bodies. */
export const AfCompositionProjectId = z
  .string()
  .regex(AF_PROJECT_ID_RE, "Invalid project ID");
export type AfCompositionProjectId = z.infer<typeof AfCompositionProjectId>;

/** Bounded non-empty UTF-8 YAML source text (up to 256 KiB). */
export const AfCompositionYamlSource = z
  .string()
  .refine((value) => value.trim().length > 0 && !value.includes("\0"), "YAML content is required")
  .refine(
    (value) => utf8ByteLength(value) <= AF_COMPOSITION_MAX_BYTES,
    `YAML content exceeds maximum size of ${AF_COMPOSITION_MAX_BYTES} bytes`,
  );

/** Origin of a workflow composition entry. */
export const AfCompositionSource = z.enum(["builtin", "custom"]);
export type AfCompositionSource = z.infer<typeof AfCompositionSource>;

/** Terminal completion disposition of a v2 composition graph. */
export const AfCompositionDisposition = z.enum(["pr", "report"]);
export type AfCompositionDisposition = z.infer<typeof AfCompositionDisposition>;

/** Compact stage metadata suitable for flow selectors and list rows. */
export const AfCompositionNodeSummary = z.object({
  name: z.string().min(1),
  kind: z.string().min(1),
  collector: z.boolean(),
});
export type AfCompositionNodeSummary = z.infer<typeof AfCompositionNodeSummary>;

/** Normalized node emitted by `af decl check composition` (`expanded.nodes[]`). */
export const AfCompositionExpandedNode = z.object({
  name: z.string().min(1),
  kind: z.string().min(1),
  phase: z.string().nullable().optional(),
  scope: z.string().nullable().optional(),
  collector: z.boolean(),
  roundsMax: z
    .union([z.number().int().min(1).max(MAX_REVIEW_ROUNDS), z.string().min(1)])
    .nullable()
    .optional(),
  params: z.record(z.string(), z.unknown()).default({}),
});
export type AfCompositionExpandedNode = z.infer<typeof AfCompositionExpandedNode>;

/** Normalized directed transition emitted by `af decl check composition` (`expanded.edges[]`). */
export const AfCompositionExpandedEdge = z.object({
  from: z.string().min(1),
  key: z.string().min(1),
  to: z.string().min(1),
  edgeClass: z.string().min(1),
  collector: z.string().nullable().optional(),
  generated: z.boolean(),
});
export type AfCompositionExpandedEdge = z.infer<typeof AfCompositionExpandedEdge>;

/** Project kit capability summary for custom workflow readiness checks. */
export const AfCompositionKitStatus = z.object({
  version: z.string().nullable(),
  capabilities: z.array(z.string()),
  supportsCustomWorkflows: z.boolean(),
  differsFromMachine: z.boolean().nullable(),
});
export type AfCompositionKitStatus = z.infer<typeof AfCompositionKitStatus>;

/** Single built-in or repository custom v2 composition entry returned by the server API. */
export const AfCompositionItem = z.object({
  id: z.string().min(1),
  selector: z.string().min(1),
  source: AfCompositionSource,
  readOnly: z.boolean(),
  cloneable: z.boolean(),
  label: z.string().min(1),
  summary: z.string().min(1),
  disposition: AfCompositionDisposition.optional(),
  relPath: z.string().min(1).nullable(),
  yaml: z.string().nullable(),
  sha256: z.string().regex(SHA256_HEX_RE).nullable(),
  valid: z.boolean(),
  digestExpanded: z.string().min(1).optional(),
  fuelBound: z.number().int().nonnegative().optional(),
  errors: z.array(AfCompositionFinding),
  nodes: z.array(AfCompositionExpandedNode).optional(),
  edges: z.array(AfCompositionExpandedEdge).optional(),
  nodesSummary: z.array(AfCompositionNodeSummary).optional(),
  hasActiveRun: z.boolean().optional(),
});
export type AfCompositionItem = z.infer<typeof AfCompositionItem>;

/** Response returned by `GET /api/af/compositions?project=<id>`. */
export const AfCompositionListResponse = z.object({
  project: z.string().min(1),
  kit: AfCompositionKitStatus,
  hasLiveRuns: z.boolean(),
  activeRunCount: z.number().int().nonnegative(),
  builtins: z.array(AfCompositionItem),
  customs: z.array(AfCompositionItem),
});
export type AfCompositionListResponse = z.infer<typeof AfCompositionListResponse>;

/** Response returned by `GET /api/af/compositions/:id?project=<id>`. */
export const AfCompositionDetailResponse = z.object({
  project: z.string().min(1),
  kit: AfCompositionKitStatus,
  hasLiveRuns: z.boolean(),
  activeRunCount: z.number().int().nonnegative(),
  item: AfCompositionItem,
});
export type AfCompositionDetailResponse = z.infer<typeof AfCompositionDetailResponse>;

/** Request payload for `POST /api/af/compositions/check`. */
export const AfCheckCompositionRequest = z
  .object({
    project: AfCompositionProjectId,
    yaml: AfCompositionYamlSource,
  })
  .strict();
export type AfCheckCompositionRequest = z.infer<typeof AfCheckCompositionRequest>;

/** Response payload for `POST /api/af/compositions/check`. */
export const AfCheckCompositionResponse = z.object({
  ok: z.boolean(),
  digest: z.string().regex(SHA256_HEX_RE).optional(),
  digestExpanded: z.string().min(1).optional(),
  fuelBound: z.number().int().nonnegative().optional(),
  entry: z.string().min(1).optional(),
  graphId: z.string().min(1).optional(),
  version: z.number().int().positive().optional(),
  disposition: AfCompositionDisposition.optional(),
  errors: z.array(AfCompositionFinding),
  nodes: z.array(AfCompositionExpandedNode).optional(),
  edges: z.array(AfCompositionExpandedEdge).optional(),
});
export type AfCheckCompositionResponse = z.infer<typeof AfCheckCompositionResponse>;

/** Request payload for `PUT /api/af/compositions/:id`. */
export const AfSaveCompositionRequest = z
  .object({
    project: AfCompositionProjectId,
    yaml: AfCompositionYamlSource,
    expectedSha256: z.string().regex(SHA256_HEX_RE).nullable().optional(),
  })
  .strict();
export type AfSaveCompositionRequest = z.infer<typeof AfSaveCompositionRequest>;

/** Response payload for `PUT /api/af/compositions/:id`. */
export const AfSaveCompositionResponse = z.object({
  id: AfCustomCompositionId,
  selector: z.string().min(1),
  relPath: z.string().min(1),
  sha256: z.string().regex(SHA256_HEX_RE),
  check: AfCheckCompositionResponse,
});
export type AfSaveCompositionResponse = z.infer<typeof AfSaveCompositionResponse>;

/** Response payload for `DELETE /api/af/compositions/:id?project=<id>`. */
export const AfDeleteCompositionResponse = z.object({
  deleted: z.literal(true),
  id: AfCustomCompositionId,
  relPath: z.string().min(1),
});
export type AfDeleteCompositionResponse = z.infer<typeof AfDeleteCompositionResponse>;

/** Read-only built-in composition template seed shared between server and clients. */
export interface AfBuiltinCompositionSeed {
  readonly id: AfBuiltinCompositionId;
  readonly label: string;
  readonly summary: string;
  readonly disposition: AfCompositionDisposition;
  readonly cloneable: boolean;
  readonly yaml: string;
  readonly nodes: readonly AfCompositionExpandedNode[];
  readonly edges: readonly AfCompositionExpandedEdge[];
}

/** Canonical catalog of the 7 built-in v2 workflow compositions shipped with `af`. */
export const AF_BUILTIN_COMPOSITION_SEEDS: readonly AfBuiltinCompositionSeed[] = Object.freeze([
  {
    id: "core-stage1",
    label: "기본 개발 흐름",
    summary: "요구사항 정리 → 작업 계획 → 구현 → 자동 검증 → 코드 리뷰(2명) → 요구사항 확인 → PR 완료",
    disposition: "pr",
    cloneable: true,
    yaml: [
      "id: core-stage1",
      "version: 1",
      "kind: graph",
      "description: stage-1 run — spec, one-task plan, the bound session's work, controller verify, two reviewers, spec check, done",
      "entry: spec",
      "nodes:",
      "  spec:       {kind: spec, phase: spec_pending}",
      "  plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}",
      "  work:       {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: policy.review_rounds_max}",
      "  verify:     {kind: verify, phase: verifying, scope: run}",
      "  review:     {kind: review, phase: verifying, scope: run, min_approvals: 2}",
      "  spec_check: {kind: spec_check, phase: verifying}",
      "  done:       {kind: done, disposition: pr}",
      "routes:",
      "  spec:       {baselined: plan}",
      "  plan:       {validated: work}",
      "  work:       {exited: verify}",
      "  verify:     {green: review, fail: work, error: '@blocked'}",
      "  review:     {approve: spec_check, request-changes: work}",
      "  spec_check: {met: done, unmet: plan}",
      "",
    ].join("\n"),
    nodes: [
      { name: "spec", kind: "spec", phase: "spec_pending", scope: "run", collector: false, roundsMax: null, params: {} },
      { name: "plan", kind: "plan", phase: "planned", scope: "run", collector: true, roundsMax: "policy.max_plan_revs", params: { max_tasks: 1 } },
      { name: "work", kind: "agent_step", phase: "executing", scope: "run", collector: true, roundsMax: "policy.review_rounds_max", params: { workspace: "integration", prompt_ref: "prompts/work.md" } },
      { name: "verify", kind: "verify", phase: "verifying", scope: "run", collector: false, roundsMax: null, params: {} },
      { name: "review", kind: "review", phase: "verifying", scope: "run", collector: false, roundsMax: null, params: { min_approvals: 2 } },
      { name: "spec_check", kind: "spec_check", phase: "verifying", scope: "run", collector: false, roundsMax: null, params: {} },
      { name: "done", kind: "done", phase: null, scope: "run", collector: false, roundsMax: null, params: { disposition: "pr" } },
    ],
    edges: [
      { from: "spec", key: "baselined", to: "plan", edgeClass: "forward", collector: null, generated: false },
      { from: "plan", key: "validated", to: "work", edgeClass: "forward", collector: null, generated: false },
      { from: "work", key: "exited", to: "verify", edgeClass: "forward", collector: null, generated: false },
      { from: "verify", key: "green", to: "review", edgeClass: "forward", collector: null, generated: false },
      { from: "verify", key: "fail", to: "work", edgeClass: "rework", collector: "work", generated: false },
      { from: "verify", key: "error", to: "@blocked", edgeClass: "forward", collector: null, generated: false },
      { from: "review", key: "approve", to: "spec_check", edgeClass: "forward", collector: null, generated: false },
      { from: "review", key: "request-changes", to: "work", edgeClass: "rework", collector: "work", generated: false },
      { from: "spec_check", key: "met", to: "done", edgeClass: "forward", collector: null, generated: false },
      { from: "spec_check", key: "unmet", to: "plan", edgeClass: "rework", collector: "plan", generated: false },
    ],
  },
  {
    id: "bugfix",
    label: "버그 수정",
    summary: "재현 테스트로 버그를 먼저 확인한 뒤 수정·자동 검증·코드 리뷰를 거쳐 PR로 완료합니다.",
    disposition: "pr",
    cloneable: true,
    yaml: [
      "id: bugfix",
      "version: 1",
      "kind: graph",
      "description: bug-fix run — spec, one-task plan with its reproduction test, work, controller RED/GREEN check, verify, two reviewers, spec check, done",
      "entry: spec",
      "nodes:",
      "  spec:       {kind: spec, phase: spec_pending}",
      "  plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}",
      "  work:       {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: policy.review_rounds_max}",
      "  test_first: {kind: test_first, phase: verifying}",
      "  verify:     {kind: verify, phase: verifying, scope: run}",
      "  review:     {kind: review, phase: verifying, scope: run, min_approvals: 2}",
      "  spec_check: {kind: spec_check, phase: verifying}",
      "  done:       {kind: done, disposition: pr}",
      "routes:",
      "  spec:       {baselined: plan}",
      "  plan:       {validated: work}",
      "  work:       {exited: test_first}",
      "  test_first: {green: verify, missing: work}",
      "  verify:     {green: review, fail: work, error: '@blocked'}",
      "  review:     {approve: spec_check, request-changes: work}",
      "  spec_check: {met: done, unmet: plan}",
      "",
    ].join("\n"),
    nodes: [
      { name: "spec", kind: "spec", phase: "spec_pending", scope: "run", collector: false, roundsMax: null, params: {} },
      { name: "plan", kind: "plan", phase: "planned", scope: "run", collector: true, roundsMax: "policy.max_plan_revs", params: { max_tasks: 1 } },
      { name: "work", kind: "agent_step", phase: "executing", scope: "run", collector: true, roundsMax: "policy.review_rounds_max", params: { workspace: "integration", prompt_ref: "prompts/work.md" } },
      { name: "test_first", kind: "test_first", phase: "verifying", scope: "run", collector: false, roundsMax: null, params: {} },
      { name: "verify", kind: "verify", phase: "verifying", scope: "run", collector: false, roundsMax: null, params: {} },
      { name: "review", kind: "review", phase: "verifying", scope: "run", collector: false, roundsMax: null, params: { min_approvals: 2 } },
      { name: "spec_check", kind: "spec_check", phase: "verifying", scope: "run", collector: false, roundsMax: null, params: {} },
      { name: "done", kind: "done", phase: null, scope: "run", collector: false, roundsMax: null, params: { disposition: "pr" } },
    ],
    edges: [
      { from: "spec", key: "baselined", to: "plan", edgeClass: "forward", collector: null, generated: false },
      { from: "plan", key: "validated", to: "work", edgeClass: "forward", collector: null, generated: false },
      { from: "work", key: "exited", to: "test_first", edgeClass: "forward", collector: null, generated: false },
      { from: "test_first", key: "green", to: "verify", edgeClass: "forward", collector: null, generated: false },
      { from: "test_first", key: "missing", to: "work", edgeClass: "rework", collector: "work", generated: false },
      { from: "verify", key: "green", to: "review", edgeClass: "forward", collector: null, generated: false },
      { from: "verify", key: "fail", to: "work", edgeClass: "rework", collector: "work", generated: false },
      { from: "verify", key: "error", to: "@blocked", edgeClass: "forward", collector: null, generated: false },
      { from: "review", key: "approve", to: "spec_check", edgeClass: "forward", collector: null, generated: false },
      { from: "review", key: "request-changes", to: "work", edgeClass: "rework", collector: "work", generated: false },
      { from: "spec_check", key: "met", to: "done", edgeClass: "forward", collector: null, generated: false },
      { from: "spec_check", key: "unmet", to: "plan", edgeClass: "rework", collector: "plan", generated: false },
    ],
  },
  {
    id: "refactor",
    label: "리팩터링",
    summary: "기존 테스트 계약을 유지하면서 구조를 개선하고 자동 검증·코드 리뷰를 거쳐 PR로 완료합니다.",
    disposition: "pr",
    cloneable: true,
    yaml: [
      "id: refactor",
      "version: 1",
      "kind: graph",
      "description: refactoring run — spec, one-task plan, work, controller contract check (base and HEAD on the same tests), verify, two reviewers, spec check, done",
      "entry: spec",
      "nodes:",
      "  spec:       {kind: spec, phase: spec_pending}",
      "  plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}",
      "  work:       {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: policy.review_rounds_max}",
      "  contract:   {kind: contract, phase: verifying}",
      "  verify:     {kind: verify, phase: verifying, scope: run}",
      "  review:     {kind: review, phase: verifying, scope: run, min_approvals: 2}",
      "  spec_check: {kind: spec_check, phase: verifying}",
      "  done:       {kind: done, disposition: pr}",
      "routes:",
      "  spec:       {baselined: plan}",
      "  plan:       {validated: work}",
      "  work:       {exited: contract}",
      "  contract:   {held: verify, broken: work, base_red: '@blocked'}",
      "  verify:     {green: review, fail: work, error: '@blocked'}",
      "  review:     {approve: spec_check, request-changes: work}",
      "  spec_check: {met: done, unmet: plan}",
      "",
    ].join("\n"),
    nodes: [
      { name: "spec", kind: "spec", phase: "spec_pending", scope: "run", collector: false, roundsMax: null, params: {} },
      { name: "plan", kind: "plan", phase: "planned", scope: "run", collector: true, roundsMax: "policy.max_plan_revs", params: { max_tasks: 1 } },
      { name: "work", kind: "agent_step", phase: "executing", scope: "run", collector: true, roundsMax: "policy.review_rounds_max", params: { workspace: "integration", prompt_ref: "prompts/work.md" } },
      { name: "contract", kind: "contract", phase: "verifying", scope: "run", collector: false, roundsMax: null, params: {} },
      { name: "verify", kind: "verify", phase: "verifying", scope: "run", collector: false, roundsMax: null, params: {} },
      { name: "review", kind: "review", phase: "verifying", scope: "run", collector: false, roundsMax: null, params: { min_approvals: 2 } },
      { name: "spec_check", kind: "spec_check", phase: "verifying", scope: "run", collector: false, roundsMax: null, params: {} },
      { name: "done", kind: "done", phase: null, scope: "run", collector: false, roundsMax: null, params: { disposition: "pr" } },
    ],
    edges: [
      { from: "spec", key: "baselined", to: "plan", edgeClass: "forward", collector: null, generated: false },
      { from: "plan", key: "validated", to: "work", edgeClass: "forward", collector: null, generated: false },
      { from: "work", key: "exited", to: "contract", edgeClass: "forward", collector: null, generated: false },
      { from: "contract", key: "held", to: "verify", edgeClass: "forward", collector: null, generated: false },
      { from: "contract", key: "broken", to: "work", edgeClass: "rework", collector: "work", generated: false },
      { from: "contract", key: "base_red", to: "@blocked", edgeClass: "forward", collector: null, generated: false },
      { from: "verify", key: "green", to: "review", edgeClass: "forward", collector: null, generated: false },
      { from: "verify", key: "fail", to: "work", edgeClass: "rework", collector: "work", generated: false },
      { from: "verify", key: "error", to: "@blocked", edgeClass: "forward", collector: null, generated: false },
      { from: "review", key: "approve", to: "spec_check", edgeClass: "forward", collector: null, generated: false },
      { from: "review", key: "request-changes", to: "work", edgeClass: "rework", collector: "work", generated: false },
      { from: "spec_check", key: "met", to: "done", edgeClass: "forward", collector: null, generated: false },
      { from: "spec_check", key: "unmet", to: "plan", edgeClass: "rework", collector: "plan", generated: false },
    ],
  },
  {
    id: "figure-out",
    label: "조사 보고서",
    summary: "코드 변경 없이 문제를 조사해 보고서를 작성하고, 내용 확인·승인으로 완료합니다.",
    disposition: "report",
    cloneable: false,
    yaml: [
      "id: figure-out",
      "version: 1",
      "kind: graph",
      "description: investigation run — spec (the question), explore, controller report check (report-only commit, form), a person's decision, done as a report",
      "entry: spec",
      "nodes:",
      "  spec:     {kind: spec, phase: spec_pending}",
      "  explore:  {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/explore.md, collector: true, rounds_max: policy.review_rounds_max}",
      "  findings: {kind: findings, phase: verifying}",
      "  decide:   {kind: approval, phase: deciding, display: findings, authorized_by_allowed: [human], ci: block}",
      "  done:     {kind: done, disposition: report}",
      "routes:",
      "  spec:     {baselined: explore}",
      "  explore:  {exited: findings}",
      "  findings: {bound: decide, unbound: explore}",
      "  decide:   {approve: done, reject: explore, skipped: '@blocked'}",
      "",
    ].join("\n"),
    nodes: [
      { name: "spec", kind: "spec", phase: "spec_pending", scope: "run", collector: false, roundsMax: null, params: {} },
      { name: "explore", kind: "agent_step", phase: "executing", scope: "run", collector: true, roundsMax: "policy.review_rounds_max", params: { workspace: "integration", prompt_ref: "prompts/explore.md" } },
      { name: "findings", kind: "findings", phase: "verifying", scope: "run", collector: false, roundsMax: null, params: {} },
      { name: "decide", kind: "approval", phase: "deciding", scope: "run", collector: false, roundsMax: null, params: { display: "findings", authorized_by_allowed: ["human"], ci: "block" } },
      { name: "done", kind: "done", phase: null, scope: "run", collector: false, roundsMax: null, params: { disposition: "report" } },
    ],
    edges: [
      { from: "spec", key: "baselined", to: "explore", edgeClass: "forward", collector: null, generated: false },
      { from: "explore", key: "exited", to: "findings", edgeClass: "forward", collector: null, generated: false },
      { from: "findings", key: "bound", to: "decide", edgeClass: "forward", collector: null, generated: false },
      { from: "findings", key: "unbound", to: "explore", edgeClass: "rework", collector: "explore", generated: false },
      { from: "decide", key: "approve", to: "done", edgeClass: "forward", collector: null, generated: false },
      { from: "decide", key: "reject", to: "explore", edgeClass: "rework", collector: "explore", generated: false },
      { from: "decide", key: "skipped", to: "@blocked", edgeClass: "forward", collector: null, generated: false },
    ],
  },
  {
    id: "doc-stage1",
    label: "문서 작성",
    summary: "코드 변경 없이 문서를 작성·검토하고, 내용 확인·승인으로 완료합니다.",
    disposition: "report",
    cloneable: false,
    yaml: [
      "id: doc-stage1",
      "version: 1",
      "kind: graph",
      "description: non-coding document run — spec, document authoring, controller doc verification (UTF-8, zero placeholders, spec consistency), human approval, done as a report",
      "entry: spec",
      "nodes:",
      "  spec:     {kind: spec, phase: spec_pending}",
      "  work:     {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: policy.review_rounds_max}",
      "  findings: {kind: findings, phase: verifying}",
      "  decide:   {kind: approval, phase: deciding, display: findings, authorized_by_allowed: [human], ci: block}",
      "  done:     {kind: done, disposition: report}",
      "routes:",
      "  spec:     {baselined: work}",
      "  work:     {exited: findings}",
      "  findings: {bound: decide, unbound: work}",
      "  decide:   {approve: done, reject: work, skipped: '@blocked'}",
      "",
    ].join("\n"),
    nodes: [
      { name: "spec", kind: "spec", phase: "spec_pending", scope: "run", collector: false, roundsMax: null, params: {} },
      { name: "work", kind: "agent_step", phase: "executing", scope: "run", collector: true, roundsMax: "policy.review_rounds_max", params: { workspace: "integration", prompt_ref: "prompts/work.md" } },
      { name: "findings", kind: "findings", phase: "verifying", scope: "run", collector: false, roundsMax: null, params: {} },
      { name: "decide", kind: "approval", phase: "deciding", scope: "run", collector: false, roundsMax: null, params: { display: "findings", authorized_by_allowed: ["human"], ci: "block" } },
      { name: "done", kind: "done", phase: null, scope: "run", collector: false, roundsMax: null, params: { disposition: "report" } },
    ],
    edges: [
      { from: "spec", key: "baselined", to: "work", edgeClass: "forward", collector: null, generated: false },
      { from: "work", key: "exited", to: "findings", edgeClass: "forward", collector: null, generated: false },
      { from: "findings", key: "bound", to: "decide", edgeClass: "forward", collector: null, generated: false },
      { from: "findings", key: "unbound", to: "work", edgeClass: "rework", collector: "work", generated: false },
      { from: "decide", key: "approve", to: "done", edgeClass: "forward", collector: null, generated: false },
      { from: "decide", key: "reject", to: "work", edgeClass: "rework", collector: "work", generated: false },
      { from: "decide", key: "skipped", to: "@blocked", edgeClass: "forward", collector: null, generated: false },
    ],
  },
  {
    id: "parallel",
    label: "병렬 작업",
    summary: "독립된 하위 작업으로 나누어 동시에 실행한 뒤 결과를 통합·검증해 PR로 완료합니다.",
    disposition: "pr",
    cloneable: false,
    yaml: [
      "id: parallel",
      "version: 1",
      "kind: graph",
      "description: fan-out run — spec, a plan of up to two disjoint tasks, one managed worker and task verify per task, controller join and integration, verify of the integrated tree, two reviewers, spec check, done",
      "entry: spec",
      "nodes:",
      "  spec:       {kind: spec, phase: spec_pending}",
      "  plan:       {kind: plan, phase: planned, max_tasks: 2, collector: true, rounds_max: policy.max_plan_revs}",
      "  fan_out:    {kind: fan_out, phase: executing, each: {subgraph: task-verify@1}}",
      "  integrate:  {kind: integrate, phase: integrating}",
      "  verify_run: {kind: verify, phase: verifying, scope: run}",
      "  review_run: {kind: review, phase: verifying, scope: run, min_approvals: 2}",
      "  spec_check: {kind: spec_check, phase: verifying}",
      "  done:       {kind: done, disposition: pr}",
      "routes:",
      "  spec:       {baselined: plan}",
      "  plan:       {validated: fan_out}",
      "  fan_out:    {joined: integrate}",
      "  integrate:  {merged: verify_run, conflict: fan_out}",
      "  verify_run: {green: review_run, fail: '@blocked', error: '@blocked'}",
      "  review_run: {approve: spec_check, request-changes: plan}",
      "  spec_check: {met: done, unmet: plan}",
      "",
    ].join("\n"),
    nodes: [
      { name: "spec", kind: "spec", phase: "spec_pending", scope: "run", collector: false, roundsMax: null, params: {} },
      { name: "plan", kind: "plan", phase: "planned", scope: "run", collector: true, roundsMax: "policy.max_plan_revs", params: { max_tasks: 2 } },
      { name: "fan_out", kind: "fan_out", phase: "executing", scope: "run", collector: false, roundsMax: null, params: { each: { subgraph: "task-verify@1" } } },
      { name: "integrate", kind: "integrate", phase: "integrating", scope: "run", collector: false, roundsMax: null, params: {} },
      { name: "verify_run", kind: "verify", phase: "verifying", scope: "run", collector: false, roundsMax: null, params: {} },
      { name: "review_run", kind: "review", phase: "verifying", scope: "run", collector: false, roundsMax: null, params: { min_approvals: 2 } },
      { name: "spec_check", kind: "spec_check", phase: "verifying", scope: "run", collector: false, roundsMax: null, params: {} },
      { name: "done", kind: "done", phase: null, scope: "run", collector: false, roundsMax: null, params: { disposition: "pr" } },
    ],
    edges: [
      { from: "spec", key: "baselined", to: "plan", edgeClass: "forward", collector: null, generated: false },
      { from: "plan", key: "validated", to: "fan_out", edgeClass: "forward", collector: null, generated: false },
      { from: "fan_out", key: "joined", to: "integrate", edgeClass: "forward", collector: null, generated: false },
      { from: "integrate", key: "merged", to: "verify_run", edgeClass: "forward", collector: null, generated: false },
      { from: "integrate", key: "conflict", to: "fan_out", edgeClass: "retry", collector: null, generated: false },
      { from: "verify_run", key: "green", to: "review_run", edgeClass: "forward", collector: null, generated: false },
      { from: "verify_run", key: "fail", to: "@blocked", edgeClass: "forward", collector: null, generated: false },
      { from: "verify_run", key: "error", to: "@blocked", edgeClass: "forward", collector: null, generated: false },
      { from: "review_run", key: "approve", to: "spec_check", edgeClass: "forward", collector: null, generated: false },
      { from: "review_run", key: "request-changes", to: "plan", edgeClass: "rework", collector: "plan", generated: false },
      { from: "spec_check", key: "met", to: "done", edgeClass: "forward", collector: null, generated: false },
      { from: "spec_check", key: "unmet", to: "plan", edgeClass: "rework", collector: "plan", generated: false },
    ],
  },
  {
    id: "orchestrate",
    label: "조사 후 병렬 조율",
    summary: "먼저 저장소를 조사한 뒤 작업을 나누어 병렬 실행·통합·검증을 거쳐 PR로 완료합니다.",
    disposition: "pr",
    cloneable: false,
    yaml: [
      "id: orchestrate",
      "version: 1",
      "kind: graph",
      "description: orchestrated fan-out run — spec, the orchestrator's report-only survey, controller report check, a plan of up to two disjoint slices with a frozen set, one managed worker and task verify per slice, controller join and integration, verify of the integrated tree (red opens the next round), two reviewers, spec check, done",
      "entry: spec",
      "nodes:",
      "  spec:       {kind: spec, phase: spec_pending}",
      "  survey:     {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/orchestrate-survey.md, collector: true, rounds_max: policy.review_rounds_max}",
      "  findings:   {kind: findings, phase: planned}",
      "  plan:       {kind: plan, phase: planned, max_tasks: 2, collector: true, rounds_max: policy.max_plan_revs}",
      "  fan_out:    {kind: fan_out, phase: executing, each: {subgraph: task-verify@1}}",
      "  integrate:  {kind: integrate, phase: integrating}",
      "  verify_run: {kind: verify, phase: verifying, scope: run}",
      "  review_run: {kind: review, phase: verifying, scope: run, min_approvals: 2}",
      "  spec_check: {kind: spec_check, phase: verifying}",
      "  done:       {kind: done, disposition: pr}",
      "routes:",
      "  spec:       {baselined: survey}",
      "  survey:     {exited: findings}",
      "  findings:   {bound: plan, unbound: survey}",
      "  plan:       {validated: fan_out}",
      "  fan_out:    {joined: integrate}",
      "  integrate:  {merged: verify_run, conflict: fan_out}",
      "  verify_run: {green: review_run, fail: plan, error: '@blocked'}",
      "  review_run: {approve: spec_check, request-changes: plan}",
      "  spec_check: {met: done, unmet: plan}",
      "",
    ].join("\n"),
    nodes: [
      { name: "spec", kind: "spec", phase: "spec_pending", scope: "run", collector: false, roundsMax: null, params: {} },
      { name: "survey", kind: "agent_step", phase: "executing", scope: "run", collector: true, roundsMax: "policy.review_rounds_max", params: { workspace: "integration", prompt_ref: "prompts/orchestrate-survey.md" } },
      { name: "findings", kind: "findings", phase: "planned", scope: "run", collector: false, roundsMax: null, params: {} },
      { name: "plan", kind: "plan", phase: "planned", scope: "run", collector: true, roundsMax: "policy.max_plan_revs", params: { max_tasks: 2 } },
      { name: "fan_out", kind: "fan_out", phase: "executing", scope: "run", collector: false, roundsMax: null, params: { each: { subgraph: "task-verify@1" } } },
      { name: "integrate", kind: "integrate", phase: "integrating", scope: "run", collector: false, roundsMax: null, params: {} },
      { name: "verify_run", kind: "verify", phase: "verifying", scope: "run", collector: false, roundsMax: null, params: {} },
      { name: "review_run", kind: "review", phase: "verifying", scope: "run", collector: false, roundsMax: null, params: { min_approvals: 2 } },
      { name: "spec_check", kind: "spec_check", phase: "verifying", scope: "run", collector: false, roundsMax: null, params: {} },
      { name: "done", kind: "done", phase: null, scope: "run", collector: false, roundsMax: null, params: { disposition: "pr" } },
    ],
    edges: [
      { from: "spec", key: "baselined", to: "survey", edgeClass: "forward", collector: null, generated: false },
      { from: "survey", key: "exited", to: "findings", edgeClass: "forward", collector: null, generated: false },
      { from: "findings", key: "bound", to: "plan", edgeClass: "forward", collector: null, generated: false },
      { from: "findings", key: "unbound", to: "survey", edgeClass: "rework", collector: "survey", generated: false },
      { from: "plan", key: "validated", to: "fan_out", edgeClass: "forward", collector: null, generated: false },
      { from: "fan_out", key: "joined", to: "integrate", edgeClass: "forward", collector: null, generated: false },
      { from: "integrate", key: "merged", to: "verify_run", edgeClass: "forward", collector: null, generated: false },
      { from: "integrate", key: "conflict", to: "fan_out", edgeClass: "retry", collector: null, generated: false },
      { from: "verify_run", key: "green", to: "review_run", edgeClass: "forward", collector: null, generated: false },
      { from: "verify_run", key: "fail", to: "plan", edgeClass: "rework", collector: "plan", generated: false },
      { from: "verify_run", key: "error", to: "@blocked", edgeClass: "forward", collector: null, generated: false },
      { from: "review_run", key: "approve", to: "spec_check", edgeClass: "forward", collector: null, generated: false },
      { from: "review_run", key: "request-changes", to: "plan", edgeClass: "rework", collector: "plan", generated: false },
      { from: "spec_check", key: "met", to: "done", edgeClass: "forward", collector: null, generated: false },
      { from: "spec_check", key: "unmet", to: "plan", edgeClass: "rework", collector: "plan", generated: false },
    ],
  },
]);
