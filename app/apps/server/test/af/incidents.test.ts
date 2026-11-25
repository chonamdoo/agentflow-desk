import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  type AfIncidentDraft,
  type AfIncidentTrackingRecord,
  computeIncidentLifecycleStage,
} from "@codeden/contracts";
import { Hono } from "hono";
import { afterEach, describe, expect, it } from "vitest";
import { AfDiagnosticsTracker } from "../../src/af/diagnostics";
import {
  FileIncidentTrackingStore,
  MemoryIncidentTrackingStore,
} from "../../src/af/incident-tracking-store";
import type { AfCall, AfResult } from "../../src/af/routes-table";
import { AfToolsError } from "../../src/af/tools";
import { afIncidentsRoutes } from "../../src/routes/af-incidents";
import { MemoryDiagnosticDraftStore } from "../../src/services/diagnostics/draft-store";

const BASE_SHA_64 = "a".repeat(64);
const DESK_SHA_64 = "b".repeat(64);

function makeDraft(overrides: Partial<AfIncidentDraft> = {}): AfIncidentDraft {
  const base: AfIncidentDraft = {
    schema: 1,
    draft_id: "inc-000001",
    fingerprint: "fp-v1:1111111111111111111111111111111111111111111111111111111111111111",
    aliases: [],
    contract_id: "desk_projection_parity",
    observation_point_id: "desk_surface_parity_check",
    reason_code: "desk_surface_mismatch",
    owner_repo: "desk",
    status: "confirmed",
    visibility: "shareable",
    unique_occurrence_count: 2,
    versions: {
      "0.7.9": {
        first_seen_ts: "2026-11-24T00:00:00Z",
        last_seen_ts: "2026-11-24T01:00:00Z",
        unique_occurrences: 2,
        kit_version: "0.2.0",
        binary_sha256: BASE_SHA_64,
      },
    },
    occurrences: [
      {
        occurrence_id: "occ-1",
        source: "desk_observation",
        observed_repo: "desk",
        version: "0.7.9",
        kit_version: "0.2.0",
        binary_sha256: BASE_SHA_64,
        observed_at: "2026-11-24T00:00:00Z",
        run_alias: "run-1",
        approved: false,
      },
      {
        occurrence_id: "occ-2",
        source: "desk_observation",
        observed_repo: "desk",
        version: "0.7.9",
        kit_version: "0.2.0",
        binary_sha256: BASE_SHA_64,
        observed_at: "2026-11-24T01:00:00Z",
        run_alias: "run-2",
        approved: false,
      },
    ],
    sources: ["desk_observation"],
    linked_issue: null,
    body: JSON.stringify(
      {
        schema: "incident-draft-body/1",
        draft_id: "inc-000001",
        contract_id: "desk_projection_parity",
        reason_code: "desk_surface_mismatch",
        owner_repo: "desk",
        unique_occurrence_count: 2,
      },
      null,
      2,
    ),
  };
  return { ...base, ...overrides };
}

function createHarness(options?: {
  drafts?: AfIncidentDraft[];
  privateDrafts?: AfIncidentDraft[];
  publishSupported?: boolean;
  publishEnabled?: boolean;
  publishOutcome?: Record<string, unknown>;
  reopenDecision?: string;
}) {
  const calls: AfCall[] = [];
  const drafts = new Map<string, AfIncidentDraft>();
  for (const d of options?.drafts ?? [makeDraft()]) {
    drafts.set(d.draft_id, structuredClone(d));
  }
  const privateDrafts = new Map<string, AfIncidentDraft>();
  for (const d of options?.privateDrafts ?? []) {
    privateDrafts.set(d.draft_id, structuredClone(d));
  }
  let publishEnabled = options?.publishEnabled ?? false;
  const publishSupported = options?.publishSupported ?? true;
  const trackingStore = new MemoryIncidentTrackingStore();
  const diagDraftStore = new MemoryDiagnosticDraftStore();
  const diagnostics = new AfDiagnosticsTracker({ draftSink: diagDraftStore });

  const af = async (call: AfCall): Promise<AfResult> => {
    calls.push(call);
    const [cmd, sub, ...rest] = call.argv;
    if (cmd !== "incident") {
      return { code: 2, stdout: "", stderr: `unexpected command ${cmd}`, timedOut: false };
    }
    if (sub === "list") {
      return {
        code: 0,
        stdout: JSON.stringify({
          schema: 1,
          drafts: [...drafts.values()],
          private_drafts: [...privateDrafts.values()],
          unobserved: [],
          env_only: [],
          network_requests: 0,
        }),
        stderr: "",
        timedOut: false,
      };
    }
    if (sub === "show") {
      const id = rest[0] ?? "";
      const found = drafts.get(id) ?? privateDrafts.get(id);
      if (!found) return { code: 2, stdout: "", stderr: `not found: ${id}`, timedOut: false };
      return { code: 0, stdout: JSON.stringify(found), stderr: "", timedOut: false };
    }
    if (sub === "publish-status") {
      if (!publishSupported) {
        return {
          code: 2,
          stdout: "",
          stderr: "unknown subcommand publish-status",
          timedOut: false,
        };
      }
      return {
        code: 0,
        stdout: JSON.stringify({
          config: {
            schema: 1,
            enabled: publishEnabled,
            unattended_updates_enabled: false,
            targets: {
              "chonamdoo/agentflow-desk": {
                enabled: publishEnabled,
                writer_id: "desk-local-writer",
                authoritative_state_root: "/tmp/af-state",
                writer_registry_dir: null,
                allowed_fields: ["draft_id", "fingerprint", "contract_id"],
                max_pending_queue: 32,
                min_comment_interval_secs: 300,
              },
            },
          },
          ledger: {
            schema: 1,
            records: [
              {
                request_marker: "req-v1:pending",
                target_repo: "chonamdoo/agentflow-desk",
                draft_id: "inc-000001",
                fingerprint: makeDraft().fingerprint,
                action: "create",
                issue_number: null,
                occurrence_ids: ["occ-1", "occ-2"],
                state: "pending_confirmation",
                body_sha256: BASE_SHA_64,
                created_at: "2026-11-24T01:00:00Z",
                updated_at: "2026-11-24T01:00:00Z",
              },
            ],
            dropped_count: 0,
            error_counts: {},
          },
        }),
        stderr: "",
        timedOut: false,
      };
    }
    if (sub === "publish-config") {
      publishEnabled = rest.includes("--enable");
      return {
        code: 0,
        stdout: JSON.stringify({
          schema: 1,
          enabled: publishEnabled,
          unattended_updates_enabled: false,
          targets: {
            "chonamdoo/agentflow-desk": {
              enabled: publishEnabled,
              writer_id: "desk-local-writer",
              authoritative_state_root: "/tmp/af-state",
              writer_registry_dir: null,
              allowed_fields: ["draft_id"],
              max_pending_queue: 32,
              min_comment_interval_secs: 300,
            },
          },
        }),
        stderr: "",
        timedOut: false,
      };
    }
    if (sub === "report") {
      return {
        code: 0,
        stdout: JSON.stringify({
          outcome: "draft_created",
          draft_id: "inc-000099",
          owner_repo: "desk",
          status: "confirmed",
          visibility: "shareable",
          deduplicated_retransmission: false,
          unique_occurrence_count: 1,
          network_requests: 0,
        }),
        stderr: "",
        timedOut: false,
      };
    }
    if (sub === "reassign") {
      const id = rest[0] ?? "";
      const repoIdx = rest.indexOf("--repo");
      const nextRepo = (rest[repoIdx + 1] ?? "desk") as AfIncidentDraft["owner_repo"];
      const d = drafts.get(id);
      if (!d) return { code: 2, stdout: "", stderr: "not found", timedOut: false };
      d.owner_repo = nextRepo;
      d.body = `${d.body}\n`;
      return { code: 0, stdout: JSON.stringify(d), stderr: "", timedOut: false };
    }
    if (sub === "link") {
      const id = rest[0] ?? "";
      const issueIdx = rest.indexOf("--issue");
      const issueRef = rest[issueIdx + 1] ?? "";
      const d = drafts.get(id);
      if (!d) return { code: 2, stdout: "", stderr: "not found", timedOut: false };
      d.linked_issue = issueRef;
      d.body = JSON.stringify({ ...JSON.parse(d.body), linked_issue: issueRef });
      return { code: 0, stdout: JSON.stringify(d), stderr: "", timedOut: false };
    }
    if (sub === "split") {
      const id = rest[0] ?? "";
      const d = drafts.get(id);
      if (!d) return { code: 2, stdout: "", stderr: "not found", timedOut: false };
      const splitOccs = rest.filter((_, i) => rest[i - 1] === "--occurrence");
      const moved = d.occurrences.filter((o) => splitOccs.includes(o.occurrence_id));
      d.occurrences = d.occurrences.filter((o) => !splitOccs.includes(o.occurrence_id));
      d.unique_occurrence_count = d.occurrences.length;
      d.body = JSON.stringify({
        ...JSON.parse(d.body),
        unique_occurrence_count: d.occurrences.length,
      });
      const splitDraft = makeDraft({
        draft_id: "inc-000002",
        occurrences: moved,
        unique_occurrence_count: moved.length,
        body: JSON.stringify({ draft_id: "inc-000002", unique_occurrence_count: moved.length }),
      });
      drafts.set(splitDraft.draft_id, splitDraft);
      return {
        code: 0,
        stdout: JSON.stringify({ kept: d, split: splitDraft, network_requests: 0 }),
        stderr: "",
        timedOut: false,
      };
    }
    if (sub === "approve") {
      const id = rest[0] ?? "";
      const target = rest[rest.indexOf("--target") + 1] ?? "";
      const action = rest[rest.indexOf("--action") + 1] ?? "create";
      const issueIdx = rest.indexOf("--issue");
      const issueNum = issueIdx >= 0 ? Number(rest[issueIdx + 1]) : null;
      return {
        code: 0,
        stdout: JSON.stringify({
          schema: 1,
          approval_id: "appr-0123456789abcdef",
          draft_id: id,
          target_repo: target,
          action,
          existing_issue_number: issueNum,
          visibility: "shareable",
          body_sha256: BASE_SHA_64,
          approved_by: "human_outside_scope",
          approved_at: "2026-11-24T01:30:00Z",
          used: false,
        }),
        stderr: "",
        timedOut: false,
      };
    }
    if (sub === "publish") {
      const id = rest[0] ?? "";
      const target = rest[rest.indexOf("--target") + 1] ?? "";
      const outcome = options?.publishOutcome ?? {
        outcome: publishEnabled ? "confirmed_from_pending" : "disabled_by_default",
        target_repo: target,
        draft_id: id,
        request_marker: "req-v1:pending",
        issue_number: publishEnabled ? 78 : null,
        state: publishEnabled ? "confirmed" : null,
        external_requests_sent: publishEnabled ? 1 : 0,
      };
      return { code: 0, stdout: JSON.stringify(outcome), stderr: "", timedOut: false };
    }
    if (sub === "evaluate-reopen") {
      const kitFixedIdx = rest.indexOf("--kit-fix-included");
      const kitFixed = kitFixedIdx >= 0 ? rest[kitFixedIdx + 1] === "true" : null;
      const decision =
        options?.reopenDecision ?? (kitFixed === false ? "aggregate_only" : "reopen_with_approval");
      return {
        code: 0,
        stdout: JSON.stringify({
          decision,
          provenance: {
            binary_version: "0.2.0",
            provenance_verified: rest.includes("--provenance-verified"),
            binary_fix_included: true,
            kit_fix_included: kitFixed,
            same_contract_violation: !rest.includes("--different-cause"),
          },
        }),
        stderr: "",
        timedOut: false,
      };
    }
    return { code: 2, stdout: "", stderr: `unhandled subcommand ${sub}`, timedOut: false };
  };

  const app = new Hono().route(
    "/api/af/incidents",
    afIncidentsRoutes({
      af,
      homeDir: "/tmp/af-home",
      diagnostics,
      trackingStore,
    }),
  );

  return { app, calls, drafts, privateDrafts, trackingStore, diagDraftStore };
}

const tempDirs: string[] = [];
afterEach(() => {
  for (const d of tempDirs.splice(0)) {
    rmSync(d, { recursive: true, force: true });
  }
});

describe("Desk #78 incidents server routes & Core #179/#180 contract integration", () => {
  it("keeps external publishing disabled by default and gracefully supports local-only mode before #180", async () => {
    const h = createHarness({ publishSupported: false });
    const res = await h.app.request("/api/af/incidents");
    expect(res.status).toBe(200);
    const body = (await res.json()) as {
      publishSupported: boolean;
      publishConfig: { enabled: boolean };
      drafts: AfIncidentDraft[];
    };
    expect(body.publishSupported).toBe(false);
    expect(body.publishConfig.enabled).toBe(false);
    expect(body.drafts).toHaveLength(1);
    expect(h.calls.every((c) => c.human === true && c.cwd === "/tmp/af-home")).toBe(true);
    expect(h.calls.some((c) => c.argv[0] === "start")).toBe(false);
  });

  it("blocks private/sensitive and unclassified drafts from approve and publish", async () => {
    const privateDraft = makeDraft({
      draft_id: "priv-000001",
      visibility: "private",
    });
    const unclassified = makeDraft({
      draft_id: "inc-000003",
      fingerprint: null,
      status: "unclassified",
    });
    const h = createHarness({
      drafts: [unclassified],
      privateDrafts: [privateDraft],
    });

    const privApprove = await h.app.request("/api/af/incidents/approve", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        draftId: "priv-000001",
        targetRepo: "chonamdoo/agentflow-desk",
        action: "create",
      }),
    });
    expect(privApprove.status).toBe(409);

    const privPublish = await h.app.request("/api/af/incidents/publish", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        draftId: "priv-000001",
        targetRepo: "chonamdoo/agentflow-desk",
        action: "create",
        approvalId: "appr-0123456789abcdef",
      }),
    });
    expect(privPublish.status).toBe(409);

    const unclApprove = await h.app.request("/api/af/incidents/approve", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        draftId: "inc-000003",
        targetRepo: "chonamdoo/agentflow-desk",
        action: "create",
      }),
    });
    expect(unclApprove.status).toBe(409);
    expect(h.calls.some((c) => c.argv[1] === "approve" || c.argv[1] === "publish")).toBe(false);
  });

  it("requires re-approval when target repo or shared draft content changes after approval", async () => {
    const h = createHarness({ publishEnabled: true });

    const approveRes = await h.app.request("/api/af/incidents/approve", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        draftId: "inc-000001",
        targetRepo: "chonamdoo/agentflow-desk",
        action: "create",
      }),
    });
    expect(approveRes.status).toBe(200);

    const changedTargetRes = await h.app.request("/api/af/incidents/publish", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        draftId: "inc-000001",
        targetRepo: "chonamdoo/agentflow-core",
        action: "create",
        approvalId: "appr-0123456789abcdef",
      }),
    });
    expect(changedTargetRes.status).toBe(409);

    const splitRes = await h.app.request("/api/af/incidents/split", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        draftId: "inc-000001",
        occurrences: ["occ-2"],
      }),
    });
    expect(splitRes.status).toBe(200);
    expect(h.trackingStore.getApproval("inc-000001")).toBeNull();
  });

  it("forwards confirmed Desk #77 display-lag diagnostic drafts via af incident report and handles link/retry", async () => {
    const h = createHarness({ publishEnabled: true });
    h.diagDraftStore.record({
      schema: "afdesk-defect-draft/1",
      id: "diag-1",
      fingerprint: "desk-fp-1",
      target: "desk",
      reasonCode: "ui_state_stale",
      projectId: "proj-1",
      runId: "run-42",
      requestId: null,
      origin: "card:c1",
      coreStage: "cleanup_done",
      coreCardState: "CANCELLED",
      uiCardState: "WORKING",
      verdict: "desk_display_delayed",
      uiDeadlineMs: 2_000,
      elapsedSinceBoardMs: 4_500,
      count: 1,
    });

    const fwd = await h.app.request("/api/af/incidents/forward-diagnostic", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ diagnosticDraftId: "diag-1" }),
    });
    expect(fwd.status).toBe(200);
    const reportCall = h.calls.find((c) => c.argv[1] === "report");
    expect(reportCall?.argv).toContain("--occurrence");
    expect(reportCall?.argv).toContain("desk-diag-diag-1");
    expect(reportCall?.argv).toContain("--desk-only");
    expect(reportCall?.argv).toContain("--core-snapshot-valid");

    const linkRes = await h.app.request("/api/af/incidents/link", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        draftId: "inc-000001",
        issueRef: "chonamdoo/agentflow-desk#78",
      }),
    });
    expect(linkRes.status).toBe(200);

    const approveRes = await h.app.request("/api/af/incidents/approve", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        draftId: "inc-000001",
        targetRepo: "chonamdoo/agentflow-desk",
        action: "create",
      }),
    });
    expect(approveRes.status).toBe(200);

    const retryPublish = await h.app.request("/api/af/incidents/publish", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        draftId: "inc-000001",
        targetRepo: "chonamdoo/agentflow-desk",
        action: "create",
        approvalId: "appr-0123456789abcdef",
      }),
    });
    expect(retryPublish.status).toBe(200);
    const outcome = (await retryPublish.json()) as { outcome: string; issue_number: number };
    expect(outcome.outcome).toBe("confirmed_from_pending");
    expect(outcome.issue_number).toBe(78);
  });

  it("enforces Section B tracking invariants: confirmed-only assignment, unreproduced gate, no self-review, and rollout sample verification", async () => {
    const investigating = makeDraft({ draft_id: "inc-000010", status: "investigating" });
    const confirmed = makeDraft({
      draft_id: "inc-000011",
      status: "confirmed",
      linked_issue: "chonamdoo/agentflow-desk#78",
    });
    const bothDraft = makeDraft({
      draft_id: "inc-000012",
      owner_repo: "both",
      status: "confirmed",
    });
    const h = createHarness({ drafts: [investigating, confirmed, bothDraft] });

    const assignInvestigating = await h.app.request("/api/af/incidents/tracking", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ draftId: "inc-000010", assigned: true }),
    });
    expect(assignInvestigating.status).toBe(409);

    const invalidRepro = await h.app.request("/api/af/incidents/tracking", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        draftId: "inc-000011",
        assigned: true,
        reproduction: {
          status: "reproduced",
          condition: "only note",
          baseSha: null,
          baseFailedTest: null,
        },
      }),
    });
    expect(invalidRepro.status).toBe(400);

    const selfReview = await h.app.request("/api/af/incidents/tracking", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        draftId: "inc-000011",
        assigned: true,
        pullRequest: {
          url: "https://github.com/chonamdoo/agentflow-desk/pull/101",
          author: "bot-author",
          approvalPolicyRef: "chonamdoo/agentflow-core#153",
          creationApprovedByHuman: true,
          merged: false,
          mergeSha: null,
        },
        independentReview: {
          reviewer: "bot-author",
          verdict: "approved",
          reviewedSha: "1234567",
        },
      }),
    });
    expect(selfReview.status).toBe(409);

    const mergedWithoutSampleRes = await h.app.request("/api/af/incidents/tracking", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        draftId: "inc-000011",
        assigned: true,
        reproduction: {
          status: "reproduced",
          condition: "board CANCELLED while UI stays WORKING",
          baseSha: "1111111",
          baseFailedTest: "diagnostics.test.ts",
        },
        fixVerification: {
          fixSha: "2222222",
          sameTestPassed: true,
          normalControlPassed: true,
          normalControlNote: "normal ABORTING->CANCELLED verified",
        },
        independentReview: {
          reviewer: "verifier-desk",
          verdict: "approved",
          reviewedSha: "2222222",
        },
        pullRequest: {
          url: "https://github.com/chonamdoo/agentflow-desk/pull/101",
          author: "desk-m3-m5",
          approvalPolicyRef: "chonamdoo/agentflow-core#153",
          creationApprovedByHuman: true,
          merged: true,
          mergeSha: "3333333",
        },
      }),
    });
    expect(mergedWithoutSampleRes.status).toBe(200);
    const mergedWithoutSample = (await mergedWithoutSampleRes.json()) as AfIncidentTrackingRecord;
    expect(computeIncidentLifecycleStage(confirmed, mergedWithoutSample)).toBe(
      "awaiting_rollout_verification",
    );

    const verifiedRolloutRes = await h.app.request("/api/af/incidents/tracking", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        draftId: "inc-000011",
        rollout: {
          buildVersion: "0.7.10",
          buildSha256: BASE_SHA_64,
          kitVersion: "0.2.1",
          kitSha256: null,
          deskVersion: "0.7.10",
          deskSha256: DESK_SHA_64,
          provenanceVerified: true,
          sampleId: "sample-001",
          observedBuildRef: BASE_SHA_64.toUpperCase(),
          contractPremiseObserved: true,
          normalResultConfirmed: true,
          verifiedAt: "2026-11-24T02:00:00Z",
        },
      }),
    });
    expect(verifiedRolloutRes.status).toBe(200);
    const verifiedRollout = (await verifiedRolloutRes.json()) as AfIncidentTrackingRecord;
    expect(computeIncidentLifecycleStage(confirmed, verifiedRollout)).toBe("rollout_verified");

    const bothPartialRes = await h.app.request("/api/af/incidents/tracking", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        draftId: "inc-000012",
        coreTrack: {
          issueRef: "chonamdoo/agentflow-core#179",
          pullRequest: {
            url: "https://github.com/chonamdoo/agentflow-core/pull/200",
            author: "core-issues",
            approvalPolicyRef: "chonamdoo/agentflow-core#153",
            creationApprovedByHuman: true,
            merged: true,
            mergeSha: "4444444",
          },
          rollout: {
            buildVersion: "0.2.1",
            buildSha256: BASE_SHA_64,
            kitVersion: null,
            kitSha256: null,
            deskVersion: null,
            deskSha256: null,
            provenanceVerified: true,
            sampleId: "core-sample-1",
            observedBuildRef: BASE_SHA_64,
            contractPremiseObserved: true,
            normalResultConfirmed: true,
            verifiedAt: "2026-11-24T02:00:00Z",
          },
        },
        deskTrack: {
          issueRef: "chonamdoo/agentflow-desk#78",
          pullRequest: {
            url: "https://github.com/chonamdoo/agentflow-desk/pull/101",
            author: "desk-m3-m5",
            approvalPolicyRef: "chonamdoo/agentflow-core#153",
            creationApprovedByHuman: true,
            merged: true,
            mergeSha: "5555555",
          },
          rollout: {
            buildVersion: null,
            buildSha256: null,
            kitVersion: null,
            kitSha256: null,
            deskVersion: null,
            deskSha256: null,
            provenanceVerified: false,
            sampleId: null,
            observedBuildRef: null,
            contractPremiseObserved: false,
            normalResultConfirmed: false,
            verifiedAt: null,
          },
        },
      }),
    });
    expect(bothPartialRes.status).toBe(200);
    const bothPartial = (await bothPartialRes.json()) as AfIncidentTrackingRecord;
    expect(computeIncidentLifecycleStage(bothDraft, bothPartial)).toBe(
      "awaiting_rollout_verification",
    );
  });

  it("evaluates old-kit late reports as aggregate_only and fixed-build recurrence as reopen_with_approval", async () => {
    const h = createHarness();
    const oldKitRes = await h.app.request("/api/af/incidents/evaluate-reopen", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        draftId: "inc-000001",
        binaryVersion: "0.2.1",
        kitVersion: "0.1.9",
        provenanceVerified: true,
        binaryFixIncluded: true,
        kitFixIncluded: false,
        sameContractViolation: true,
      }),
    });
    expect(oldKitRes.status).toBe(200);
    const oldKitBody = (await oldKitRes.json()) as {
      evaluation: { decision: string };
      tracking: { lateOldKitReports: number };
    };
    expect(oldKitBody.evaluation.decision).toBe("aggregate_only");
    expect(oldKitBody.tracking.lateOldKitReports).toBe(1);

    const fixedRecurrenceRes = await h.app.request("/api/af/incidents/evaluate-reopen", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        draftId: "inc-000001",
        binaryVersion: "0.2.1",
        kitVersion: "0.2.1",
        provenanceVerified: true,
        binaryFixIncluded: true,
        kitFixIncluded: true,
        sameContractViolation: true,
      }),
    });
    expect(fixedRecurrenceRes.status).toBe(200);
    const fixedBody = (await fixedRecurrenceRes.json()) as {
      evaluation: { decision: string };
    };
    expect(fixedBody.evaluation.decision).toBe("reopen_with_approval");
  });

  it("persists tracking records and approval cache atomically in FileIncidentTrackingStore", () => {
    const dir = mkdtempSync(join(tmpdir(), "af-inc-track-"));
    tempDirs.push(dir);
    const store1 = new FileIncidentTrackingStore(dir);
    const draft = makeDraft();
    store1.upsertTracking(draft, { draftId: draft.draft_id, assigned: true });
    store1.recordLateOldKitReport(draft.draft_id);

    const store2 = new FileIncidentTrackingStore(dir);
    const loaded = store2.getTracking(draft.draft_id);
    expect(loaded?.assigned).toBe(true);
    expect(loaded?.lateOldKitReports).toBe(1);
  });

  it("returns HTTP 200 empty overview on a fresh uninitialized temp home when af is unavailable", async () => {
    const freshHome = mkdtempSync(join(tmpdir(), "af-inc-fresh-"));
    tempDirs.push(freshHome);

    const unavailableApp = new Hono().route(
      "/api/af/incidents",
      afIncidentsRoutes({
        af: async () => {
          throw new AfToolsError(
            "state_root_resolution_failed",
            "Could not resolve AGENT_FLOW_STATE_ROOT via af state-root",
            "Initialize AgentFlow first.",
          );
        },
        homeDir: freshHome,
        trackingStore: new FileIncidentTrackingStore(freshHome),
      }),
    );

    const res = await unavailableApp.request("/api/af/incidents");
    expect(res.status).toBe(200);
    const body = (await res.json()) as {
      drafts: unknown[];
      privateDrafts: unknown[];
      unobserved: unknown[];
      envOnly: unknown[];
      publishSupported: boolean;
      publishConfig: { enabled: boolean };
      diagnosticDrafts: unknown[];
    };
    expect(body.drafts).toEqual([]);
    expect(body.privateDrafts).toEqual([]);
    expect(body.unobserved).toEqual([]);
    expect(body.envOnly).toEqual([]);
    expect(body.publishSupported).toBe(false);
    expect(body.publishConfig.enabled).toBe(false);
    expect(body.diagnosticDrafts).toEqual([]);

    const uninitCliApp = new Hono().route(
      "/api/af/incidents",
      afIncidentsRoutes({
        af: async () => ({
          code: 1,
          stdout: "",
          stderr: "incident store not initialized",
          timedOut: false,
        }),
        homeDir: freshHome,
        trackingStore: new FileIncidentTrackingStore(freshHome),
      }),
    );
    const uninitRes = await uninitCliApp.request("/api/af/incidents");
    expect(uninitRes.status).toBe(200);
    const uninitBody = (await uninitRes.json()) as { drafts: unknown[]; publishSupported: boolean };
    expect(uninitBody.drafts).toEqual([]);
    expect(uninitBody.publishSupported).toBe(false);
  });
});
