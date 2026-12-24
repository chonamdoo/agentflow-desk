import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ResponseStyleSettingsSection } from "@/components/settings/response-style";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const owner = { accountId: "mine", deviceId: "browser" };
const requestId = "reply-1";
const evaluatePath = "/personal-assist/suggestions/evaluate";
const input = "Confirm Thursday at 2";
const draft = "목요일 오후 2시에 뵙겠습니다";
const styledDraft = "좋아요, 목요일 오후 2시에 뵐게요!";
const example = { accountId: "mine", exampleId: "saved-1", text: "Thanks!", createdAtMs: 45 };

beforeEach(() => {
  vi.stubGlobal("BroadcastChannel", undefined);
  useConnectionStore.setState({ auth: "ok", disconnected: false, checkingDrafts: false });
  useLocaleStore.getState().setLanguage("en");
});
afterEach(() => {
  vi.restoreAllMocks();
  act(() => useConnectionStore.setState(useConnectionStore.getInitialState()));
  vi.unstubAllGlobals();
});

function setup({
  available = true,
  create = () => Response.json({ requestId, draft }),
}: {
  available?: boolean;
  create?: () => Response | Promise<Response>;
} = {}) {
  const server = {
    context: (): Response | Promise<Response> => Response.json(owner),
    create,
  };
  const request = vi.spyOn(globalThis, "fetch").mockImplementation(async (url) => {
    const path = String(url);
    if (path.endsWith("/personal-assist/context")) return server.context();
    if (path.includes("/personal-assist/style?")) {
      const accountId = new URL(path, "http://localhost").searchParams.get("accountId");
      return Response.json({
        accountId,
        styleActive: true,
        examples: [{ ...example, accountId }],
      });
    }
    if (path.endsWith("/personal-assist/drafts")) return server.create();
    if (path.endsWith(`/personal-assist/drafts/${requestId}/apply-style`))
      return Response.json({ requestId, styledDraft });
    if (path.includes("/personal-assist/preferences?")) {
      const accountId = new URL(path, "http://localhost").searchParams.get("accountId");
      return Response.json({
        preferences: {
          accountId,
          feature: "reply_style",
          optedOut: false,
          snoozedUntilMs: null,
          dismissedAtMs: null,
        },
      });
    }
    if (path.endsWith(evaluatePath))
      return Response.json({ decision: "none", reason: "insufficient_signals" });
    throw new Error("Unexpected request");
  });
  const client = createMockClient();
  const get = client.getSnapshot;
  client.getSnapshot = async () => ({
    ...(await get()),
    capabilities: {
      schema: 1,
      items: {
        "personal_assist.reply_style": available
          ? { state: "available" }
          : { state: "unavailable", reason: "disabled" },
      },
    },
  });
  const view = renderWithClient(<ResponseStyleSettingsSection />, client);
  const isEvaluation = (url: unknown) => String(url).endsWith(evaluatePath);
  const posts = () =>
    request.mock.calls.filter(([url, options]) => options?.method === "POST" && !isEvaluation(url));
  const evaluations = () => request.mock.calls.filter(([url]) => isEvaluation(url));
  const bodies = () => posts().map(([, options]) => JSON.parse(String(options?.body)));
  return { ...view, server, request, posts, bodies, evaluations };
}

const requestField = () => screen.queryByRole("textbox", { name: "Describe the reply you need" });
const draftField = () => screen.queryByRole("textbox", { name: "Personal reply draft" });

async function compose() {
  fireEvent.click(await screen.findByRole("button", { name: "Start a reply draft" }));
  const field = screen.getByRole("textbox", { name: "Describe the reply you need" });
  fireEvent.change(field, { target: { value: input } });
  return field;
}
function clickCreate() {
  fireEvent.click(screen.getByRole("button", { name: "Create draft" }));
}

it("offers nothing and requests nothing while the capability is disabled", async () => {
  const { queryClient, request } = setup({ available: false });
  await waitFor(() => expect(queryClient.getQueryData(snapshotKey)).toBeDefined());
  expect(screen.getByTestId("response-style-section")).toBeTruthy();
  expect(screen.queryByText("Write a personal reply")).toBeNull();
  expect(request).not.toHaveBeenCalled();
});

it("offers nothing when the server refuses this connection", async () => {
  const { server, request } = setup();
  server.context = () => Response.json({}, { status: 403 });
  await waitFor(() => expect(request).toHaveBeenCalled());
  await act(async () => {});
  expect(screen.queryByText("Write a personal reply")).toBeNull();
});

it("creates only on request, then applies a style and undoes it", async () => {
  const { posts, bodies, evaluations } = setup();
  const field = await compose();
  fireEvent.keyDown(field, { key: "Enter" });
  expect(posts()).toHaveLength(0);
  const create = screen.getByRole("button", { name: "Create draft" });
  fireEvent.click(create);
  fireEvent.click(create);
  const editor = await screen.findByRole("textbox", { name: "Personal reply draft" });
  expect(editor).toHaveProperty("value", draft);
  expect(posts()).toHaveLength(1);
  expect(bodies()[0]).toEqual({
    clientRequestId: expect.stringMatching(/^[0-9a-f-]{36}$/),
    input,
  });
  expect(posts()[0]?.[1]).toMatchObject({ credentials: "include", cache: "no-store" });
  await waitFor(() => expect(evaluations()).toHaveLength(1));
  expect(JSON.parse(String(evaluations()[0]?.[1]?.body))).toEqual({ ...owner, requestId });
  fireEvent.click(screen.getByRole("button", { name: "Apply once" }));
  const undo = await screen.findByRole("button", { name: "Undo" });
  expect(editor).toHaveProperty("value", styledDraft);
  fireEvent.click(undo);
  expect(editor).toHaveProperty("value", draft);
  expect(posts()).toHaveLength(2);
});

it("keeps an edited draft until the user discards it", async () => {
  const { posts } = setup();
  await compose();
  clickCreate();
  const editor = await screen.findByRole("textbox", { name: "Personal reply draft" });
  fireEvent.change(editor, { target: { value: "edited" } });
  expect(screen.queryByRole("button", { name: "Create draft" })).toBeNull();
  expect(draftField()).toHaveProperty("value", "edited");
  fireEvent.click(screen.getByRole("button", { name: "Discard and start a new draft" }));
  expect(draftField()).toBeNull();
  expect(requestField()).toHaveProperty("value", "");
  expect(posts()).toHaveLength(1);
});

it.each([
  ["network", true],
  ["draft_pending", true],
  ["draft_failed", false],
  ["draft_request_conflict", false],
])("retries only by hand after %s and reuses the request ID: %s", async (failure, reused) => {
  const { server, posts, bodies } = setup({
    create: () => {
      if (failure === "network") throw new TypeError("private network text");
      return Response.json(
        { error: { code: failure, message: "private server text" } },
        { status: failure === "draft_failed" ? 502 : 409 },
      );
    },
  });
  const field = await compose();
  clickCreate();
  const alert = await screen.findByRole("alert");
  expect(alert.textContent).not.toContain("private");
  expect(field).toHaveProperty("value", input);
  expect(posts()).toHaveLength(1);
  server.create = () => Response.json({ requestId, draft });
  clickCreate();
  await screen.findByRole("textbox", { name: "Personal reply draft" });
  const [first, second] = bodies();
  expect(second.clientRequestId === first.clientRequestId).toBe(reused);
});

it("uses a new request ID after the text changes", async () => {
  const { bodies } = setup({ create: () => Promise.reject(new TypeError("network")) });
  const field = await compose();
  clickCreate();
  await screen.findByRole("alert");
  fireEvent.change(field, { target: { value: "Something else" } });
  clickCreate();
  await waitFor(() => expect(bodies()).toHaveLength(2));
  await screen.findByRole("alert");
  const [first, second] = bodies();
  expect(second.clientRequestId).not.toBe(first.clientRequestId);
});

it("explains rejected text without showing the server error", async () => {
  setup({
    create: () =>
      Response.json({ error: { code: "secret_detected", message: "private" } }, { status: 400 }),
  });
  const field = await compose();
  clickCreate();
  expect((await screen.findByRole("alert")).textContent).toContain("Could not use this text");
  expect(field).toHaveProperty("value", input);
});

it.each([
  { ...owner, accountId: "other" },
  { ...owner, deviceId: "next" },
])("drops the result when the context becomes %o", async (next) => {
  const pending = Promise.withResolvers<Response>();
  const { server, posts } = setup({ create: () => pending.promise });
  await compose();
  clickCreate();
  await waitFor(() => expect(posts()).toHaveLength(1));
  server.context = () => Response.json(next);
  await act(async () => pending.resolve(Response.json({ requestId, draft })));
  await waitFor(() => expect(requestField()).toBeNull());
  expect(draftField()).toBeNull();
  expect(screen.queryByDisplayValue(input)).toBeNull();
  expect(posts()).toHaveLength(1);
});

it.each([401, 403, 503])("clears the request when access is lost (%i)", async (status) => {
  const { server, posts } = setup({ create: () => Response.json({}, { status }) });
  await compose();
  server.create = () => {
    server.context = () => Response.json({}, { status });
    return Response.json({}, { status });
  };
  clickCreate();
  await waitFor(() => expect(screen.queryByText("Write a personal reply")).toBeNull());
  await waitFor(() => expect(screen.queryByText(example.text)).toBeNull());
  expect(posts()).toHaveLength(1);
});

it.each(["disconnect", "account", "capability", "close", "unmount"])(
  "aborts and ignores a late result after %s",
  async (event) => {
    const pending = Promise.withResolvers<Response>();
    const { posts, queryClient, unmount } = setup({ create: () => pending.promise });
    await compose();
    clickCreate();
    await waitFor(() => expect(posts()).toHaveLength(1));
    act(() => {
      if (event === "disconnect") useConnectionStore.getState().markDisconnected(1);
      if (event === "account") useConnectionStore.setState({ accountScope: "next-account" });
      if (event === "capability")
        queryClient.setQueryData(snapshotKey, (current: object | undefined) => ({
          ...current,
          capabilities: { schema: 1, items: {} },
        }));
      if (event === "close")
        fireEvent.click(screen.getByRole("button", { name: "Close draft request" }));
      if (event === "unmount") unmount();
    });
    await waitFor(() => expect(posts()[0]?.[1]?.signal?.aborted).toBe(true));
    if (event === "disconnect") act(() => useConnectionStore.getState().markHealthy(2));
    await act(async () => pending.resolve(Response.json({ requestId, draft })));
    expect(draftField()).toBeNull();
    expect(requestField()).toBeNull();
    expect(posts()).toHaveLength(1);
  },
);

it("stops waiting while hidden and checks the same request only by hand", async () => {
  const pending = Promise.withResolvers<Response>();
  const { server, posts, bodies } = setup({ create: () => pending.promise });
  await compose();
  clickCreate();
  await waitFor(() => expect(posts()).toHaveLength(1));
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
  act(() => {
    document.dispatchEvent(new Event("visibilitychange"));
  });
  expect(posts()[0]?.[1]?.signal?.aborted).toBe(true);
  await act(async () => pending.resolve(Response.json({ requestId, draft })));
  expect(draftField()).toBeNull();
  hidden.mockReturnValue(false);
  await act(async () => {
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await waitFor(() => expect(requestField()).toHaveProperty("value", input));
  expect(posts()).toHaveLength(1);
  server.create = () => Response.json({ requestId, draft });
  clickCreate();
  expect(await screen.findByRole("textbox", { name: "Personal reply draft" })).toBeTruthy();
  expect(bodies()[1]).toEqual(bodies()[0]);
});

function changeVisibility(hidden: boolean) {
  vi.spyOn(document, "hidden", "get").mockReturnValue(hidden);
  document.dispatchEvent(new Event("visibilitychange"));
}
function expectNothingShown() {
  expect(requestField()).toBeNull();
  expect(draftField()).toBeNull();
  expect(screen.queryByDisplayValue(input)).toBeNull();
  expect(screen.queryByDisplayValue("edited")).toBeNull();
  expect(screen.queryByText("Write a personal reply")).toBeNull();
  for (const name of [
    "Start a reply draft",
    "Create draft",
    "Close draft request",
    "Discard and start a new draft",
    "Apply once",
    "Undo",
  ])
    expect(screen.queryByRole("button", { name, hidden: true })).toBeNull();
}
async function composeDraft() {
  await compose();
  clickCreate();
  const editor = await screen.findByRole("textbox", { name: "Personal reply draft" });
  fireEvent.change(editor, { target: { value: "edited" } });
}
const stages = ["request", "draft"] as const;

it.each(stages)("shows the %s again only after the same owner is confirmed", async (stage) => {
  const { server, posts } = setup();
  await (stage === "request" ? compose() : composeDraft());
  const sent = posts().length;
  act(() => changeVisibility(true));
  expectNothingShown();
  const gate = Promise.withResolvers<void>();
  const context = vi.fn(async () => {
    await gate.promise;
    return Response.json(owner);
  });
  server.context = context;
  await act(async () => changeVisibility(false));
  expect(context).toHaveBeenCalled();
  expectNothingShown();
  await act(async () => gate.resolve());
  await waitFor(() =>
    expect(stage === "request" ? requestField() : draftField()).toHaveProperty(
      "value",
      stage === "request" ? input : "edited",
    ),
  );
  expect(posts()).toHaveLength(sent);
});

it.each(
  stages.flatMap((stage) => [
    { stage, next: { ...owner, accountId: "other" } },
    { stage, next: { ...owner, deviceId: "next" } },
  ]),
)("discards the $stage when the owner became $next while hidden", async ({ stage, next }) => {
  const { server, posts } = setup();
  await (stage === "request" ? compose() : composeDraft());
  const sent = posts().length;
  act(() => changeVisibility(true));
  const gate = Promise.withResolvers<void>();
  server.context = async () => {
    await gate.promise;
    return Response.json(next);
  };
  await act(async () => changeVisibility(false));
  expectNothingShown();
  await act(async () => gate.resolve());
  fireEvent.click(await screen.findByRole("button", { name: "Start a reply draft" }));
  expect(requestField()).toHaveProperty("value", "");
  expect(draftField()).toBeNull();
  expect(posts()).toHaveLength(sent);
});

it("stays empty after a temporary failure and keeps the request ID for the same owner", async () => {
  const { server, posts, bodies } = setup({
    create: () => Promise.reject(new TypeError("network")),
  });
  await compose();
  clickCreate();
  await screen.findByRole("alert");
  act(() => changeVisibility(true));
  const failing = vi.fn(() => Promise.reject(new TypeError("network")));
  server.context = failing;
  await act(async () => changeVisibility(false));
  await waitFor(() => expect(failing).toHaveBeenCalled());
  await act(async () => {});
  expectNothingShown();
  act(() => changeVisibility(true));
  server.context = () => Response.json(owner);
  server.create = () => Response.json({ requestId, draft });
  await act(async () => changeVisibility(false));
  await waitFor(() => expect(requestField()).toHaveProperty("value", input));
  expect(posts()).toHaveLength(1);
  clickCreate();
  await screen.findByRole("textbox", { name: "Personal reply draft" });
  expect(bodies()[1]).toEqual(bodies()[0]);
});

it("discards the request for good when access was revoked while hidden", async () => {
  const { server, posts } = setup();
  await compose();
  act(() => changeVisibility(true));
  const refused = vi.fn(() => Response.json({}, { status: 403 }));
  server.context = refused;
  await act(async () => changeVisibility(false));
  await waitFor(() => expect(refused).toHaveBeenCalled());
  await act(async () => {});
  expectNothingShown();
  act(() => changeVisibility(true));
  server.context = () => Response.json(owner);
  await act(async () => changeVisibility(false));
  fireEvent.click(await screen.findByRole("button", { name: "Start a reply draft" }));
  expect(requestField()).toHaveProperty("value", "");
  expect(posts()).toHaveLength(0);
});

it("ignores an older owner check after a rapid hide and return", async () => {
  const { server, posts } = setup();
  await compose();
  const older = Promise.withResolvers<void>();
  server.context = async () => {
    await older.promise;
    return Response.json(owner);
  };
  act(() => {
    changeVisibility(true);
    changeVisibility(false);
  });
  expectNothingShown();
  const newer = Promise.withResolvers<void>();
  server.context = async () => {
    await newer.promise;
    return Response.json({ ...owner, deviceId: "next" });
  };
  act(() => {
    changeVisibility(true);
    changeVisibility(false);
  });
  await act(async () => older.resolve());
  expectNothingShown();
  await act(async () => newer.resolve());
  fireEvent.click(await screen.findByRole("button", { name: "Start a reply draft" }));
  expect(requestField()).toHaveProperty("value", "");
  expect(posts()).toHaveLength(0);
});

it("cancels a pending request on a rapid hide and return without sending it again", async () => {
  const pending = Promise.withResolvers<Response>();
  const { posts } = setup({ create: () => pending.promise });
  await compose();
  clickCreate();
  await waitFor(() => expect(posts()).toHaveLength(1));
  act(() => {
    changeVisibility(true);
    changeVisibility(false);
  });
  expect(posts()[0]?.[1]?.signal?.aborted).toBe(true);
  await act(async () => pending.resolve(Response.json({ requestId, draft })));
  await waitFor(() => expect(requestField()).toHaveProperty("value", input));
  expect(screen.getByRole("button", { name: "Create draft" })).toHaveProperty("disabled", false);
  expect(draftField()).toBeNull();
  expect(posts()).toHaveLength(1);
});

it.each([
  { ...owner, accountId: "other" },
  { ...owner, deviceId: "next" },
])("sends nothing when the owner became %o before the click", async (next) => {
  const { server, posts } = setup();
  await compose();
  server.context = () => Response.json(next);
  clickCreate();
  await waitFor(() => expect(requestField()).toBeNull());
  expect(screen.queryByDisplayValue(input)).toBeNull();
  fireEvent.click(await screen.findByRole("button", { name: "Start a reply draft" }));
  expect(requestField()).toHaveProperty("value", "");
  expect(posts()).toHaveLength(0);
});
