import type { ProviderAccountsListResponse, ProviderAccountWithStatus } from "@codeden/contracts";
import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ModelPicker } from "@/components/composer/model-picker/model-picker";
import { ProviderAccountsSettings } from "@/components/settings/provider-accounts";
import {
  directionParticle,
  earliestAccountReset,
  hasNoUsableAccount,
  isAccountRotatable,
  isAccountUsable,
} from "@/lib/account-rotation";
import { ApiRequestError } from "@/lib/api";
import type { Fetcher } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import {
  type AccountFailoverPatchInput,
  createHttpProviderAccountsApi,
  createMockProviderAccountsApi,
  decodeFailoverSettings,
} from "@/lib/api/provider-accounts-api";
import { NewSessionPage } from "@/routes/new-session";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { useNewSessionStore } from "@/stores/new-session";
import { renderWithClient } from "./utils";

const NOW = "2026-12-28T00:00:00.000Z";
const FOURTH = "fourth_cli";
const SUPPORTED = {
  officialLogin: true,
  identityVerification: true,
  isolatedMultiProfile: true,
  individualLogout: true,
  concurrentMultiAccount: true,
  perAccountUsageSource: true,
  latestVersionCheck: false,
  optInAutoUpdate: false,
};
const PHONE_STARTED = "휴대폰에서 시작한 일은 자동으로 전환하지 않아요. 한도가 차면 멈춰요.";
const ON_COMPUTER = "나머지는 컴퓨터에서 바꿀 수 있어요.";

function account(
  id: string,
  providerKind: string,
  status: Partial<ProviderAccountWithStatus["status"]> = {},
  enabled = true,
): ProviderAccountWithStatus {
  return {
    account: {
      id,
      providerKind,
      label: id,
      displayAlias: id,
      authMode: "subscription_cli",
      profileIsolation: "isolated_dir",
      profileDir: `/tmp/synthetic/${id}`,
      vaultSecretRef: null,
      endpointUrl: null,
      enabled,
      priority: 0,
      defaultModel: null,
      defaultEffort: null,
      createdAt: NOW,
      updatedAt: NOW,
      archivedAt: null,
    },
    status: {
      accountId: id,
      authState: "ready",
      verificationState: "verified",
      isolationStatus: "isolated_verified",
      failureClass: null,
      accountEmail: null,
      loginExpiresAt: null,
      quotaSnapshot: { windows: [], worstRemainingPercent: 60, status: "ok", resetsAt: null },
      cooldownUntil: null,
      lastCheckedAt: NOW,
      hostCompatibility: "local_and_cloud",
      ...status,
    },
  };
}

const stopped = (id: string, provider: string) =>
  account(id, provider, { failureClass: "billing_inactive" });
const unverified = (id: string, provider: string) =>
  account(id, provider, { authState: "unknown", verificationState: "unverified" });
const limited = (id: string, provider: string, limitingResetsAt: string | null) =>
  account(id, provider, {
    quotaSnapshot: {
      windows: [],
      worstRemainingPercent: 0,
      status: "limited",
      resetsAt: "2099-01-01T00:00:00.000Z",
      limitingWindowId: "seven_day",
      limitingRemainingPercent: 0,
      limitingResetsAt,
      limitingUsedPercentAt: NOW,
    },
  });

function setup(
  accounts: ProviderAccountWithStatus[],
  opts: {
    capabilities?: ProviderAccountsListResponse["accountCapabilitiesByProvider"];
    policy?: AccountFailoverPatchInput;
    mode?: string;
  } = {},
) {
  const base = createMockClient();
  const provider = accounts[0]?.account.providerKind ?? FOURTH;
  const api = createMockProviderAccountsApi();
  const ready = opts.policy
    ? api.updateAccountFailover(provider, opts.policy)
    : Promise.resolve(null);
  const update = vi.fn(api.updateAccountFailover);
  const client = {
    ...base,
    providerAccounts: {
      ...base.providerAccounts,
      list: async (): Promise<ProviderAccountsListResponse> => ({
        accounts,
        hostKind: "local_mac",
        isBOff: false,
        accountCapabilitiesByProvider: opts.capabilities ?? { [provider]: SUPPORTED },
      }),
      getFailoverSettings: async () => {
        await ready;
        return api.getFailoverSettings();
      },
      updateAccountFailover: update,
    },
    diagnostics: {
      ...base.diagnostics,
      getRealtimeAuthContext: async () => ({ mode: opts.mode ?? "loopback" }),
    },
  };
  renderWithClient(<ProviderAccountsSettings />, client, { withRouter: true });
  return { client, update, provider };
}

const toggleOf = (provider: string) =>
  screen.findByTestId<HTMLButtonElement>(`owner-auto-rotate-toggle-${provider}`);

beforeEach(() => {
  localStorage.clear();
  useLocaleStore.setState({ language: "ko" });
  useConnectionStore.setState({ viewOnly: false, disconnected: false, draftScope: null });
  useNewSessionStore.setState({ drafts: {}, firstMessages: {} });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("owner auto-rotate settings", () => {
  it("turns on for a provider this app does not know, then picks and clears the early threshold", async () => {
    const { update } = setup([account("a1", FOURTH), account("a2", FOURTH)]);
    const toggle = await toggleOf(FOURTH);
    await waitFor(() => expect(toggle.disabled).toBe(false));
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    expect(screen.queryByTestId(`proactive-switch-${FOURTH}`)).toBeNull();
    expect(screen.queryByText(PHONE_STARTED)).toBeNull();

    fireEvent.click(toggle);
    const picker = await screen.findByTestId(`proactive-switch-${FOURTH}`);
    expect(update).toHaveBeenLastCalledWith(FOURTH, { ownerAutoRotate: true });
    const option = (name: string) => within(picker).getByRole("button", { name });
    expect(option("0% 도달 시").getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(option("잔여 15%"));
    await waitFor(() => expect(option("잔여 15%").getAttribute("aria-pressed")).toBe("true"));
    expect(update).toHaveBeenLastCalledWith(FOURTH, { proactiveSwitchRemainingPct: 15 });
    fireEvent.click(option("0% 도달 시"));
    await waitFor(() => expect(option("0% 도달 시").getAttribute("aria-pressed")).toBe("true"));
    expect(update).toHaveBeenLastCalledWith(FOURTH, { proactiveSwitchRemainingPct: null });
  });

  it("offers the card only where the server says several accounts work", async () => {
    setup([account("a1", FOURTH), account("b1", "claude")], {
      capabilities: { [FOURTH]: SUPPORTED, claude: { ...SUPPORTED, isolatedMultiProfile: false } },
    });
    await toggleOf(FOURTH);
    expect(screen.getByTestId("provider-account-row-b1")).toBeTruthy();
    expect(screen.queryByTestId("owner-auto-rotate-claude")).toBeNull();
  });

  it("keeps the saved value and says so when saving fails", async () => {
    const { update } = setup([account("a1", FOURTH)]);
    update.mockRejectedValue(new ApiRequestError(500, "internal", "boom"));
    const toggle = await toggleOf(FOURTH);
    await waitFor(() => expect(toggle.disabled).toBe(false));
    fireEvent.click(toggle);
    expect((await screen.findByRole("alert")).textContent).toContain("저장하지 못했어요");
    expect(toggle.getAttribute("aria-checked")).toBe("false");
  });

  it("locks after the server refuses a caller that is not the owner", async () => {
    const { update } = setup([account("a1", FOURTH)]);
    update.mockRejectedValue(new ApiRequestError(403, "owner_required", "no"));
    const toggle = await toggleOf(FOURTH);
    await waitFor(() => expect(toggle.disabled).toBe(false));
    fireEvent.click(toggle);
    await screen.findByText("소유자만 바꿀 수 있어요. 여기서는 볼 수만 있어요.");
    expect(toggle.disabled).toBe(true);
  });

  it.each([
    { name: "a remote phone", mode: "tailscale", viewOnly: false },
    { name: "a view-only device", mode: "loopback", viewOnly: true },
  ])("shows the owner's values to $name without sending a change", async ({ mode, viewOnly }) => {
    useConnectionStore.setState({ viewOnly });
    const { update } = setup([account("a1", FOURTH), account("a2", FOURTH)], {
      mode,
      policy: { ownerAutoRotate: true, proactiveSwitchRemainingPct: 30 },
    });
    await screen.findByText(PHONE_STARTED);
    expect(screen.getByText(ON_COMPUTER)).toBeTruthy();
    const toggle = await toggleOf(FOURTH);
    expect(toggle.getAttribute("aria-checked")).toBe("true");
    const saved = screen.getByRole<HTMLButtonElement>("button", { name: "잔여 30%" });
    expect(saved.getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(toggle);
    fireEvent.click(screen.getByRole("button", { name: "잔여 10%" }));
    expect(toggle.disabled && saved.disabled).toBe(true);
    expect(update).not.toHaveBeenCalled();
  });

  it("sends only the changed owner fields and reads back what the server saved", async () => {
    const saved = {
      providers: {
        accountFailover: {
          [FOURTH]: { ownerAutoRotate: true, proactiveSwitchRemainingPct: 20 },
          claude: { autoSwitchOnLimit: true, proactiveSwitchRemainingPct: 80 },
        },
      },
    };
    const call = vi.fn(async (_method, _path, _body, parse) => parse(saved));
    const api = createHttpProviderAccountsApi({ call } as unknown as Fetcher);
    const state = await api.updateAccountFailover(FOURTH, { proactiveSwitchRemainingPct: 20 });
    expect(call.mock.calls[0]?.slice(0, 3)).toEqual([
      "PATCH",
      "/settings",
      { providers: { accountFailover: { [FOURTH]: { proactiveSwitchRemainingPct: 20 } } } },
    ]);
    expect(state).toEqual(decodeFailoverSettings(saved));
    expect(state.accountFailover[FOURTH]).toMatchObject(
      saved.providers.accountFailover[FOURTH] ?? {},
    );
    expect(state.accountFailover.claude).toMatchObject({
      ownerAutoRotate: false,
      proactiveSwitchRemainingPct: null,
    });
  });
});

describe("accounts whose payment stopped", () => {
  const BLOCKED = "결제가 멈춰 쓸 수 없어요";
  const EXCLUDED = "자동 전환에서 제외됨";
  const CONTINUES = "자동 전환에서 제외됨 · 남은 계정으로 이어서 진행돼요";
  const withKey = (id: string): ProviderAccountWithStatus => {
    const item = account(id, "agy");
    return { ...item, account: { ...item.account, authMode: "api_key" } };
  };
  const row = () => screen.findByTestId("provider-account-row-stopped");
  const danger = (provider: string) => screen.queryByTestId(`no-usable-account-${provider}`);

  it.each([
    { name: "off, verified sibling", on: false, spare: account("spare", "agy"), copy: BLOCKED },
    { name: "on, verified sibling", on: true, spare: account("spare", "agy"), copy: CONTINUES },
    { name: "on, unverified sibling", on: true, spare: unverified("spare", "agy"), copy: EXCLUDED },
    { name: "on, API key sibling", on: true, spare: withKey("spare"), copy: EXCLUDED },
    { name: "on, no sibling", on: true, spare: null, copy: BLOCKED },
    {
      name: "on, sibling outside the saved backups",
      on: true,
      spare: account("spare", "agy"),
      backups: ["other"],
      copy: EXCLUDED,
    },
    {
      name: "on, but the service cannot switch",
      on: true,
      spare: account("spare", "agy"),
      capabilities: {},
      copy: BLOCKED,
    },
  ])("says what happens next: $name", async ({ on, spare, copy, backups, capabilities }) => {
    setup([stopped("stopped", "agy"), ...(spare ? [spare] : [])], {
      capabilities,
      policy: { ownerAutoRotate: on, backupAccountIds: backups },
    });
    const line = await within(await row()).findByText(/^(결제가 멈춰|자동 전환에서)/);
    await waitFor(() => expect(line.textContent).toBe(copy));
    const badge = within(await row()).getByText("결제 중단");
    expect(danger("agy") === null).toBe(spare !== null);
    expect(badge.className.includes("--failed")).toBe(spare === null);
  });

  it("only counts accounts the server would switch to", () => {
    const ready = account("ok", FOURTH);
    expect(isAccountRotatable(ready)).toBe(true);
    const over = (part: Partial<ProviderAccountWithStatus["account"]>) => ({
      ...ready,
      account: { ...ready.account, ...part },
    });
    for (const item of [
      unverified("u", FOURTH),
      stopped("s", FOURTH),
      limited("l", FOURTH, "2099-01-02T00:00:00.000Z"),
      account("shared", FOURTH, { isolationStatus: "host_shared" }),
      over({ profileIsolation: "host_default" }),
      over({ authMode: "api_key" }),
      over({ enabled: false }),
      over({ archivedAt: NOW }),
    ])
      expect(isAccountRotatable(item)).toBe(false);
  });

  it("counts working unverified accounts and names the soonest limiting reset", () => {
    const soon = "2099-01-02T00:00:00.000Z";
    const late = "2099-01-05T00:00:00.000Z";
    const exhausted = [
      stopped("s", FOURTH),
      limited("late", FOURTH, late),
      limited("soon", FOURTH, soon),
    ];
    expect(isAccountUsable(unverified("u", FOURTH))).toBe(true);
    expect(hasNoUsableAccount([unverified("u", FOURTH)])).toBe(false);
    expect(hasNoUsableAccount([...exhausted, unverified("u", FOURTH)])).toBe(false);
    expect(hasNoUsableAccount([...exhausted, account("off", FOURTH, {}, false)])).toBe(true);
    expect(earliestAccountReset(exhausted)).toBe(soon);
    expect(earliestAccountReset([stopped("s", FOURTH)])).toBeNull();
    const [first] = exhausted.slice(2);
    if (!first) throw new Error("Missing limited account");
    const archived = { ...first, account: { ...first.account, archivedAt: NOW } };
    expect(earliestAccountReset([archived, limited("late", FOURTH, late)])).toBe(late);
    expect(earliestAccountReset([limited("unknown", FOURTH, null)])).toBeNull();
  });

  it("leaves the account out of the new conversation picker", async () => {
    const client = createMockClient();
    const model = { id: "m1", displayName: "M1", efforts: [], isDefault: true };
    const base = (await client.getSnapshot()).runner.providers[0];
    if (!base) throw new Error("Missing provider in mock snapshot");
    renderWithClient(
      <ModelPicker
        providers={[{ ...base, id: FOURTH, displayName: "Fourth", models: [model as never] }]}
        accounts={[account("a1", FOURTH), account("a2", FOURTH), stopped("stopped", FOURTH)]}
        value={{ provider: FOURTH, model: "m1", effort: null }}
        onChange={() => {}}
      />,
      client,
      { withRouter: true },
    );
    fireEvent.click(await screen.findByRole("button", { name: /Fourth/ }));
    const options = [...(await screen.findByRole("combobox", { name: /계정/ })).children];
    expect(options.map((o) => (o as HTMLOptionElement).value)).toEqual(["", "a1", "a2"]);
  });

  it("lets go of a chosen account once its payment stops", async () => {
    const client = createMockClient();
    let served = [account("a1", "claude"), account("a2", "claude")];
    client.providerAccounts.list = async () => ({
      accounts: served,
      hostKind: "local_mac",
      isBOff: false,
    });
    const evaluate = vi.fn(async (_selection: { accountId?: string }) => ({ allowed: true }));
    Object.assign(client, { sessionPolicy: { ...client.sessionPolicy, evaluate } });
    const sent = () => evaluate.mock.lastCall?.[0].accountId;
    useNewSessionStore
      .getState()
      .setChoice("p-storefront", { provider: "claude", accountId: "a1" });
    const { queryClient } = renderWithClient(<NewSessionPage projectId="p-storefront" />, client, {
      withRouter: true,
    });
    await screen.findByTestId("new-session");
    await waitFor(() => expect(sent()).toBe("a1"));
    served = [stopped("a1", "claude"), account("a2", "claude")];
    await queryClient.invalidateQueries({ queryKey: ["provider-accounts"] });
    await waitFor(() => expect(sent()).toBeUndefined());
  });
});

it("picks the particle that fits the account name", () => {
  const read = ["회사 계정", "학교", "서울", "Team", "계정 1", "계정 3", "계정 6", ""];
  expect(read.map(directionParticle)).toEqual([
    "으로",
    "로",
    "로",
    "로",
    "로",
    "으로",
    "으로",
    "로",
  ]);
});
