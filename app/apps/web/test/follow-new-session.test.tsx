import type { Session } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactElement } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { SessionComposer } from "@/components/composer/composer";
import { ErrorCard } from "@/components/thread/cards/simple-cards";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { sendToSession } from "@/lib/send-to-session";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useLayoutStore } from "@/stores/layout";
import { useLocaleStore } from "@/stores/locale";
import { useUiStore } from "@/stores/ui";

const TITLE = "새 대화에서 이어졌어요";
const BODY =
  "마지막에 보낸 말은 새 대화로 이어졌어요. 여기 있던 대화와 쓰던 글은 그대로 남아 있어요.";

async function chat() {
  const client = createMockClient();
  const found = (await client.getSnapshot()).sessions.find(
    (s) => s.role === "agent" && s.projectId && !s.archivedAt && !s.forkedFrom,
  );
  if (!found) throw new Error("no agent session");
  return { client, session: { ...found, status: "idle" as const } };
}

function open(ui: ReactElement, client: CodeDenClient, path: string) {
  const router = createRouter({
    routeTree: createRootRoute({ component: () => ui }),
    history: createMemoryHistory({ initialEntries: [path] }),
  });
  render(
    <ClientProvider client={client}>
      <QueryClientProvider
        client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
      >
        <TooltipProvider>
          <RouterProvider router={router} />
        </TooltipProvider>
      </QueryClientProvider>
    </ClientProvider>,
  );
  return router;
}

const composer = (session: Session) => <SessionComposer session={session} running={false} />;

async function say(session: Session, text: string) {
  await screen.findByRole("button", { name: /^(Send|전송)$/ });
  act(() => useComposerStore.getState().setText(session.id, text));
  fireEvent.click(screen.getByRole("button", { name: /^(Send|전송)$/ }));
}

beforeEach(() => act(() => useLocaleStore.getState().setLanguage("ko")));
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  useUiStore.setState({ movedSessions: {} });
  useLayoutStore.setState({ sideChat: null });
});

it("opens the new chat the server names and leaves a card in the old one", async () => {
  const { client, session } = await chat();
  client.sendMessage = vi.fn(async () => "moved-chat");
  const router = open(composer(session), client, `/sessions/${session.id}`);

  await say(session, "이어서 해 줘");

  await waitFor(() => expect(router.state.location.pathname).toBe("/sessions/moved-chat"));
  expect(screen.getByText(TITLE)).toBeTruthy();
  expect(screen.getByText(BODY)).toBeTruthy();
  expect(screen.getByRole("button", { name: "새 대화 열기" }).textContent).toBe("열기");
  expect(getDraft(useComposerStore.getState(), session.id).text).toBe("");
});

it.each(["same", "nothing"])("stays without a card when the server names %s", async (named) => {
  const { client, session } = await chat();
  const send = vi.fn(async () => (named === "same" ? session.id : undefined));
  client.sendMessage = send;
  const router = open(composer(session), client, `/sessions/${session.id}`);

  await say(session, "이어서 해 줘");

  await waitFor(() => expect(send).toHaveBeenCalled());
  await act(async () => {});
  expect(router.state.location.pathname).toBe(`/sessions/${session.id}`);
  expect(screen.queryByText(TITLE)).toBeNull();
});

it("does not move someone who left before the answer, and the card opens the new chat", async () => {
  const { client, session } = await chat();
  let answer: (id: string) => void = () => {};
  client.sendMessage = vi.fn(
    () =>
      new Promise<string>((resolve) => {
        answer = resolve;
      }),
  );
  const router = open(composer(session), client, `/sessions/${session.id}`);
  await say(session, "이어서 해 줘");
  await waitFor(() => expect(client.sendMessage).toHaveBeenCalled());

  await act(() => router.navigate({ to: "/search", search: {} }));
  await act(async () => answer("moved-chat"));

  expect(router.state.location.pathname).toBe("/search");
  fireEvent.click(screen.getByRole("button", { name: "새 대화 열기" }));
  await waitFor(() => expect(router.state.location.pathname).toBe("/sessions/moved-chat"));
});

it("takes the card away once a later message stays in the old chat", async () => {
  const { client, session } = await chat();
  const answers = ["moved-chat", session.id];
  client.sendMessage = vi.fn(async () => answers.shift());
  open(composer(session), client, "/");

  await say(session, "하나");
  expect(await screen.findByText(TITLE)).toBeTruthy();
  await say(session, "둘");

  await waitFor(() => expect(screen.queryByText(TITLE)).toBeNull());
});

it("keeps the result of the message sent last when answers arrive out of order", async () => {
  const { client, session } = await chat();
  const waiting: ((id: string) => void)[] = [];
  client.sendMessage = vi.fn(
    () =>
      new Promise<string>((resolve) => {
        waiting.push(resolve);
      }),
  );
  open(
    <>
      <ErrorCard
        item={{
          id: "e1",
          kind: "error",
          status: "completed",
          error: { code: "overloaded", message: "busy", retryable: true },
        }}
        sessionId={session.id}
        retryTurnId="t1"
      />
      {composer(session)}
    </>,
    client,
    "/",
  );
  await say(session, "하나");
  fireEvent.click(screen.getByRole("button", { name: /retry|다시/i }));
  await waitFor(() => expect(waiting).toHaveLength(2));

  await act(async () => waiting[1]?.("later-chat"));
  await act(async () => waiting[0]?.(session.id));

  expect(screen.getByText(TITLE)).toBeTruthy();
  expect(useUiStore.getState().movedSessions[session.id]?.to).toBe("later-chat");
});

it("opens the new chat in the side panel when the old one was asked there", async () => {
  const { client, session } = await chat();
  client.sendMessage = vi.fn(async () => "moved-chat");
  useLayoutStore.setState({ sideChat: { parentSessionId: "parent", sessionId: session.id } });
  const router = open(composer(session), client, "/sessions/parent");

  await say(session, "이어서 해 줘");

  await waitFor(() => expect(useLayoutStore.getState().sideChat?.sessionId).toBe("moved-chat"));
  expect(router.state.location.pathname).toBe("/sessions/parent");
});

it("reads the session a role chat message went to", async () => {
  const { client, session } = await chat();
  client.orchestration.send = vi.fn(async () => ({
    sessionId: "moved-chat",
    status: "sent" as const,
  }));

  await expect(
    sendToSession(client, { ...session, role: "pm" }, { text: "안녕" }, "queue"),
  ).resolves.toBe("moved-chat");
});

it.each([
  [{ status: "running", sessionId: "moved-chat" }, "moved-chat"],
  [{ status: "running" }, undefined],
  [{ status: "running", sessionId: "" }, undefined],
])("reads %j from the send answer", async (answer, expected) => {
  vi.stubGlobal(
    "fetch",
    vi.fn(
      async () =>
        new Response(JSON.stringify(answer), { headers: { "content-type": "application/json" } }),
    ),
  );
  const client = createHttpClient("http://example.invalid");

  await expect(client.sendMessage("old-chat", { text: "안녕" }, "send")).resolves.toBe(expected);
});
