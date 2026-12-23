import type { Session } from "@codeden/contracts";
import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { SessionComposer } from "@/components/composer/composer";
import { ErrorCard } from "@/components/thread/cards/simple-cards";
import { ApiRequestError } from "@/lib/api/http";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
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
  return { client, session: { ...found, provider, accountId: "gone", status: "idle" as const } };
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

const gone = () => new ApiRequestError(409, "account_unavailable", "server words");

it.each(["claude", "acme"])("sends the kept text with the %s default login", async (provider) => {
  const { client, session } = await chat(provider);
  const listed = await client.providerAccounts.list();
  client.providerAccounts.list = vi.fn(async () => ({ ...listed, accounts: [] }));
  const sendMessage = vi.fn(async () => {});
  sendMessage.mockRejectedValueOnce(gone());
  client.sendMessage = sendMessage;
  act(() => useComposerStore.getState().setText(session.id, "이어서 해 줘"));
  renderWithClient(<SessionComposer session={session} running={false} />, client, {
    withRouter: true,
  });
  fireEvent.click(await screen.findByRole("button", { name: /^(Send|전송)$/ }));
  fireEvent.click(await screen.findByRole("button", { name: "기본 로그인으로 보내기" }));

  await waitFor(() => expect(sendMessage).toHaveBeenCalledTimes(2));
  expect(sendMessage).toHaveBeenLastCalledWith(
    session.id,
    expect.objectContaining({ text: "이어서 해 줘" }),
    "send",
    {
      modelSelection: {
        provider,
        accountId: `host:${provider}`,
        model: session.model ?? "default",
      },
    },
  );
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  expect(getDraft(useComposerStore.getState(), session.id).text).toBe("");
});

it("offers no default login while two accounts of the provider are on", async () => {
  const { client, session } = await chat("claude");
  const listed = await client.providerAccounts.list();
  const [first] = listed.accounts;
  if (!first) throw new Error("no mock account");
  const list = vi.fn(async () => ({
    ...listed,
    accounts: ["a", "b"].map((id) => ({
      ...first,
      account: {
        ...first.account,
        id,
        providerKind: "claude" as const,
        enabled: true,
        archivedAt: null,
      },
    })),
  }));
  client.providerAccounts.list = list;
  client.sendMessage = vi.fn(async () => {
    throw gone();
  });
  act(() => useComposerStore.getState().setText(session.id, "이어서 해 줘"));
  renderWithClient(<SessionComposer session={session} running={false} />, client, {
    withRouter: true,
  });
  fireEvent.click(await screen.findByRole("button", { name: /^(Send|전송)$/ }));
  await screen.findByRole("alert");
  await waitFor(() => expect(list).toHaveBeenCalled());
  expect(screen.queryByRole("button", { name: "기본 로그인으로 보내기" })).toBeNull();
});

it("puts the chosen login into the request body", async () => {
  const request = vi.fn(async (_url: string, _init?: RequestInit) =>
    Response.json({ status: "sent" }),
  );
  vi.stubGlobal("fetch", request);
  try {
    const modelSelection = { provider: "acme", accountId: "host:acme", model: "default" };
    await createHttpClient("http://desk").sendMessage("s1", { text: "x" }, "send", {
      modelSelection,
    });
    expect(JSON.parse(String(request.mock.calls[0]?.[1]?.body)).modelSelection).toEqual(
      modelSelection,
    );
  } finally {
    vi.unstubAllGlobals();
  }
});
