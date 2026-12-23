import {
  CAPABILITIES_SCHEMA,
  type ItemOf,
  type ProviderAccountWithStatus,
  type ProviderLimitReachedPayload,
} from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ErrorCard } from "@/components/thread/cards/simple-cards";
import { providerAccountsKey } from "@/lib/api/provider-accounts-api";
import { sessionRecordKey, snapshotKey } from "@/lib/queries";
import { emptyTranscript } from "@/lib/transcript/reducer";
import { limitOutlook, limitResetLabel } from "@/lib/usage-limit";
import { useLocaleStore } from "@/stores/locale";
import { useSessionLimitsStore } from "@/stores/session-limits";
import { useTranscriptsStore } from "@/stores/transcripts";

const live = vi.hoisted(() => ({
  switchAccount: vi.fn(),
  getSessions: vi.fn(),
  send: vi.fn(),
  navigate: vi.fn(),
  autoRetry: true,
  role: "agent",
  provider: "claude",
  accountId: "a1" as string | null,
  multiAccount: true,
  accounts: [] as unknown[],
}));

vi.mock("@/lib/api", () => ({
  useClient: () => ({
    setSessionAccount: live.switchAccount,
    getSessions: live.getSessions,
    sendMessage: live.send,
    providerAccounts: { list: async () => ({ accounts: live.accounts }) },
  }),
}));
vi.mock("@tanstack/react-router", () => ({
  useNavigate: () => live.navigate,
  Link: ({ children }: { children: ReactNode }) => <a href="/settings/general">{children}</a>,
}));
vi.mock("@/lib/capabilities", async (original) => ({
  ...(await original<typeof import("@/lib/capabilities")>()),
  useCapabilities: () => ({
    schema: CAPABILITIES_SCHEMA,
    items: {
      "providers.multi_account_login": { state: live.multiAccount ? "available" : "disabled" },
    },
  }),
}));
vi.mock("sonner", () => ({ toast: { error: vi.fn(), success: vi.fn() } }));
vi.mock("@/lib/queries", async (original) => ({
  ...(await original<typeof import("@/lib/queries")>()),
  useProjectArchived: () => false,
  useSetupStatus: () => ({ data: undefined }),
  useSnapshotData: () => live.autoRetry,
  useEnabledProviders: () => [
    { id: "claude", displayName: "Claude" },
    { id: "codex", displayName: "Codex" },
    { id: "agy", displayName: "AGY" },
    { id: "acme", displayName: "Acme" },
  ],
  useSession: () => ({
    id: "s1",
    provider: live.provider,
    role: live.role,
    status: "idle",
    projectId: "p1",
    accountId: live.accountId,
  }),
}));

const account = (
  id: string,
  label: string,
  quota: Record<string, unknown>,
  overrides: { provider?: string; verificationState?: string; identitySource?: string } = {},
) =>
  ({
    account: {
      id,
      label,
      providerKind: overrides.provider ?? "claude",
      authMode: "subscription_cli",
      enabled: true,
      archivedAt: null,
      priority: 0,
    },
    status: {
      authState: "ready",
      verificationState: overrides.verificationState ?? "verified",
      identitySource: overrides.identitySource ?? "official_cli",
      quotaSnapshot: { status: "ok", resetsAt: null, worstRemainingPercent: null, ...quota },
    },
  }) as unknown as ProviderAccountWithStatus;

const inHours = (hours: number) => new Date(Date.now() + hours * 3_600_000).toISOString();
const limited = () => ({
  status: "limited",
  limitingWindowId: "five_hour",
  limitingRemainingPercent: 0,
  limitingResetsAt: inHours(2),
});
const item = {
  id: "e1",
  kind: "error",
  error: { code: "usage_limit_reached", message: "raw limit text", retryable: false },
} as ItemOf<"error">;
const reached = (resetsAt: string | null): ProviderLimitReachedPayload => ({
  sessionId: "s1",
  projectId: "p1",
  provider: "claude",
  message: "raw limit text",
  resetsAt,
  accountId: "a1",
});

function setTurns(turnIds: string[], text = "안내문을 써 주세요") {
  const transcript = emptyTranscript("s1");
  transcript.rootThreadId = "r";
  transcript.threads.r = { ...transcript.threads.r, id: "r", turnIds } as never;
  for (const id of turnIds) {
    transcript.turns[id] = {
      id,
      threadId: "r",
      status: "failed",
      startedAt: null,
      completedAt: null,
      error: { code: "usage_limit_reached", message: "" },
      kind: null,
    } as never;
  }
  const last = turnIds.at(-1) ?? "";
  transcript.items.u1 = {
    item: { id: "u1", kind: "user_message", status: "completed", input: { text, attachments: [] } },
    turnId: last,
    threadId: "r",
  };
  useTranscriptsStore.setState({ byId: { s1: transcript } });
}

let queries: QueryClient;
function show(latest: boolean | string = true) {
  queries = new QueryClient();
  queries.setQueryData(providerAccountsKey, { accounts: live.accounts });
  queries.setQueryData(snapshotKey, {
    sessions: [{ id: "s1", title: "earlier", updatedAt: "2026-12-23T00:00:00Z" }],
  });
  render(
    <QueryClientProvider client={queries}>
      <ErrorCard item={item} sessionId="s1" retryTurnId={latest === true ? "t1" : latest || null} />
    </QueryClientProvider>,
  );
}
const outlook = () => screen.getByTestId("usage-limit-outlook").textContent ?? "";

beforeEach(() => {
  vi.clearAllMocks();
  useLocaleStore.setState({ language: "ko" });
  useSessionLimitsStore.getState().clear();
  useTranscriptsStore.setState({ byId: {} });
  live.autoRetry = true;
  live.role = "agent";
  live.provider = "claude";
  live.accountId = "a1";
  live.multiAccount = true;
  live.accounts = [
    account("a1", "계정 1", limited()),
    account("a2", "계정 2", { limitingWindowId: "weekly", limitingRemainingPercent: 41 }),
    account("a3", "계정 3", {}),
    account("a4", "로그인 필요", {}, { verificationState: "needs_login" }),
    account("a5", "모름", {}, { verificationState: "unverified" }),
    account("a6", "다 쓴 계정", limited()),
    account("a7", "확인한 적 없음", {}, { identitySource: "none" }),
    account("b1", "다른 도구", {}, { provider: "codex" }),
  ];
});
afterEach(cleanup);

describe("usage limit card", () => {
  it("promises to continue only when the server scheduled it", () => {
    useSessionLimitsStore.getState().record(reached(inHours(2)), { autoRetry: true, turnId: "t1" });
    show();
    expect(screen.getByText("Claude · 계정 1의 5시간 한도가 찼어요")).toBeTruthy();
    expect(outlook()).toContain("AgentFlow를 켜 두면 보통 한도가 풀린 뒤 이 대화를 이어서 해요");
    expect(screen.queryByRole("button", { name: "다시 시도하기" })).toBeNull();
    expect(screen.queryByText(/기다리기/)).toBeNull();
  });

  it("does not promise it when the setting was off as the conversation stopped", () => {
    useSessionLimitsStore
      .getState()
      .record(reached(inHours(2)), { autoRetry: false, turnId: "t1" });
    show();
    expect(outlook()).toContain("이미 멈춘 대화는 이어지지 않아요");
    expect(outlook()).not.toContain("켜 두면");
  });

  it("does not promise it after a reload, when the setting is off, or after a fourth limit", () => {
    show();
    expect(outlook()).toContain("그때 대화가 이어지지 않으면");
    cleanup();

    live.autoRetry = false;
    useSessionLimitsStore.getState().record(reached(inHours(2)), { autoRetry: true, turnId: "t1" });
    show();
    expect(outlook()).toContain("이미 멈춘 대화는 이어지지 않아요");
    cleanup();

    live.autoRetry = true;
    setTurns(["t1", "t2", "t3", "t4"]);
    show();
    expect(outlook()).toContain("이미 멈춘 대화는 이어지지 않아요");
  });

  it("says so when the reset time is unknown and lets the user try again", async () => {
    useSessionLimitsStore.getState().record(reached(null), { autoRetry: true, turnId: "t1" });
    show();
    expect(outlook()).toBe("언제 다시 쓸 수 있는지 알 수 없어요. 나중에 직접 다시 보내 주세요.");
    live.send.mockResolvedValue({});
    fireEvent.click(screen.getByRole("button", { name: "다시 시도하기" }));
    await waitFor(() => expect(live.send).toHaveBeenCalledTimes(1));
  });

  it("offers only verified accounts of the same provider and opens the new session the server made", async () => {
    const created = { id: "s2", accountId: "a3" };
    live.switchAccount.mockResolvedValue(created);
    show();
    const choices = screen.getByRole("group", { name: "새 대화에 쓸 계정" });
    expect([...choices.querySelectorAll("button")].map((b) => b.textContent)).toEqual([
      "Claude · 계정 2주간 41% 남음",
      "Claude · 계정 3한도 정보 없음",
    ]);
    fireEvent.click(screen.getByRole("button", { name: /계정 3/ }));
    fireEvent.click(screen.getByRole("button", { name: "새 대화 시작하기" }));
    await waitFor(() => expect(live.navigate).toHaveBeenCalled());
    expect(live.switchAccount).toHaveBeenCalledExactlyOnceWith("s1", "a3");
    expect(live.navigate).toHaveBeenCalledWith({
      to: "/sessions/$sessionId",
      params: { sessionId: "s2" },
    });
    expect(live.send).not.toHaveBeenCalled();
    expect(queries.getQueryData(snapshotKey)).toMatchObject({
      sessions: [created, { id: "s1", title: "earlier" }],
    });
    expect(queries.getQueryData(sessionRecordKey("s2"))).toEqual(created);
  });

  it.each([
    ["claude", "Claude", "live"],
    ["codex", "Codex", "live"],
    ["acme", "Acme", "live"],
    ["acme", "Acme", "reloaded"],
  ])(
    "changes the account of the same %s conversation while multi-account login is off (%s, %s)",
    async (provider, name, state) => {
      live.multiAccount = false;
      live.provider = provider;
      live.accounts = [
        account("a1", "계정 1", limited(), { provider }),
        account("a2", "계정 2", {}, { provider }),
      ];
      setTurns(["t1"]);
      const updated = { id: "s1", accountId: "a2", updatedAt: "2026-12-23T00:00:01Z" };
      live.switchAccount.mockResolvedValue(updated);
      live.getSessions.mockResolvedValue([updated]);
      if (state === "live") {
        useSessionLimitsStore
          .getState()
          .record(
            { ...reached(inHours(2)), provider },
            { autoRetry: false, turnId: "t1", sessionAccountId: "a1" },
          );
      }
      show();
      expect(screen.queryByRole("button", { name: "새 대화 시작하기" })).toBeNull();
      expect(screen.getByRole("group", { name: "이 대화에서 쓸 계정" })).toBeTruthy();
      fireEvent.click(screen.getByRole("button", { name: "이 계정으로 바꾸기" }));
      await waitFor(() => expect(toast.success).toHaveBeenCalled());
      expect(live.switchAccount).toHaveBeenCalledExactlyOnceWith("s1", "a2");
      expect(live.navigate).not.toHaveBeenCalled();
      expect(live.send).not.toHaveBeenCalled();
      expect(queries.getQueryData(snapshotKey)).toMatchObject({ sessions: [updated] });
      cleanup();

      live.accountId = "a2";
      show();
      expect(
        screen.getByText(
          state === "live"
            ? `${name} · 계정 1의 5시간 한도가 찼어요`
            : `${name}의 사용 한도가 찼어요`,
        ),
      ).toBeTruthy();
      expect(outlook()).toBe(
        `이 대화의 계정을 바꿨어요: ${name} · 계정 2. 멈춘 요청은 직접 다시 보내 주세요.`,
      );
      expect(screen.queryByRole("button", { name: "이 계정으로 바꾸기" })).toBeNull();
      live.send.mockResolvedValue({});
      fireEvent.click(screen.getByRole("button", { name: "다시 시도하기" }));
      await waitFor(() => expect(live.send).toHaveBeenCalledTimes(1));
    },
  );

  it("tells that a scheduled conversation goes on with the new account", () => {
    live.multiAccount = false;
    useSessionLimitsStore
      .getState()
      .record(reached(inHours(2)), { autoRetry: true, turnId: "t1", sessionAccountId: "a1" });
    live.accountId = "a3";
    show();
    expect(outlook()).toContain("보내지 않으면 보통 한도가 풀린 뒤 바꾼 계정으로 이어서 해요");
  });

  it.each([null, "default:claude"])(
    "does not call a conversation without a chosen account (%s) switched",
    (chosen) => {
      live.multiAccount = false;
      live.accountId = chosen;
      useSessionLimitsStore
        .getState()
        .record(reached(inHours(2)), { autoRetry: true, turnId: "t1", sessionAccountId: chosen });
      show();
      expect(screen.getByText("Claude · 계정 1의 5시간 한도가 찼어요")).toBeTruthy();
      expect(outlook()).toContain("이 대화를 이어서 해요");
      expect(screen.getByRole("button", { name: "이 계정으로 바꾸기" })).toBeTruthy();
      cleanup();

      live.accountId = "a1";
      show();
      expect(outlook()).not.toContain("바꿨어요");
    },
  );

  it("does not send while the account change is unconfirmed", async () => {
    live.multiAccount = false;
    live.switchAccount.mockImplementation(async () => {
      live.accountId = "a2";
      return { id: "s1", accountId: "a2" };
    });
    live.getSessions.mockRejectedValue(new Error("offline"));
    setTurns(["t1"]);
    useSessionLimitsStore
      .getState()
      .record(reached(inHours(2)), { autoRetry: false, turnId: "t1", sessionAccountId: "a1" });
    show();
    fireEvent.click(screen.getByRole("button", { name: "이 계정으로 바꾸기" }));
    const unconfirmed = "계정이 바뀌었는지 확인하지 못했어요. 입력창 위에서 다시 확인해 주세요.";
    await waitFor(() =>
      expect(toast.error).toHaveBeenCalledExactlyOnceWith(unconfirmed, { description: "offline" }),
    );
    await waitFor(() => expect(outlook()).toBe(unconfirmed));
    expect(screen.queryByRole("button", { name: "다시 시도하기" })).toBeNull();
    expect(screen.queryByRole("button", { name: "이 계정으로 바꾸기" })).toBeNull();

    act(() => queries.setQueryData(["session-account-unconfirmed", "s1"], false));
    expect(await screen.findByRole("button", { name: "다시 시도하기" })).toBeTruthy();
    expect(outlook()).toContain("이 대화의 계정을 바꿨어요: Claude · 계정 2");
    expect(live.send).not.toHaveBeenCalled();
  });

  it("does not blame the conversation's account when a called bot may have hit its own limit", () => {
    live.multiAccount = false;
    setTurns(["t1", "t2"], "@리뷰봇 이 변경을 봐 주세요");
    useSessionLimitsStore
      .getState()
      .record(reached(inHours(2)), { autoRetry: true, turnId: "t1", sessionAccountId: "a1" });
    show("t2");
    expect(screen.getByText("사용 한도가 찼어요")).toBeTruthy();
    expect(outlook()).toBe(
      "봇이 쓰는 계정의 한도일 수 있어서 언제 다시 쓸 수 있는지 알 수 없어요. 나중에 직접 다시 보내 주세요.",
    );
    expect(screen.queryByRole("button")).toBeNull();
    cleanup();

    useSessionLimitsStore
      .getState()
      .record(reached(inHours(2)), { autoRetry: true, turnId: "t2", sessionAccountId: "a1" });
    show("t2");
    expect(screen.getByText("Claude · 계정 1의 5시간 한도가 찼어요")).toBeTruthy();
    expect(screen.getByRole("button", { name: "이 계정으로 바꾸기" })).toBeTruthy();
  });

  it("does not reuse what an earlier turn learned about its limit", () => {
    live.accounts = [account("a1", "계정 1", {})];
    setTurns(["t1", "t2"]);
    useSessionLimitsStore
      .getState()
      .record(reached(inHours(2)), { autoRetry: true, turnId: "t1", sessionAccountId: "a1" });
    show("t2");
    expect(screen.getByText("Claude의 사용 한도가 찼어요")).toBeTruthy();
    expect(outlook()).toBe("언제 다시 쓸 수 있는지 알 수 없어요. 나중에 직접 다시 보내 주세요.");
  });

  it("offers no account of a provider whose accounts the server cannot verify", () => {
    live.multiAccount = false;
    live.provider = "agy";
    const unverifiable = {
      provider: "agy",
      verificationState: "unverified",
      identitySource: "none",
    };
    live.accounts = [
      account("a1", "계정 1", limited(), unverifiable),
      account("a2", "계정 2", {}, unverifiable),
    ];
    useSessionLimitsStore
      .getState()
      .record(
        { ...reached(null), provider: "agy" },
        { autoRetry: true, turnId: "t1", sessionAccountId: "a1" },
      );
    show();
    expect(screen.getByText("AGY · 계정 1의 5시간 한도가 찼어요")).toBeTruthy();
    expect(screen.queryByRole("group", { name: "이 대화에서 쓸 계정" })).toBeNull();
    expect(screen.queryByRole("button", { name: "이 계정으로 바꾸기" })).toBeNull();
    expect(screen.getByRole("button", { name: "다시 시도하기" })).toBeTruthy();
  });

  it("treats no chosen account and the default account as the same one", () => {
    live.multiAccount = false;
    live.accountId = "default:claude";
    useSessionLimitsStore
      .getState()
      .record(
        { ...reached(inHours(2)), accountId: null },
        { autoRetry: true, turnId: "t1", sessionAccountId: null },
      );
    show();
    expect(outlook()).not.toContain("바꿨어요");
    expect(outlook()).toContain("이 대화를 이어서 해요");
  });

  it("works for a local model without accounts or limits", () => {
    live.multiAccount = false;
    live.provider = "local-llm";
    live.accountId = null;
    live.accounts = [];
    show();
    expect(screen.getByText("local-llm의 사용 한도가 찼어요")).toBeTruthy();
    expect(outlook()).toBe("언제 다시 쓸 수 있는지 알 수 없어요. 나중에 직접 다시 보내 주세요.");
    expect(screen.queryByRole("button", { name: "이 계정으로 바꾸기" })).toBeNull();
    expect(screen.getByRole("button", { name: "다시 시도하기" })).toBeTruthy();
  });

  it("follows the server when it opens a new session although the app expected the same one", async () => {
    live.multiAccount = false;
    live.switchAccount.mockResolvedValue({ id: "s2", accountId: "a2" });
    show();
    fireEvent.click(screen.getByRole("button", { name: "이 계정으로 바꾸기" }));
    await waitFor(() =>
      expect(live.navigate).toHaveBeenCalledWith({
        to: "/sessions/$sessionId",
        params: { sessionId: "s2" },
      }),
    );
  });

  it("does not blame an account it cannot tie to the limit after a reload", () => {
    live.accountId = "a3";
    show();
    expect(screen.getByText("Claude의 사용 한도가 찼어요")).toBeTruthy();
  });

  it("stays in place and tells why when the server refuses", async () => {
    live.switchAccount.mockRejectedValue(new Error("Target account identity must be verified"));
    live.getSessions.mockResolvedValue([{ id: "s1", updatedAt: "2026-12-23T00:00:00Z" }]);
    show();
    fireEvent.click(screen.getByRole("button", { name: "새 대화 시작하기" }));
    await waitFor(() =>
      expect(toast.error).toHaveBeenCalledExactlyOnceWith("새 대화를 시작하지 못했어요", {
        description: "Target account identity must be verified",
      }),
    );
    expect(live.navigate).not.toHaveBeenCalled();
  });

  it("has no start button without another account, in a role chat that would lose its role, or on an earlier turn", () => {
    const start = () => screen.queryByRole("button", { name: "새 대화 시작하기" });
    const all = live.accounts;
    live.accounts = all.slice(0, 1);
    show();
    expect(start()).toBeNull();
    cleanup();

    live.accounts = all;
    live.role = "pm";
    show();
    expect(start()).toBeNull();
    cleanup();

    live.multiAccount = false;
    show();
    expect(screen.getByRole("button", { name: "이 계정으로 바꾸기" })).toBeTruthy();
    cleanup();

    live.multiAccount = true;
    live.role = "agent";
    useSessionLimitsStore.getState().record(reached(inHours(2)), { autoRetry: true, turnId: "t1" });
    show(false);
    expect(screen.getByText("사용 한도가 찼어요")).toBeTruthy();
    expect(screen.getByTestId("usage-limit-card")).toBeTruthy();
    expect(screen.queryByTestId("usage-limit-outlook")).toBeNull();
    expect(screen.queryByRole("button")).toBeNull();
  });
});

describe("limit times", () => {
  const now = new Date(2026, 11, 23, 10, 0);
  const at = (day: number, hour: number) => new Date(2026, 11, day, hour, 30).toISOString();

  it("names the day the way people do", () => {
    expect(limitResetLabel(at(23, 14), "ko", now)).toBe("오늘 14:30");
    expect(limitResetLabel(at(24, 9), "ko", now)).toBe("내일 09:30");
    expect(limitResetLabel(at(27, 9), "ko", now)).toBe("12월 27일 09:30");
    expect(limitResetLabel(at(23, 14), "en", now)).toBe("today at 14:30");
  });

  it("does not schedule a reset more than eight days away", () => {
    const store = useSessionLimitsStore.getState();
    store.record(reached(inHours(24 * 9)), { autoRetry: true, turnId: "t1" });
    expect(useSessionLimitsStore.getState().byId.s1?.resumes).toBe(false);
    store.record(reached("tomorrow at 3pm"), { autoRetry: true, turnId: "t1" });
    expect(useSessionLimitsStore.getState().byId.s1).toMatchObject({
      resetsAt: null,
      resumes: false,
    });
    expect(limitOutlook({ resetsAt: inHours(-1), scheduled: true, autoRetry: true })).toBe(
      "passed",
    );
  });
});
