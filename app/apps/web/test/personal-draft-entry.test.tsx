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
  const server = { context: () => Response.json(owner), create };
  const request = vi.spyOn(globalThis, "fetch").mockImplementation(async (url) => {
    const path = String(url);
    if (path.endsWith("/personal-assist/context")) return server.context();
    if (path.includes("/personal-assist/style?"))
      return Response.json({ accountId: "mine", styleActive: true, examples: [example] });
    if (path.endsWith("/personal-assist/drafts")) return server.create();
    if (path.endsWith(`/personal-assist/drafts/${requestId}/apply-style`))
      return Response.json({ requestId, styledDraft });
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
  const posts = () => request.mock.calls.filter(([, options]) => options?.method === "POST");
  const bodies = () => posts().map(([, options]) => JSON.parse(String(options?.body)));
  return { ...view, server, request, posts, bodies };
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
  const { posts, bodies } = setup();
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
  expect(requestField()).toHaveProperty("value", input);
  expect(posts()).toHaveLength(1);
  server.create = () => Response.json({ requestId, draft });
  clickCreate();
  expect(await screen.findByRole("textbox", { name: "Personal reply draft" })).toBeTruthy();
  expect(bodies()[1]).toEqual(bodies()[0]);
});
