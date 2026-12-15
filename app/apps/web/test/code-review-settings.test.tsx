import type {
  AfBoardRunReview,
  AfReviewStatusResponse,
  ProviderAccountWithStatus,
  RateLimitWindow,
} from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import {
  classifyUnitLifecycleBadges,
  moveSlotBackup,
} from "@/components/settings/code-review-policy-state";
import { CodeReviewSettings } from "@/components/settings/code-review-settings";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import { SettingsPage } from "@/routes/settings";
import { renderWithClient } from "./utils";

function makeAccount(
  id: string,
  providerKind: "claude" | "codex",
  label: string,
  overrides: Partial<ProviderAccountWithStatus["status"]> = {},
  accountOverrides: Partial<ProviderAccountWithStatus["account"]> = {},
): ProviderAccountWithStatus {
  const now = "2026-12-15T00:00:00Z";
  return {
    account: {
      id,
      providerKind,
      label,
      authMode: "subscription_cli",
      profileIsolation: "host_default",
      profileDir: null,
      vaultSecretRef: null,
      endpointUrl: null,
      enabled: true,
      priority: 0,
      defaultModel: null,
      defaultEffort: null,
      createdAt: now,
      updatedAt: now,
      archivedAt: null,
      ...accountOverrides,
    },
    status: {
      accountId: id,
      authState: "ready",
      accountEmail: null,
      loginExpiresAt: null,
      quotaSnapshot: {
        windows: [],
        worstRemainingPercent: 80,
        status: "ok",
        resetsAt: null,
      },
      cooldownUntil: null,
      lastCheckedAt: now,
      hostCompatibility: "local_and_cloud",
      ...overrides,
    },
  };
}

function makePolicyStatus(overrides: Partial<AfReviewStatusResponse> = {}): AfReviewStatusResponse {
  return {
    projectId: "proj-1",
    supportsReviewConfig: true,
    supportsPolicyConfig: true,
    degradedReason: null,
    kitCapabilities: ["afdesk/1", "afdesk/6", "afdesk/9"],
    profile: "default",
    backend: "sandbox",
    floor: "cross_provider",
    required: 2,
    usableCount: 2,
    legacyMaxSlotCap: 2,
    runnerMaxParallelCap: 3,
    maxParallelCap: 3,
    recommendedMaxParallel: 2,
    effectiveMaxParallel: 2,
    independentProviderCount: 2,
    minRoundsCap: 1,
    maxRoundsCap: 3,
    drift: "none",
    revision: "rev-1",
    policy: {
      revision: "rev-1",
      parallel: true,
      max_rounds: 3,
      slots: [
        {
          id: "slot-1",
          primary: {
            provider: "claude",
            account_id: "acct-claude-1",
            model: "claude-opus-4-6",
            effort: "high",
          },
          backups: [
            {
              provider: "claude",
              account_id: "acct-claude-2",
              model: "claude-sonnet-4-6",
              effort: "medium",
            },
            {
              provider: "codex",
              account_id: "acct-codex-1",
              model: "gpt-5.4",
              effort: "high",
            },
          ],
        },
        {
          id: "slot-2",
          primary: {
            provider: "codex",
            account_id: "acct-codex-1",
            model: "gpt-5.4",
            effort: "high",
          },
          backups: [],
        },
      ],
    },
    hasExtendedPolicy: true,
    policyParseError: null,
    stackPolicies: [],
    stackConflict: false,
    declared: {
      slots: [
        { provider: "claude", model: "claude-opus-4-6", effort: "high" },
        { provider: "codex", model: "gpt-5.4", effort: "high" },
      ],
      maxParallel: 2,
    },
    units: [
      {
        provider: "claude",
        pinned: true,
        version: "2.1.300",
        launcher: "/usr/local/bin/claude",
        credential: "host_session",
        loggedIn: true,
        loginExpiresAt: null,
        disabled: false,
        usable: true,
        reason: null,
        supportsEffort: true,
        accountCount: 2,
        accountLabels: ["Claude Work", "Claude Backup"],
        accountIds: ["acct-claude-1", "acct-claude-2"],
      },
      {
        provider: "codex",
        pinned: true,
        version: "0.160.0",
        launcher: "/usr/local/bin/codex",
        credential: "seeded_login",
        loggedIn: true,
        loginExpiresAt: null,
        disabled: false,
        usable: true,
        reason: null,
        supportsEffort: true,
        accountCount: 1,
        accountLabels: ["Codex Main"],
        accountIds: ["acct-codex-1"],
      },
    ],
    availableModels: {
      claude: [
        {
          id: "claude-opus-4-6",
          label: "Claude Opus 4.6",
          efforts: ["low", "medium", "high"],
          defaultEffort: "high",
        },
        {
          id: "claude-sonnet-4-6",
          label: "Claude Sonnet 4.6",
          efforts: ["low", "medium", "high"],
          defaultEffort: "medium",
        },
      ],
      codex: [
        {
          id: "gpt-5.4",
          label: "GPT-5.4",
          efforts: ["low", "medium", "high"],
          defaultEffort: "high",
        },
      ],
    },
    supportsEffort: { claude: true, codex: true },
    checkedAt: "2026-12-15T00:00:00Z",
    ...overrides,
  };
}

async function createReviewClient(parallelEnabled: boolean) {
  const client = createMockClient();
  const base = await client.getSnapshot();
  const firstProject = base.projects[0];
  const snapshot = {
    ...base,
    projects: firstProject
      ? [{ ...firstProject, id: "proj-1", name: "Alpha Repo", archivedAt: null }]
      : base.projects,
    capabilities: {
      schema: base.capabilities?.schema ?? 1,
      ...base.capabilities,
      items: {
        ...base.capabilities?.items,
        "af.parallel_review": parallelEnabled
          ? { state: "available" as const }
          : { state: "unavailable" as const, reason: "disabled" as const },
      },
    },
  };
  client.getSnapshot = vi.fn().mockResolvedValue(snapshot);
  return { client, snapshot };
}

function renderReviewUi(
  ui: React.ReactElement,
  client: ReturnType<typeof createMockClient>,
  snapshot: Awaited<ReturnType<ReturnType<typeof createMockClient>["getSnapshot"]>>,
) {
  const rendered = renderWithClient(ui, client, { withRouter: true });
  rendered.queryClient.setQueryData(snapshotKey, snapshot);
  return rendered;
}

describe("CodeReviewSettings (#960 RP5)", () => {
  it("hides settings section and fires zero review API calls when af.parallel_review is disabled", async () => {
    const { client, snapshot } = await createReviewClient(false);
    const getStatusSpy = vi.fn().mockResolvedValue(makePolicyStatus());
    const listAccountsSpy = vi.fn().mockResolvedValue({ accounts: [], isBOff: false });
    client.getAfReviewStatus = getStatusSpy;
    client.providerAccounts.list = listAccountsSpy;

    renderReviewUi(<CodeReviewSettings />, client, snapshot);

    await waitFor(() => {
      expect(screen.queryByTestId("code-review-settings")).toBeNull();
    });
    expect(getStatusSpy).not.toHaveBeenCalled();
    expect(listAccountsSpy).not.toHaveBeenCalled();
  });

  it("omits code-review from SettingsPage navigation when af.parallel_review is disabled", async () => {
    const { client, snapshot } = await createReviewClient(false);
    renderReviewUi(<SettingsPage section="code-review" />, client, snapshot);

    await waitFor(() => {
      expect(screen.getByTestId("settings-shell")).toBeTruthy();
    });
    expect(screen.queryByTestId("code-review-settings")).toBeNull();
    expect(document.querySelector('[data-section="code-review"]')).toBeNull();
  });

  it("locks save and displays zero false save on old kit (supportsPolicyConfig=false)", async () => {
    const { client, snapshot } = await createReviewClient(true);
    const updateSpy = vi.fn();
    client.getAfReviewStatus = vi.fn().mockResolvedValue(
      makePolicyStatus({
        supportsPolicyConfig: false,
        kitCapabilities: ["afdesk/1", "afdesk/6"],
        policy: null,
        revision: null,
      }),
    );
    client.updateAfReviewConfig = updateSpy;

    renderReviewUi(<CodeReviewSettings />, client, snapshot);

    await waitFor(() => {
      expect(screen.getByTestId("code-review-kit-locked-banner")).toBeTruthy();
    });
    expect(screen.getByTestId("code-review-kit-locked-banner").textContent).toContain("afdesk/9");
    expect((screen.getByTestId("code-review-save-btn") as HTMLButtonElement).disabled).toBe(true);
    expect(updateSpy).not.toHaveBeenCalled();
  });

  it("shows subscription 0 and single-slot effective concurrency 1 clearly", async () => {
    const { client, snapshot } = await createReviewClient(true);
    client.getAfReviewStatus = vi.fn().mockResolvedValue(
      makePolicyStatus({
        usableCount: 0,
        effectiveMaxParallel: 1,
        independentProviderCount: 0,
        policy: {
          revision: "rev-1",
          parallel: false,
          max_rounds: 2,
          slots: [
            { id: "slot-1", primary: { provider: "claude", account_id: "default" }, backups: [] },
          ],
        },
        units: [
          {
            provider: "claude",
            pinned: true,
            version: "2.1.300",
            launcher: "/usr/local/bin/claude",
            credential: "none",
            loggedIn: false,
            loginExpiresAt: null,
            disabled: false,
            usable: false,
            reason: "logged_out",
            supportsEffort: true,
            accountCount: 0,
            accountLabels: [],
            accountIds: [],
          },
        ],
      }),
    );

    renderReviewUi(<CodeReviewSettings />, client, snapshot);

    await waitFor(() => {
      expect(screen.getByTestId("code-review-subscription-summary")).toBeTruthy();
    });
    expect(screen.getByTestId("code-review-subscription-summary").textContent).toContain(
      "구독 0개",
    );
    expect(screen.getByTestId("code-review-subscription-summary").textContent).toContain(
      "실제 동시성 1",
    );
    expect(screen.getByTestId("code-review-single-slot-notice").textContent).toContain(
      "실제 동시성 1",
    );
    expect((screen.getByTestId("code-review-parallel-switch") as HTMLButtonElement).disabled).toBe(
      true,
    );
  });

  it("edits max_rounds independently, reorders explicit backups, and saves exact afdesk/9 policy", async () => {
    const { client, snapshot } = await createReviewClient(true);
    const initial = makePolicyStatus();
    const updateSpy = vi.fn().mockImplementation(async (req) => ({
      ok: true,
      status: makePolicyStatus({
        revision: "rev-2",
        policy: "policy" in req ? { ...req.policy, revision: "rev-2" } : initial.policy,
      }),
    }));
    client.getAfReviewStatus = vi.fn().mockResolvedValue(initial);
    client.updateAfReviewConfig = updateSpy;

    renderReviewUi(<CodeReviewSettings />, client, snapshot);

    await waitFor(() => {
      expect(screen.getByTestId("code-review-max-rounds-select")).toBeTruthy();
    });

    fireEvent.change(screen.getByTestId("code-review-max-rounds-select"), {
      target: { value: "2" },
    });

    const upButtons = screen.getAllByTestId("code-review-backup-up-btn");
    const secondUpBtn = upButtons[1];
    expect(secondUpBtn).toBeDefined();
    if (secondUpBtn) fireEvent.click(secondUpBtn);

    fireEvent.click(screen.getByTestId("code-review-slot-add-btn"));
    fireEvent.click(screen.getByTestId("code-review-save-btn"));

    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledTimes(1);
    });
    const payload = updateSpy.mock.calls[0]?.[0];
    expect(payload.projectId).toBe("proj-1");
    expect(payload.revision).toBe("rev-1");
    expect(payload.policy.max_rounds).toBe(2);
    expect(payload.policy.slots).toHaveLength(3);
    expect(payload.policy.slots[0].backups[0]).toMatchObject({
      provider: "codex",
      account_id: "acct-codex-1",
    });
    expect(payload.policy.slots[0].backups[1]).toMatchObject({
      provider: "claude",
      account_id: "acct-claude-2",
    });
    expect(screen.getByTestId("code-review-save-success")).toBeTruthy();
  });

  it("preserves unsaved draft on review_revision_conflict and reloads only on explicit user click", async () => {
    const { client, snapshot } = await createReviewClient(true);
    const rev1 = makePolicyStatus({ revision: "rev-1" });
    const rev2 = makePolicyStatus({
      revision: "rev-2",
      policy: {
        revision: "rev-2",
        parallel: false,
        max_rounds: 1,
        slots: [
          {
            id: "slot-1",
            primary: { provider: "claude", account_id: "acct-claude-1" },
            backups: [],
          },
        ],
      },
    });
    const getStatusSpy = vi.fn().mockResolvedValueOnce(rev1).mockResolvedValueOnce(rev2);
    client.getAfReviewStatus = getStatusSpy;
    const conflictErr = Object.assign(new Error("revision mismatch"), {
      code: "review_revision_conflict",
      status: 409,
    });
    client.updateAfReviewConfig = vi.fn().mockRejectedValue(conflictErr);

    renderReviewUi(<CodeReviewSettings />, client, snapshot);

    await waitFor(() => {
      expect(screen.getByTestId("code-review-max-rounds-select")).toBeTruthy();
    });

    fireEvent.change(screen.getByTestId("code-review-max-rounds-select"), {
      target: { value: "2" },
    });
    fireEvent.click(screen.getByTestId("code-review-save-btn"));

    await waitFor(() => {
      expect(screen.getByTestId("code-review-conflict-banner")).toBeTruthy();
    });
    expect((screen.getByTestId("code-review-max-rounds-select") as HTMLSelectElement).value).toBe(
      "2",
    );

    fireEvent.click(screen.getByTestId("code-review-reload-conflict-btn"));
    await waitFor(() => {
      expect((screen.getByTestId("code-review-max-rounds-select") as HTMLSelectElement).value).toBe(
        "1",
      );
    });
    expect(getStatusSpy).toHaveBeenCalledWith("proj-1", { refresh: true });
  });

  it("distinguishes 5h/weekly quota, cancelled, auth lost, failing over, held, reauth, and resume states", () => {
    const now = "2026-12-15T00:00:00Z";
    const windows: RateLimitWindow[] = [
      {
        provider: "claude",
        windowId: "5h",
        label: "5h",
        status: "limited",
        usedPercent: 100,
        usedPercentAt: now,
        resetsAt: "2026-12-15T04:00:00Z",
        observedAt: now,
        stale: false,
      },
      {
        provider: "claude",
        windowId: "weekly",
        label: "weekly",
        status: "warning",
        usedPercent: 85,
        usedPercentAt: now,
        resetsAt: "2026-12-20T00:00:00Z",
        observedAt: now,
        stale: false,
      },
    ];
    const runReviews: AfBoardRunReview[] = [
      {
        slots: [{ reviewer: "claude", verdict: "failover_active" }],
      },
    ];
    const [claudeUnit, codexUnit] = makePolicyStatus().units;
    expect(claudeUnit).toBeDefined();
    expect(codexUnit).toBeDefined();
    if (!claudeUnit || !codexUnit) return;
    const badges = classifyUnitLifecycleBadges({
      unit: claudeUnit,
      accounts: [
        makeAccount("acct-claude-1", "claude", "Primary", { authState: "needs_login" }),
        makeAccount("acct-claude-2", "claude", "Old", {}, { enabled: false }),
      ],
      windows,
      projectHeld: true,
      activeRunReviews: runReviews,
    });
    const kinds = badges.map((b) => b.kind);
    expect(kinds).toContain("quota_5h");
    expect(kinds).toContain("quota_weekly");
    expect(kinds).toContain("cancelled");
    expect(kinds).toContain("auth_lost");
    expect(kinds).toContain("failing_over");
    expect(kinds).toContain("held");

    const reauthBadges = classifyUnitLifecycleBadges({
      unit: codexUnit,
      accounts: [makeAccount("acct-codex-1", "codex", "Codex", { authState: "expiring" })],
      windows: [],
      projectHeld: false,
      activeRunReviews: [],
    });
    expect(reauthBadges.map((b) => b.kind)).toContain("reauth");

    const resumeBadges = classifyUnitLifecycleBadges({
      unit: codexUnit,
      accounts: [makeAccount("acct-codex-1", "codex", "Codex", { authState: "ready" })],
      windows: [],
      projectHeld: false,
      activeRunReviews: [],
    });
    expect(resumeBadges.map((b) => b.kind)).toContain("resume");

    const moved = moveSlotBackup(
      {
        revision: "rev-1",
        parallel: true,
        maxRounds: 3,
        slots: [
          {
            id: "slot-1",
            primary: { provider: "claude", account_id: "a1" },
            backups: [
              { provider: "claude", account_id: "a2" },
              { provider: "codex", account_id: "c1" },
            ],
          },
        ],
      },
      0,
      0,
      "down",
    );
    expect(moved.slots[0]?.backups.map((b) => b.account_id)).toEqual(["c1", "a2"]);
  });
});
