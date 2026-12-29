import type { ProviderInfo } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import type { ModelChoice } from "@/components/composer/model-picker/logic";
import {
  ModelPicker,
  type ModelPickerProps,
} from "@/components/composer/model-picker/model-picker";
import { CustomModelSettings } from "@/components/settings/custom-models";
import { ModelVisibilitySettings } from "@/components/settings/model-visibility";
import { createMockClient } from "@/lib/api/mock";
import { providers } from "@/lib/api/mock/fixtures/world";
import { providerAccountsKey } from "@/lib/api/provider-accounts-api";
import { snapshotKey } from "@/lib/queries";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function Harness({
  initial,
  onPick,
  ...rest
}: Partial<ModelPickerProps> & {
  initial: ModelChoice | null;
  onPick?: (v: ModelChoice) => void;
}) {
  const [value, setValue] = useState(initial);
  return (
    <ModelPicker
      providers={providers}
      value={value}
      onChange={(v) => {
        onPick?.(v);
        setValue(v);
      }}
      {...rest}
    />
  );
}

const codexCannotReadOnly = providers.map((p) =>
  p.id === "codex" ? { ...p, capabilities: { ...p.capabilities, readOnly: false } } : p,
);

let revokeReadOnly = () => {};

function Revocable(props: Parameters<typeof Harness>[0]) {
  const [listed, setListed] = useState(providers);
  revokeReadOnly = () => setListed(codexCannotReadOnly);
  return <Harness {...props} providers={listed} />;
}

async function setup(props: Parameters<typeof Harness>[0], client = createMockClient()) {
  const onPick = vi.fn();
  const { queryClient } = renderWithClient(<Harness onPick={onPick} {...props} />, client, {
    withRouter: true,
  });
  const trigger = await screen.findByRole("button", { name: /^Provider and model/ });
  // Favourites live in the snapshot's settings.
  await waitFor(() => expect(queryClient.getQueryData(snapshotKey)).toBeTruthy());
  return { onPick, trigger, client };
}

async function openPicker(trigger: HTMLElement) {
  fireEvent.click(trigger);
  return screen.findByTestId("model-picker");
}

function SpeedHarness({
  provider,
  initial,
  onPick,
  showServiceTier = true,
}: {
  provider: ProviderInfo;
  initial: ModelChoice;
  onPick: (next: ModelChoice) => void;
  showServiceTier?: boolean;
}) {
  const [choice, setChoice] = useState<ModelChoice>(initial);
  return (
    <ModelPicker
      providers={[provider]}
      value={choice}
      showServiceTier={showServiceTier}
      onChange={(next) => {
        onPick(next);
        setChoice(next);
      }}
    />
  );
}

describe("ModelPicker", () => {
  it("offers to continue in a new session on another provider, when a handoff can run", async () => {
    const onHandoff = vi.fn();
    const { trigger, onPick } = await setup({
      initial: { provider: "codex", model: "gpt-6-nova", effort: null },
      lockedProvider: "codex",
      handoff: { blocked: null, onHandoff },
    });
    const picker = await openPicker(trigger);
    const claude = within(picker).getByRole("button", {
      name: "Continue in a new Claude Code session",
    });
    expect(claude.getAttribute("aria-disabled")).toBeNull();
    fireEvent.click(claude);
    expect(onHandoff).toHaveBeenCalledWith("claude");
    expect(onPick).not.toHaveBeenCalled();
    // The picker closes for the handoff dialog.
    await waitFor(() => expect(screen.queryByTestId("model-picker")).toBeNull());
  });

  it("locks a provider that can't enforce read-only for a read-only role, and says why", async () => {
    const { trigger, onPick } = await setup({
      initial: { provider: "claude", model: "claude-fable-5-2", effort: null },
      providers: codexCannotReadOnly,
      requireReadOnly: true,
    });
    const picker = await openPicker(trigger);
    const locked = within(picker).getByRole("button", {
      name: /Codex: (can't enforce read-only|읽기 전용을 보장할 수 없어)/,
    });
    expect(locked.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(locked);
    expect(within(picker).getByTestId("model-picker-blocked").textContent).toContain("Codex");
    expect(within(picker).queryByText("gpt-6-nova")).toBeNull();
    expect(onPick).not.toHaveBeenCalled();
  });

  it("changes nothing for a saved choice whose provider can't enforce read-only", async () => {
    const account = (id: string) => ({
      account: { id, providerKind: "claude", label: id, enabled: true, archivedAt: null },
      status: { quotaSnapshot: { windows: [], status: "ok", worstRemainingPercent: null } },
    });
    const { trigger, onPick } = await setup({
      initial: { provider: "codex", model: "gpt-6-nova", effort: "medium" },
      providers: codexCannotReadOnly,
      accounts: [account("first"), account("second")] as unknown as ModelPickerProps["accounts"],
      requireReadOnly: true,
    });
    const picker = await openPicker(trigger);
    expect(within(picker).queryByRole("radio")).toBeNull();
    fireEvent.change(within(picker).getByLabelText("프로바이더 계정 선택"), {
      target: { value: "second" },
    });
    expect(onPick).not.toHaveBeenCalled();
  });

  it("drops the open tab's models when its provider stops enforcing read-only", async () => {
    const onPick = vi.fn();
    renderWithClient(
      <Revocable
        initial={{ provider: "codex", model: "gpt-6-nova", effort: null }}
        onPick={onPick}
        requireReadOnly
      />,
      createMockClient(),
      { withRouter: true },
    );
    const picker = await openPicker(
      await screen.findByRole("button", { name: /^Provider and model/ }),
    );
    expect(within(picker).getAllByText(/gpt-6/).length).toBeGreaterThan(0);
    act(() => revokeReadOnly());
    expect(within(picker).queryAllByText(/gpt-6/)).toEqual([]);
    expect(onPick).not.toHaveBeenCalled();
  });
});

describe("ModelPicker provider connect shortcuts", () => {
  it("prefers limitingRemainingPercent over legacy worstRemainingPercent and hides stale percentages in account select", async () => {
    const now = new Date().toISOString();
    const later = new Date(Date.now() + 13 * 3_600_000).toISOString();
    const soon = new Date(Date.now() + 8 * 3_600_000).toISOString();
    const client = createMockClient();
    const { trigger } = await setup(
      {
        initial: { provider: "codex", model: "gpt-6-nova", effort: null },
        accounts: [
          {
            account: {
              id: "cx-paired",
              providerKind: "codex",
              label: "Paired",
              authMode: "subscription_cli",
              profileIsolation: "isolated_dir",
              profileDir: "/tmp/cx-paired",
              vaultSecretRef: null,
              endpointUrl: null,
              enabled: true,
              priority: 0,
              defaultModel: null,
              defaultEffort: null,
              createdAt: now,
              updatedAt: now,
              archivedAt: null,
            },
            status: {
              accountId: "cx-paired",
              authState: "ready",
              accountEmail: null,
              loginExpiresAt: null,
              quotaSnapshot: {
                windows: [],
                worstRemainingPercent: 80,
                status: "warning",
                resetsAt: later,
                limitingWindowId: "weekly",
                limitingRemainingPercent: 10,
                limitingResetsAt: later,
                limitingUsedPercentAt: now,
                earliestResetsAt: soon,
                authGeneration: 2,
              },
              cooldownUntil: null,
              lastCheckedAt: now,
              hostCompatibility: "local_only",
            },
          },
          {
            account: {
              id: "cx-stale",
              providerKind: "codex",
              label: "Stale",
              authMode: "subscription_cli",
              profileIsolation: "isolated_dir",
              profileDir: "/tmp/cx-stale",
              vaultSecretRef: null,
              endpointUrl: null,
              enabled: true,
              priority: 1,
              defaultModel: null,
              defaultEffort: null,
              createdAt: now,
              updatedAt: now,
              archivedAt: null,
            },
            status: {
              accountId: "cx-stale",
              authState: "ready",
              accountEmail: null,
              loginExpiresAt: null,
              quotaSnapshot: {
                windows: [],
                worstRemainingPercent: 55,
                status: "stale",
                resetsAt: null,
              },
              cooldownUntil: null,
              lastCheckedAt: now,
              hostCompatibility: "local_only",
            },
          },
          {
            account: {
              id: "cx-restricted",
              providerKind: "codex",
              label: "Restricted",
              authMode: "subscription_cli",
              profileIsolation: "isolated_dir",
              profileDir: "/tmp/cx-restricted",
              vaultSecretRef: null,
              endpointUrl: null,
              enabled: true,
              priority: 2,
              defaultModel: null,
              defaultEffort: null,
              createdAt: now,
              updatedAt: now,
              archivedAt: null,
            },
            status: {
              accountId: "cx-restricted",
              authState: "ready",
              accountEmail: null,
              loginExpiresAt: null,
              quotaSnapshot: {
                windows: [],
                worstRemainingPercent: null,
                status: "restricted",
                resetsAt: null,
                limitingWindowId: null,
                limitingRemainingPercent: null,
                limitingResetsAt: null,
                limitingUsedPercentAt: null,
                earliestResetsAt: null,
                authGeneration: 1,
              },
              cooldownUntil: null,
              lastCheckedAt: now,
              hostCompatibility: "local_only",
            },
          },
        ],
      },
      client,
    );
    const picker = await openPicker(trigger);
    const select = within(picker).getByLabelText("프로바이더 계정 선택");
    const options = within(select)
      .getAllByRole("option")
      .map((el) => el.textContent);
    expect(options).toContain("Paired (10%)");
    expect(options).toContain("Stale (오래됨)");
    expect(options).not.toContain("Stale (55%)");
    expect(options).toContain("Restricted (사용 제한)");
  });

  it("prioritizes limited status over stale legacy worstRemainingPercent in account select", async () => {
    const now = "2026-12-22T10:00:00.000Z";
    const client = createMockClient();
    const { trigger } = await setup(
      {
        initial: { provider: "codex", model: "gpt-6-nova", effort: null },
        accounts: [
          {
            account: {
              id: "cx-limited-stale-pct",
              providerKind: "codex",
              label: "LimitedLegacy",
              authMode: "subscription_cli",
              profileIsolation: "isolated_dir",
              profileDir: "/tmp/cx-limited",
              vaultSecretRef: null,
              endpointUrl: null,
              enabled: true,
              priority: 0,
              defaultModel: null,
              defaultEffort: null,
              createdAt: now,
              updatedAt: now,
              archivedAt: null,
            },
            status: {
              accountId: "cx-limited-stale-pct",
              authState: "ready",
              accountEmail: null,
              loginExpiresAt: null,
              quotaSnapshot: {
                windows: [],
                worstRemainingPercent: 80,
                status: "limited",
                resetsAt: null,
              },
              cooldownUntil: null,
              lastCheckedAt: now,
              hostCompatibility: "local_only",
            },
          },
          {
            account: {
              id: "cx-ok",
              providerKind: "codex",
              label: "Healthy",
              authMode: "subscription_cli",
              profileIsolation: "isolated_dir",
              profileDir: "/tmp/cx-ok",
              vaultSecretRef: null,
              endpointUrl: null,
              enabled: true,
              priority: 1,
              defaultModel: null,
              defaultEffort: null,
              createdAt: now,
              updatedAt: now,
              archivedAt: null,
            },
            status: {
              accountId: "cx-ok",
              authState: "ready",
              accountEmail: null,
              loginExpiresAt: null,
              quotaSnapshot: {
                windows: [],
                worstRemainingPercent: 70,
                status: "ok",
                resetsAt: null,
              },
              cooldownUntil: null,
              lastCheckedAt: now,
              hostCompatibility: "local_only",
            },
          },
        ],
      },
      client,
    );
    const picker = await openPicker(trigger);
    const select = within(picker).getByLabelText("프로바이더 계정 선택");
    const options = within(select)
      .getAllByRole("option")
      .map((el) => el.textContent);
    expect(options).toContain("LimitedLegacy (한도 도달)");
    expect(options).not.toContain("LimitedLegacy (80%)");
    expect(options).toContain("Healthy (70%)");
  });

  it("renders per-model speed section data-driven, updates composer pill, and resets on model switch", async () => {
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
    });
    const customProvider: ProviderInfo = {
      id: "unseen-speed-provider",
      displayName: "Unseen Speed",
      capabilities: {
        resume: false,
        steer: false,
        interrupt: false,
        approvals: false,
        userQuestions: false,
        subagents: false,
        rollback: false,
        fork: false,
        images: false,
        planMode: false,
        reasoningEffort: true,
        mcp: false,
        skills: false,
      },
      models: [
        {
          id: "speedy-1",
          label: "Speedy 1",
          efforts: ["low", "high"],
          defaultEffort: "low",
          serviceTiers: [
            { id: "standard", label: "Standard" },
            { id: "fast", label: "Fast", description: "2배 속도" },
            { id: "ultrafast", label: "Ultrafast", description: "가장 빠른 응답" },
          ],
        },
        {
          id: "steady-1",
          label: "Steady 1",
          efforts: ["low", "high"],
          defaultEffort: "low",
          serviceTiers: [],
        },
      ],
    };

    const onPick = vi.fn();
    const client = createMockClient();
    renderWithClient(
      <SpeedHarness
        provider={customProvider}
        initial={{
          provider: customProvider.id,
          model: "speedy-1",
          effort: "low",
          serviceTier: null,
        }}
        onPick={onPick}
      />,
      client,
      { withRouter: true },
    );

    const trigger = await screen.findByRole("button");
    expect(screen.queryByTestId("model-speed-suffix")).toBeNull();

    fireEvent.click(trigger);
    const picker = await screen.findByTestId("model-picker");
    const speedGroup = within(picker).getByRole("radiogroup", { name: "속도" });
    expect(within(speedGroup).getAllByText("보통")).toHaveLength(1);
    expect(within(speedGroup).getByText("빠름")).toBeTruthy();
    expect(within(speedGroup).getByText("2배 속도")).toBeTruthy();
    expect(within(speedGroup).getByText("초고속")).toBeTruthy();
    expect(within(speedGroup).getByText("가장 빠른 응답")).toBeTruthy();

    fireEvent.click(within(speedGroup).getByRole("radio", { name: /초고속/ }));
    await waitFor(() =>
      expect(screen.getByTestId("model-speed-suffix").textContent).toContain("초고속"),
    );

    fireEvent.click(trigger);
    const reopened = await screen.findByTestId("model-picker");
    fireEvent.click(within(reopened).getByText("Steady 1"));
    await waitFor(() => {
      expect(screen.queryByTestId("model-speed-suffix")).toBeNull();
    });
    expect(onPick).toHaveBeenLastCalledWith(
      expect.objectContaining({ model: "steady-1", serviceTier: null }),
    );
    expect(screen.queryByRole("radiogroup", { name: "속도" })).toBeNull();
    act(() => {
      useLocaleStore.getState().setLanguage("en");
    });
  });

  it("keeps the picker open for a speed-only model, focuses speed, and closes on Enter over the active speed", async () => {
    act(() => {
      useLocaleStore.getState().setLanguage("en");
    });
    const speedOnlyProvider: ProviderInfo = {
      id: "speed-only-provider",
      displayName: "Speed Only",
      capabilities: {
        resume: false,
        steer: false,
        interrupt: false,
        approvals: false,
        userQuestions: false,
        subagents: false,
        rollback: false,
        fork: false,
        images: false,
        planMode: false,
        reasoningEffort: false,
        mcp: false,
        skills: false,
      },
      models: [
        {
          id: "plain-1",
          label: "Plain 1",
          efforts: [],
          serviceTiers: [],
        },
        {
          id: "speed-only-1",
          label: "Speed Only 1",
          efforts: [],
          serviceTiers: [{ id: "fast", label: "Fast" }],
        },
      ],
    };

    const onPick = vi.fn();
    renderWithClient(
      <SpeedHarness
        provider={speedOnlyProvider}
        initial={{
          provider: speedOnlyProvider.id,
          model: "plain-1",
          effort: null,
          serviceTier: null,
        }}
        onPick={onPick}
      />,
      createMockClient(),
      { withRouter: true },
    );

    const trigger = await screen.findByRole("button");
    fireEvent.click(trigger);
    const picker = await screen.findByTestId("model-picker");
    fireEvent.click(within(picker).getByText("Speed Only 1"));

    expect(screen.getByTestId("model-picker")).toBeTruthy();
    const speedGroup = within(picker).getByRole("radiogroup", { name: "Speed" });
    const standardRadio = within(speedGroup).getByRole("radio", {
      name: "Standard",
    }) as HTMLInputElement;
    expect(standardRadio.checked).toBe(true);
    await waitFor(() => expect(document.activeElement).toBe(standardRadio));

    fireEvent.keyDown(standardRadio, { key: "Enter" });
    await waitFor(() => expect(screen.queryByTestId("model-picker")).toBeNull());
    expect(onPick).toHaveBeenLastCalledWith(
      expect.objectContaining({ model: "speed-only-1", serviceTier: null }),
    );
  });

  it("connects custom model add, search, and hide controls to ModelPicker", async () => {
    const base = createMockClient();
    const snapshot = await base.getSnapshot();
    const alpha = providers.find((p) => p.id === "claude") as ProviderInfo;
    const client = {
      ...base,
      getSnapshot: async () => ({
        ...snapshot,
        settings: { ...snapshot.settings, models: { favorites: [], hidden: {}, custom: {} } },
        runner: { ...snapshot.runner, providers: [alpha] },
      }),
      updateSettings: async (patch: Parameters<typeof base.updateSettings>[0]) => {
        const nextHidden: Record<string, string[]> = { ...snapshot.settings.models.hidden };
        for (const [key, value] of Object.entries(patch.models?.hidden ?? {})) {
          if (value !== undefined) nextHidden[key] = value;
        }
        const nextCustom = { ...snapshot.settings.models.custom };
        for (const [key, value] of Object.entries(patch.models?.custom ?? {})) {
          if (value !== undefined) nextCustom[key] = value;
        }
        return {
          ...snapshot.settings,
          models: {
            favorites: patch.models?.favorites ?? [],
            hidden: nextHidden,
            custom: nextCustom,
          },
        };
      },
    };
    const { queryClient } = renderWithClient(
      <>
        <CustomModelSettings />
        <ModelVisibilitySettings />
        <Harness initial={{ provider: alpha.id, accountId: "acc-2", model: null, effort: null }} />
      </>,
      client,
      { withRouter: true },
    );
    await waitFor(() => expect(screen.getByTestId(`custom-models-${alpha.id}`)).toBeTruthy());
    act(() => {
      queryClient.setQueryData(providerAccountsKey, {
        accounts: [],
        hostKind: "local_mac",
        isBOff: false,
        loginSessionSupported: true,
      });
    });

    fireEvent.change(screen.getByLabelText(`${alpha.displayName} custom model id`), {
      target: { value: "m-custom" },
    });
    fireEvent.change(screen.getByLabelText(`${alpha.displayName} custom model label`), {
      target: { value: "Custom Model X" },
    });
    fireEvent.click(
      within(screen.getByTestId(`custom-models-${alpha.id}`)).getByRole("button", { name: "Add" }),
    );
    await waitFor(() =>
      expect(screen.getByTestId(`model-visibility-${alpha.id}`).textContent).toContain(
        "Custom Model X",
      ),
    );

    fireEvent.change(screen.getByTestId("model-visibility-search"), {
      target: { value: "custom model x" },
    });
    const vis = screen.getByTestId(`model-visibility-${alpha.id}`);
    fireEvent.click(within(vis).getByRole("button", { name: "Show Custom Model X in the picker" }));

    fireEvent.click(screen.getByRole("button", { name: /^Provider and model/ }));
    const picker = await screen.findByTestId("model-picker");
    expect(within(picker).queryByText("Custom Model X")).toBeNull();
    fireEvent.click(within(picker).getByRole("option", { name: /Show 1 hidden model/ }));
    expect(within(picker).getByText("Custom Model X")).toBeTruthy();
  });

  it("switches provider cleanly instead of pairing another provider account after rail tab switch", async () => {
    const base = createMockClient();
    const now = "2026-12-29T00:00:00.000Z";
    const mkAccount = (id: string, providerKind: string, label: string, priority: number) => ({
      account: {
        id,
        providerKind,
        label,
        defaultDisplayNumber: priority,
        displayAlias: label,
        authGeneration: 1,
        authMode: "subscription_cli" as const,
        profileIsolation: "isolated_dir" as const,
        profileDir: null,
        vaultSecretRef: null,
        endpointUrl: null,
        enabled: true,
        priority,
        defaultModel: null,
        defaultEffort: null,
        createdAt: now,
        updatedAt: now,
        archivedAt: null,
      },
      status: {
        accountId: id,
        authState: "ready" as const,
        verificationState: "verified" as const,
        isolationStatus: "isolated_verified" as const,
        identitySource: "official_cli" as const,
        identitySubject: id,
        identityOrg: null,
        authGeneration: 1,
        failureClass: null,
        recheckBackoff: null,
        usage: null,
        accountEmail: null,
        loginExpiresAt: null,
        quotaSnapshot: {
          windows: [],
          worstRemainingPercent: 80,
          status: "ok" as const,
          resetsAt: null,
        },
        cooldownUntil: null,
        lastCheckedAt: now,
        hostCompatibility: "local_and_cloud" as const,
        errorMessage: null,
      },
    });
    const accounts = [
      mkAccount("claude-1", "claude", "Claude One", 1),
      mkAccount("codex-1", "codex", "Codex One", 1),
      mkAccount("codex-2", "codex", "Codex Two", 2),
    ];
    const { trigger, onPick } = await setup(
      {
        initial: { provider: "claude", model: "sonnet", effort: null, accountId: "claude-1" },
        accounts,
      },
      base,
    );
    const picker = await openPicker(trigger);
    expect(trigger.textContent).toContain("Claude One");
    fireEvent.click(within(picker).getByRole("button", { name: /^Codex/ }));

    const accountSelect = within(picker).getByLabelText(
      "프로바이더 계정 선택",
    ) as HTMLSelectElement;
    expect(accountSelect.value).toBe("");
    expect(within(accountSelect).queryByText("Claude One")).toBeNull();
    expect(trigger.textContent).toContain("Claude One");

    fireEvent.change(accountSelect, { target: { value: "codex-2" } });
    expect(onPick).toHaveBeenCalledWith({
      provider: "codex",
      accountId: "codex-2",
      model: null,
      effort: null,
    });
  });
});
