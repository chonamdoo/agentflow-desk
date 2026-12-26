import type {
  AfIncidentApprovalRecord,
  AfIncidentDraft,
  AfIncidentsOverviewResponse,
  AfIncidentTrackingRecord,
  Snapshot,
} from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiRequestError } from "@/lib/api";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import { IncidentsPage } from "@/routes/incidents";
import { renderWithClient } from "./utils";

const SHA_64 = "a".repeat(64);
const UNSUPPORTED_PUBLISH_COPY =
  "외부 발행을 지원하지 않는 서버입니다. 로컬 초안은 계속 관리할 수 있습니다.";

type SnapshotCapabilityMode =
  | { kind: "available" }
  | {
      kind: "unavailable";
      reason: "not_built" | "unsupported_platform" | "missing_dependency" | "disabled";
    }
  | { kind: "missing" };

function applyIncidentPublishCapability(base: Snapshot, mode: SnapshotCapabilityMode): Snapshot {
  const existingItems = { ...(base.capabilities?.items ?? {}) };
  if (mode.kind === "missing") {
    delete existingItems["af.incident_publish"];
    return {
      ...base,
      capabilities: {
        schema: base.capabilities?.schema ?? 1,
        items: existingItems,
      },
    };
  }
  return {
    ...base,
    capabilities: {
      schema: base.capabilities?.schema ?? 1,
      items: {
        ...existingItems,
        "af.incident_publish":
          mode.kind === "available"
            ? { state: "available" }
            : { state: "unavailable", reason: mode.reason },
      },
    },
  };
}

function createSnapshotController(
  client: ReturnType<typeof createMockClient>,
  initialMode: SnapshotCapabilityMode,
) {
  let mode = initialMode;
  const baseGetSnapshot = client.getSnapshot.bind(client);
  client.getSnapshot = async () => applyIncidentPublishCapability(await baseGetSnapshot(), mode);
  return {
    setMode(nextMode: SnapshotCapabilityMode) {
      mode = nextMode;
    },
  };
}

function createIncidentSpies(overview: AfIncidentsOverviewResponse) {
  const getOverview = vi.fn(async () => overview);
  const configurePublish = vi.fn(async () => overview.publishConfig);
  const approve = vi.fn(async () => overview.approvals["inc-000001"] as AfIncidentApprovalRecord);
  const publish = vi.fn(async () => ({
    outcome: "confirmed_from_pending",
    target_repo: "chonamdoo/agentflow-desk",
    draft_id: "inc-000001",
    request_marker: "req-v1:pending",
    issue_number: 78,
    state: "confirmed" as const,
    external_requests_sent: 1,
  }));
  const reassign = vi.fn(async () => overview.drafts[0] as AfIncidentDraft);
  const link = vi.fn(async () => overview.drafts[0] as AfIncidentDraft);
  const split = vi.fn(async () => ({
    kept: overview.drafts[0] as AfIncidentDraft,
    split: overview.drafts[0] as AfIncidentDraft,
    network_requests: 0,
  }));
  const merge = vi.fn(async () => overview.drafts[0] as AfIncidentDraft);

  return {
    getOverview,
    configurePublish,
    approve,
    publish,
    reassign,
    link,
    split,
    merge,
  };
}

async function expectUnsupportedExternalControls(spies: {
  configurePublish: ReturnType<typeof vi.fn>;
  approve: ReturnType<typeof vi.fn>;
  publish: ReturnType<typeof vi.fn>;
}) {
  expect(await screen.findByText(UNSUPPORTED_PUBLISH_COPY)).toBeTruthy();
  expect(screen.queryByText(/#180 공용 발송기 미연결/)).toBeNull();

  const toggleBtn = screen.getByTestId("incident-toggle-publish-btn") as HTMLButtonElement;
  const approveBtn = screen.getByTestId("incident-approve-btn") as HTMLButtonElement;
  const publishBtn = screen.getByTestId("incident-publish-btn") as HTMLButtonElement;
  const targetRepoInput = screen.getByTestId("incident-target-repo-input") as HTMLInputElement;
  const writerIdInput = screen.getByTestId("incident-writer-id-input") as HTMLInputElement;
  const publishActionSelect = screen.getByTestId(
    "incident-publish-action-select",
  ) as HTMLSelectElement;
  const issueNumberInput = screen.getByTestId("incident-issue-number-input") as HTMLInputElement;

  await waitFor(() => {
    expect(toggleBtn.disabled).toBe(true);
    expect(approveBtn.disabled).toBe(true);
    expect(publishBtn.disabled).toBe(true);
    expect(targetRepoInput.disabled).toBe(true);
    expect(writerIdInput.disabled).toBe(true);
    expect(publishActionSelect.disabled).toBe(true);
    expect(issueNumberInput.disabled).toBe(true);
  });

  expect(screen.queryAllByTestId("incident-retry-dispatch-btn")).toHaveLength(0);

  fireEvent.click(toggleBtn);
  fireEvent.click(approveBtn);
  fireEvent.click(publishBtn);

  expect(spies.configurePublish).not.toHaveBeenCalled();
  expect(spies.approve).not.toHaveBeenCalled();
  expect(spies.publish).not.toHaveBeenCalled();
}

function makeOverview(
  overrides: Partial<AfIncidentsOverviewResponse> = {},
): AfIncidentsOverviewResponse {
  const shareable: AfIncidentDraft = {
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
        kit_version: null,
        binary_sha256: null,
      },
    },
    occurrences: [
      {
        occurrence_id: "occ-1",
        source: "desk_observation",
        observed_repo: "desk",
        version: "0.7.9",
        kit_version: null,
        binary_sha256: null,
        observed_at: "2026-11-24T00:00:00Z",
        run_alias: "run-1",
        approved: false,
      },
      {
        occurrence_id: "occ-2",
        source: "desk_observation",
        observed_repo: "desk",
        version: "0.7.9",
        kit_version: null,
        binary_sha256: null,
        observed_at: "2026-11-24T01:00:00Z",
        run_alias: "run-2",
        approved: false,
      },
    ],
    sources: ["desk_observation"],
    linked_issue: "chonamdoo/agentflow-desk#78",
    body: JSON.stringify(
      {
        schema: "incident-draft-body/1",
        draft_id: "inc-000001",
        contract_id: "desk_projection_parity",
        reason_code: "desk_surface_mismatch",
      },
      null,
      2,
    ),
  };

  const privateDraft: AfIncidentDraft = {
    ...shareable,
    draft_id: "priv-000001",
    visibility: "private",
    linked_issue: null,
  };

  const investigatingDraft: AfIncidentDraft = {
    ...shareable,
    draft_id: "inc-000002",
    status: "investigating",
    linked_issue: null,
  };

  const approval: AfIncidentApprovalRecord = {
    schema: 1,
    approval_id: "appr-0123456789abcdef",
    draft_id: "inc-000001",
    target_repo: "chonamdoo/agentflow-desk",
    action: "create",
    existing_issue_number: null,
    visibility: "shareable",
    body_sha256: SHA_64,
    approved_by: "human_outside_scope",
    approved_at: "2026-11-24T01:10:00Z",
    used: false,
    draft_body_snapshot: shareable.body,
  };

  const tracking: AfIncidentTrackingRecord = {
    draftId: "inc-000001",
    assigned: true,
    assignedBy: "human",
    assignedAt: "2026-11-24T01:15:00Z",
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
      normalControlNote: "normal case verified",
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
    coreTrack: null,
    deskTrack: null,
    lateOldKitReports: 2,
    lastReopenDecision: null,
    updatedAt: "2026-11-24T01:20:00Z",
  };

  return {
    drafts: [shareable, investigatingDraft],
    privateDrafts: [privateDraft],
    unobserved: [],
    envOnly: [],
    publishSupported: true,
    publishConfig: {
      schema: 1,
      enabled: false,
      unattended_updates_enabled: false,
      targets: {},
    },
    dispatchLedger: {
      schema: 1,
      records: [
        {
          request_marker: "req-v1:pending",
          target_repo: "chonamdoo/agentflow-desk",
          draft_id: "inc-000001",
          fingerprint: shareable.fingerprint ?? "",
          action: "create",
          issue_number: null,
          occurrence_ids: ["occ-1", "occ-2"],
          state: "pending_confirmation",
          body_sha256: SHA_64,
          created_at: "2026-11-24T01:00:00Z",
          updated_at: "2026-11-24T01:00:00Z",
        },
        {
          request_marker: "req-v1:perm",
          target_repo: "chonamdoo/agentflow-desk",
          draft_id: "inc-000001",
          fingerprint: shareable.fingerprint ?? "",
          action: "create",
          issue_number: null,
          occurrence_ids: ["occ-1"],
          state: { failed: "permission_denied" },
          body_sha256: SHA_64,
          created_at: "2026-11-24T01:01:00Z",
          updated_at: "2026-11-24T01:01:00Z",
        },
        {
          request_marker: "req-v1:done",
          target_repo: "chonamdoo/agentflow-desk",
          draft_id: "inc-000001",
          fingerprint: shareable.fingerprint ?? "",
          action: "create",
          issue_number: 78,
          occurrence_ids: ["occ-1", "occ-2"],
          state: "confirmed",
          body_sha256: SHA_64,
          created_at: "2026-11-24T01:02:00Z",
          updated_at: "2026-11-24T01:02:00Z",
        },
      ],
      dropped_count: 0,
      error_counts: {},
    },
    approvals: {
      "inc-000001": approval,
    },
    tracking: {
      "inc-000001": tracking,
    },
    diagnosticDrafts: [],
    ...overrides,
  };
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("Desk #78 IncidentsPage UI (Section A draft review & Section B fix/rollout tracking)", () => {
  it("shows default-off publish state, shared fields, unknowns, dispatch states, re-approval on target change, and blocks private drafts", async () => {
    const overview = makeOverview();
    const client = createMockClient();
    createSnapshotController(client, { kind: "available" });
    const splitSpy = vi.fn(async () => ({
      kept: overview.drafts[0] as AfIncidentDraft,
      split: overview.drafts[0] as AfIncidentDraft,
      network_requests: 0,
    }));
    const publishSpy = vi.fn(async () => ({
      outcome: "confirmed_from_pending",
      target_repo: "chonamdoo/agentflow-desk",
      draft_id: "inc-000001",
      request_marker: "req-v1:pending",
      issue_number: 78,
      state: "confirmed" as const,
      external_requests_sent: 1,
    }));
    Object.assign(client.incidents, {
      getOverview: vi.fn(async () => overview),
      split: splitSpy,
      publish: publishSpy,
    });

    renderWithClient(<IncidentsPage />, client);

    expect((await screen.findByTestId("incident-external-status-badge")).textContent).toContain(
      "외부 전송 꺼짐 (기본값)",
    );
    expect(screen.getByTestId("incident-expected-result").textContent).toContain("Core board");
    expect(screen.getByTestId("incident-actual-result").textContent).toContain(
      "desk_surface_mismatch",
    );
    expect(screen.getByTestId("incident-unknowns-list").textContent).toContain("kit 버전 미확인");
    expect(screen.getByTestId("incident-shared-fields").textContent).toContain("contract_id");

    expect(screen.getByTestId("incident-dispatch-row-pending_confirmation").textContent).toContain(
      "확인 대기",
    );
    expect(screen.getByTestId("incident-dispatch-row-permission_denied").textContent).toContain(
      "권한 거부",
    );
    expect(screen.getByTestId("incident-dispatch-row-confirmed").textContent).toContain(
      "등록 완료",
    );
    expect(screen.getByTestId("incident-confirmed-issue-link").getAttribute("href")).toBe(
      "https://github.com/chonamdoo/agentflow-desk/issues/78",
    );

    const publishBtn = screen.getByTestId("incident-publish-btn") as HTMLButtonElement;
    await waitFor(() => expect(publishBtn.disabled).toBe(false));
    expect(screen.queryByText(UNSUPPORTED_PUBLISH_COPY)).toBeNull();

    fireEvent.click(publishBtn);
    await waitFor(() =>
      expect(publishSpy).toHaveBeenCalledWith({
        draftId: "inc-000001",
        targetRepo: "chonamdoo/agentflow-desk",
        action: "create",
        approvalId: "appr-0123456789abcdef",
        issueNumber: null,
      }),
    );

    const retryButtons = screen.getAllByTestId("incident-retry-dispatch-btn");
    expect(retryButtons.length).toBeGreaterThan(0);

    const targetRepoInput = screen.getByTestId("incident-target-repo-input") as HTMLInputElement;
    const writerIdInput = screen.getByTestId("incident-writer-id-input") as HTMLInputElement;
    const publishActionSelect = screen.getByTestId(
      "incident-publish-action-select",
    ) as HTMLSelectElement;
    const issueNumberInput = screen.getByTestId("incident-issue-number-input") as HTMLInputElement;

    expect(targetRepoInput.disabled).toBe(false);
    expect(writerIdInput.disabled).toBe(false);
    expect(publishActionSelect.disabled).toBe(false);
    expect(publishActionSelect.value).toBe("create");
    expect(issueNumberInput.disabled).toBe(true);

    fireEvent.change(writerIdInput, { target: { value: "human-reviewer" } });
    expect(writerIdInput.value).toBe("human-reviewer");

    fireEvent.change(publishActionSelect, { target: { value: "reopen" } });
    expect(publishActionSelect.value).toBe("reopen");
    await waitFor(() => expect(issueNumberInput.disabled).toBe(false));
    fireEvent.change(issueNumberInput, { target: { value: "78" } });
    expect(issueNumberInput.value).toBe("78");

    fireEvent.change(publishActionSelect, { target: { value: "create" } });
    expect(publishActionSelect.value).toBe("create");
    await waitFor(() => expect(issueNumberInput.disabled).toBe(true));

    fireEvent.change(targetRepoInput, {
      target: { value: "chonamdoo/agentflow-core" },
    });
    expect(targetRepoInput.value).toBe("chonamdoo/agentflow-core");
    expect(screen.getByTestId("incident-reapproval-required-badge").textContent).toContain(
      "재승인 필요",
    );
    expect(publishBtn.disabled).toBe(true);

    fireEvent.click(screen.getByTestId("incident-occ-checkbox-occ-2"));
    fireEvent.click(screen.getByTestId("incident-split-btn"));
    await waitFor(() =>
      expect(splitSpy).toHaveBeenCalledWith({ draftId: "inc-000001", occurrences: ["occ-2"] }),
    );

    fireEvent.click(screen.getByTestId("incident-item-priv-000001"));
    expect(await screen.findByTestId("incident-private-block-banner")).toBeTruthy();
    expect((screen.getByTestId("incident-approve-btn") as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId("incident-publish-btn") as HTMLButtonElement).disabled).toBe(true);
  });

  it("enforces Section B awaiting_rollout_verification without sample, blocks unconfirmed assignment, and distinguishes old-kit vs fixed-build recurrence", async () => {
    const overview = makeOverview();
    const client = createMockClient();
    createSnapshotController(client, { kind: "available" });
    const evalSpy = vi.fn(async (input: { kitFixIncluded?: boolean | null }) => ({
      evaluation: {
        decision: (input.kitFixIncluded ? "reopen_with_approval" : "aggregate_only") as
          | "reopen_with_approval"
          | "aggregate_only",
        provenance: {
          binary_version: "0.2.0",
          provenance_verified: true,
          binary_fix_included: true,
          kit_fix_included: input.kitFixIncluded ?? false,
          same_contract_violation: true,
        },
      },
      tracking: {
        ...(overview.tracking["inc-000001"] as AfIncidentTrackingRecord),
        lateOldKitReports: input.kitFixIncluded ? 2 : 3,
      },
    }));
    Object.assign(client.incidents, {
      getOverview: vi.fn(async () => overview),
      evaluateReopen: evalSpy,
    });

    renderWithClient(<IncidentsPage />, client);

    await screen.findByTestId("incident-selected-id");
    fireEvent.click(screen.getByTestId("incident-tab-tracking"));

    expect((await screen.findByTestId("incident-lifecycle-stage")).textContent).toBe(
      "배포 확인 대기",
    );
    expect(screen.getByTestId("incident-late-old-kit-count").textContent).toContain("2건");

    fireEvent.click(screen.getByTestId("incident-evaluate-reopen-btn"));
    expect(
      (await screen.findByTestId("incident-reopen-decision-badge")).getAttribute("data-decision"),
    ).toBe("aggregate_only");

    fireEvent.change(screen.getByTestId("incident-recurrence-desk-version"), {
      target: { value: "0.7.10" },
    });
    fireEvent.change(screen.getByTestId("incident-recurrence-desk-fixed"), {
      target: { value: "true" },
    });
    fireEvent.click(screen.getByTestId("incident-recurrence-kit-fixed"));
    fireEvent.click(screen.getByTestId("incident-evaluate-reopen-btn"));
    await waitFor(() =>
      expect(
        screen.getByTestId("incident-reopen-decision-badge").getAttribute("data-decision"),
      ).toBe("reopen_with_approval"),
    );
    expect(evalSpy).toHaveBeenLastCalledWith(
      expect.objectContaining({
        deskVersion: "0.7.10",
        deskFixIncluded: true,
      }),
    );

    fireEvent.click(screen.getByTestId("incident-goto-reopen-approval-btn"));
    expect(await screen.findByTestId("incident-draft-panel")).toBeTruthy();
    expect((screen.getByTestId("incident-publish-action-select") as HTMLSelectElement).value).toBe(
      "reopen",
    );

    fireEvent.click(screen.getByTestId("incident-item-inc-000002"));
    expect((await screen.findByTestId("incident-selected-id")).textContent).toBe("inc-000002");
    expect((screen.getByTestId("incident-publish-action-select") as HTMLSelectElement).value).toBe(
      "create",
    );

    fireEvent.click(screen.getByTestId("incident-tab-tracking"));
    expect(((await screen.findByTestId("incident-assign-btn")) as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect(screen.getByTestId("incident-assign-blocked")).toBeTruthy();
  });

  it("renders per-repo rollout evidence inputs for owner_repo=both and persists both coreTrack and deskTrack", async () => {
    const base = makeOverview();
    const bothDraft: AfIncidentDraft = {
      ...(base.drafts[0] as AfIncidentDraft),
      draft_id: "inc-both-1",
      owner_repo: "both",
    };
    const overview = makeOverview({ drafts: [bothDraft], privateDrafts: [], tracking: {} });
    const client = createMockClient();
    createSnapshotController(client, { kind: "available" });
    const updateTrackingSpy = vi.fn(async (input) => ({
      draftId: input.draftId,
      assigned: false,
      assignedBy: null,
      assignedAt: null,
      reproduction: input.reproduction,
      fixVerification: input.fixVerification,
      independentReview: input.independentReview,
      pullRequest: input.pullRequest,
      rollout: input.rollout,
      coreTrack: input.coreTrack ?? null,
      deskTrack: input.deskTrack ?? null,
      lateOldKitReports: 0,
      lastReopenDecision: null,
      updatedAt: "2026-11-24T02:00:00Z",
    }));
    Object.assign(client.incidents, {
      getOverview: vi.fn(async () => overview),
      updateTracking: updateTrackingSpy,
    });

    renderWithClient(<IncidentsPage />, client);
    await screen.findByTestId("incident-selected-id");
    fireEvent.click(screen.getByTestId("incident-tab-tracking"));

    expect(await screen.findByTestId("incident-both-tracks")).toBeTruthy();
    fireEvent.change(screen.getByTestId("incident-track-core-build-version"), {
      target: { value: "0.2.1" },
    });
    fireEvent.change(screen.getByTestId("incident-track-core-build-sha256"), {
      target: { value: SHA_64 },
    });
    fireEvent.click(screen.getByTestId("incident-track-core-provenance-verified"));
    fireEvent.change(screen.getByTestId("incident-track-core-sample-id"), {
      target: { value: "core-sample-1" },
    });
    fireEvent.change(screen.getByTestId("incident-track-core-observed-build-ref"), {
      target: { value: SHA_64.toUpperCase() },
    });
    fireEvent.click(screen.getByTestId("incident-track-core-premise-observed"));
    fireEvent.click(screen.getByTestId("incident-track-core-normal-confirmed"));

    fireEvent.change(screen.getByTestId("incident-track-desk-build-version"), {
      target: { value: "0.7.10" },
    });
    fireEvent.change(screen.getByTestId("incident-track-desk-build-sha256"), {
      target: { value: SHA_64 },
    });
    fireEvent.click(screen.getByTestId("incident-track-desk-provenance-verified"));
    fireEvent.change(screen.getByTestId("incident-track-desk-sample-id"), {
      target: { value: "desk-sample-1" },
    });
    fireEvent.change(screen.getByTestId("incident-track-desk-observed-build-ref"), {
      target: { value: SHA_64 },
    });
    fireEvent.click(screen.getByTestId("incident-track-desk-premise-observed"));
    fireEvent.click(screen.getByTestId("incident-track-desk-normal-confirmed"));

    expect(screen.getByTestId("incident-track-core").textContent).toContain("배포 확인 완료");
    expect(screen.getByTestId("incident-track-desk").textContent).toContain("배포 확인 완료");

    fireEvent.click(screen.getByTestId("incident-save-tracking-btn"));
    await waitFor(() =>
      expect(updateTrackingSpy).toHaveBeenCalledWith(
        expect.objectContaining({
          draftId: "inc-both-1",
          coreTrack: expect.objectContaining({
            rollout: expect.objectContaining({
              buildVersion: "0.2.1",
              sampleId: "core-sample-1",
              provenanceVerified: true,
              contractPremiseObserved: true,
              normalResultConfirmed: true,
            }),
          }),
          deskTrack: expect.objectContaining({
            rollout: expect.objectContaining({
              deskVersion: "0.7.10",
              sampleId: "desk-sample-1",
              provenanceVerified: true,
              contractPremiseObserved: true,
              normalResultConfirmed: true,
            }),
          }),
        }),
      ),
    );
  });

  it("denies external publish when af.incident_publish is unavailable and preserves local workflow", async () => {
    const overview = makeOverview({ publishSupported: false });
    const client = createMockClient();
    createSnapshotController(client, { kind: "unavailable", reason: "disabled" });
    const spies = createIncidentSpies(overview);
    Object.assign(client.incidents, spies);

    renderWithClient(<IncidentsPage />, client);

    await expectUnsupportedExternalControls(spies);

    expect(screen.getByTestId("incident-selected-id").textContent).toBe("inc-000001");
    expect(screen.getByTestId("incident-expected-result").textContent).toContain("Core board");
    expect(screen.getByTestId("incident-actual-result").textContent).toContain(
      "desk_surface_mismatch",
    );
    expect(screen.getByTestId("incident-shared-fields").textContent).toContain("contract_id");
    expect(screen.getByTestId("incident-dispatch-row-pending_confirmation").textContent).toContain(
      "확인 대기",
    );
    expect(screen.getByTestId("incident-dispatch-row-confirmed").textContent).toContain(
      "등록 완료",
    );
    expect(screen.getByTestId("incident-confirmed-issue-link").getAttribute("href")).toBe(
      "https://github.com/chonamdoo/agentflow-desk/issues/78",
    );
    expect(screen.getByTestId("incident-linked-issue-url").getAttribute("href")).toBe(
      "https://github.com/chonamdoo/agentflow-desk/issues/78",
    );

    const targetInput = screen.getByTestId("incident-target-repo-input") as HTMLInputElement;
    const writerInput = screen.getByTestId("incident-writer-id-input") as HTMLInputElement;
    const actionSelect = screen.getByTestId("incident-publish-action-select") as HTMLSelectElement;
    const issueNumberInput = screen.getByTestId("incident-issue-number-input") as HTMLInputElement;
    expect(targetInput.disabled).toBe(true);
    expect(targetInput.value).toBe("chonamdoo/agentflow-desk");
    expect(writerInput.disabled).toBe(true);
    expect(writerInput.value).not.toBe("local-editor");
    expect(actionSelect.disabled).toBe(true);
    expect(actionSelect.value).toBe("create");
    expect(issueNumberInput.disabled).toBe(true);

    fireEvent.change(screen.getByTestId("incident-owner-repo-select"), {
      target: { value: "core" },
    });
    const reassignBtn = screen.getByTestId("incident-reassign-btn") as HTMLButtonElement;
    fireEvent.click(reassignBtn);
    await waitFor(() =>
      expect(spies.reassign).toHaveBeenCalledWith({ draftId: "inc-000001", ownerRepo: "core" }),
    );
    await waitFor(() => expect(reassignBtn.disabled).toBe(false));

    fireEvent.change(screen.getByTestId("incident-link-input"), {
      target: { value: "chonamdoo/agentflow-desk#99" },
    });
    const linkBtn = screen.getByTestId("incident-link-btn") as HTMLButtonElement;
    fireEvent.click(linkBtn);
    await waitFor(() =>
      expect(spies.link).toHaveBeenCalledWith({
        draftId: "inc-000001",
        issueRef: "chonamdoo/agentflow-desk#99",
      }),
    );
    await waitFor(() => expect(linkBtn.disabled).toBe(false));

    fireEvent.click(screen.getByTestId("incident-occ-checkbox-occ-2"));
    const splitBtn = screen.getByTestId("incident-split-btn") as HTMLButtonElement;
    fireEvent.click(splitBtn);
    await waitFor(() =>
      expect(spies.split).toHaveBeenCalledWith({ draftId: "inc-000001", occurrences: ["occ-2"] }),
    );
    await waitFor(() => expect(linkBtn.disabled).toBe(false));

    fireEvent.change(screen.getByTestId("incident-merge-select"), {
      target: { value: "inc-000002" },
    });
    fireEvent.click(screen.getByTestId("incident-merge-btn"));
    await waitFor(() =>
      expect(spies.merge).toHaveBeenCalledWith({ targetId: "inc-000001", sourceId: "inc-000002" }),
    );

    fireEvent.click(screen.getByTestId("incident-tab-tracking"));
    expect((await screen.findByTestId("incident-lifecycle-stage")).textContent).toBe(
      "배포 확인 대기",
    );
    expect(screen.getByTestId("incident-late-old-kit-count").textContent).toContain("2건");

    fireEvent.click(screen.getByTestId("incident-tab-draft"));
    fireEvent.click(screen.getByTestId("incident-item-priv-000001"));
    expect(await screen.findByTestId("incident-private-block-banner")).toBeTruthy();
    expect((screen.getByTestId("incident-approve-btn") as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId("incident-publish-btn") as HTMLButtonElement).disabled).toBe(true);
    expect(spies.configurePublish).not.toHaveBeenCalled();
    expect(spies.approve).not.toHaveBeenCalled();
    expect(spies.publish).not.toHaveBeenCalled();
  });

  it("denies external publish when af.incident_publish is missing from snapshot", async () => {
    const overview = makeOverview({ publishSupported: true });
    const client = createMockClient();
    createSnapshotController(client, { kind: "missing" });
    const spies = createIncidentSpies(overview);
    Object.assign(client.incidents, spies);

    renderWithClient(<IncidentsPage />, client);

    await expectUnsupportedExternalControls(spies);

    expect(screen.getByTestId("incident-confirmed-issue-link").getAttribute("href")).toBe(
      "https://github.com/chonamdoo/agentflow-desk/issues/78",
    );
    fireEvent.click(screen.getByTestId("incident-occ-checkbox-occ-2"));
    fireEvent.click(screen.getByTestId("incident-split-btn"));
    await waitFor(() =>
      expect(spies.split).toHaveBeenCalledWith({ draftId: "inc-000001", occurrences: ["occ-2"] }),
    );
    expect(spies.publish).not.toHaveBeenCalled();
  });

  it("denies external publish when snapshot is available but overview.publishSupported is false", async () => {
    const overview = makeOverview({ publishSupported: false });
    const client = createMockClient();
    createSnapshotController(client, { kind: "available" });
    const spies = createIncidentSpies(overview);
    Object.assign(client.incidents, spies);

    renderWithClient(<IncidentsPage />, client);

    await expectUnsupportedExternalControls(spies);

    expect(screen.getByTestId("incident-confirmed-issue-link").getAttribute("href")).toBe(
      "https://github.com/chonamdoo/agentflow-desk/issues/78",
    );
    fireEvent.change(screen.getByTestId("incident-owner-repo-select"), {
      target: { value: "core" },
    });
    fireEvent.click(screen.getByTestId("incident-reassign-btn"));
    await waitFor(() =>
      expect(spies.reassign).toHaveBeenCalledWith({ draftId: "inc-000001", ownerRepo: "core" }),
    );
    expect(spies.publish).not.toHaveBeenCalled();
  });

  it("denies external publish when overview.publishSupported is true but snapshot capability is unavailable", async () => {
    const overview = makeOverview({ publishSupported: true });
    const client = createMockClient();
    createSnapshotController(client, { kind: "unavailable", reason: "not_built" });
    const spies = createIncidentSpies(overview);
    Object.assign(client.incidents, spies);

    renderWithClient(<IncidentsPage />, client);

    await expectUnsupportedExternalControls(spies);

    expect(screen.getByTestId("incident-confirmed-issue-link").getAttribute("href")).toBe(
      "https://github.com/chonamdoo/agentflow-desk/issues/78",
    );
    fireEvent.change(screen.getByTestId("incident-link-input"), {
      target: { value: "chonamdoo/agentflow-desk#88" },
    });
    fireEvent.click(screen.getByTestId("incident-link-btn"));
    await waitFor(() =>
      expect(spies.link).toHaveBeenCalledWith({
        draftId: "inc-000001",
        issueRef: "chonamdoo/agentflow-desk#88",
      }),
    );
    expect(spies.publish).not.toHaveBeenCalled();
  });

  it("disables external controls and omits retry when af.incident_publish becomes unavailable while mounted", async () => {
    const overview = makeOverview({ publishSupported: true });
    const client = createMockClient();
    const snapshotController = createSnapshotController(client, { kind: "available" });
    const spies = createIncidentSpies(overview);
    Object.assign(client.incidents, spies);

    const { queryClient } = renderWithClient(<IncidentsPage />, client);

    expect(await screen.findByTestId("incident-dispatch-row-pending_confirmation")).toBeTruthy();
    const toggleBtn = screen.getByTestId("incident-toggle-publish-btn") as HTMLButtonElement;
    const approveBtn = screen.getByTestId("incident-approve-btn") as HTMLButtonElement;
    const publishBtn = screen.getByTestId("incident-publish-btn") as HTMLButtonElement;
    const targetRepoInput = screen.getByTestId("incident-target-repo-input") as HTMLInputElement;
    const writerIdInput = screen.getByTestId("incident-writer-id-input") as HTMLInputElement;
    const publishActionSelect = screen.getByTestId(
      "incident-publish-action-select",
    ) as HTMLSelectElement;
    const issueNumberInput = screen.getByTestId("incident-issue-number-input") as HTMLInputElement;

    await waitFor(() => {
      expect(toggleBtn.disabled).toBe(false);
      expect(approveBtn.disabled).toBe(false);
      expect(publishBtn.disabled).toBe(false);
      expect(targetRepoInput.disabled).toBe(false);
      expect(writerIdInput.disabled).toBe(false);
      expect(publishActionSelect.disabled).toBe(false);
      expect(issueNumberInput.disabled).toBe(true);
    });
    expect(screen.getAllByTestId("incident-retry-dispatch-btn").length).toBeGreaterThan(0);
    expect(screen.queryByText(UNSUPPORTED_PUBLISH_COPY)).toBeNull();

    fireEvent.change(targetRepoInput, { target: { value: "chonamdoo/agentflow-core" } });
    expect(targetRepoInput.value).toBe("chonamdoo/agentflow-core");
    fireEvent.change(writerIdInput, { target: { value: "reviewer-1" } });
    expect(writerIdInput.value).toBe("reviewer-1");
    fireEvent.change(publishActionSelect, { target: { value: "reopen" } });
    expect(publishActionSelect.value).toBe("reopen");
    await waitFor(() => expect(issueNumberInput.disabled).toBe(false));
    fireEvent.change(issueNumberInput, { target: { value: "78" } });
    expect(issueNumberInput.value).toBe("78");

    snapshotController.setMode({ kind: "unavailable", reason: "disabled" });
    await act(async () => {
      await queryClient.invalidateQueries({ queryKey: snapshotKey });
    });

    await expectUnsupportedExternalControls(spies);
    expect(targetRepoInput.value).toBe("chonamdoo/agentflow-core");
    expect(writerIdInput.value).toBe("reviewer-1");
    expect(publishActionSelect.value).toBe("reopen");
    expect(issueNumberInput.value).toBe("78");

    expect(screen.getByTestId("incident-dispatch-row-pending_confirmation").textContent).toContain(
      "확인 대기",
    );
    expect(screen.getByTestId("incident-confirmed-issue-link").getAttribute("href")).toBe(
      "https://github.com/chonamdoo/agentflow-desk/issues/78",
    );

    fireEvent.click(screen.getByTestId("incident-occ-checkbox-occ-2"));
    fireEvent.click(screen.getByTestId("incident-split-btn"));
    await waitFor(() =>
      expect(spies.split).toHaveBeenCalledWith({ draftId: "inc-000001", occurrences: ["occ-2"] }),
    );

    fireEvent.click(screen.getByTestId("incident-tab-tracking"));
    expect((await screen.findByTestId("incident-lifecycle-stage")).textContent).toBe(
      "배포 확인 대기",
    );
    expect(spies.configurePublish).not.toHaveBeenCalled();
    expect(spies.approve).not.toHaveBeenCalled();
    expect(spies.publish).not.toHaveBeenCalled();
  });

  it("shows user feedback for supported publish success, retry success, and publish failure", async () => {
    const overview = makeOverview({ publishSupported: true });
    const client = createMockClient();
    createSnapshotController(client, { kind: "available" });
    const spies = createIncidentSpies(overview);
    Object.assign(client.incidents, spies);

    renderWithClient(<IncidentsPage />, client);

    const publishBtn = (await screen.findByTestId("incident-publish-btn")) as HTMLButtonElement;
    await waitFor(() => expect(publishBtn.disabled).toBe(false));

    fireEvent.click(publishBtn);
    expect((await screen.findByTestId("incident-draft-feedback")).textContent).toContain(
      "confirmed_from_pending",
    );
    expect(screen.getByTestId("incident-last-outcome").textContent).toContain(
      "chonamdoo/agentflow-desk#78",
    );
    await waitFor(() => expect(publishBtn.disabled).toBe(false));

    const retryButtons = screen.getAllByTestId("incident-retry-dispatch-btn");
    fireEvent.click(retryButtons[0] as HTMLButtonElement);
    await waitFor(() =>
      expect(screen.getByTestId("incident-draft-feedback").textContent).toContain(
        "같은 발생 ID로 공용 발송기 재시도 완료",
      ),
    );
    await waitFor(() => expect(publishBtn.disabled).toBe(false));

    spies.publish.mockRejectedValueOnce(new Error("publish_unsupported: server returned 501"));
    fireEvent.click(publishBtn);
    expect((await screen.findByTestId("incident-draft-error")).textContent).toContain(
      "publish_unsupported: server returned 501",
    );
    expect(screen.queryByTestId("incident-draft-feedback")).toBeNull();
  });
});

describe("new incident draft", () => {
  it("saves once with the same key after a lost reply, then opens the new draft", async () => {
    const overview = makeOverview();
    const created = {
      ...(overview.drafts[0] as AfIncidentDraft),
      draft_id: "9f0b2c1e-new",
      title: "Board stays on WORKING",
    };
    const getOverview = vi
      .fn(async () => ({ ...overview, drafts: [...overview.drafts, created] }))
      .mockResolvedValueOnce(overview);
    const report = vi
      .fn(async () => ({ id: created.draft_id, duplicate: true }))
      .mockRejectedValueOnce(new ApiRequestError(0, "network", "raw"));
    const client = createMockClient();
    Object.assign(client.incidents, { getOverview, report });
    renderWithClient(<IncidentsPage />, client);
    await screen.findByTestId("incident-item-inc-000001");

    fireEvent.click(screen.getByRole("button", { name: "New draft" }));
    const save = screen.getByRole("button", { name: "Save draft" });
    expect(save).toHaveProperty("disabled", true);
    fireEvent.change(screen.getByLabelText("Title"), {
      target: { value: " Board stays on WORKING " },
    });
    fireEvent.change(screen.getByLabelText("What happened"), { target: { value: "Cancelled" } });
    fireEvent.click(screen.getByLabelText("Sensitive"));
    fireEvent.click(save);
    expect((await screen.findByRole("alert")).textContent).toContain("Couldn't reach the server");
    fireEvent.click(screen.getByRole("button", { name: "Save draft" }));

    const row = await screen.findByTestId("incident-item-9f0b2c1e-new");
    await waitFor(() => expect(row.getAttribute("aria-current")).toBe("true"));
    expect(row.textContent).toContain("Board stays on WORKING");
    expect(screen.queryByRole("dialog")).toBeNull();
    const calls = report.mock.calls as unknown as [Record<string, unknown>][];
    expect(calls).toHaveLength(2);
    expect(calls[0]?.[0]).toMatchObject({
      title: "Board stays on WORKING",
      summary: "Cancelled",
      ownerRepo: "desk",
      sensitive: true,
    });
    expect(calls[1]).toEqual(calls[0]);
  });

  it.each(["summary", "sensitive"] as const)(
    "sends a changed %s as a new draft after a lost reply",
    async (changed) => {
      const overview = makeOverview();
      const saved = new Map<string, { id: string; body: Record<string, unknown> }>();
      const report = vi.fn(async (body: Record<string, unknown>) => {
        const key = String(body.idempotencyKey);
        const known = saved.get(key);
        if (known) return { id: known.id, duplicate: true };
        saved.set(key, { id: `new-${saved.size + 1}`, body });
        if (saved.size === 1) throw new ApiRequestError(0, "network", "raw");
        return { id: `new-${saved.size}`, duplicate: false };
      });
      const client = createMockClient();
      Object.assign(client.incidents, { getOverview: vi.fn(async () => overview), report });
      renderWithClient(<IncidentsPage />, client);
      fireEvent.click(await screen.findByRole("button", { name: "New draft" }));
      fireEvent.change(screen.getByLabelText("Title"), { target: { value: "Board stays" } });
      fireEvent.change(screen.getByLabelText("What happened"), { target: { value: "First" } });
      fireEvent.click(screen.getByRole("button", { name: "Save draft" }));
      expect((await screen.findByRole("alert")).textContent).toContain("Couldn't reach the server");

      if (changed === "sensitive") fireEvent.click(screen.getByLabelText("Sensitive"));
      else
        fireEvent.change(screen.getByLabelText("What happened"), { target: { value: "Edited" } });
      fireEvent.click(screen.getByRole("button", { name: "Save draft" }));
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
      expect(saved.size).toBe(2);
      expect([...saved.values()][1]?.body).toMatchObject({
        title: "Board stays",
        summary: changed === "summary" ? "Edited" : "First",
        sensitive: changed === "sensitive",
      });
    },
  );

  it("says in plain words that this device cannot save", async () => {
    const response = new Response(
      JSON.stringify({
        error: {
          code: "forbidden",
          message: "This endpoint is not permitted for this mobile session.",
        },
      }),
      { status: 403 },
    );
    Object.defineProperty(response, "url", {
      value: "http://127.0.0.1:1/api/af/incidents/report",
    });
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(response));
    const client = createMockClient();
    Object.assign(client.incidents, {
      getOverview: vi.fn(async () => makeOverview()),
      report: createHttpClient("http://127.0.0.1:1").incidents.report,
    });
    renderWithClient(<IncidentsPage />, client);
    fireEvent.click(await screen.findByRole("button", { name: "New draft" }));
    fireEvent.change(screen.getByLabelText("Title"), { target: { value: "a" } });
    fireEvent.change(screen.getByLabelText("What happened"), { target: { value: "b" } });
    fireEvent.click(screen.getByRole("button", { name: "Save draft" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe("연결된 기기에서는 할 수 없는 작업입니다.");
    expect(client.incidents.getOverview).toHaveBeenCalledOnce();
    vi.unstubAllGlobals();
  });
});
