import {
  type BOT_TEMPLATE_CATEGORIES,
  type BotCreateOptions,
  type BotDraftSuggestionResponse,
  BotDraftSuggestionResponseSchema,
  type BotExecHost,
  type BotTemplateListingV1,
  type BringItOverSource,
  type FromALinkPreviewResult,
  type ParsedSchedule,
  ParsedScheduleSchema,
  type RoutineSafeDryRunResult,
  RoutineSafeDryRunResultSchema,
  type WorkBoardBucket,
  type WorkBoardSnapshot,
  WorkBoardSnapshotSchema,
} from "@codeden/contracts";

export type BotTemplateCategory = (typeof BOT_TEMPLATE_CATEGORIES)[number]["id"];

import {
  type ImportBundleFile,
  type InstallIntentPreview,
  type McpSlotMapping,
  type PackInstallPreview,
  type WorkflowDelegationProgress,
  WorkflowPredicateSchema,
  type WorkflowRunSnapshot,
  type WorkflowRunStatus,
  type WorkflowStepDisplayState,
  type WorkflowStepSpec,
} from "@codeden/contracts/bots";
import { serverOrigin } from "@/lib/api";
import { explainDeviceRefusal, botFetch as fetch } from "@/lib/view-only";
import { toPackInstallPreview } from "./bots-api";

export interface BotTemplateCategoryCount {
  readonly id: BotTemplateCategory;
  readonly labelKo: string;
  readonly count: number;
}

export interface BotRolePackSkillSummary {
  readonly skillId: string;
  readonly name: string;
  readonly treeSha256?: string;
}

export interface BotRolePack {
  readonly packId: string;
  readonly packVersion: number;
  readonly title: string;
  readonly summary: string;
  readonly category: string;
  readonly autonomyLevel: number;
  readonly skills: readonly BotRolePackSkillSummary[];
  readonly routinesCount: number;
}

export interface BotTemplatesResponse {
  readonly categories: readonly BotTemplateCategoryCount[];
  readonly templates: readonly BotTemplateListingV1[];
  readonly rolePacks?: readonly BotRolePack[];
}

export interface BotTemplateInstallSelection {
  readonly preview: PackInstallPreview;
  readonly files: ImportBundleFile[];
  readonly fallbackName: string;
  readonly policyEpoch?: number;
  readonly installPreview?: InstallIntentPreview;
  readonly mcpSlotMappings?: readonly McpSlotMapping[];
}

export interface BringItOverPreviewResponse {
  readonly ok: boolean;
  readonly sourceId?: string;
  readonly intentId?: string;
  readonly bundleSha256?: string;
  readonly previewSha256?: string;
  readonly importedFiles?: readonly string[];
  readonly skippedPaths?: readonly string[];
  readonly suggestedName?: string;
  readonly suggestedSummary?: string;
  readonly suggestedInstructionsMd?: string;
  readonly files?: ImportBundleFile[];
  readonly installPreview?: InstallIntentPreview;
  readonly code?: string;
  readonly messageKo?: string;
}

export type DraftBotSuggestionResponse = BotDraftSuggestionResponse;

export class BotApiError extends Error {
  readonly status: number;
  readonly code?: string;
  readonly capability?: string;
  readonly reason?: string;

  constructor(
    message: string,
    opts: {
      readonly status: number;
      readonly code?: string;
      readonly capability?: string;
      readonly reason?: string;
    },
  ) {
    super(message);
    this.name = "BotApiError";
    this.status = opts.status;
    this.code = opts.code;
    this.capability = opts.capability;
    this.reason = opts.reason;
  }
}

export async function readJsonPayload<T>(res: Response): Promise<T> {
  const payload = (await res.json().catch(() => null)) as
    | (T & {
        readonly error?: {
          readonly code?: string;
          readonly message?: string;
          readonly capability?: string;
          readonly reason?: string;
        };
      })
    | null;
  if (!res.ok) {
    const code = payload?.error?.code;
    const refusal = explainDeviceRefusal(res, code, payload?.error?.message);
    if (refusal) throw new Error(refusal);
    const message = payload?.error?.message ?? `HTTP ${res.status}`;
    throw new BotApiError(code ? `${code}: ${message}` : message, {
      status: res.status,
      code,
      capability: payload?.error?.capability,
      reason: payload?.error?.reason,
    });
  }
  return payload as T;
}

function parseBotRolePacks(raw: unknown): BotRolePack[] {
  if (!Array.isArray(raw)) return [];
  const packs: BotRolePack[] = [];
  for (const item of raw) {
    if (!item || typeof item !== "object" || Array.isArray(item)) continue;
    const rec = item as Record<string, unknown>;
    const packId = typeof rec.packId === "string" ? rec.packId.trim() : "";
    const title = typeof rec.title === "string" ? rec.title.trim() : "";
    if (!packId || !title) continue;
    const skillsRaw = Array.isArray(rec.skills) ? rec.skills : [];
    const skills: BotRolePackSkillSummary[] = [];
    for (const sk of skillsRaw) {
      if (!sk || typeof sk !== "object" || Array.isArray(sk)) continue;
      const skRec = sk as Record<string, unknown>;
      const skillId = typeof skRec.skillId === "string" ? skRec.skillId.trim() : "";
      if (!skillId) continue;
      skills.push({
        skillId,
        name: typeof skRec.name === "string" && skRec.name.trim() ? skRec.name.trim() : skillId,
        ...(typeof skRec.treeSha256 === "string" && skRec.treeSha256.trim()
          ? { treeSha256: skRec.treeSha256.trim() }
          : {}),
      });
    }
    packs.push({
      packId,
      packVersion:
        typeof rec.packVersion === "number" &&
        Number.isInteger(rec.packVersion) &&
        rec.packVersion > 0
          ? rec.packVersion
          : 1,
      title,
      summary: typeof rec.summary === "string" ? rec.summary.trim() : "",
      category:
        typeof rec.category === "string" && rec.category.trim() ? rec.category.trim() : "all",
      autonomyLevel:
        typeof rec.autonomyLevel === "number" && Number.isInteger(rec.autonomyLevel)
          ? rec.autonomyLevel
          : 0,
      skills,
      routinesCount: Array.isArray(rec.routines) ? rec.routines.length : 0,
    });
  }
  return packs;
}

export async function fetchBotTemplates(botId?: string): Promise<BotTemplatesResponse> {
  const params = new URLSearchParams();
  if (botId) {
    params.set("botId", botId);
  }
  const qs = params.toString();
  const res = await fetch(`${serverOrigin}/api/bots/templates${qs ? `?${qs}` : ""}`, {
    credentials: "include",
  });
  const payload = await readJsonPayload<{
    readonly categories: ReadonlyArray<{
      readonly id: BotTemplateCategory;
      readonly labelKo: string;
    }>;
    readonly templates: readonly BotTemplateListingV1[];
    readonly rolePacks?: readonly unknown[];
    readonly packs?: readonly unknown[];
  }>(res);
  const categories: BotTemplateCategoryCount[] = payload.categories.map((cat) => ({
    id: cat.id,
    labelKo: cat.labelKo,
    count:
      cat.id === "all"
        ? payload.templates.length
        : payload.templates.filter((t) => t.galleryCategory === cat.id).length,
  }));
  const rolePacks = parseBotRolePacks(payload.rolePacks ?? payload.packs);
  return {
    categories,
    templates: payload.templates,
    ...(rolePacks.length > 0 ? { rolePacks } : {}),
  };
}

export async function fetchBotRolePacks(
  category?: string,
  signal?: AbortSignal,
): Promise<BotRolePack[]> {
  const params = new URLSearchParams();
  if (category && category !== "all") {
    params.set("category", category);
  }
  const qs = params.toString();
  const res = await fetch(`${serverOrigin}/api/bots/role-packs${qs ? `?${qs}` : ""}`, {
    credentials: "include",
    signal,
  });
  const payload = await readJsonPayload<{
    readonly rolePacks?: readonly unknown[];
    readonly packs?: readonly unknown[];
  }>(res);
  return parseBotRolePacks(payload.rolePacks ?? payload.packs);
}

export async function fetchBotTemplatePreview(
  templateId: string,
  packVersion: number,
  botId?: string,
): Promise<BotTemplateInstallSelection> {
  const res = await fetch(
    `${serverOrigin}/api/bots/templates/${encodeURIComponent(templateId)}/preview`,
    {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ packVersion, ...(botId ? { botId } : {}) }),
    },
  );
  const raw = await readJsonPayload<{
    readonly templateId: string;
    readonly policyEpoch?: number;
    readonly listing: BotTemplateListingV1;
    readonly defaultSkill?: { readonly skillId: string; readonly version: string };
    readonly defaultSkills?: readonly { readonly skillId: string; readonly version: string }[];
    readonly preview: InstallIntentPreview;
    readonly files: ImportBundleFile[];
  }>(res);
  const preview = toPackInstallPreview(raw.preview, raw.listing.titleKo);
  const defaults = raw.defaultSkills ?? (raw.defaultSkill ? [raw.defaultSkill] : []);
  const skillIds = new Set(raw.preview.pack?.skills?.map((skill) => skill.skillId));
  for (const skill of defaults) skillIds.add(skill.skillId);
  return {
    preview: { ...preview, skillsCount: skillIds.size },
    files: raw.files,
    fallbackName: raw.listing.titleKo,
    ...(typeof raw.policyEpoch === "number" ? { policyEpoch: raw.policyEpoch } : {}),
  };
}

export type LinkTemplatePreviewOutcome =
  | {
      readonly ok: true;
      readonly selection: BotTemplateInstallSelection;
      readonly result: Extract<FromALinkPreviewResult, { ok: true }>;
    }
  | {
      readonly ok: false;
      readonly result: Extract<FromALinkPreviewResult, { ok: false }>;
      readonly installPreview?: InstallIntentPreview;
    };

export async function fetchLinkTemplatePreview(input: {
  readonly url: string;
  readonly expectedSha256?: string;
  readonly selectedAgentSlug?: string;
}): Promise<LinkTemplatePreviewOutcome> {
  const res = await fetch(`${serverOrigin}/api/bots/templates/link/preview`, {
    method: "POST",
    credentials: "include",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(input),
  });
  const payload = (await res.json().catch(() => null)) as
    | (FromALinkPreviewResult & {
        readonly installPreview?: InstallIntentPreview;
        readonly files?: ImportBundleFile[];
      })
    | null;
  if (!payload) {
    throw new Error("링크 미리보기 응답을 읽을 수 없습니다.");
  }
  if (!payload.ok) {
    return {
      ok: false,
      result: payload,
      ...(payload.installPreview ? { installPreview: payload.installPreview } : {}),
    };
  }
  const fallbackName = payload.titleKo;
  const preview: PackInstallPreview = payload.installPreview
    ? toPackInstallPreview(payload.installPreview, fallbackName)
    : {
        intentId: payload.intentId,
        packName: fallbackName,
        sourceFormat: "native_recipe_v2",
        bundleSha256: payload.bundleSha256,
        previewSha256: payload.previewSha256,
        targetAutonomyLevel: 0,
        routinesPaused: true,
        scriptsInert: true,
        enabledCapabilities: [],
        skillsCount: 0,
        blockers: [],
        lossReport: {
          droppedFields: [],
          droppedMultiAgentTopology: false,
          warnings: payload.warnings,
        },
      };
  return {
    ok: true,
    result: payload,
    selection: {
      preview,
      files: payload.files ?? [],
      fallbackName,
      policyEpoch: payload.policyEpoch,
      installPreview: payload.installPreview,
      mcpSlotMappings: payload.installPreview?.mcpSlotMappings,
    },
  };
}

export async function previewBundleImport(input: {
  readonly fileName?: string;
  readonly rawText?: string;
  readonly zipBase64?: string;
  readonly files?: readonly ImportBundleFile[];
  readonly selectedAgentSlug?: string;
}): Promise<LinkTemplatePreviewOutcome> {
  const res = await fetch(`${serverOrigin}/api/bots/import/bundle/preview`, {
    method: "POST",
    credentials: "include",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(input),
  });
  const payload = (await res.json().catch(() => null)) as
    | {
        readonly ok: true;
        readonly result: Extract<FromALinkPreviewResult, { ok: true }>;
        readonly installPreview: InstallIntentPreview;
        readonly files: ImportBundleFile[];
      }
    | {
        readonly ok: false;
        readonly code: FromALinkPreviewResult extends { ok: false; code: infer C } ? C : string;
        readonly messageKo: string;
        readonly blockers?: string[];
        readonly installPreview?: InstallIntentPreview;
      }
    | null;
  if (!payload) {
    throw new Error("가져오기 미리보기 응답을 읽을 수 없습니다.");
  }
  if (!payload.ok) {
    return {
      ok: false,
      result: {
        ok: false,
        code:
          (payload.code as Extract<FromALinkPreviewResult, { ok: false }>["code"]) ??
          "invalid_pack",
        messageKo: payload.messageKo,
        ...(payload.blockers ? { blockers: payload.blockers } : {}),
      },
      ...(payload.installPreview ? { installPreview: payload.installPreview } : {}),
    };
  }
  const fallbackName = payload.result.titleKo;
  const preview = toPackInstallPreview(payload.installPreview, fallbackName);
  return {
    ok: true,
    result: payload.result,
    selection: {
      preview,
      files: payload.files,
      fallbackName,
      policyEpoch: payload.result.policyEpoch,
      installPreview: payload.installPreview,
      mcpSlotMappings: payload.installPreview.mcpSlotMappings,
    },
  };
}

export async function fetchBotCreateOptions(): Promise<BotCreateOptions> {
  const res = await fetch(`${serverOrigin}/api/bots/create-options`, {
    credentials: "include",
  });
  return readJsonPayload<BotCreateOptions>(res);
}

export async function draftBotFromSentence(text: string): Promise<DraftBotSuggestionResponse> {
  const res = await fetch(`${serverOrigin}/api/bots/draft`, {
    method: "POST",
    credentials: "include",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ text }),
  });
  const payload = await readJsonPayload<unknown>(res);
  return BotDraftSuggestionResponseSchema.parse(payload);
}

export async function acceptFirstChatOnboarding(
  botId: string,
  templateId?: string,
): Promise<{
  readonly accepted: true;
  readonly botId: string;
  readonly routineId: string;
  readonly paused: true;
  readonly state: "paused";
  readonly cron: string | null;
  readonly title: string;
}> {
  const res = await fetch(
    `${serverOrigin}/api/bots/${encodeURIComponent(botId)}/onboarding/first-chat/accept`,
    {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(templateId ? { templateId } : {}),
    },
  );
  return readJsonPayload(res);
}

export async function previewLocalImport(
  sourceId: BringItOverSource["sourceId"],
): Promise<BringItOverPreviewResponse> {
  const res = await fetch(`${serverOrigin}/api/bots/import/local/preview`, {
    method: "POST",
    credentials: "include",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ sourceId }),
  });
  const payload = (await res.json().catch(() => null)) as BringItOverPreviewResponse | null;
  if (!payload) {
    throw new Error("로컬 가져오기 미리보기 응답을 읽을 수 없습니다.");
  }
  return payload;
}

export async function registerBotExecHost(input: {
  readonly kind: "ssh" | "remote_agentflow";
  readonly label: string;
  readonly address?: string;
}): Promise<BotExecHost> {
  const res = await fetch(`${serverOrigin}/api/bots/hosts`, {
    method: "POST",
    credentials: "include",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(input),
  });
  const payload = await readJsonPayload<{ readonly host: BotExecHost }>(res);
  return payload.host;
}

export async function fetchWorkBoardSnapshot(params?: {
  readonly botId?: string;
  readonly bucket?: WorkBoardBucket;
  readonly search?: string;
  readonly cursor?: string;
  readonly limit?: number;
  readonly signal?: AbortSignal;
}): Promise<WorkBoardSnapshot> {
  const qs = new URLSearchParams();
  qs.set("view", "snapshot");
  if (params?.botId) qs.set("botId", params.botId);
  if (params?.bucket) qs.set("bucket", params.bucket);
  if (params?.search) qs.set("search", params.search);
  if (params?.cursor) qs.set("cursor", params.cursor);
  if (params?.limit !== undefined) qs.set("limit", String(params.limit));
  const res = await fetch(`${serverOrigin}/api/bots/board?${qs.toString()}`, {
    credentials: "include",
    ...(params?.signal ? { signal: params.signal } : {}),
  });
  const payload = await readJsonPayload<unknown>(res);
  try {
    return WorkBoardSnapshotSchema.parse(payload);
  } catch (err) {
    console.error("[bot-templates-api] work board snapshot schema mismatch", err);
    throw new BotApiError("invalid_response", { status: res.status, code: "invalid_response" });
  }
}

export async function runBotRoutineSafeDryRun(
  botId: string,
  routineId: string,
): Promise<RoutineSafeDryRunResult> {
  const res = await fetch(
    `${serverOrigin}/api/bots/${encodeURIComponent(botId)}/routines/${encodeURIComponent(routineId)}/run`,
    {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ dryRun: true }),
    },
  );
  const payload = await readJsonPayload<unknown>(res);
  try {
    return RoutineSafeDryRunResultSchema.parse(payload);
  } catch (err) {
    console.error("[bot-templates-api] routine dry-run schema mismatch", err);
    throw new Error("안전 테스트 응답 형식이 올바르지 않습니다.");
  }
}

export async function runBotRoutineNow(botId: string, routineId: string): Promise<void> {
  const res = await fetch(
    `${serverOrigin}/api/bots/${encodeURIComponent(botId)}/routines/${encodeURIComponent(routineId)}/run`,
    {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({}),
    },
  );
  await readJsonPayload<unknown>(res);
}

export async function parseScheduleText(
  text: string,
  tzOffsetMinutes: number,
): Promise<ParsedSchedule | null> {
  const res = await fetch(`${serverOrigin}/api/schedules/parse`, {
    method: "POST",
    credentials: "include",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ text, tzOffsetMinutes }),
  });
  return ParsedScheduleSchema.safeParse(await readJsonPayload<unknown>(res)).data ?? null;
}

export type RoutineScheduleMode =
  | "daily"
  | "weekly"
  | "interval"
  | "monthly"
  | "custom"
  | "off"
  | "first_chat";

export interface BotRoutineMutationInput {
  readonly routineId?: string;
  readonly paused?: boolean;
  readonly title?: string;
  readonly promptMd?: string;
  readonly cron?: string;
  readonly cronExpr?: string;
  readonly timezone?: string;
  readonly timezoneRule?: "legacy" | "local";
  readonly scheduleMode?: RoutineScheduleMode;
  readonly timeOfDay?: string;
  readonly daysOfWeek?: readonly string[];
  readonly dayOfMonth?: number;
  readonly intervalMinutes?: number;
  readonly intervalHours?: number;
  readonly missedPolicy?: "skip" | "run_once_on_wake" | "catch_up";
  readonly maxCatchUp?: number;
  readonly overlapPolicy?: "skip" | "queue" | "run_anyway";
  readonly quietHours?: {
    readonly start: string;
    readonly end: string;
    readonly timezone?: string;
  } | null;
  readonly critical?: boolean;
  readonly deepDrill?: boolean;
  readonly skillIds?: readonly string[];
  readonly workflowId?: string | null;
}

export async function createBotRoutine(
  botId: string,
  input: BotRoutineMutationInput & { readonly title: string },
): Promise<{
  readonly routine: {
    readonly routineId: string;
    readonly title: string;
    readonly paused: boolean;
    readonly cron: string | null;
    readonly timezone: string;
    readonly timezoneRule?: "legacy" | "local" | null;
  };
}> {
  const res = await fetch(`${serverOrigin}/api/bots/${encodeURIComponent(botId)}/routines`, {
    method: "POST",
    credentials: "include",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(input),
  });
  return readJsonPayload(res);
}

export async function patchBotRoutineMetadata(
  botId: string,
  routineId: string,
  patch: BotRoutineMutationInput,
): Promise<{
  readonly routineId: string;
  readonly state: string;
  readonly paused: boolean;
  readonly cron?: string | null;
  readonly nextRunAtMs?: number | null;
}> {
  const res = await fetch(
    `${serverOrigin}/api/bots/${encodeURIComponent(botId)}/routines/${encodeURIComponent(routineId)}`,
    {
      method: "PATCH",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(patch),
    },
  );
  return readJsonPayload(res);
}

export async function deleteBotRoutine(
  botId: string,
  routineId: string,
): Promise<{ readonly ok: true; readonly routineId: string }> {
  const res = await fetch(
    `${serverOrigin}/api/bots/${encodeURIComponent(botId)}/routines/${encodeURIComponent(routineId)}`,
    {
      method: "DELETE",
      credentials: "include",
    },
  );
  return readJsonPayload(res);
}

export interface WorkflowTriggerWeb {
  readonly type: "manual" | "schedule" | "watch" | "event";
  readonly cron?: string;
  readonly timezone?: string;
  readonly watchId?: string;
  readonly event?: string;
}

type PredicateStepWeb = Extract<WorkflowStepSpec, { kind: "check" | "decide_rule" }>;

type OtherWorkflowStepWeb = {
  readonly kind: Exclude<WorkflowStepSpec["kind"], "check" | "decide_rule">;
  readonly stepName: string;
  readonly [key: string]: unknown;
};

export type WorkflowStepWeb = PredicateStepWeb | OtherWorkflowStepWeb;

export interface StoredWorkflowStepWeb {
  readonly kind: string;
  readonly stepName: string;
  readonly [key: string]: unknown;
}

export interface WorkflowDefinitionRecordWeb {
  readonly workflowId: string;
  readonly botId: string;
  readonly version: number;
  readonly definitionSha256: string;
  readonly behaviorSha256?: string;
  readonly name: string;
  readonly description: string;
  readonly enabled: boolean;
  readonly trigger: WorkflowTriggerWeb;
  readonly skillIds: readonly string[];
  readonly definition: {
    readonly workflowId: string;
    readonly version: number;
    readonly botId: string;
    readonly steps: readonly StoredWorkflowStepWeb[];
  };
  readonly createdAt: number;
  readonly updatedAt: number;
}

export interface WorkflowRunRecordWeb {
  readonly workflowRunId: string;
  readonly workflowId: string;
  readonly definitionVersion: number;
  readonly definitionSha256?: string;
  readonly botId: string;
  readonly status: WorkflowRunStatus | (string & {});
  readonly stepCount: number;
  readonly completedSteps: number;
  readonly currentStepIndex: number;
  readonly stateJson?: string;
  readonly stateSha256?: string;
  readonly updatedAt: number;
  readonly runNumber?: number | null;
  readonly delegation?: WorkflowDelegationProgress;
  readonly verifiedStepIndexes?: readonly number[];
}

export interface WorkflowStepExecutionOutputWeb {
  readonly errorCode?: string;
  readonly message?: string;
  readonly stateKey?: string;
  readonly op?: string;
  readonly [key: string]: unknown;
}

export interface WorkflowStepExecutionWeb {
  readonly workflowRunId?: string;
  readonly stepIndex: number;
  readonly nodeId?: string;
  readonly attempt: number;
  readonly stepName?: string;
  readonly kind: string;
  readonly status: string;
  readonly displayState?: WorkflowStepDisplayState;
  readonly outputKey?: string | null;
  readonly inputSummary?: string;
  readonly outputSummary?: string;
  readonly reasonCode?: string | null;
  readonly branchCount?: number;
  readonly llmCalls: number;
  readonly outputJson: string;
  readonly output?: WorkflowStepExecutionOutputWeb;
  readonly startedAt: number;
  readonly endedAt: number;
}

export interface WorkflowHandoffWeb {
  readonly handoffId: string;
  readonly workflowRunId: string;
  readonly stepIndex: number;
  readonly generation: number;
  readonly kind: string;
  readonly goalJson: string;
  readonly deadlineAt: number;
  readonly state: string;
  readonly resultJson: string | null;
}

export async function listBotWorkflowDefinitions(
  botId: string,
): Promise<WorkflowDefinitionRecordWeb[]> {
  const res = await fetch(`${serverOrigin}/api/bots/${encodeURIComponent(botId)}/workflows`, {
    credentials: "include",
  });
  const payload = await readJsonPayload<{ readonly workflows?: WorkflowDefinitionRecordWeb[] }>(
    res,
  );
  return Array.isArray(payload?.workflows) ? payload.workflows : [];
}

function serializeWorkflowSteps(steps: readonly StoredWorkflowStepWeb[]): StoredWorkflowStepWeb[] {
  return steps.map((step) => {
    if (step.kind !== "check" && step.kind !== "decide_rule") {
      return step;
    }
    return {
      ...step,
      predicate: WorkflowPredicateSchema.parse(step.predicate),
    };
  });
}

export async function createBotWorkflowDefinition(
  botId: string,
  input: {
    readonly workflowId?: string;
    readonly name: string;
    readonly description?: string;
    readonly enabled?: boolean;
    readonly trigger?: WorkflowTriggerWeb;
    readonly skillIds?: readonly string[];
    readonly steps: readonly StoredWorkflowStepWeb[];
  },
): Promise<WorkflowDefinitionRecordWeb> {
  const res = await fetch(`${serverOrigin}/api/bots/${encodeURIComponent(botId)}/workflows`, {
    method: "POST",
    credentials: "include",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      ...input,
      steps: serializeWorkflowSteps(input.steps),
    }),
  });
  const payload = await readJsonPayload<{ readonly workflow: WorkflowDefinitionRecordWeb }>(res);
  return payload.workflow;
}

export async function patchBotWorkflowDefinition(
  botId: string,
  workflowId: string,
  patch: {
    readonly name?: string;
    readonly description?: string;
    readonly enabled?: boolean;
    readonly trigger?: WorkflowTriggerWeb;
    readonly skillIds?: readonly string[];
    readonly steps?: readonly StoredWorkflowStepWeb[];
  },
): Promise<WorkflowDefinitionRecordWeb> {
  const res = await fetch(
    `${serverOrigin}/api/bots/${encodeURIComponent(botId)}/workflows/${encodeURIComponent(workflowId)}`,
    {
      method: "PATCH",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(
        patch.steps === undefined
          ? patch
          : {
              ...patch,
              steps: serializeWorkflowSteps(patch.steps),
            },
      ),
    },
  );
  const payload = await readJsonPayload<{ readonly workflow: WorkflowDefinitionRecordWeb }>(res);
  return payload.workflow;
}

export async function deleteBotWorkflowDefinition(
  botId: string,
  workflowId: string,
): Promise<{ readonly ok: true; readonly workflowId: string }> {
  const res = await fetch(
    `${serverOrigin}/api/bots/${encodeURIComponent(botId)}/workflows/${encodeURIComponent(workflowId)}`,
    {
      method: "DELETE",
      credentials: "include",
    },
  );
  return readJsonPayload(res);
}

export async function runBotWorkflowDefinition(
  botId: string,
  workflowId: string,
  opts: {
    readonly initialState?: Record<string, unknown>;
    readonly dryRun?: boolean;
  } = {},
): Promise<
  | {
      readonly dryRun: true;
      readonly workflowId: string;
      readonly stepsPlanned: ReadonlyArray<{
        readonly stepIndex: number;
        readonly stepName: string;
        readonly kind: string;
        readonly requiresApproval: boolean;
        readonly approvalLabel: string | null;
      }>;
    }
  | {
      readonly workflowRun: WorkflowRunRecordWeb;
      readonly outcome?: {
        readonly failureCode?: string;
        readonly totalLlmCalls?: number;
        readonly pendingHandoff?: {
          readonly handoffId: string;
          readonly kind: string;
        };
      };
    }
> {
  const res = await fetch(
    `${serverOrigin}/api/bots/${encodeURIComponent(botId)}/workflows/${encodeURIComponent(workflowId)}/run?includeDelegation=1`,
    {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(opts),
    },
  );
  return readJsonPayload(res);
}

export async function listBotWorkflowRuns(botId?: string): Promise<WorkflowRunRecordWeb[]> {
  const params = new URLSearchParams({ includeDelegation: "1" });
  if (botId) params.set("botId", botId);
  const res = await fetch(`${serverOrigin}/api/bots/workflows?${params.toString()}`, {
    credentials: "include",
  });
  const payload = await readJsonPayload<{ readonly workflows?: WorkflowRunRecordWeb[] }>(res);
  return Array.isArray(payload?.workflows) ? payload.workflows : [];
}

export async function getBotWorkflowRunSteps(runId: string): Promise<{
  readonly workflowRun: WorkflowRunRecordWeb;
  readonly snapshot?: WorkflowRunSnapshot | null;
  readonly steps: readonly WorkflowStepExecutionWeb[];
  readonly handoffs: readonly WorkflowHandoffWeb[];
}> {
  const res = await fetch(
    `${serverOrigin}/api/bots/workflows/${encodeURIComponent(runId)}/steps?includeDelegation=1`,
    {
      credentials: "include",
    },
  );
  return readJsonPayload(res);
}

export async function cancelBotWorkflowRun(
  runId: string,
): Promise<{ readonly workflowRun: WorkflowRunRecordWeb }> {
  const res = await fetch(
    `${serverOrigin}/api/bots/workflows/${encodeURIComponent(runId)}/cancel?includeDelegation=1`,
    {
      method: "POST",
      credentials: "include",
    },
  );
  return readJsonPayload(res);
}

export async function completeBotWorkflowHandoff(
  runId: string,
  handoffId: string,
  output: { readonly approved: boolean; readonly generation?: number },
): Promise<{ readonly workflowRun: WorkflowRunRecordWeb }> {
  const sanitizedOutput =
    output.generation !== undefined
      ? { approved: output.approved, generation: output.generation }
      : { approved: output.approved };
  const res = await fetch(
    `${serverOrigin}/api/bots/workflows/${encodeURIComponent(runId)}/handoffs/${encodeURIComponent(handoffId)}/complete?includeDelegation=1`,
    {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ output: sanitizedOutput }),
    },
  );
  return readJsonPayload(res);
}
