import type { Session } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { AccountUnavailableNotice } from "@/components/composer/account-unavailable";
import { SessionComposer } from "@/components/composer/composer";
import { ErrorCard } from "@/components/thread/cards/simple-cards";
import { SessionDecisionSurfaces } from "@/components/thread/session-decision-surface";
import { ClientProvider } from "@/lib/api";
import type { CodeDenClient } from "@/lib/api/client";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { providerAccountsKey } from "@/lib/api/provider-accounts-api";
import { snapshotKey } from "@/lib/queries";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useLayoutStore } from "@/stores/layout";
import { useLocaleStore } from "@/stores/locale";
import { useUiStore } from "@/stores/ui";
import { renderWithClient } from "./utils";

const toast = vi.hoisted(() => Object.assign(vi.fn(), { error: vi.fn(), success: vi.fn() }));
vi.mock("sonner", () => ({ toast }));

const HELP = "이 대화에서 쓰던 계정을 사용할 수 없어요. 계정을 골라 다시 보내 주세요.";

async function chat(provider: string) {
  const client = createMockClient();
  const found = (await client.getSnapshot()).sessions.find(
    (s) => s.role === "agent" && s.projectId && !s.archivedAt && !s.forkedFrom,
  );
  if (!found) throw new Error("no agent session");
  const session = { ...found, provider, accountId: "gone", status: "idle" as const };
  const snapshot = await client.getSnapshot();
  client.getSnapshot = vi.fn(async () => ({
    ...snapshot,
    sessions: snapshot.sessions.map((s) => (s.id === session.id ? session : s)),
  }));
  await accounts(client, provider, [true]);
  return { client, session };
}

async function accounts(client: CodeDenClient, provider: string, enabled: boolean[]) {
  const listed = await client.providerAccounts.list();
  const [first] = listed.accounts;
  if (!first) throw new Error("no mock account");
  client.providerAccounts.list = vi.fn(async () => ({
    ...listed,
    accounts: enabled.map((on, index) => ({
      ...first,
      account: {
        ...first.account,
        id: `account-${index}`,
        providerKind: provider as typeof first.account.providerKind,
        enabled: on,
        archivedAt: null,
      },
    })),
  }));
}

function Swappable({ session }: { session: Session }) {
  const [current, setCurrent] = useState(session);
  return (
    <>
      <button type="button" onClick={() => setCurrent({ ...session, accountId: "other" })}>
        swap
      </button>
      <SessionComposer session={current} running={false} />
    </>
  );
}

beforeEach(() => act(() => useLocaleStore.getState().setLanguage("ko")));
afterEach(() => {
  cleanup();
  toast.error.mockClear();
  useUiStore.setState({ accountBlocked: {}, accountPickerRequest: null });
  useLayoutStore.setState({ activeRightSessionId: null });
});

it.each(["claude", "acme"])(
  "keeps the message and opens the account picker when a %s chat's account is gone",
  async (provider) => {
    const { client, session } = await chat(provider);
    client.sendMessage = vi.fn(async () => {
      throw new ApiRequestError(409, "account_unavailable", "server words");
    });
    act(() => {
      useComposerStore.getState().setText(session.id, "이어서 해 줘");
      useLayoutStore.setState({ activeRightSessionId: session.id });
    });
    renderWithClient(<SessionComposer session={session} running={false} />, client, {
      withRouter: true,
    });
    fireEvent.click(await screen.findByRole("button", { name: /^(Send|전송)$/ }));

    expect((await screen.findByRole("alert")).textContent).toContain(HELP);
    await waitFor(() =>
      expect(getDraft(useComposerStore.getState(), session.id).text).toBe("이어서 해 줘"),
    );
    expect(toast.error).not.toHaveBeenCalled();
    expect(screen.queryByTestId("model-picker")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "계정 고르기" }));
    expect(await screen.findByTestId("model-picker")).toBeTruthy();
  },
);

it("shows the same help when a waiting message ends with the same code", async () => {
  const { client, session } = await chat("claude");
  act(() => useLayoutStore.setState({ activeRightSessionId: session.id }));
  renderWithClient(
    <ErrorCard
      item={{
        id: "e1",
        kind: "error",
        status: "completed",
        error: { code: "account_unavailable", message: "server words", retryable: false },
      }}
      sessionId={session.id}
      retryTurnId="t1"
    />,
    client,
    { withRouter: true },
  );
  expect((await screen.findByRole("alert")).textContent).toContain(HELP);
  fireEvent.click(screen.getByRole("button", { name: "계정 고르기" }));
  expect(useUiStore.getState().accountPickerRequest?.sessionId).toBe(session.id);
  expect(screen.getByRole("link", { name: "계정 관리" }).getAttribute("href")).toBe(
    "/settings/providers",
  );
});

it("keeps an older turn's failure as history", async () => {
  const { client, session } = await chat("claude");
  renderWithClient(
    <ErrorCard
      item={{
        id: "e1",
        kind: "error",
        status: "completed",
        error: { code: "account_unavailable", message: "server words", retryable: false },
      }}
      sessionId={session.id}
      retryTurnId={null}
    />,
    client,
    { withRouter: true },
  );
  expect(await screen.findByText("server words")).toBeTruthy();
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.queryByRole("button", { name: "계정 고르기" })).toBeNull();
});

it("drops the help once the chat uses another account", async () => {
  const { client, session } = await chat("claude");
  client.sendMessage = vi.fn(async () => {
    throw new ApiRequestError(409, "account_unavailable", "server words");
  });
  act(() => useComposerStore.getState().setText(session.id, "이어서 해 줘"));
  renderWithClient(<Swappable session={session} />, client, { withRouter: true });
  fireEvent.click(await screen.findByRole("button", { name: /^(Send|전송)$/ }));
  await screen.findByRole("alert");
  fireEvent.click(screen.getByRole("button", { name: "swap" }));
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
});

it.each([
  ["claude", []],
  ["claude", [false]],
  ["acme", [false, false]],
])("offers to add or turn on an account when a %s chat has %j on", async (provider, enabled) => {
  const { client, session } = await chat(provider);
  await accounts(client, provider, enabled);
  client.sendMessage = vi.fn(async () => {
    throw new ApiRequestError(409, "account_unavailable", "server words");
  });
  act(() => useComposerStore.getState().setText(session.id, "이어서 해 줘"));
  renderWithClient(<SessionComposer session={session} running={false} />, client, {
    withRouter: true,
  });
  fireEvent.click(await screen.findByRole("button", { name: /^(Send|전송)$/ }));

  for (const name of ["계정 추가", "꺼 둔 계정 보기"])
    expect((await screen.findByRole("link", { name })).getAttribute("href")).toBe(
      "/settings/providers",
    );
  expect(screen.getByRole("alert").textContent).toContain("지금 켜진 계정이 없어요");
  expect(screen.queryByRole("button", { name: "계정 고르기" })).toBeNull();
  await waitFor(() =>
    expect(getDraft(useComposerStore.getState(), session.id).text).toBe("이어서 해 줘"),
  );
});

function Tickable({ session }: { session: Session }) {
  const [, setTick] = useState(0);
  return (
    <>
      <button type="button" onClick={() => setTick((n) => n + 1)}>
        tick
      </button>
      <SessionComposer session={session} running={false} />
    </>
  );
}

it("keeps the help hidden past 30s once the blocked account is turned back on", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    const { client, session } = await chat("claude");
    const listed = await client.providerAccounts.list();
    const [first] = listed.accounts;
    if (!first) throw new Error("no mock account");
    let enabled = false;
    client.providerAccounts.list = vi.fn(async () => ({
      ...listed,
      accounts: [
        {
          ...first,
          account: {
            ...first.account,
            id: "gone",
            providerKind: "claude" as typeof first.account.providerKind,
            enabled,
            archivedAt: null,
          },
        },
      ],
    }));
    client.sendMessage = vi.fn(async () => {
      throw new ApiRequestError(409, "account_unavailable", "server words");
    });
    act(() => useComposerStore.getState().setText(session.id, "이어서 해 줘"));
    const { queryClient } = renderWithClient(<Tickable session={session} />, client, {
      withRouter: true,
    });
    fireEvent.click(await screen.findByRole("button", { name: /^(Send|전송)$/ }));
    await screen.findByRole("alert");

    enabled = true;
    await act(async () => {
      vi.advanceTimersByTime(10);
      await queryClient.invalidateQueries({ queryKey: providerAccountsKey });
    });
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());

    await act(async () => {
      vi.advanceTimersByTime(31_000);
    });
    fireEvent.click(screen.getByRole("button", { name: "tick" }));
    expect(
      Date.now() - (queryClient.getQueryState(providerAccountsKey)?.dataUpdatedAt ?? 0),
    ).toBeGreaterThan(30_000);
    expect(screen.queryByRole("alert")).toBeNull();

    enabled = false;
    await act(async () => {
      await queryClient.invalidateQueries({ queryKey: providerAccountsKey });
    });
    expect((await screen.findByRole("alert")).textContent).toContain("지금 켜진 계정이 없어요");
  } finally {
    vi.useRealTimers();
  }
});

it("shows the help and keeps the draft when a decision reply gets 409", async () => {
  const { client, session } = await chat("claude");
  client.sendMessage = vi.fn(async () => {
    throw new ApiRequestError(409, "account_unavailable", "server words");
  });
  act(() => useComposerStore.getState().setText(session.id, "적던 글"));
  const { queryClient } = renderWithClient(
    <>
      <SessionDecisionSurfaces
        sessionId={session.id}
        current
        rendered={[
          {
            entry: {
              blockId: "b1",
              fenceIndex: 0,
              block: {
                kind: "choice_list",
                title: "방식 선택",
                content: { options: [{ id: "a", title: "안 A" }] },
              },
            },
            generic: null,
          },
        ]}
      />
      <SessionComposer session={session} running={false} />
    </>,
    client,
    { withRouter: true },
  );
  await waitFor(() => expect(queryClient.getQueryData(snapshotKey)).toBeTruthy());
  fireEvent.click(await screen.findByRole("button", { name: "안 A" }));
  fireEvent.click(screen.getByRole("button", { name: "선택" }));

  expect((await screen.findByRole("alert")).textContent).toContain(HELP);
  expect(getDraft(useComposerStore.getState(), session.id).text).toBe("적던 글");
  expect(screen.queryByText("전송하지 못했습니다. 다시 선택해 주세요.")).toBeNull();
});

it("navigates to the session screen when Pick account is clicked outside main view", async () => {
  const { client, session } = await chat("claude");
  act(() => useLayoutStore.setState({ activeRightSessionId: "other-session" }));
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const rootRoute = createRootRoute();
  const homeRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/",
    component: () => <AccountUnavailableNotice sessionId={session.id} />,
  });
  const sessionRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/sessions/$sessionId",
    component: () => null,
  });
  const history = createMemoryHistory({ initialEntries: ["/"] });
  const router = createRouter({
    routeTree: rootRoute.addChildren([homeRoute, sessionRoute]),
    history,
  });
  render(
    <ClientProvider client={client}>
      <QueryClientProvider client={queryClient}>
        <RouterProvider router={router} />
      </QueryClientProvider>
    </ClientProvider>,
  );

  fireEvent.click(await screen.findByRole("button", { name: "계정 고르기" }));
  await waitFor(() => expect(history.location.pathname).toBe(`/sessions/${session.id}`));
  expect(useUiStore.getState().accountPickerRequest).toBeNull();
});

it("keeps login and identity recheck notices visible while enabled until verified, preserving draft", async () => {
  const { client, session: base } = await chat("claude");
  const session = { ...base, accountId: "account-0" };
  const listed = await client.providerAccounts.list();
  const [template] = listed.accounts;
  if (!template) throw new Error("no mock account");
  let verificationState: "needs_login" | "unverified" | "verified" = "needs_login";
  client.providerAccounts.list = vi.fn(async () => ({
    ...listed,
    accounts: [
      {
        ...template,
        account: {
          ...template.account,
          id: "account-0",
          providerKind: "claude" as typeof template.account.providerKind,
          enabled: true,
          archivedAt: null,
        },
        status: { ...template.status, verificationState },
      },
    ],
  }));
  const sendMessage = vi
    .fn()
    .mockRejectedValueOnce(new ApiRequestError(409, "account_login_required", "login required"))
    .mockRejectedValueOnce(
      new ApiRequestError(409, "account_identity_unverified", "identity unverified"),
    );
  client.sendMessage = sendMessage;
  act(() => useComposerStore.getState().setText(session.id, "보존할 초안"));

  const { queryClient } = renderWithClient(
    <SessionComposer session={session} running={false} />,
    client,
    {
      withRouter: true,
    },
  );
  await waitFor(() => expect(queryClient.getQueryData(providerAccountsKey)).toBeTruthy());

  fireEvent.click(screen.getByRole("button", { name: /전송|보내기|Send/i }));
  expect((await screen.findByRole("alert")).textContent).toContain("로그인이 필요합니다.");
  expect(getDraft(useComposerStore.getState(), session.id).text).toBe("보존할 초안");
  expect(toast.error).not.toHaveBeenCalled();

  await act(async () => {
    await queryClient.refetchQueries({ queryKey: providerAccountsKey });
  });
  expect(screen.getByRole("alert").textContent).toContain("로그인이 필요합니다.");
  expect(sendMessage).toHaveBeenCalledTimes(1);

  verificationState = "unverified";
  fireEvent.click(screen.getByRole("button", { name: /전송|보내기|Send/i }));
  expect((await screen.findByRole("alert")).textContent).toContain(
    "계정 신원을 아직 확인하지 못했습니다.",
  );
  expect(getDraft(useComposerStore.getState(), session.id).text).toBe("보존할 초안");
  expect(sendMessage).toHaveBeenCalledTimes(2);

  verificationState = "verified";
  await act(async () => {
    await queryClient.refetchQueries({ queryKey: providerAccountsKey });
  });
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  expect(sendMessage).toHaveBeenCalledTimes(2);
});
