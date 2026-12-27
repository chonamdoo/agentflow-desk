import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import type { ModelChoice } from "@/components/composer/model-picker/logic";
import {
  ModelPicker,
  type ModelPickerProps,
} from "@/components/composer/model-picker/model-picker";
import { createMockClient } from "@/lib/api/mock";
import { providers } from "@/lib/api/mock/fixtures/world";
import { snapshotKey } from "@/lib/queries";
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
    const now = "2026-12-22T10:00:00.000Z";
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
                resetsAt: "2026-12-22T23:00:00.000Z",
                limitingWindowId: "weekly",
                limitingRemainingPercent: 10,
                limitingResetsAt: "2026-12-22T23:00:00.000Z",
                limitingUsedPercentAt: now,
                earliestResetsAt: "2026-12-22T18:00:00.000Z",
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
    expect(options).toContain("Stale");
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
});
