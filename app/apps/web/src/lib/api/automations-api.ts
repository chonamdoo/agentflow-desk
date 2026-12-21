import {
  AutomationExport,
  AutomationImportLinkResponse,
  AutomationImportPreviewResponse,
  type AutomationImportSource,
  AutomationListItem,
  AutomationListResponse,
  AutomationProjectSettings,
  AutomationRun,
  type AutomationRunStatus,
  AutomationTemplate,
  type CreateAutomationRequest,
  type DuplicateAutomationRequest,
  ExportAutomationsResponse,
  type ImportAutomationsRequest,
  ImportAutomationsResponse,
  InboxItem,
  type RunAutomationRequest,
  RunAutomationResponse,
  ScheduledRun,
  Session,
  StarterSetResponse,
  type TriageDecisionRequest,
  TriageDecisionResponse,
  TriageReport,
  UnskipNextResponse,
  type UpdateAutomationRequest,
} from "@codeden/contracts";
import { z } from "zod";
import type { Fetcher } from "./http";
import { qs } from "./http-features";

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function firstNonEmptyString(...values: unknown[]): string | null {
  for (const value of values) {
    if (typeof value === "string" && value.trim().length > 0) {
      return value.trim();
    }
  }
  return null;
}

function toWorkSummary(
  existing: Record<string, unknown>,
  rawItem: Record<string, unknown> | null,
): Record<string, unknown> {
  const rawId = firstNonEmptyString(existing.id, existing.sessionId);
  const id = rawId ?? "unknown";
  const projectId =
    typeof existing.projectId === "string"
      ? existing.projectId
      : typeof rawItem?.projectId === "string"
        ? rawItem.projectId
        : null;
  const rawWorkKey = typeof existing.workKey === "string" ? existing.workKey.trim() : "";
  const workKey = /^[a-z][a-z0-9_-]*:\S.*$/.test(rawWorkKey) ? rawWorkKey : `session:${id}`;
  const purpose = firstNonEmptyString(existing.purpose, existing.title, rawWorkKey) ?? workKey;
  const startedAt =
    firstNonEmptyString(
      existing.startedAt,
      existing.createdAt,
      existing.updatedAt,
      rawItem?.updatedAt,
      rawItem?.createdAt,
    ) ?? "1970-01-01T00:00:00.000Z";
  return {
    kind: existing.kind === "automation_run" ? "automation_run" : "session",
    id,
    sessionId: firstNonEmptyString(existing.sessionId, existing.id),
    projectId,
    startedBy: isRecord(existing.startedBy) ? existing.startedBy : { kind: "user" },
    purpose,
    workKey,
    scope: isRecord(existing.scope) ? existing.scope : { projectId },
    progress: existing.progress ?? null,
    status: firstNonEmptyString(existing.status) ?? "running",
    startedAt,
  };
}

export function normalizeTriageDecisionResponse(raw: unknown): unknown {
  if (!isRecord(raw) || !isRecord(raw.start)) return raw;
  const start = raw.start;
  const rawItem = isRecord(raw.item) ? raw.item : null;
  if (start.status === "conflict" && isRecord(start.existing)) {
    return {
      ...raw,
      start: {
        ...start,
        existing: [toWorkSummary(start.existing, rawItem)],
      },
    };
  }
  if (start.status === "queued" && !Array.isArray(start.behind)) {
    return {
      ...raw,
      start: {
        ...start,
        behind: [],
      },
    };
  }
  return raw;
}

/** `POST /api/automations` body before defaults (`enabled` is optional). */
export type CreateAutomationInput = z.input<typeof CreateAutomationRequest>;

/** Filters for the runs history (`GET /api/automations/runs`). */
export interface AutomationRunsQuery {
  projectId?: string;
  automationId?: string;
  status?: AutomationRunStatus;
  limit?: number;
}

/**
 * `/api/automations/*` and `/api/projects/:id/automations/*` (§10, §8.4): definitions, per
 * project state, runs, the upcoming runs of the Now / Next strip, templates and the starter
 * set, and "Should I take this on?" triage decisions.
 */
export type AutomationPrecheckInput = Record<string, unknown>;

export const AutomationPrecheckResponseSchema = z.strictObject({
  ok: z.literal(true),
});
export type AutomationPrecheckResponse = z.infer<typeof AutomationPrecheckResponseSchema>;

export const WebTriageReportRequestSchema = TriageReport.extend({
  projectId: z.string().trim().min(1),
  title: z.string().optional(),
  policyAllowStart: z.boolean().optional(),
}).strict();
export type WebTriageReport = z.infer<typeof WebTriageReportRequestSchema>;

export const TriageReportWireResultSchema = z.discriminatedUnion("status", [
  z.strictObject({
    status: z.literal("recorded"),
  }),
  z.strictObject({
    status: z.literal("inbox"),
    workKey: z.string(),
    item: InboxItem,
    seq: z.number().int(),
  }),
  z.strictObject({
    status: z.literal("already_running"),
    workKey: z.string(),
    existing: Session,
    settledCount: z.number().int().nonnegative(),
    seq: z.number().int(),
  }),
  z.strictObject({
    status: z.literal("started"),
    workKey: z.string(),
    session: Session,
    start: z.object({
      status: z.literal("started"),
      sessionId: z.string(),
      session: Session,
    }),
    seq: z.number().int(),
  }),
]);
export type TriageReportWireResult = z.infer<typeof TriageReportWireResultSchema>;

export interface AutomationsApi {
  list(projectId?: string): Promise<AutomationListResponse>;
  get(automationId: string): Promise<AutomationListItem>;
  create(req: CreateAutomationInput): Promise<AutomationListItem>;
  /** Database automations only (409 `automation_read_only` for file-based ones). */
  update(automationId: string, req: UpdateAutomationRequest): Promise<AutomationListItem>;
  remove(automationId: string): Promise<void>;
  /** With `projectId` on an all-projects automation, sets that project's override. */
  setEnabled(
    automationId: string,
    enabled: boolean,
    projectId?: string,
  ): Promise<AutomationListItem>;
  /** Run now; a `conflict` result means nothing was recorded yet. */
  run(automationId: string, req: RunAutomationRequest): Promise<RunAutomationResponse>;
  pause(automationId: string, projectId: string): Promise<AutomationListItem>;
  resume(automationId: string, projectId: string): Promise<AutomationListItem>;
  skipNext(automationId: string, projectId: string): Promise<ScheduledRun | null>;
  /** Undo a skip; the next run (now not skipped), or null when nothing was skipped. */
  unskipNext(automationId: string, projectId: string): Promise<ScheduledRun | null>;
  /** Drop the project's override of an all-projects automation. */
  clearOverride(automationId: string, projectId: string): Promise<AutomationListItem>;
  runs(query?: AutomationRunsQuery): Promise<AutomationRun[]>;
  /** Queued runs only (409 `not_queued`). */
  cancelRun(runId: string): Promise<AutomationRun>;
  upcoming(projectId?: string, limit?: number): Promise<ScheduledRun[]>;
  templates(): Promise<AutomationTemplate[]>;
  /** Re-read automation files now. */
  reload(): Promise<AutomationListResponse>;
  starterSet(projectId: string, enable: boolean): Promise<StarterSetResponse>;
  projectSettings(projectId: string): Promise<AutomationProjectSettings>;
  setProjectEnabled(projectId: string, enabled: boolean): Promise<AutomationProjectSettings>;
  acceptTriage(itemId: string, req?: TriageDecisionRequest): Promise<TriageDecisionResponse>;
  declineTriage(itemId: string, req?: TriageDecisionRequest): Promise<TriageDecisionResponse>;
  validateArgs(input: AutomationPrecheckInput): Promise<AutomationPrecheckResponse>;
  reportTriage(input: WebTriageReport): Promise<TriageReportWireResult>;
  /** An editable copy (also of file-based automations), off. */
  duplicate(automationId: string, req?: DuplicateAutomationRequest): Promise<AutomationListItem>;
  /** One automation in the Markdown + frontmatter file format. */
  exportOne(automationId: string): Promise<AutomationExport>;
  /** A project's automations (all of them without a project) as a zip. */
  exportAll(projectId?: string): Promise<ExportAutomationsResponse>;
  /** Parse an import without saving anything. */
  previewImport(source: AutomationImportSource): Promise<AutomationImportPreviewResponse>;
  /** Download a link's automation files once and preview them; import the returned `source`. */
  previewLink(url: string): Promise<AutomationImportLinkResponse>;
  /** Create the selected files of an import, all off. */
  importAutomations(req: ImportAutomationsRequest): Promise<ImportAutomationsResponse>;
}

const enc = encodeURIComponent;

/** The real automations API over the server routes; responses are validated. */
export function httpAutomationsApi(http: Fetcher): AutomationsApi {
  const { get, post, call } = http;
  const one = (v: unknown) => AutomationListItem.parse(v);
  const path = (id: string) => `/automations/${enc(id)}`;
  const projectPath = (id: string) => `/projects/${enc(id)}/automations`;
  return {
    list: (projectId) =>
      get(`/automations${projectId ? qs({ projectId }) : "?format=list"}`, (v) =>
        AutomationListResponse.parse(v),
      ),
    get: (id) => get(`${path(id)}?format=list`, one),
    create: (req) => post("/automations?format=list", req, one),
    update: (id, req) => call("PATCH", `${path(id)}?format=list`, req, one),
    async remove(id) {
      await call("DELETE", path(id));
    },
    setEnabled: (id, enabled, projectId) =>
      post(
        `${path(id)}/${enabled ? "enable" : "disable"}?format=list`,
        projectId ? { projectId } : {},
        one,
      ),
    run: (id, req) => post(`${path(id)}/run`, req, (v) => RunAutomationResponse.parse(v)),
    pause: (id, projectId) => post(`${path(id)}/pause`, { projectId }, one),
    resume: (id, projectId) => post(`${path(id)}/resume`, { projectId }, one),
    skipNext: (id, projectId) =>
      post(`${path(id)}/skip-next`, { projectId }, (v) =>
        ScheduledRun.nullable().parse((v as { skipped: unknown }).skipped),
      ),
    unskipNext: (id, projectId) =>
      post(`${path(id)}/unskip-next`, { projectId }, (v) => UnskipNextResponse.parse(v).next),
    clearOverride: (id, projectId) => post(`${path(id)}/clear-override`, { projectId }, one),
    runs: (q = {}) =>
      get(`/automations/runs${qs({ ...q })}`, (v) => AutomationRun.array().parse(v)),
    cancelRun: (runId) =>
      post(`/automations/runs/${enc(runId)}/cancel`, {}, (v) => AutomationRun.parse(v)),
    upcoming: (projectId, limit) =>
      get(`/automations/upcoming${qs({ projectId, limit })}`, (v) => ScheduledRun.array().parse(v)),
    templates: () => get("/automations/templates", (v) => AutomationTemplate.array().parse(v)),
    reload: () => post("/automations/reload", {}, (v) => AutomationListResponse.parse(v)),
    starterSet: (id, enable) =>
      post(`${projectPath(id)}/starter`, { enable }, (v) => StarterSetResponse.parse(v)),
    projectSettings: (id) =>
      get(`${projectPath(id)}/settings`, (v) => AutomationProjectSettings.parse(v)),
    setProjectEnabled: (id, enabled) =>
      call("PATCH", `${projectPath(id)}/settings`, { enabled }, (v) =>
        AutomationProjectSettings.parse(v),
      ),
    acceptTriage: (itemId, req = {}) =>
      post(`/automations/triage/${enc(itemId)}/accept`, req, (v) =>
        TriageDecisionResponse.parse(normalizeTriageDecisionResponse(v)),
      ),
    declineTriage: (itemId, req = {}) =>
      post(`/automations/triage/${enc(itemId)}/decline`, req, (v) =>
        TriageDecisionResponse.parse(v),
      ),
    validateArgs: (input) =>
      post("/automations/precheck/validate-args", input, (v) =>
        AutomationPrecheckResponseSchema.parse(v),
      ),
    reportTriage: async (input) =>
      post("/automations/triage/report", WebTriageReportRequestSchema.parse(input), (v) =>
        TriageReportWireResultSchema.parse(v),
      ),
    duplicate: (id, req = {}) => post(`${path(id)}/duplicate?format=list`, req, one),
    exportOne: (id) => get(`${path(id)}/export`, (v) => AutomationExport.parse(v)),
    exportAll: (projectId) =>
      get(`/automations/export${qs({ projectId })}`, (v) => ExportAutomationsResponse.parse(v)),
    previewImport: (source) =>
      post("/automations/import/preview", source, (v) => AutomationImportPreviewResponse.parse(v)),
    previewLink: (url) =>
      post("/automations/import/link", { url }, (v) => AutomationImportLinkResponse.parse(v)),
    importAutomations: (req) =>
      post("/automations/import", req, (v) => ImportAutomationsResponse.parse(v)),
  };
}
