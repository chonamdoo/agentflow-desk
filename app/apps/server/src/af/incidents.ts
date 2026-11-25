import {
  AfIncidentApprovalRecord,
  type AfIncidentApproveRequest,
  AfIncidentDispatchLedger,
  AfIncidentDraft,
  type AfIncidentEvaluateReopenRequest,
  AfIncidentEvaluateReopenResponse,
  type AfIncidentForwardDiagnosticRequest,
  type AfIncidentLinkRequest,
  AfIncidentListResponse,
  type AfIncidentMergeRequest,
  AfIncidentPublishConfig,
  type AfIncidentPublishConfigRequest,
  AfIncidentPublishOutcome,
  type AfIncidentPublishRequest,
  type AfIncidentReassignRequest,
  type AfIncidentReportRequest,
  type AfIncidentSplitRequest,
  type AfIncidentsOverviewResponse,
  type AfIncidentTrackingRecord,
  type AfIncidentTrackingUpdateRequest,
  CODEDEN_VERSION,
  isApprovalValidForDraft,
} from "@codeden/contracts";
import { badRequest, conflict, notFound, ServiceError } from "../services/errors";
import type { AfDiagnosticsTracker } from "./diagnostics";
import { type IncidentTrackingStore, MemoryIncidentTrackingStore } from "./incident-tracking-store";
import type { AfInvokeFn, AfResult } from "./routes-table";
import { AfToolsError } from "./tools";

const AF_INCIDENT_READ_TIMEOUT_MS = 30_000;
const AF_INCIDENT_WRITE_TIMEOUT_MS = 60_000;

const EMPTY_INCIDENT_LIST: AfIncidentListResponse = AfIncidentListResponse.parse({});

const UNINITIALIZED_INCIDENT_DETAIL_RE =
  /not initialized|does not exist|no such file|enoent|not found|state.?root|unrecognized subcommand|unknown subcommand/i;

function isUnavailableAfError(error: unknown): boolean {
  if (error instanceof AfToolsError) return true;
  if (error && typeof error === "object" && "code" in error) {
    const code = (error as { readonly code?: unknown }).code;
    if (code === "ENOENT" || code === "ENOTDIR") return true;
  }
  return false;
}

const DEFAULT_PUBLISH_CONFIG = AfIncidentPublishConfig.parse({
  schema: 1,
  enabled: false,
  unattended_updates_enabled: false,
  targets: {},
});

const DEFAULT_DISPATCH_LEDGER = AfIncidentDispatchLedger.parse({
  schema: 1,
  records: [],
  dropped_count: 0,
  error_counts: {},
});

export interface AfIncidentServiceDeps {
  af: AfInvokeFn;
  homeDir: string;
  diagnostics?: AfDiagnosticsTracker;
  trackingStore?: IncidentTrackingStore;
}

function parseAfJson<T>(res: AfResult, label: string, parse: (v: unknown) => T): T {
  if (res.timedOut) {
    throw new ServiceError(504, "af_timeout", `af ${label} timed out`);
  }
  if (res.code !== 0) {
    const detail = (res.stderr || res.stdout).trim();
    const message = detail || `af ${label} failed (exit ${res.code})`;
    if (res.code === 2) {
      throw conflict(message, "af_incident_rejected");
    }
    throw new ServiceError(502, "af_incident_failed", message);
  }
  let raw: unknown;
  try {
    raw = JSON.parse(res.stdout);
  } catch {
    throw new ServiceError(502, "af_invalid_json", `af ${label} returned invalid JSON`);
  }
  return parse(raw);
}

export class AfIncidentService {
  private readonly trackingStore: IncidentTrackingStore;

  constructor(private readonly deps: AfIncidentServiceDeps) {
    this.trackingStore = deps.trackingStore ?? new MemoryIncidentTrackingStore();
  }

  private runRead(argv: string[]): Promise<AfResult> {
    return this.deps.af({
      argv,
      cwd: this.deps.homeDir,
      kind: "read",
      human: true,
      timeoutMs: AF_INCIDENT_READ_TIMEOUT_MS,
    });
  }

  private runWrite(argv: string[]): Promise<AfResult> {
    return this.deps.af({
      argv,
      cwd: this.deps.homeDir,
      kind: "write",
      human: true,
      timeoutMs: AF_INCIDENT_WRITE_TIMEOUT_MS,
    });
  }

  async listIncidents(): Promise<AfIncidentListResponse> {
    let res: AfResult;
    try {
      res = await this.runRead(["incident", "list", "--include-private", "--json"]);
    } catch (error) {
      if (isUnavailableAfError(error)) {
        return structuredClone(EMPTY_INCIDENT_LIST);
      }
      throw error;
    }
    if (res.code !== 0 && !res.timedOut) {
      const detail = (res.stderr || res.stdout).trim();
      if (detail.length === 0 || UNINITIALIZED_INCIDENT_DETAIL_RE.test(detail)) {
        return structuredClone(EMPTY_INCIDENT_LIST);
      }
    }
    return parseAfJson(res, "incident list", AfIncidentListResponse.parse);
  }

  async showDraft(draftId: string): Promise<AfIncidentDraft> {
    const res = await this.runRead(["incident", "show", draftId, "--json"]);
    return parseAfJson(res, "incident show", AfIncidentDraft.parse);
  }

  async getPublishStatus(): Promise<{
    publishSupported: boolean;
    config: AfIncidentPublishConfig;
    ledger: AfIncidentDispatchLedger;
  }> {
    let res: AfResult;
    try {
      res = await this.runRead(["incident", "publish-status", "--json"]);
    } catch {
      return {
        publishSupported: false,
        config: structuredClone(DEFAULT_PUBLISH_CONFIG),
        ledger: structuredClone(DEFAULT_DISPATCH_LEDGER),
      };
    }
    if (res.timedOut || res.code !== 0) {
      return {
        publishSupported: false,
        config: structuredClone(DEFAULT_PUBLISH_CONFIG),
        ledger: structuredClone(DEFAULT_DISPATCH_LEDGER),
      };
    }
    try {
      const parsed = JSON.parse(res.stdout) as { config?: unknown; ledger?: unknown };
      const config = AfIncidentPublishConfig.parse(parsed.config ?? DEFAULT_PUBLISH_CONFIG);
      const ledger = AfIncidentDispatchLedger.parse(parsed.ledger ?? DEFAULT_DISPATCH_LEDGER);
      return { publishSupported: true, config, ledger };
    } catch {
      return {
        publishSupported: false,
        config: structuredClone(DEFAULT_PUBLISH_CONFIG),
        ledger: structuredClone(DEFAULT_DISPATCH_LEDGER),
      };
    }
  }

  async getOverview(): Promise<AfIncidentsOverviewResponse> {
    const [list, publish] = await Promise.all([this.listIncidents(), this.getPublishStatus()]);
    return {
      drafts: list.drafts,
      privateDrafts: list.private_drafts,
      unobserved: list.unobserved,
      envOnly: list.env_only,
      publishSupported: publish.publishSupported,
      publishConfig: publish.config,
      dispatchLedger: publish.ledger,
      approvals: this.trackingStore.listApprovals(),
      tracking: this.trackingStore.listTracking(),
      diagnosticDrafts: this.deps.diagnostics?.getState().drafts ?? [],
    };
  }

  async report(input: AfIncidentReportRequest): Promise<Record<string, unknown>> {
    const argv = [
      "incident",
      "report",
      "--occurrence",
      input.occurrenceId,
      "--contract",
      input.contractId,
      "--point",
      input.observationPointId,
      "--reason",
      input.reasonCode,
      "--source",
      input.source,
      "--repo",
      input.ownerRepo,
    ];
    if (input.cliReproduced) argv.push("--cli-reproduced");
    if (input.coreSnapshotValid) argv.push("--core-snapshot-valid");
    if (input.deskOnly) argv.push("--desk-only");
    if (input.bothConfirmed) argv.push("--both-confirmed");
    if (input.sensitive) argv.push("--sensitive");
    if (input.version) argv.push("--version", input.version);
    if (input.kitVersion) argv.push("--kit-version", input.kitVersion);
    if (input.binarySha256) argv.push("--binary-sha256", input.binarySha256);
    if (input.runAlias) argv.push("--run", input.runAlias);
    if (input.note) argv.push("--note", input.note);
    argv.push("--json");

    const res = await this.runWrite(argv);
    const out = parseAfJson(res, "incident report", (v) => v as Record<string, unknown>);
    if (typeof out.draft_id === "string") {
      this.trackingStore.clearApproval(out.draft_id);
    }
    return out;
  }

  async forwardDiagnosticDraft(
    input: AfIncidentForwardDiagnosticRequest,
  ): Promise<Record<string, unknown>> {
    const diagDraft = this.deps.diagnostics
      ?.getState()
      .drafts.find((d) => d.id === input.diagnosticDraftId);
    if (!diagDraft) {
      throw notFound(
        `Diagnostic draft ${input.diagnosticDraftId} not found`,
        "diagnostic_draft_not_found",
      );
    }
    if (diagDraft.verdict !== "desk_display_delayed" || diagDraft.target !== "desk") {
      throw conflict(
        "Only confirmed Desk display-lag diagnostic drafts may be forwarded",
        "unconfirmed_diagnostic_draft",
      );
    }
    return this.report({
      occurrenceId: `desk-diag-${diagDraft.id}`,
      contractId: "desk_projection_parity",
      observationPointId: "desk_surface_parity_check",
      reasonCode: "desk_surface_mismatch",
      source: "desk_observation",
      ownerRepo: "desk",
      coreSnapshotValid: true,
      deskOnly: true,
      version: CODEDEN_VERSION,
      ...(diagDraft.runId ? { runAlias: diagDraft.runId } : {}),
    });
  }

  async reassign(input: AfIncidentReassignRequest): Promise<AfIncidentDraft> {
    const argv = ["incident", "reassign", input.draftId, "--repo", input.ownerRepo];
    if (input.status) argv.push("--status", input.status);
    argv.push("--json");
    const res = await this.runWrite(argv);
    const draft = parseAfJson(res, "incident reassign", AfIncidentDraft.parse);
    this.trackingStore.clearApproval(input.draftId);
    return draft;
  }

  async merge(input: AfIncidentMergeRequest): Promise<AfIncidentDraft> {
    if (input.targetId === input.sourceId) {
      throw badRequest("targetId and sourceId must be different");
    }
    const res = await this.runWrite([
      "incident",
      "merge",
      "--into",
      input.targetId,
      "--from",
      input.sourceId,
      "--json",
    ]);
    const draft = parseAfJson(res, "incident merge", AfIncidentDraft.parse);
    this.trackingStore.clearApproval(input.targetId);
    this.trackingStore.clearApproval(input.sourceId);
    return draft;
  }

  async split(input: AfIncidentSplitRequest): Promise<{
    kept: AfIncidentDraft;
    split: AfIncidentDraft;
    network_requests: number;
  }> {
    const argv = ["incident", "split", input.draftId];
    for (const occ of input.occurrences) {
      argv.push("--occurrence", occ);
    }
    argv.push("--json");
    const res = await this.runWrite(argv);
    const out = parseAfJson(res, "incident split", (v) => {
      const obj = v as { kept: unknown; split: unknown; network_requests?: unknown };
      return {
        kept: AfIncidentDraft.parse(obj.kept),
        split: AfIncidentDraft.parse(obj.split),
        network_requests: typeof obj.network_requests === "number" ? obj.network_requests : 0,
      };
    });
    this.trackingStore.clearApproval(input.draftId);
    return out;
  }

  async link(input: AfIncidentLinkRequest): Promise<AfIncidentDraft> {
    const res = await this.runWrite([
      "incident",
      "link",
      input.draftId,
      "--issue",
      input.issueRef,
      "--json",
    ]);
    const draft = parseAfJson(res, "incident link", AfIncidentDraft.parse);
    this.trackingStore.clearApproval(input.draftId);
    return draft;
  }

  async configurePublish(input: AfIncidentPublishConfigRequest): Promise<AfIncidentPublishConfig> {
    const argv = [
      "incident",
      "publish-config",
      "--target",
      input.targetRepo,
      "--writer",
      input.writerId,
      input.enable ? "--enable" : "--disable",
      "--json",
    ];
    const res = await this.runWrite(argv);
    return parseAfJson(res, "incident publish-config", AfIncidentPublishConfig.parse);
  }

  async approve(input: AfIncidentApproveRequest): Promise<AfIncidentApprovalRecord> {
    if ((input.action === "update" || input.action === "reopen") && !input.issueNumber) {
      throw badRequest(`${input.action} requires issueNumber`);
    }
    const draft = await this.showDraft(input.draftId);
    if (draft.visibility !== "shareable") {
      throw conflict(
        "Private or sensitive drafts cannot be approved for external publishing",
        "private_draft_forbidden",
      );
    }
    if (!draft.fingerprint) {
      throw conflict(
        "Unclassified drafts without a contract fingerprint cannot be approved for external publishing",
        "unclassified_draft_forbidden",
      );
    }
    const argv = [
      "incident",
      "approve",
      input.draftId,
      "--target",
      input.targetRepo,
      "--action",
      input.action,
    ];
    if (input.issueNumber) argv.push("--issue", String(input.issueNumber));
    argv.push("--json");
    const res = await this.runWrite(argv);
    const parsed = parseAfJson(res, "incident approve", AfIncidentApprovalRecord.parse);
    const enriched: AfIncidentApprovalRecord = {
      ...parsed,
      draft_body_snapshot: draft.body,
    };
    this.trackingStore.saveApproval(enriched);
    return enriched;
  }

  async publish(input: AfIncidentPublishRequest): Promise<AfIncidentPublishOutcome> {
    if ((input.action === "update" || input.action === "reopen") && !input.issueNumber) {
      throw badRequest(`${input.action} requires issueNumber`);
    }
    const draft = await this.showDraft(input.draftId);
    if (draft.visibility !== "shareable") {
      throw conflict(
        "Private or sensitive drafts cannot be published externally",
        "private_draft_forbidden",
      );
    }
    if (!draft.fingerprint) {
      throw conflict(
        "Unclassified drafts cannot be published externally",
        "unclassified_draft_forbidden",
      );
    }
    const cachedApproval = this.trackingStore.getApproval(input.draftId);
    if (
      cachedApproval &&
      cachedApproval.approval_id === input.approvalId &&
      !isApprovalValidForDraft(
        cachedApproval,
        draft,
        input.targetRepo,
        input.action,
        input.issueNumber ?? null,
      )
    ) {
      throw conflict(
        "Target repository, action, issue, or shared content changed after approval; re-approval is required",
        "reapproval_required",
      );
    }

    const argv = [
      "incident",
      "publish",
      input.draftId,
      "--target",
      input.targetRepo,
      "--action",
      input.action,
      "--approval",
      input.approvalId,
    ];
    if (input.issueNumber) argv.push("--issue", String(input.issueNumber));
    argv.push("--json");

    const res = await this.runWrite(argv);
    const outcome = parseAfJson(res, "incident publish", AfIncidentPublishOutcome.parse);
    if (
      cachedApproval &&
      cachedApproval.approval_id === input.approvalId &&
      (outcome.state === "confirmed" ||
        outcome.outcome === "confirmed" ||
        outcome.outcome === "confirmed_from_pending")
    ) {
      this.trackingStore.saveApproval({ ...cachedApproval, used: true });
    }
    return outcome;
  }

  async evaluateReopen(
    input: AfIncidentEvaluateReopenRequest,
  ): Promise<{ evaluation: AfIncidentEvaluateReopenResponse; tracking: AfIncidentTrackingRecord }> {
    const argv = ["incident", "evaluate-reopen", "--binary-version", input.binaryVersion];
    if (input.binarySha256) argv.push("--binary-sha256", input.binarySha256);
    if (input.kitVersion) argv.push("--kit-version", input.kitVersion);
    if (input.kitSha256) argv.push("--kit-sha256", input.kitSha256);
    if (input.deskVersion) argv.push("--desk-version", input.deskVersion);
    if (input.deskSha256) argv.push("--desk-sha256", input.deskSha256);
    if (input.provenanceVerified) argv.push("--provenance-verified");
    if (input.binaryFixIncluded !== null && input.binaryFixIncluded !== undefined) {
      argv.push("--binary-fix-included", String(input.binaryFixIncluded));
    }
    if (input.kitFixIncluded !== null && input.kitFixIncluded !== undefined) {
      argv.push("--kit-fix-included", String(input.kitFixIncluded));
    }
    if (input.deskFixIncluded !== null && input.deskFixIncluded !== undefined) {
      argv.push("--desk-fix-included", String(input.deskFixIncluded));
    }
    if (!input.sameContractViolation) argv.push("--different-cause");
    argv.push("--json");

    const res = await this.runRead(argv);
    const evaluation = parseAfJson(
      res,
      "incident evaluate-reopen",
      AfIncidentEvaluateReopenResponse.parse,
    );
    const tracking =
      evaluation.decision === "aggregate_only"
        ? this.trackingStore.recordLateOldKitReport(input.draftId)
        : this.trackingStore.recordReopenEvaluation(input.draftId, evaluation.decision);
    return { evaluation, tracking };
  }

  async updateTracking(input: AfIncidentTrackingUpdateRequest): Promise<AfIncidentTrackingRecord> {
    const draft = await this.showDraft(input.draftId);
    return this.trackingStore.upsertTracking(draft, input);
  }
}
