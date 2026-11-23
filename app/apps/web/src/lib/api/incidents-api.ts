import {
  AfIncidentApprovalRecord,
  type AfIncidentApproveRequest,
  AfIncidentDraft,
  type AfIncidentEvaluateReopenRequest,
  AfIncidentEvaluateReopenResponse,
  type AfIncidentForwardDiagnosticRequest,
  type AfIncidentLinkRequest,
  type AfIncidentMergeRequest,
  AfIncidentPublishConfig,
  type AfIncidentPublishConfigRequest,
  AfIncidentPublishOutcome,
  type AfIncidentPublishRequest,
  type AfIncidentReassignRequest,
  type AfIncidentReportRequest,
  type AfIncidentSplitRequest,
  AfIncidentsOverviewResponse,
  AfIncidentTrackingRecord,
  type AfIncidentTrackingUpdateRequest,
} from "@codeden/contracts";
import type { Fetcher } from "./http";

export interface AfIncidentSplitResponse {
  kept: AfIncidentDraft;
  split: AfIncidentDraft;
  network_requests: number;
}

export interface AfIncidentReopenEvalResult {
  evaluation: AfIncidentEvaluateReopenResponse;
  tracking: AfIncidentTrackingRecord;
}

export interface IncidentsApi {
  getOverview(): Promise<AfIncidentsOverviewResponse>;
  showDraft(draftId: string): Promise<AfIncidentDraft>;
  report(input: AfIncidentReportRequest): Promise<Record<string, unknown>>;
  forwardDiagnostic(input: AfIncidentForwardDiagnosticRequest): Promise<Record<string, unknown>>;
  reassign(input: AfIncidentReassignRequest): Promise<AfIncidentDraft>;
  merge(input: AfIncidentMergeRequest): Promise<AfIncidentDraft>;
  split(input: AfIncidentSplitRequest): Promise<AfIncidentSplitResponse>;
  link(input: AfIncidentLinkRequest): Promise<AfIncidentDraft>;
  configurePublish(input: AfIncidentPublishConfigRequest): Promise<AfIncidentPublishConfig>;
  approve(input: AfIncidentApproveRequest): Promise<AfIncidentApprovalRecord>;
  publish(input: AfIncidentPublishRequest): Promise<AfIncidentPublishOutcome>;
  evaluateReopen(input: AfIncidentEvaluateReopenRequest): Promise<AfIncidentReopenEvalResult>;
  updateTracking(input: AfIncidentTrackingUpdateRequest): Promise<AfIncidentTrackingRecord>;
}

export function httpIncidentsApi(http: Fetcher): IncidentsApi {
  const enc = encodeURIComponent;
  return {
    getOverview: () => http.get("/af/incidents", AfIncidentsOverviewResponse.parse),
    showDraft: (draftId) => http.get(`/af/incidents/drafts/${enc(draftId)}`, AfIncidentDraft.parse),
    report: (input) =>
      http.post("/af/incidents/report", input, (v) => v as Record<string, unknown>),
    forwardDiagnostic: (input) =>
      http.post("/af/incidents/forward-diagnostic", input, (v) => v as Record<string, unknown>),
    reassign: (input) => http.post("/af/incidents/reassign", input, AfIncidentDraft.parse),
    merge: (input) => http.post("/af/incidents/merge", input, AfIncidentDraft.parse),
    split: (input) =>
      http.post("/af/incidents/split", input, (v) => {
        const obj = v as { kept: unknown; split: unknown; network_requests?: unknown };
        return {
          kept: AfIncidentDraft.parse(obj.kept),
          split: AfIncidentDraft.parse(obj.split),
          network_requests: typeof obj.network_requests === "number" ? obj.network_requests : 0,
        };
      }),
    link: (input) => http.post("/af/incidents/link", input, AfIncidentDraft.parse),
    configurePublish: (input) =>
      http.post("/af/incidents/publish-config", input, AfIncidentPublishConfig.parse),
    approve: (input) => http.post("/af/incidents/approve", input, AfIncidentApprovalRecord.parse),
    publish: (input) => http.post("/af/incidents/publish", input, AfIncidentPublishOutcome.parse),
    evaluateReopen: (input) =>
      http.post("/af/incidents/evaluate-reopen", input, (v) => {
        const obj = v as { evaluation: unknown; tracking: unknown };
        return {
          evaluation: AfIncidentEvaluateReopenResponse.parse(obj.evaluation),
          tracking: AfIncidentTrackingRecord.parse(obj.tracking),
        };
      }),
    updateTracking: (input) =>
      http.post("/af/incidents/tracking", input, AfIncidentTrackingRecord.parse),
  };
}

export function mockIncidentsApi(): IncidentsApi {
  const unavailable = () => Promise.reject(new Error("Incident API is not available in mock mode"));
  return {
    getOverview: async () =>
      AfIncidentsOverviewResponse.parse({
        drafts: [],
        privateDrafts: [],
        unobserved: [],
        envOnly: [],
        publishSupported: false,
        publishConfig: {
          schema: 1,
          enabled: false,
          unattended_updates_enabled: false,
          targets: {},
        },
        dispatchLedger: {
          schema: 1,
          records: [],
          dropped_count: 0,
          error_counts: {},
        },
        approvals: {},
        tracking: {},
        diagnosticDrafts: [],
      }),
    showDraft: unavailable,
    report: unavailable,
    forwardDiagnostic: unavailable,
    reassign: unavailable,
    merge: unavailable,
    split: unavailable,
    link: unavailable,
    configurePublish: unavailable,
    approve: unavailable,
    publish: unavailable,
    evaluateReopen: unavailable,
    updateTracking: unavailable,
  };
}
