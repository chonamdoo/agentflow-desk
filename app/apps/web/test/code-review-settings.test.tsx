import type { AfReviewStatusResponse, ProviderAccountWithStatus } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import {
  addReviewerSlot,
  addSlotBackup,
  classifyUnitLifecycleBadges,
  draftFromReviewStatus,
  getDraftAccountBlockers,
  getEffortsForModel,
  getModelsForProvider,
  getUnitAccountOptions,
  normalizeProvider,
  updateSlotPrimary,
} from "@/components/settings/code-review-policy-state";
import { CodeReviewSettings } from "@/components/settings/code-review-settings";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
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
    providers: [
      { id: "claude", displayName: "Claude", aliases: ["claude-code"] },
      { id: "codex", displayName: "Codex", aliases: [] },
      { id: "agy", displayName: "Antigravity", aliases: ["antigravity"] },
    ],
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

  it("removes the chosen reviewer slot, keeps the last slot, and saves the remaining policy", async () => {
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
      expect(screen.getAllByTestId("code-review-slot-remove-btn")).toHaveLength(2);
    });

    const removeButtons = screen.getAllByTestId("code-review-slot-remove-btn");
    expect(removeButtons.map((btn) => btn.getAttribute("aria-label"))).toEqual([
      "slot-1 슬롯 제거",
      "slot-2 슬롯 제거",
    ]);
    expect(removeButtons.every((btn) => !btn.hasAttribute("disabled"))).toBe(true);

    const firstRemove = removeButtons[0];
    expect(firstRemove).toBeDefined();
    if (firstRemove) fireEvent.click(firstRemove);

    const remaining = screen.getAllByTestId("code-review-slot-remove-btn");
    expect(remaining).toHaveLength(1);
    expect(remaining[0]?.getAttribute("aria-label")).toBe("slot-2 슬롯 제거");
    expect(remaining[0]?.hasAttribute("disabled")).toBe(true);
    expect(document.querySelector('[data-slot-id="slot-1"]')).toBeNull();
    expect(document.querySelector('[data-slot-id="slot-2"]')).not.toBeNull();

    const lastRemove = remaining[0];
    if (lastRemove) fireEvent.click(lastRemove);
    expect(screen.getAllByTestId("code-review-slot-remove-btn")).toHaveLength(1);

    fireEvent.click(screen.getByTestId("code-review-save-btn"));

    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledTimes(1);
    });
    const payload = updateSpy.mock.calls[0]?.[0];
    expect(payload.revision).toBe("rev-1");
    expect(payload.policy.slots).toHaveLength(1);
    expect(payload.policy.slots[0]).toMatchObject({
      id: "slot-2",
      primary: { provider: "codex", account_id: "acct-codex-1", model: "gpt-5.4", effort: "high" },
      backups: [],
    });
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

  it("guards delayed save, refresh(true), and floor confirm across project switches without wiping project B", async () => {
    const { client, snapshot } = await createReviewClient(true);
    const firstProject = snapshot.projects[0];
    if (!firstProject) throw new Error("expected seed project");
    const multiSnapshot = {
      ...snapshot,
      projects: [
        { ...firstProject, id: "proj-a", name: "Project A", archivedAt: null },
        { ...firstProject, id: "proj-b", name: "Project B", archivedAt: null },
      ],
    };
    client.getSnapshot = vi.fn().mockResolvedValue(multiSnapshot);

    const statusA = makePolicyStatus({ projectId: "proj-a", revision: "rev-a1" });
    const statusB = makePolicyStatus({
      projectId: "proj-b",
      revision: "rev-b1",
      policy: {
        revision: "rev-b1",
        parallel: false,
        max_rounds: 3,
        slots: [
          {
            id: "slot-1",
            primary: { provider: "claude", account_id: "acct-claude-1" },
            backups: [],
          },
        ],
      },
    });

    const deferred: {
      resolveSaveA: ((v: { ok: true; status: AfReviewStatusResponse }) => void) | null;
      resolveRefreshA: ((v: AfReviewStatusResponse) => void) | null;
      rejectFloorA: ((err: Error) => void) | null;
    } = {
      resolveSaveA: null,
      resolveRefreshA: null,
      rejectFloorA: null,
    };

    client.getAfReviewStatus = vi
      .fn()
      .mockImplementation((projectId: string, opts?: { refresh?: boolean }) => {
        if (projectId === "proj-a" && opts?.refresh) {
          return new Promise<AfReviewStatusResponse>((resolve) => {
            deferred.resolveRefreshA = resolve;
          });
        }
        return Promise.resolve(projectId === "proj-b" ? statusB : statusA);
      });
    client.updateAfReviewConfig = vi.fn().mockImplementation(
      () =>
        new Promise<{ ok: true; status: AfReviewStatusResponse }>((resolve) => {
          deferred.resolveSaveA = resolve;
        }),
    );
    client.setAfReviewFloor = vi.fn().mockImplementation(
      () =>
        new Promise<{ ok: true; status: AfReviewStatusResponse }>((_, reject) => {
          deferred.rejectFloorA = reject;
        }),
    );

    renderReviewUi(<CodeReviewSettings />, client, multiSnapshot);

    await waitFor(() => {
      expect(screen.getByTestId("code-review-max-rounds-select")).toBeTruthy();
    });

    fireEvent.change(screen.getByTestId("code-review-max-rounds-select"), {
      target: { value: "2" },
    });
    fireEvent.click(screen.getByTestId("code-review-save-btn"));
    expect(
      (screen.getByTestId("code-review-max-rounds-select") as HTMLSelectElement).disabled,
    ).toBe(true);

    fireEvent.change(screen.getByTestId("code-review-project-select"), {
      target: { value: "proj-b" },
    });
    await waitFor(() => {
      expect((screen.getByTestId("code-review-max-rounds-select") as HTMLSelectElement).value).toBe(
        "3",
      );
    });
    expect(
      (screen.getByTestId("code-review-max-rounds-select") as HTMLSelectElement).disabled,
    ).toBe(false);

    fireEvent.change(screen.getByTestId("code-review-max-rounds-select"), {
      target: { value: "1" },
    });

    deferred.resolveSaveA?.({ ok: true, status: { ...statusA, revision: "rev-a2" } });
    await waitFor(() => {
      expect(screen.queryByTestId("code-review-save-success")).toBeNull();
    });
    expect((screen.getByTestId("code-review-max-rounds-select") as HTMLSelectElement).value).toBe(
      "1",
    );
    expect((screen.getByTestId("code-review-save-btn") as HTMLButtonElement).disabled).toBe(false);

    fireEvent.change(screen.getByTestId("code-review-project-select"), {
      target: { value: "proj-a" },
    });
    await waitFor(() => {
      expect(screen.getByTestId("code-review-subscription-summary").textContent).toContain(
        "rev-a2",
      );
    });
    fireEvent.click(screen.getByTestId("code-review-refresh-btn"));
    fireEvent.change(screen.getByTestId("code-review-project-select"), {
      target: { value: "proj-b" },
    });
    await waitFor(() => {
      expect((screen.getByTestId("code-review-max-rounds-select") as HTMLSelectElement).value).toBe(
        "3",
      );
    });
    fireEvent.change(screen.getByTestId("code-review-max-rounds-select"), {
      target: { value: "2" },
    });
    deferred.resolveRefreshA?.({ ...statusA, revision: "rev-a3" });
    await waitFor(() => {
      expect((screen.getByTestId("code-review-max-rounds-select") as HTMLSelectElement).value).toBe(
        "2",
      );
    });

    fireEvent.change(screen.getByTestId("code-review-project-select"), {
      target: { value: "proj-a" },
    });
    await waitFor(() => {
      expect(screen.getByTestId("code-review-floor-toggle-btn")).toBeTruthy();
    });
    fireEvent.click(screen.getByTestId("code-review-floor-toggle-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("code-review-floor-confirm-btn")).toBeTruthy();
    });
    fireEvent.click(screen.getByTestId("code-review-floor-confirm-btn"));
    fireEvent.change(screen.getByTestId("code-review-project-select"), {
      target: { value: "proj-b" },
    });
    deferred.rejectFloorA?.(new Error("floor failed on proj-a"));
    await waitFor(() => {
      expect(screen.queryByTestId("code-review-policy-error")).toBeNull();
    });
  });

  it("normalizes provider aliases and preserves unknown provider, account, model, and effort options", async () => {
    const { client, snapshot } = await createReviewClient(true);
    client.getAfReviewStatus = vi.fn().mockResolvedValue(
      makePolicyStatus({
        policy: {
          revision: "rev-9",
          parallel: false,
          max_rounds: 2,
          slots: [
            {
              id: "slot-1",
              primary: {
                provider: "claude-code",
                account_id: "legacy-acct-99",
                model: "legacy-model-x",
                effort: "max",
              },
              backups: [
                {
                  provider: "custom-provider",
                  account_id: "custom-acct",
                  model: "custom-model",
                  effort: "extreme",
                },
              ],
            },
          ],
        },
      }),
    );

    renderReviewUi(<CodeReviewSettings />, client, snapshot);

    await waitFor(() => {
      expect((screen.getByLabelText("slot-1 제공자") as HTMLSelectElement).value).toBe("claude");
    });
    expect((screen.getByLabelText("slot-1 계정") as HTMLSelectElement).value).toBe(
      "legacy-acct-99",
    );
    expect((screen.getByLabelText("slot-1 모델") as HTMLSelectElement).value).toBe(
      "legacy-model-x",
    );
    expect((screen.getByLabelText("slot-1 추론 강도") as HTMLSelectElement).value).toBe("max");
    expect((screen.getByLabelText("slot-1 대체 1 제공자") as HTMLSelectElement).value).toBe(
      "custom-provider",
    );
    expect((screen.getByLabelText("slot-1 대체 1 계정") as HTMLSelectElement).value).toBe(
      "custom-acct",
    );
    expect((screen.getByLabelText("slot-1 대체 1 추론 강도") as HTMLSelectElement).value).toBe(
      "extreme",
    );
  });

  it("preserves explicitly empty accountIds allowlists without falling back to DB accounts and blocks save", async () => {
    const dbAccounts = [
      makeAccount("acct-db-1", "claude", "DB Claude"),
      makeAccount("acct-db-2", "codex", "DB Codex"),
    ];
    const baseStatus = makePolicyStatus();
    const claudeUnit = baseStatus.units[0];
    if (!claudeUnit) throw new Error("expected claude unit");

    expect(
      getUnitAccountOptions({ ...claudeUnit, accountIds: [], accountCount: 0 }, dbAccounts),
    ).toEqual([]);
    expect(
      getUnitAccountOptions({ ...claudeUnit, accountIds: undefined, accountCount: 0 }, dbAccounts),
    ).toEqual([{ id: "acct-db-1", label: "DB Claude" }]);

    const { client, snapshot } = await createReviewClient(true);
    const updateSpy = vi.fn();
    client.providerAccounts.list = vi
      .fn()
      .mockResolvedValue({ accounts: dbAccounts, isBOff: false });
    client.getAfReviewStatus = vi.fn().mockResolvedValue(
      makePolicyStatus({
        units: [
          {
            ...claudeUnit,
            usable: true,
            accountCount: 0,
            accountLabels: [],
            accountIds: [],
          },
        ],
        policy: {
          revision: "rev-1",
          parallel: false,
          max_rounds: 2,
          slots: [
            {
              id: "slot-1",
              primary: { provider: "claude", account_id: "acct-stale" },
              backups: [],
            },
          ],
        },
      }),
    );
    client.updateAfReviewConfig = updateSpy;

    renderReviewUi(<CodeReviewSettings />, client, snapshot);

    await waitFor(() => {
      expect(screen.getByTestId("code-review-account-blocked-banner")).toBeTruthy();
    });
    expect(screen.getByTestId("code-review-lifecycle-section").textContent).toContain(
      "허용된 계정 없음",
    );
    const acctSelect = screen.getByLabelText("slot-1 계정") as HTMLSelectElement;
    expect(Array.from(acctSelect.options).map((o) => o.value)).not.toContain("acct-db-1");
    expect((screen.getByTestId("code-review-save-btn") as HTMLButtonElement).disabled).toBe(true);
    expect(updateSpy).not.toHaveBeenCalled();
  });

  it("honors models with explicit empty efforts and clears incompatible effort on model switch", async () => {
    const statusWithHaiku = makePolicyStatus({
      availableModels: {
        claude: [
          {
            id: "claude-opus-4-6",
            label: "Claude Opus 4.6",
            efforts: ["low", "medium", "high"],
            defaultEffort: "high",
          },
          {
            id: "claude-haiku-4-5",
            label: "Claude Haiku 4.5",
            efforts: [],
            defaultEffort: null,
          },
        ],
        codex: [{ id: "gpt-5.4", label: "GPT-5.4", efforts: ["low", "medium", "high"] }],
      },
      supportsEffort: { claude: true, codex: true },
    });

    expect(getEffortsForModel(statusWithHaiku, "claude", "claude-haiku-4-5")).toEqual([]);
    expect(getEffortsForModel(statusWithHaiku, "claude", "claude-opus-4-6")).toEqual([
      "low",
      "medium",
      "high",
    ]);

    const nextDraft = updateSlotPrimary(
      {
        revision: "rev-1",
        parallel: false,
        maxRounds: 2,
        slots: [
          {
            id: "slot-1",
            primary: {
              provider: "claude",
              account_id: "acct-claude-1",
              model: "claude-opus-4-6",
              effort: "high",
            },
            backups: [],
          },
        ],
      },
      0,
      { model: "claude-haiku-4-5" },
      statusWithHaiku,
      [],
    );
    expect(nextDraft.slots[0]?.primary.model).toBe("claude-haiku-4-5");
    expect(nextDraft.slots[0]?.primary.effort).toBeUndefined();

    const { client, snapshot } = await createReviewClient(true);
    const updateSpy = vi.fn().mockResolvedValue({ ok: true, status: statusWithHaiku });
    client.getAfReviewStatus = vi.fn().mockResolvedValue(statusWithHaiku);
    client.updateAfReviewConfig = updateSpy;

    renderReviewUi(<CodeReviewSettings />, client, snapshot);

    await waitFor(() => {
      expect((screen.getByLabelText("slot-1 추론 강도") as HTMLSelectElement).value).toBe("high");
    });
    fireEvent.change(screen.getByLabelText("slot-1 모델"), {
      target: { value: "claude-haiku-4-5" },
    });
    const effortSelect = screen.getByLabelText("slot-1 추론 강도") as HTMLSelectElement;
    expect(effortSelect.value).toBe("");
    expect(effortSelect.disabled).toBe(true);

    fireEvent.click(screen.getByTestId("code-review-save-btn"));
    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledTimes(1);
    });
    const sent = updateSpy.mock.calls[0]?.[0] as {
      policy: { slots: Array<{ primary: { model?: string; effort?: string } }> };
    };
    expect(sent.policy.slots[0]?.primary.model).toBe("claude-haiku-4-5");
    expect(sent.policy.slots[0]?.primary.effort).toBeUndefined();
  });

  it("ignores unknown/stale/expired windows and classifies restricted as exhausted in review lifecycle badges", () => {
    const now = "2026-12-22T10:00:00.000Z";
    const unit = makePolicyStatus().units.find((u) => u.provider === "codex");
    expect(unit).toBeDefined();
    if (!unit) return;

    const ignored = classifyUnitLifecycleBadges({
      unit,
      accounts: [],
      windows: [
        {
          provider: "codex",
          windowId: "5h",
          label: "5h",
          status: "unknown",
          usedPercent: null,
          usedPercentAt: null,
          resetsAt: null,
          observedAt: now,
          stale: false,
        },
        {
          provider: "codex",
          windowId: "weekly",
          label: "Weekly",
          status: "stale",
          usedPercent: 90,
          usedPercentAt: now,
          resetsAt: null,
          observedAt: now,
          stale: false,
        },
        {
          provider: "codex",
          windowId: "5h",
          label: "5h",
          status: "expired",
          usedPercent: 95,
          usedPercentAt: now,
          resetsAt: null,
          observedAt: now,
          stale: false,
        },
      ],
      projectHeld: false,
      activeRunReviews: [],
    });
    expect(ignored.filter((b) => b.kind === "quota_5h" || b.kind === "quota_weekly")).toEqual([]);

    const restricted = classifyUnitLifecycleBadges({
      unit,
      accounts: [],
      windows: [
        {
          provider: "codex",
          windowId: "weekly",
          label: "Weekly",
          status: "restricted",
          usedPercent: null,
          usedPercentAt: null,
          resetsAt: null,
          observedAt: now,
          stale: false,
        },
      ],
      projectHeld: false,
      activeRunReviews: [],
    });
    const weeklyBadge = restricted.find((b) => b.kind === "quota_weekly");
    expect(weeklyBadge?.label).toBe("주간 한도 소진");
    expect(weeklyBadge?.tone).toBe("failed");
    for (const [usedPercent, expected] of [
      [88.5, "12% 남음 (88% 사용)"],
      [99.6, "1% 남음 (99% 사용)"],
    ] as const) {
      const badges = classifyUnitLifecycleBadges({
        unit,
        accounts: [],
        windows: [
          {
            provider: "codex",
            windowId: "weekly",
            label: "Weekly",
            status: "warning",
            usedPercent,
            usedPercentAt: now,
            resetsAt: null,
            observedAt: now,
            stale: false,
          },
        ],
        projectHeld: false,
        activeRunReviews: [],
      });
      expect(badges.find((b) => b.kind === "quota_weekly")?.detail).toContain(expected);
    }
  });

  it("resolves provider aliases dynamically from descriptors and avoids defaulting empty units to claude", () => {
    const descriptors = [
      { id: "future-provider-x", aliases: ["future-alias", "future-x"] },
      { id: "agy", aliases: ["antigravity"] },
    ];
    expect(normalizeProvider("future-alias", descriptors)).toBe("future-provider-x");
    expect(normalizeProvider("ANTIGRAVITY", descriptors)).toBe("agy");
    expect(normalizeProvider("claude-code")).toBe("claude-code");

    const account = makeAccount("acct-future-1", "codex", "Future Main");
    const futureAccount: ProviderAccountWithStatus = {
      ...account,
      account: { ...account.account, providerKind: "future-provider-x" },
    };
    const options = getUnitAccountOptions(
      {
        provider: "future-alias",
        pinned: true,
        version: "1.0.0",
        launcher: "/usr/local/bin/future",
        credential: "host_session",
        loggedIn: true,
        loginExpiresAt: null,
        disabled: false,
        usable: true,
        reason: null,
        supportsEffort: false,
        accountCount: 1,
        accountLabels: ["Future Main"],
      },
      [futureAccount],
      descriptors,
    );
    expect(options).toEqual([{ id: "acct-future-1", label: "Future Main" }]);

    const emptyDraft = draftFromReviewStatus(
      makePolicyStatus({
        policy: null,
        declared: { slots: [], maxParallel: 1 },
        units: [],
      }),
    );
    expect(emptyDraft.slots[0]?.primary.provider).toBe("");

    const aliasStatus = makePolicyStatus({
      policy: null,
      declared: {
        slots: [{ provider: "future-alias", model: "fx-1" }],
        maxParallel: 1,
      },
      units: [
        {
          provider: "future-provider-x",
          pinned: true,
          version: "1.0.0",
          launcher: "/usr/local/bin/future",
          credential: "host_session",
          loggedIn: true,
          loginExpiresAt: null,
          disabled: false,
          usable: true,
          reason: null,
          supportsEffort: true,
          accountCount: 1,
          accountLabels: ["Future Main"],
          accountIds: ["acct-future-1"],
        },
        {
          provider: "agy",
          pinned: true,
          version: "1.0.0",
          launcher: "/usr/local/bin/agy",
          credential: "host_session",
          loggedIn: true,
          loginExpiresAt: null,
          disabled: false,
          usable: true,
          reason: null,
          supportsEffort: false,
          accountCount: 0,
          accountLabels: [],
          accountIds: [],
        },
      ],
      availableModels: {
        "future-provider-x": [
          { id: "fx-1", label: "FX 1", efforts: ["low", "high"], defaultEffort: "high" },
        ],
      },
      supportsEffort: { "future-provider-x": true, agy: false },
    });

    const aliasDraft = draftFromReviewStatus(aliasStatus, [futureAccount], descriptors);
    expect(aliasDraft.slots[0]?.primary).toMatchObject({
      provider: "future-alias",
      account_id: "acct-future-1",
      model: "fx-1",
    });
    expect(getModelsForProvider(aliasStatus, "future-alias", descriptors)).toHaveLength(1);
    expect(getEffortsForModel(aliasStatus, "future-alias", "fx-1", descriptors)).toEqual([
      "low",
      "high",
    ]);
    const added = addReviewerSlot(aliasDraft, aliasStatus, [futureAccount], descriptors);
    expect(added.slots[1]?.primary.provider).toBe("agy");
    expect(getDraftAccountBlockers(added, aliasStatus, descriptors)).toEqual(["slot-2 (agy)"]);
    const withBackup = addSlotBackup(aliasDraft, 0, aliasStatus, [futureAccount], descriptors);
    expect(withBackup.slots[0]?.backups[0]?.provider).toBe("future-provider-x");
  });
});
