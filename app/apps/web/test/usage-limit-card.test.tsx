import {
  CAPABILITIES_SCHEMA,
  type ItemOf,
  type LimitNotification,
  type LimitResume,
  type LimitResumeMode,
  type ProviderAccountWithStatus,
  type ProviderLimitReachedPayload,
} from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ErrorCard } from "@/components/thread/cards/simple-cards";
import { ApiRequestError } from "@/lib/api/http";
import { providerAccountsKey, providerUsageLimitsKey } from "@/lib/api/provider-accounts-api";
import { platform } from "@/lib/platform";
import { sessionRecordKey, snapshotKey } from "@/lib/queries";
import { emptyTranscript } from "@/lib/transcript/reducer";
import { formatQuotaInstant, limitResetLabel } from "@/lib/usage-limit";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { useSessionLimitsStore } from "@/stores/session-limits";
import { useTranscriptsStore } from "@/stores/transcripts";

const live = vi.hoisted(() => ({
  switchAccount: vi.fn(),
  getSessions: vi.fn(),
  send: vi.fn(),
  cancelLimitResume: vi.fn(),
  changeLimitResume: vi.fn(),
  interrupt: vi.fn(),
  navigate: vi.fn(),
  autoRetry: true,
  limitResumeMode: undefined as LimitResumeMode | undefined,
  limitResumePolicy: false,
  limitResetNotify: false,
  sessionStatus: "idle" as "idle" | "running",
  role: "agent",
  provider: "claude",
  accountId: "a1" as string | null,
  multiAccount: true,
  accounts: [] as unknown[],
  usageLimits: undefined as unknown,
  usageLimitsMode: "seeded" as "seeded" | "pending" | "error",
}));

vi.mock("@/lib/api", () => ({
  serverOrigin: "",
  useClient: () => ({
    setSessionAccount: live.switchAccount,
    getSessions: live.getSessions,
    sendMessage: live.send,
    cancelLimitResume: live.cancelLimitResume,
    changeLimitResume: live.changeLimitResume,
    interrupt: live.interrupt,
    providerAccounts: {
      list: async () => ({ accounts: live.accounts }),
      getUsageLimits: async () => {
        if (live.usageLimitsMode === "error") throw new Error("usage limits unavailable");
        if (live.usageLimitsMode === "pending") return new Promise(() => {});
        return (
          live.usageLimits ?? {
            windows: [],
            warnPercent: 80,
            billing: {},
            summary: { refreshAfterSeconds: 60, entries: [] },
          }
        );
      },
    },
  }),
}));
vi.mock("@tanstack/react-router", () => ({
  useNavigate: () => live.navigate,
  Link: ({
    children,
    to,
    "data-testid": testId,
    className,
  }: {
    children: ReactNode;
    to?: string;
    "data-testid"?: string;
    className?: string;
  }) => (
    <a href={to ?? "/settings/general"} data-testid={testId} className={className}>
      {children}
    </a>
  ),
}));
vi.mock("@/lib/capabilities", async (original) => ({
  ...(await original<typeof import("@/lib/capabilities")>()),
  useCapabilities: () => ({
    schema: CAPABILITIES_SCHEMA,
    items: {
      "providers.multi_account_login": { state: live.multiAccount ? "available" : "disabled" },
      ...(live.limitResumePolicy ? { "sessions.limit_resume_policy": { state: "available" } } : {}),
      ...(live.limitResetNotify ? { "sessions.limit_reset_notify": { state: "available" } } : {}),
    },
  }),
}));
vi.mock("sonner", () => ({ toast: { error: vi.fn(), success: vi.fn() } }));
vi.mock("@/lib/queries", async (original) => ({
  ...(await original<typeof import("@/lib/queries")>()),
  useProjectArchived: () => false,
  useSetupStatus: () => ({ data: undefined }),
  useSnapshotData: (
    select?: (s: {
      settings: { sessions: { autoRetry: boolean; limitResumeMode?: LimitResumeMode } };
    }) => unknown,
  ) =>
    select
      ? select({
          settings: {
            sessions: {
              autoRetry: live.autoRetry,
              ...(live.limitResumeMode !== undefined
                ? { limitResumeMode: live.limitResumeMode }
                : {}),
            },
          },
        })
      : live.autoRetry,
  useEnabledProviders: () => [
    { id: "claude", displayName: "Claude" },
    { id: "codex", displayName: "Codex" },
    { id: "agy", displayName: "AGY" },
    { id: "acme", displayName: "Acme" },
  ],
  useSession: (id?: string) => ({
    id: id ?? "s1",
    provider: live.provider,
    role: live.role,
    status: live.sessionStatus,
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

function setTurns(
  turnIds: string[],
  text = "안내문을 써 주세요",
  limitResume?: LimitResume | null,
  limitNotification?: LimitNotification | null,
  sessionId = "s1",
) {
  const transcript = emptyTranscript(sessionId);
  transcript.rootThreadId = "r";
  transcript.threads.r = { ...transcript.threads.r, id: "r", turnIds } as never;
  if (limitResume !== undefined) transcript.limitResume = limitResume;
  if (limitNotification !== undefined) transcript.limitNotification = limitNotification;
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
  useTranscriptsStore.setState((s) => ({ byId: { ...s.byId, [sessionId]: transcript } }));
}

let queries: QueryClient;
function show(
  latest: boolean | string = true,
  errorItem: ItemOf<"error"> = item,
  sessionId = "s1",
) {
  queries = new QueryClient();
  queries.setQueryData(providerAccountsKey, { accounts: live.accounts });
  if (live.usageLimitsMode === "seeded") {
    queries.setQueryData(
      providerUsageLimitsKey,
      live.usageLimits ?? {
        windows: [],
        warnPercent: 80,
        billing: {},
        summary: { refreshAfterSeconds: 60, entries: [] },
      },
    );
  }
  queries.setQueryData(snapshotKey, {
    sessions: [{ id: "s1", title: "earlier", updatedAt: "2026-12-23T00:00:00Z" }],
  });
  return render(
    <QueryClientProvider client={queries}>
      <ErrorCard
        item={errorItem}
        sessionId={sessionId}
        retryTurnId={latest === true ? "t1" : latest || null}
      />
    </QueryClientProvider>,
  );
}
const outlook = () => screen.getByTestId("usage-limit-outlook").textContent ?? "";

beforeEach(() => {
  vi.clearAllMocks();
  live.cancelLimitResume.mockReset();
  live.changeLimitResume.mockReset();
  useLocaleStore.setState({ language: "ko" });
  useSessionLimitsStore.getState().clear();
  useTranscriptsStore.setState({ byId: {} });
  useConnectionStore.getState().resetHostConnection();
  live.autoRetry = true;
  live.limitResumeMode = undefined;
  live.limitResumePolicy = false;
  live.limitResetNotify = false;
  live.sessionStatus = "idle";
  live.role = "agent";
  live.provider = "claude";
  live.accountId = "a1";
  live.multiAccount = true;
  live.usageLimits = undefined;
  live.usageLimitsMode = "seeded";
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
  it("keeps a local retry estimate separate from a confirmed schedule", () => {
    useSessionLimitsStore.getState().record(reached(inHours(2)), { autoRetry: true, turnId: "t1" });
    show();
    expect(screen.getByText("Claude · 계정 1의 5시간 한도가 찼어요")).toBeTruthy();
    expect(outlook()).toContain("에 다시 쓸 수 있어요. 그때 대화가 이어지지 않으면 직접 다시 보내 주세요.");
    expect(screen.queryByRole("button", { name: "다시 시도하기" })).toBeNull();
    expect(screen.queryByText(/기다리기/)).toBeNull();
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

  const resumeAt = inHours(3);
  const resetAt = inHours(2);
  const pastResetAt = inHours(-1);
  const usableAt = `${limitResetLabel(resetAt, "ko")}에 다시 쓸 수 있어요.`;
  it.each<{
    name: string;
    limitResume: LimitResume | null;
    resetsAt: string | null;
    text?: string;
    skipLive?: boolean;
    expected: string;
    showsRetry: boolean;
  }>([
    {
      name: "scheduled",
      limitResume: { state: "scheduled", failedTurnId: "t1", resumeAt, reason: null },
      resetsAt: resetAt,
      expected: `Nara를 켜 두면 ${limitResetLabel(resumeAt, "ko")}에 저절로 이어서 해요.`,
      showsRetry: false,
    },
    {
      name: "scheduled with @file mention after reload",
      limitResume: { state: "scheduled", failedTurnId: "t1", resumeAt, reason: null },
      resetsAt: resetAt,
      text: "@src/app.ts를 고쳐 주세요",
      skipLive: true,
      expected: `Nara를 켜 두면 ${limitResetLabel(resumeAt, "ko")}에 저절로 이어서 해요.`,
      showsRetry: false,
    },
    {
      name: "setting_off",
      limitResume: {
        state: "not_scheduled",
        failedTurnId: "t1",
        resumeAt: null,
        reason: "setting_off",
      },
      resetsAt: resetAt,
      expected: `${usableAt} 자동 이어 하기가 꺼져 있어요. 직접 다시 보내 주세요.`,
      showsRetry: false,
    },
    {
      name: "setting_off with @file mention after reload",
      limitResume: {
        state: "not_scheduled",
        failedTurnId: "t1",
        resumeAt: null,
        reason: "setting_off",
      },
      resetsAt: resetAt,
      text: "@src/app.ts를 고쳐 주세요",
      skipLive: true,
      expected: `${usableAt} 자동 이어 하기가 꺼져 있어요. 직접 다시 보내 주세요.`,
      showsRetry: false,
    },
    {
      name: "reset_unknown",
      limitResume: {
        state: "not_scheduled",
        failedTurnId: "t1",
        resumeAt: null,
        reason: "reset_unknown",
      },
      resetsAt: null,
      expected: "언제 풀리는지 몰라서 이어 하지 않아요. 직접 다시 보내 주세요.",
      showsRetry: true,
    },
    {
      name: "attempts_exhausted",
      limitResume: {
        state: "not_scheduled",
        failedTurnId: "t1",
        resumeAt: null,
        reason: "attempts_exhausted",
      },
      resetsAt: resetAt,
      expected: `${usableAt} 연속으로 한도에 닿아 이어 하지 않아요. 직접 다시 보내 주세요.`,
      showsRetry: false,
    },
    {
      name: "stopped",
      limitResume: {
        state: "not_scheduled",
        failedTurnId: "t1",
        resumeAt: null,
        reason: "stopped",
      },
      resetsAt: resetAt,
      expected: `${usableAt} 대화가 멈추거나 보관돼서 이어 하지 않아요. 직접 다시 보내 주세요.`,
      showsRetry: false,
    },
    {
      name: "expired",
      limitResume: {
        state: "not_scheduled",
        failedTurnId: "t1",
        resumeAt: null,
        reason: "expired",
      },
      resetsAt: pastResetAt,
      expected: "보낼 시각이 너무 지나 이어 하지 않아요. 직접 다시 보내 주세요.",
      showsRetry: true,
    },
    {
      name: "account_changed",
      limitResume: {
        state: "not_scheduled",
        failedTurnId: "t1",
        resumeAt: null,
        reason: "account_changed",
      },
      resetsAt: resetAt,
      expected: "계정이나 로그인, 모델이 바뀌어 이어 하지 않아요. 직접 다시 보내 주세요.",
      showsRetry: true,
    },
    {
      name: "policy_denied",
      limitResume: {
        state: "not_scheduled",
        failedTurnId: "t1",
        resumeAt: null,
        reason: "policy_denied",
      },
      resetsAt: resetAt,
      expected: `${usableAt} 현재 권한이나 설정으로 이어 할 수 없어요. 직접 다시 보내 주세요.`,
      showsRetry: false,
    },
    {
      name: "future unknown reason",
      limitResume: {
        state: "not_scheduled",
        failedTurnId: "t1",
        resumeAt: null,
        reason: "future_reason",
      },
      resetsAt: resetAt,
      expected: `${usableAt} 저절로 이어 하지 않아요. 직접 다시 보내 주세요.`,
      showsRetry: false,
    },
    {
      name: "null without leaking quota window reset",
      limitResume: null,
      resetsAt: null,
      expected: "언제 다시 쓸 수 있는지 알 수 없어요. 나중에 직접 다시 보내 주세요.",
      showsRetry: true,
    },
    {
      name: "mismatched failedTurnId",
      limitResume: { state: "scheduled", failedTurnId: "other-turn", resumeAt, reason: null },
      resetsAt: null,
      expected: "언제 다시 쓸 수 있는지 알 수 없어요. 나중에 직접 다시 보내 주세요.",
      showsRetry: true,
    },
  ])(
    "shows exact server limitResume state: $name",
    ({ limitResume, resetsAt, text, skipLive, expected, showsRetry }) => {
      setTurns(["t1"], text ?? "안내문을 써 주세요", limitResume);
      if (!skipLive) {
        useSessionLimitsStore
          .getState()
          .record(reached(resetAt), { autoRetry: true, turnId: "t1" });
      }
      show(true, { ...item, error: { ...item.error, resetsAt } });
      expect(outlook()).toBe(expected);
      expect(screen.queryByRole("button", { name: "다시 시도하기" }) !== null).toBe(showsRetry);
    },
  );

  it("shows server limitResume verbatim for an unseen provider", () => {
    live.multiAccount = false;
    live.provider = "nova-x";
    live.accountId = null;
    live.accounts = [];
    const scheduledAt = inHours(3);
    setTurns(["t1"], "안내문을 써 주세요", {
      state: "scheduled",
      failedTurnId: "t1",
      resumeAt: scheduledAt,
      reason: null,
    });
    show(true, { ...item, error: { ...item.error, resetsAt: resetAt } });
    expect(screen.getByText("nova-x의 사용 한도가 찼어요")).toBeTruthy();
    expect(outlook()).toBe(
      `Nara를 켜 두면 ${limitResetLabel(scheduledAt, "ko")}에 저절로 이어서 해요.`,
    );
    expect(screen.queryByRole("button", { name: "다시 시도하기" })).toBeNull();
  });

  it("excludes unsupported isolation, unverified isolated dirs, and non-ready auth states while preserving original draft", async () => {
    const okIsolated = {
      account: {
        id: "a-iso-ok",
        label: "검증됨",
        providerKind: "codex",
        authMode: "subscription_cli",
        profileIsolation: "isolated_dir",
        enabled: true,
        archivedAt: null,
        priority: 0,
      },
      status: {
        authState: "ready",
        verificationState: "verified",
        isolationStatus: "isolated_verified",
        identitySource: "cli_status",
        quotaSnapshot: {
          status: "ok",
          resetsAt: null,
          worstRemainingPercent: 55,
          limitingWindowId: "5h",
          limitingRemainingPercent: 55,
          limitingResetsAt: inHours(2),
        },
      },
    } as unknown as ProviderAccountWithStatus;
    const badIso = {
      account: {
        ...okIsolated.account,
        id: "a-iso-bad",
        label: "격리 미확인",
      },
      status: { ...okIsolated.status, isolationStatus: "unverified" },
    } as unknown as ProviderAccountWithStatus;
    const unsupportedIso = {
      account: {
        ...okIsolated.account,
        id: "a-iso-unsupported",
        label: "지원 안 함",
      },
      status: { ...okIsolated.status, isolationStatus: "unsupported" },
    } as unknown as ProviderAccountWithStatus;
    const staleNeedsLogin = {
      account: {
        ...okIsolated.account,
        id: "a-stale-auth",
        label: "만료됨",
      },
      status: { ...okIsolated.status, authState: "needs_login" },
    } as unknown as ProviderAccountWithStatus;

    live.provider = "codex";
    live.accountId = "a-codex-limited";
    live.multiAccount = true;
    live.accounts = [
      {
        account: { ...okIsolated.account, id: "a-codex-limited", label: "한도 참" },
        status: { ...okIsolated.status, quotaSnapshot: limited() },
      } as unknown as ProviderAccountWithStatus,
      okIsolated,
      badIso,
      unsupportedIso,
      staleNeedsLogin,
    ];

    useComposerStore.getState().setText("s1", "보존할 초안");
    const created = { id: "s2", accountId: "a-iso-ok" };
    live.switchAccount.mockResolvedValue(created);
    show();

    const choices = screen.getByRole("group", { name: "새 대화에 쓸 계정" });
    expect([...choices.querySelectorAll("button")].map((b) => b.textContent)).toEqual([
      "Codex · 검증됨5시간 55% 남음",
    ]);
    fireEvent.click(screen.getByRole("button", { name: "새 대화 시작하기" }));
    await waitFor(() => expect(live.navigate).toHaveBeenCalled());
    expect(getDraft(useComposerStore.getState(), "s1").text).toBe("보존할 초안");
    expect(getDraft(useComposerStore.getState(), "s2").text).toBe("");
    useComposerStore.getState().setText("s1", "");
  });

  it("excludes shared pool, host-shared, same identity, zero-remaining warning, and expired login candidates while normalizing provider aliases", () => {
    const expiredIso = new Date(Date.now() - 3_600_000).toISOString();
    const baseAccount = (
      id: string,
      label: string,
      overAccount: Record<string, unknown> = {},
      overStatus: Record<string, unknown> = {},
    ) =>
      ({
        account: {
          id,
          label,
          providerKind: "claude",
          authMode: "subscription_cli",
          profileIsolation: "isolated_dir",
          enabled: true,
          archivedAt: null,
          priority: 0,
          ...overAccount,
        },
        status: {
          authState: "ready",
          verificationState: "verified",
          isolationStatus: "isolated_verified",
          identitySource: "cli_status",
          identitySubject: null,
          identityOrg: null,
          loginExpiresAt: null,
          quotaSnapshot: { status: "ok", resetsAt: null, worstRemainingPercent: null },
          ...overStatus,
        },
      }) as unknown as ProviderAccountWithStatus;

    live.provider = "claude";
    live.accountId = null;
    live.multiAccount = true;
    live.accounts = [
      baseAccount("acc-iso-same-pool", "같은 공유 풀", { providerKind: "claude-code" }),
      baseAccount(
        "acc-host-shared",
        "호스트 공유",
        { profileIsolation: "host_default" },
        { isolationStatus: "host_shared" },
      ),
      baseAccount(
        "acc-zero-warning",
        "잔여 0 경고",
        {},
        {
          quotaSnapshot: {
            status: "warning",
            resetsAt: inHours(2),
            worstRemainingPercent: 0,
            limitingWindowId: "5h",
            limitingRemainingPercent: 0,
            limitingResetsAt: inHours(2),
          },
        },
      ),
      baseAccount("acc-expired-login", "만료된 로그인", {}, { loginExpiresAt: expiredIso }),
      baseAccount(
        "acc-distinct-pool",
        "별도 계정",
        { providerKind: "claude-code" },
        {
          quotaSnapshot: {
            status: "ok",
            resetsAt: inHours(3),
            worstRemainingPercent: 64,
            limitingWindowId: "5h",
            limitingRemainingPercent: 64,
            limitingResetsAt: inHours(3),
          },
        },
      ),
    ];
    live.usageLimits = {
      windows: [],
      warnPercent: 80,
      billing: {},
      summary: {
        refreshAfterSeconds: 60,
        entries: [
          {
            provider: "claude",
            accountId: "default:claude",
            displayName: "Claude Host",
            accountLabel: null,
            source: "host",
            state: "limited",
            remainingPercent: 0,
            observedAt: null,
            resetsAt: inHours(2),
            windowId: "5h",
            sharedPoolId: "pool-host-1",
          },
          {
            provider: "claude",
            accountId: "acc-iso-same-pool",
            displayName: "Isolated Same Pool",
            accountLabel: null,
            source: "account",
            state: "unknown",
            remainingPercent: null,
            observedAt: null,
            resetsAt: null,
            windowId: null,
            sharedPoolId: "pool-host-1",
          },
          {
            provider: "claude",
            accountId: "acc-distinct-pool",
            displayName: "Distinct",
            accountLabel: null,
            source: "account",
            state: "ok",
            remainingPercent: 64,
            observedAt: null,
            resetsAt: inHours(3),
            windowId: "5h",
            sharedPoolId: "pool-other-2",
          },
        ],
      },
    };
    show();
    const choices = screen.getByRole("group", { name: "새 대화에 쓸 계정" });
    expect([...choices.querySelectorAll("button")].map((b) => b.textContent)).toEqual([
      "Claude · 별도 계정5시간 64% 남음",
    ]);

    cleanup();
    live.accountId = "acc-id-limited";
    live.usageLimits = undefined;
    live.accounts = [
      baseAccount(
        "acc-id-limited",
        "소진 계정",
        {},
        {
          identitySubject: "subj-1",
          identityOrg: "org-1",
          quotaSnapshot: limited(),
        },
      ),
      baseAccount(
        "acc-id-same",
        "동일 신원",
        {},
        {
          identitySubject: "subj-1",
          identityOrg: "org-1",
        },
      ),
      baseAccount(
        "acc-id-other",
        "다른 신원",
        {},
        {
          identitySubject: "subj-2",
          identityOrg: "org-1",
        },
      ),
    ];
    show();
    const idChoices = screen.getByRole("group", { name: "새 대화에 쓸 계정" });
    expect([...idChoices.querySelectorAll("button")].map((b) => b.textContent)).toEqual([
      "Claude · 다른 신원한도 정보 없음",
    ]);
  });

  it("normalizes aliased host default limitedId and fails closed while usage limits are pending or failing", async () => {
    const isoSamePool = {
      account: {
        id: "acc-iso-same-pool",
        label: "같은 풀 격리",
        providerKind: "claude",
        authMode: "subscription_cli",
        profileIsolation: "isolated_dir",
        enabled: true,
        archivedAt: null,
        priority: 0,
      },
      status: {
        authState: "ready",
        verificationState: "verified",
        isolationStatus: "isolated_verified",
        identitySource: "cli_status",
        quotaSnapshot: { status: "ok", resetsAt: null, worstRemainingPercent: null },
      },
    } as unknown as ProviderAccountWithStatus;
    const hostShared = {
      account: {
        ...isoSamePool.account,
        id: "acc-host-shared",
        label: "호스트 공유",
        profileIsolation: "host_default",
      },
      status: { ...isoSamePool.status, isolationStatus: "host_shared" },
    } as unknown as ProviderAccountWithStatus;
    const distinct = {
      account: { ...isoSamePool.account, id: "acc-distinct", label: "독립 계정" },
      status: {
        ...isoSamePool.status,
        quotaSnapshot: {
          status: "ok",
          resetsAt: inHours(3),
          worstRemainingPercent: 70,
          limitingWindowId: "5h",
          limitingRemainingPercent: 70,
          limitingResetsAt: inHours(3),
        },
      },
    } as unknown as ProviderAccountWithStatus;

    live.provider = "claude-code";
    live.accountId = null;
    live.multiAccount = true;
    live.accounts = [isoSamePool, hostShared, distinct];
    live.usageLimits = {
      windows: [],
      warnPercent: 80,
      billing: {},
      summary: {
        refreshAfterSeconds: 60,
        entries: [
          {
            provider: "claude",
            accountId: "default:claude",
            displayName: "Claude Host",
            accountLabel: null,
            source: "host",
            state: "limited",
            remainingPercent: 0,
            observedAt: null,
            resetsAt: inHours(2),
            windowId: "5h",
            sharedPoolId: "pool-host-alias",
          },
          {
            provider: "claude",
            accountId: "acc-iso-same-pool",
            displayName: "Same Pool",
            accountLabel: null,
            source: "account",
            state: "unknown",
            remainingPercent: null,
            observedAt: null,
            resetsAt: null,
            windowId: null,
            sharedPoolId: "pool-host-alias",
          },
          {
            provider: "claude",
            accountId: "acc-distinct",
            displayName: "Distinct",
            accountLabel: null,
            source: "account",
            state: "ok",
            remainingPercent: 70,
            observedAt: null,
            resetsAt: inHours(3),
            windowId: "5h",
            sharedPoolId: "pool-distinct",
          },
        ],
      },
    };
    show();
    const aliasChoices = screen.getByRole("group", { name: "새 대화에 쓸 계정" });
    expect([...aliasChoices.querySelectorAll("button")].map((b) => b.textContent)).toEqual([
      "claude-code · 독립 계정5시간 70% 남음",
    ]);

    cleanup();
    live.usageLimitsMode = "pending";
    show();
    expect(screen.queryByRole("group", { name: "새 대화에 쓸 계정" })).toBeNull();
    expect(screen.queryByRole("button", { name: "새 대화 시작하기" })).toBeNull();

    cleanup();
    live.usageLimitsMode = "error";
    show();
    await waitFor(() =>
      expect(queries.getQueryState(providerUsageLimitsKey)?.status).toBe("error"),
    );
    expect(screen.queryByRole("group", { name: "새 대화에 쓸 계정" })).toBeNull();
    expect(screen.queryByRole("button", { name: "새 대화 시작하기" })).toBeNull();
  });

  it("distinguishes reset instant from scheduled resume instant and formats midnight, next-day, and DST transitions with timezone", () => {
    const resetAt = inHours(2);
    const laterResumeAt = inHours(3);
    setTurns(["t1"], "안내문을 써 주세요", {
      state: "scheduled",
      failedTurnId: "t1",
      resumeAt: laterResumeAt,
      reason: null,
    });
    show(true, { ...item, error: { ...item.error, resetsAt: resetAt } });
    const diffCompare = screen.getByTestId("usage-limit-time-comparison");
    expect(diffCompare.textContent).toContain(`한도 초기화 ${limitResetLabel(resetAt, "ko")}`);
    expect(diffCompare.textContent).toContain(
      `자동 이어 하기 예약 ${limitResetLabel(laterResumeAt, "ko")}`,
    );
    cleanup();

    setTurns(["t1"], "안내문을 써 주세요", {
      state: "scheduled",
      failedTurnId: "t1",
      resumeAt: resetAt,
      reason: null,
    });
    show(true, { ...item, error: { ...item.error, resetsAt: resetAt } });
    expect(screen.queryByTestId("usage-limit-time-comparison")).toBeNull();

    const midnightNow = new Date("2026-12-31T14:55:00Z");
    expect(
      formatQuotaInstant("2026-12-31T15:00:00Z", "ko", midnightNow, {
        timeZone: "Asia/Seoul",
        alwaysDate: true,
      }),
    ).toBe("내일 2027.1/1 00:00 KST (UTC+9)");
    expect(
      formatQuotaInstant("2026-12-31T15:00:00Z", "ko", midnightNow, {
        timeZone: "UTC",
        alwaysDate: true,
      }),
    ).toBe("오늘 12/31 15:00 UTC+0");

    const dstNow = new Date("2026-11-01T05:30:00Z");
    expect(
      formatQuotaInstant("2026-11-01T04:40:00Z", "ko", dstNow, {
        timeZone: "America/New_York",
        alwaysDate: true,
      }),
    ).toBe("오늘 11/1 00:40 EDT (UTC-4)");
    expect(
      formatQuotaInstant("2026-11-01T09:40:00Z", "ko", dstNow, {
        timeZone: "America/New_York",
        alwaysDate: true,
      }),
    ).toBe("오늘 11/1 04:40 EST (UTC-5)");
  });

  it("distinguishes reset time from execution time on legacy servers without exposing split cancel controls (#4730)", () => {
    const resetAt = inHours(2);
    const execAt = inHours(3);
    setTurns(["t1"], "안내문을 써 주세요", {
      state: "scheduled",
      failedTurnId: "t1",
      resumeAt: execAt,
      reason: null,
      revision: "rev-legacy",
    });
    show(true, { ...item, error: { ...item.error, resetsAt: resetAt } });
    expect(screen.getByTestId("usage-limit-reset-time").textContent).toBe(
      limitResetLabel(resetAt, "ko"),
    );
    expect(screen.getByTestId("usage-limit-exec-time").textContent).toBe(
      limitResetLabel(execAt, "ko"),
    );
    expect(screen.getByTestId("usage-limit-legacy-note")).toBeTruthy();
    expect(screen.queryByTestId("usage-limit-cancel-reservation")).toBeNull();
    expect(screen.queryByTestId("usage-limit-change-reservation")).toBeNull();
  });

  it("cancels only the current conversation reservation and distinguishes scheduled auto_resume from reset time (#4740)", async () => {
    const resetAt = inHours(2);
    const execAt = inHours(3);
    live.limitResumePolicy = true;
    live.limitResetNotify = true;
    live.limitResumeMode = "auto_resume";
    const otherScheduled: LimitResume = {
      state: "scheduled",
      failedTurnId: "t2",
      resumeAt: execAt,
      reason: null,
      revision: "rev-other",
    };
    setTurns(
      ["t1"],
      "안내문을 써 주세요",
      {
        state: "scheduled",
        failedTurnId: "t1",
        resumeAt: execAt,
        reason: null,
        revision: "rev-1",
      },
      null,
      "s1",
    );
    setTurns(["t2"], "다른 대화", otherScheduled, null, "s2");
    live.cancelLimitResume.mockResolvedValue({
      ok: true,
      sessionId: "s1",
      failedTurnId: "t1",
      limitResume: {
        state: "not_scheduled",
        failedTurnId: "t1",
        resumeAt: null,
        reason: "cancelled",
      },
      limitNotification: null,
    });
    show(true, { ...item, error: { ...item.error, resetsAt: resetAt } }, "s1");

    expect(screen.getByTestId("usage-limit-reset-time").textContent).toBe(
      limitResetLabel(resetAt, "ko"),
    );
    expect(screen.getByTestId("usage-limit-exec-time").textContent).toBe(
      limitResetLabel(execAt, "ko"),
    );
    expect(screen.getByTestId("usage-limit-cost-warning")).toBeTruthy();

    fireEvent.click(screen.getByTestId("usage-limit-cancel-reservation"));
    await waitFor(() =>
      expect(live.cancelLimitResume).toHaveBeenCalledExactlyOnceWith("s1", { failedTurnId: "t1" }),
    );
    await waitFor(() =>
      expect(useTranscriptsStore.getState().byId.s1?.limitResume).toMatchObject({
        state: "not_scheduled",
        reason: "cancelled",
      }),
    );
    expect(useTranscriptsStore.getState().byId.s2?.limitResume).toEqual(otherScheduled);
    expect(toast.success).toHaveBeenCalledWith("이 대화의 이번 예약 1건을 취소했어요");
  });

  it("shows notify_only reservation schedule and sends expectedRevision when switching reservation mode", async () => {
    const resetAt = inHours(2);
    const notifyAt = inHours(2.1);
    const execAt = inHours(2.2);
    live.limitResumePolicy = true;
    live.limitResetNotify = true;
    live.limitResumeMode = "notify";
    setTurns(
      ["t1"],
      "안내문을 써 주세요",
      {
        state: "not_scheduled",
        failedTurnId: "t1",
        resumeAt: null,
        reason: "notify_only",
      },
      {
        state: "scheduled",
        failedTurnId: "t1",
        notifyAt,
        notifiedAt: null,
        reason: null,
        revision: "nrev-1",
      },
    );
    live.changeLimitResume.mockResolvedValue({
      ok: true,
      sessionId: "s1",
      failedTurnId: "t1",
      limitResume: {
        state: "scheduled",
        failedTurnId: "t1",
        resumeAt: execAt,
        reason: null,
        revision: "rev-2",
      },
      limitNotification: null,
    });
    show(true, { ...item, error: { ...item.error, resetsAt: resetAt } });

    expect(screen.getByTestId("usage-limit-notify-time").textContent).toBe(
      limitResetLabel(notifyAt, "ko"),
    );
    expect(screen.queryByTestId("usage-limit-cost-warning")).toBeNull();
    fireEvent.click(screen.getByTestId("usage-limit-change-reservation"));
    await waitFor(() =>
      expect(live.changeLimitResume).toHaveBeenCalledExactlyOnceWith("s1", {
        failedTurnId: "t1",
        mode: "auto_resume",
        expectedRevision: "nrev-1",
      }),
    );
    await waitFor(() =>
      expect(useTranscriptsStore.getState().byId.s1?.limitResume).toMatchObject({
        state: "scheduled",
        revision: "rev-2",
      }),
    );
  });

  it("never shows false cancel success on already_started, already_notified, not_pending, or failure and offers separate stop path", async () => {
    const resetAt = inHours(2);
    const execAt = inHours(3);
    live.limitResumePolicy = true;
    live.limitResetNotify = true;
    live.limitResumeMode = "auto_resume";
    setTurns(["t1"], "안내문을 써 주세요", {
      state: "scheduled",
      failedTurnId: "t1",
      resumeAt: execAt,
      reason: null,
      revision: "rev-1",
    });
    live.cancelLimitResume.mockRejectedValueOnce(
      new ApiRequestError(409, "limit_resume_already_started", "already started"),
    );
    live.interrupt.mockResolvedValueOnce(undefined);
    show(true, { ...item, error: { ...item.error, resetsAt: resetAt } });

    fireEvent.click(screen.getByTestId("usage-limit-cancel-reservation"));
    await waitFor(() => expect(screen.getByTestId("usage-limit-already-started")).toBeTruthy());
    expect(toast.success).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("usage-limit-stop-turn"));
    await waitFor(() => expect(live.interrupt).toHaveBeenCalledExactlyOnceWith("s1"));
    cleanup();

    live.cancelLimitResume.mockRejectedValueOnce(
      new ApiRequestError(409, "limit_resume_already_notified", "already notified"),
    );
    show(true, { ...item, error: { ...item.error, resetsAt: resetAt } });
    fireEvent.click(screen.getByTestId("usage-limit-cancel-reservation"));
    await waitFor(() => expect(screen.getByTestId("usage-limit-already-notified")).toBeTruthy());
    expect(toast.success).not.toHaveBeenCalled();
    cleanup();

    live.cancelLimitResume.mockRejectedValueOnce(
      new ApiRequestError(409, "limit_resume_not_pending", "not pending"),
    );
    show(true, { ...item, error: { ...item.error, resetsAt: resetAt } });
    fireEvent.click(screen.getByTestId("usage-limit-cancel-reservation"));
    await waitFor(() => expect(screen.getByTestId("usage-limit-not-pending")).toBeTruthy());
    expect(toast.success).not.toHaveBeenCalled();
    cleanup();

    live.cancelLimitResume.mockRejectedValueOnce(new Error("network lost"));
    show(true, { ...item, error: { ...item.error, resetsAt: resetAt } });
    fireEvent.click(screen.getByTestId("usage-limit-cancel-reservation"));
    await waitFor(() => expect(screen.getByTestId("usage-limit-action-error")).toBeTruthy());
    expect(screen.getByTestId("usage-limit-recheck")).toBeTruthy();
    expect(toast.success).not.toHaveBeenCalled();
    expect(useTranscriptsStore.getState().byId.s1?.limitResume?.state).toBe("scheduled");
  });

  it("blocks false success when conversation or server switches while cancel is in flight", async () => {
    const resetAt = inHours(2);
    const execAt = inHours(3);
    live.limitResumePolicy = true;
    live.limitResetNotify = true;
    live.limitResumeMode = "auto_resume";
    useConnectionStore.getState().setHostMode("normal", "host-a");
    setTurns(
      ["t1"],
      "대화 1",
      {
        state: "scheduled",
        failedTurnId: "t1",
        resumeAt: execAt,
        reason: null,
        revision: "rev-a",
      },
      null,
      "s1",
    );
    const deferred = Promise.withResolvers<unknown>();
    live.cancelLimitResume.mockReturnValueOnce(deferred.promise);
    const view = show(true, { ...item, error: { ...item.error, resetsAt: resetAt } }, "s1");

    fireEvent.click(screen.getByTestId("usage-limit-cancel-reservation"));
    await waitFor(() => expect(live.cancelLimitResume).toHaveBeenCalledTimes(1));
    act(() => {
      useConnectionStore.getState().setHostMode("normal", "host-b");
    });
    await act(async () => {
      deferred.resolve({
        ok: true,
        sessionId: "s1",
        failedTurnId: "t1",
        limitResume: {
          state: "not_scheduled",
          failedTurnId: "t1",
          resumeAt: null,
          reason: "cancelled",
        },
        limitNotification: null,
      });
    });
    expect(toast.success).not.toHaveBeenCalled();
    expect(useTranscriptsStore.getState().byId.s1?.limitResume?.state).toBe("scheduled");

    setTurns(
      ["t2"],
      "대화 2",
      {
        state: "scheduled",
        failedTurnId: "t2",
        resumeAt: execAt,
        reason: null,
        revision: "rev-b",
      },
      null,
      "s2",
    );
    const convDeferred = Promise.withResolvers<unknown>();
    live.cancelLimitResume.mockReturnValueOnce(convDeferred.promise);
    await waitFor(() =>
      expect(screen.getByTestId("usage-limit-cancel-reservation").hasAttribute("disabled")).toBe(
        false,
      ),
    );
    fireEvent.click(screen.getByTestId("usage-limit-cancel-reservation"));
    await waitFor(() => expect(live.cancelLimitResume).toHaveBeenCalledTimes(2));
    view.rerender(
      <QueryClientProvider client={queries}>
        <ErrorCard
          item={{ ...item, error: { ...item.error, resetsAt: resetAt } }}
          sessionId="s2"
          retryTurnId="t2"
        />
      </QueryClientProvider>,
    );
    await act(async () => {
      convDeferred.resolve({
        ok: true,
        sessionId: "s1",
        failedTurnId: "t1",
        limitResume: {
          state: "not_scheduled",
          failedTurnId: "t1",
          resumeAt: null,
          reason: "cancelled",
        },
        limitNotification: null,
      });
    });
    expect(toast.success).not.toHaveBeenCalled();
    expect(useTranscriptsStore.getState().byId.s2?.limitResume?.state).toBe("scheduled");
  });

  it("shows direct check guidance when reset time is unknown and keeps card and inbox accessible when browser notifications are denied", () => {
    live.limitResumePolicy = true;
    live.limitResetNotify = true;
    live.limitResumeMode = "notify";
    const permSpy = vi.spyOn(platform, "notificationPermission").mockReturnValue("denied");
    try {
      setTurns(
        ["t1"],
        "안내문을 써 주세요",
        {
          state: "not_scheduled",
          failedTurnId: "t1",
          resumeAt: null,
          reason: "reset_unknown",
        },
        {
          state: "not_scheduled",
          failedTurnId: "t1",
          notifyAt: null,
          notifiedAt: null,
          reason: "reset_unknown",
        },
      );
      show(true, { ...item, error: { ...item.error, resetsAt: null } });
      expect(screen.getByTestId("usage-limit-unknown-guide")).toBeTruthy();
      expect(screen.getByTestId("usage-limit-notif-denied")).toBeTruthy();
      expect(screen.getByTestId("usage-limit-open-inbox").getAttribute("href")).toBe("/inbox");
    } finally {
      permSpy.mockRestore();
    }
  });

  it("hides stale reset time when notify_only wraps notification reason account_changed", () => {
    const resetAt = inHours(2);
    live.limitResumePolicy = true;
    live.limitResetNotify = true;
    live.limitResumeMode = "notify";
    setTurns(
      ["t1"],
      "안내문을 써 주세요",
      {
        state: "not_scheduled",
        failedTurnId: "t1",
        resumeAt: null,
        reason: "notify_only",
      },
      {
        state: "not_scheduled",
        failedTurnId: "t1",
        notifyAt: null,
        notifiedAt: null,
        reason: "account_changed",
      },
    );
    show(true, { ...item, error: { ...item.error, resetsAt: resetAt } });
    expect(outlook()).not.toContain(limitResetLabel(resetAt, "ko"));
    expect(screen.queryByTestId("usage-limit-reset-time")).toBeNull();
  });

  it("does not show already started on manual retry when no reservation exists", () => {
    const resetAt = inHours(2);
    live.limitResumePolicy = true;
    live.limitResetNotify = true;
    live.limitResumeMode = "manual";
    live.sessionStatus = "running";
    setTurns(
      ["t1"],
      "안내문을 써 주세요",
      {
        state: "not_scheduled",
        failedTurnId: "t1",
        resumeAt: null,
        reason: "setting_off",
      },
      null,
    );
    show(true, { ...item, error: { ...item.error, resetsAt: resetAt } });
    expect(screen.queryByTestId("usage-limit-already-started")).toBeNull();
  });

  it("keeps cancel error feedback when websocket drops on the same server", async () => {
    const resetAt = inHours(2);
    const execAt = inHours(3);
    live.limitResumePolicy = true;
    live.limitResetNotify = true;
    live.limitResumeMode = "auto_resume";
    useConnectionStore.getState().setHostMode("normal", "host-a");
    useConnectionStore.setState({ socket: "open" });
    setTurns(["t1"], "안내문을 써 주세요", {
      state: "scheduled",
      failedTurnId: "t1",
      resumeAt: execAt,
      reason: null,
      revision: "rev-ws",
    });
    const deferred = Promise.withResolvers<unknown>();
    live.cancelLimitResume.mockReturnValueOnce(deferred.promise);
    try {
      show(true, { ...item, error: { ...item.error, resetsAt: resetAt } });
      fireEvent.click(screen.getByTestId("usage-limit-cancel-reservation"));
      await waitFor(() =>
        expect(live.cancelLimitResume).toHaveBeenCalledExactlyOnceWith("s1", {
          failedTurnId: "t1",
        }),
      );
      act(() => {
        useConnectionStore.getState().setSocket("closed");
      });
      await act(async () => {
        deferred.reject(new Error("network lost"));
      });
      await waitFor(() => expect(screen.getByTestId("usage-limit-action-error")).toBeTruthy());
      expect(toast.success).not.toHaveBeenCalled();
    } finally {
      useConnectionStore.setState({ socket: "connecting" });
    }
  });

  it("ignores stale change response after session A->B->A remount and newer cancel succeeds", async () => {
    const resetAt = inHours(2);
    const execAt = inHours(3);
    const notifyAt = inHours(3.2);
    live.limitResumePolicy = true;
    live.limitResetNotify = true;
    live.limitResumeMode = "auto_resume";
    useConnectionStore.getState().setHostMode("normal", "host-a");
    setTurns(
      ["t1"],
      "대화 1",
      {
        state: "scheduled",
        failedTurnId: "t1",
        resumeAt: execAt,
        reason: null,
        revision: "rev-1",
      },
      null,
      "s1",
    );
    setTurns(
      ["t2"],
      "대화 2",
      {
        state: "scheduled",
        failedTurnId: "t2",
        resumeAt: execAt,
        reason: null,
        revision: "rev-2",
      },
      null,
      "s2",
    );
    const changeDeferred = Promise.withResolvers<unknown>();
    live.changeLimitResume.mockReturnValueOnce(changeDeferred.promise);
    live.cancelLimitResume.mockResolvedValueOnce({
      ok: true,
      sessionId: "s1",
      failedTurnId: "t1",
      limitResume: {
        state: "not_scheduled",
        failedTurnId: "t1",
        resumeAt: null,
        reason: "cancelled",
      },
      limitNotification: null,
    });

    const view = show(true, { ...item, error: { ...item.error, resetsAt: resetAt } }, "s1");
    queries.setQueryData(sessionRecordKey("s1"), {
      id: "s1",
      limitResume: useTranscriptsStore.getState().byId.s1?.limitResume,
      limitNotification: null,
    });
    const invalidateSpy = vi.spyOn(queries, "invalidateQueries");

    fireEvent.click(screen.getByTestId("usage-limit-change-reservation"));
    await waitFor(() => expect(live.changeLimitResume).toHaveBeenCalledTimes(1));

    view.rerender(
      <QueryClientProvider client={queries}>
        <ErrorCard
          item={{ ...item, error: { ...item.error, resetsAt: resetAt } }}
          sessionId="s2"
          retryTurnId="t2"
        />
      </QueryClientProvider>,
    );
    view.rerender(
      <QueryClientProvider client={queries}>
        <ErrorCard
          item={{ ...item, error: { ...item.error, resetsAt: resetAt } }}
          sessionId="s1"
          retryTurnId="t1"
        />
      </QueryClientProvider>,
    );

    const cancelButton = await waitFor(() => {
      const btn = screen.getByTestId("usage-limit-cancel-reservation");
      expect(btn.hasAttribute("disabled")).toBe(false);
      return btn;
    });
    fireEvent.click(cancelButton);
    await waitFor(() =>
      expect(useTranscriptsStore.getState().byId.s1?.limitResume).toMatchObject({
        state: "not_scheduled",
        reason: "cancelled",
      }),
    );
    expect(toast.success).toHaveBeenCalledTimes(1);
    invalidateSpy.mockClear();

    await act(async () => {
      changeDeferred.resolve({
        ok: true,
        sessionId: "s1",
        failedTurnId: "t1",
        limitResume: {
          state: "not_scheduled",
          failedTurnId: "t1",
          resumeAt: null,
          reason: "notify_only",
        },
        limitNotification: {
          state: "scheduled",
          failedTurnId: "t1",
          notifyAt,
          notifiedAt: null,
          reason: null,
          revision: "nrev-stale",
        },
      });
    });

    expect(useTranscriptsStore.getState().byId.s1?.limitResume).toMatchObject({
      state: "not_scheduled",
      reason: "cancelled",
    });
    expect(useTranscriptsStore.getState().byId.s1?.limitNotification).toBeNull();
    expect(queries.getQueryData(sessionRecordKey("s1"))).toMatchObject({
      limitResume: { state: "not_scheduled", reason: "cancelled" },
      limitNotification: null,
    });
    expect(toast.success).toHaveBeenCalledTimes(1);
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["session", "s1"] });
  });

  it("keeps cancel error when hostInstanceId fills during initial connection period and drops it after period change", async () => {
    const resetAt = inHours(2);
    const execAt = inHours(3);
    live.limitResumePolicy = true;
    live.limitResetNotify = true;
    live.limitResumeMode = "auto_resume";
    useConnectionStore.setState({ hostInstanceId: null, accountScope: null, connectionPeriod: 0 });
    setTurns(["t1"], "안내문을 써 주세요", {
      state: "scheduled",
      failedTurnId: "t1",
      resumeAt: execAt,
      reason: null,
      revision: "rev-init",
    });

    const firstDeferred = Promise.withResolvers<unknown>();
    live.cancelLimitResume.mockReturnValueOnce(firstDeferred.promise);
    show(true, { ...item, error: { ...item.error, resetsAt: resetAt } });
    fireEvent.click(screen.getByTestId("usage-limit-cancel-reservation"));
    await waitFor(() => expect(live.cancelLimitResume).toHaveBeenCalledTimes(1));

    act(() => {
      useConnectionStore.setState({ hostInstanceId: "host-a" });
    });
    await act(async () => {
      firstDeferred.reject(new Error("network lost"));
    });
    await waitFor(() => expect(screen.getByTestId("usage-limit-action-error")).toBeTruthy());
    cleanup();

    useConnectionStore.setState({ hostInstanceId: null, accountScope: null, connectionPeriod: 0 });
    const droppedDeferred = Promise.withResolvers<unknown>();
    live.cancelLimitResume.mockReturnValueOnce(droppedDeferred.promise);
    show(true, { ...item, error: { ...item.error, resetsAt: resetAt } });
    fireEvent.click(screen.getByTestId("usage-limit-cancel-reservation"));
    await waitFor(() => expect(live.cancelLimitResume).toHaveBeenCalledTimes(2));

    act(() => {
      useConnectionStore.setState({ hostInstanceId: "host-b", connectionPeriod: 1 });
    });
    await act(async () => {
      droppedDeferred.reject(new Error("network lost"));
    });
    await Promise.resolve();
    expect(screen.queryByTestId("usage-limit-action-error")).toBeNull();
  });
});
