import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { PersonalDraftEditor } from "@/components/settings/personal-draft-editor";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { FakeBroadcastChannel } from "./fake-broadcast-channel";
import { renderWithClient } from "./utils";

const owner = { accountId: "mine", deviceId: "browser" };
const requestId = "reply-1";
const draft = "목요일 오후 2시에 뵙겠습니다";
const styledDraft = "좋아요, 목요일 오후 2시에 뵐게요!";

beforeEach(() => {
  FakeBroadcastChannel.reset();
  vi.stubGlobal("BroadcastChannel", FakeBroadcastChannel);
  useConnectionStore.setState({ auth: "ok", disconnected: false, checkingDrafts: false });
  useLocaleStore.getState().setLanguage("en");
});
afterEach(() => {
  vi.restoreAllMocks();
  act(() => useConnectionStore.setState(useConnectionStore.getInitialState()));
  vi.unstubAllGlobals();
});

function Parent() {
  const [renders, setRenders] = useState(0);
  return (
    <>
      <button type="button" onClick={() => setRenders((n) => n + 1)}>
        Parent {renders}
      </button>
      <PersonalDraftEditor draft={{ requestId, draft }} owner={{ ...owner }} />
    </>
  );
}

function setup(available = true, reply?: () => Response | Promise<Response>) {
  const respond = reply ?? (() => Response.json({ requestId, styledDraft }));
  const request = vi.spyOn(globalThis, "fetch").mockImplementation(async (url) => {
    if (String(url).endsWith("/personal-assist/context")) return Response.json(owner);
    if (String(url).includes("/personal-assist/style?"))
      return Response.json({ accountId: owner.accountId, styleActive: false, examples: [] });
    return respond();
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
  const view = renderWithClient(<Parent />, client);
  const posts = () => request.mock.calls.filter(([, options]) => options?.method === "POST");
  return { ...view, request, posts };
}

it("shows nothing and sends nothing while the capability is disabled", async () => {
  const { queryClient, request } = setup(false);
  await waitFor(() => expect(queryClient.getQueryData(snapshotKey)).toBeDefined());
  expect(screen.queryByRole("textbox")).toBeNull();
  act(() => {
    window.dispatchEvent(new Event("focus"));
    document.dispatchEvent(new Event("visibilitychange"));
  });
  expect(request).not.toHaveBeenCalled();
  expect(FakeBroadcastChannel.created).toBe(0);
});

it("keeps every one of several inputs dispatched in one batch", async () => {
  setup();
  const input = await screen.findByRole("textbox");
  act(() => {
    for (const value of ["a", "ab", "abc"]) fireEvent.change(input, { target: { value } });
  });
  expect(input).toHaveProperty("value", "abc");
});

it("applies only on request and undoes to the exact original", async () => {
  const { posts } = setup();
  const input = await screen.findByRole("textbox", { name: "Personal reply draft" });
  expect(input).toHaveProperty("value", draft);
  expect(posts()).toHaveLength(0);
  const apply = screen.getByRole("button", { name: "Apply once" });
  fireEvent.click(apply);
  fireEvent.click(apply);
  fireEvent.click(await screen.findByRole("button", { name: "Undo" }));
  expect(input).toHaveProperty("value", draft);
  expect(document.activeElement).toBe(input);
  expect(apply).toHaveProperty("disabled", true);
  expect(posts()).toHaveLength(1);
});

it("keeps typed text and withdraws undo after an edit", async () => {
  setup();
  const input = await screen.findByRole("textbox");
  fireEvent.click(screen.getByRole("button", { name: "Apply once" }));
  await screen.findByRole("button", { name: "Undo" });
  expect(input).toHaveProperty("value", styledDraft);
  fireEvent.change(input, { target: { value: "edited" } });
  expect(input).toHaveProperty("value", "edited");
  expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
  expect(screen.getByRole("button", { name: "Apply once" })).toHaveProperty("disabled", true);
});

it("keeps text typed while the request runs", async () => {
  const pending = Promise.withResolvers<Response>();
  const { posts } = setup(true, () => pending.promise);
  const input = await screen.findByRole("textbox");
  fireEvent.click(screen.getByRole("button", { name: "Apply once" }));
  await waitFor(() => expect(posts()).toHaveLength(1));
  fireEvent.change(input, { target: { value: "edited" } });
  await act(async () => pending.resolve(Response.json({ requestId, styledDraft })));
  expect(input).toHaveProperty("value", "edited");
  expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
});

it("cancels a pending request and keeps the original", async () => {
  const pending = Promise.withResolvers<Response>();
  const { posts } = setup(true, () => pending.promise);
  const input = await screen.findByRole("textbox");
  fireEvent.click(screen.getByRole("button", { name: "Apply once" }));
  await waitFor(() => expect(posts()).toHaveLength(1));
  fireEvent.click(screen.getByRole("button", { name: "Cancel applying" }));
  await act(async () => pending.resolve(Response.json({ requestId, styledDraft })));
  expect(input).toHaveProperty("value", draft);
  expect(screen.getByRole("status").textContent).toContain("cancelled");
});

it("explains a refusal without showing server text", async () => {
  setup(true, () =>
    Response.json(
      { error: { code: "style_unavailable", message: "private server text" } },
      { status: 409 },
    ),
  );
  await screen.findByRole("textbox");
  fireEvent.click(screen.getByRole("button", { name: "Apply once" }));
  await screen.findByText(/No saved examples/);
  expect(screen.queryByText(/private server text/)).toBeNull();
  expect(screen.getByRole("button", { name: "Apply once" })).toHaveProperty("disabled", false);
});

it("removes the draft for good after a disconnect and reconnect", async () => {
  const { request } = setup();
  await screen.findByRole("textbox");
  act(() => useConnectionStore.getState().markDisconnected(1));
  expect(screen.queryByRole("textbox")).toBeNull();
  const calls = request.mock.calls.length;
  act(() => useConnectionStore.getState().markHealthy(2));
  expect(screen.queryByRole("textbox")).toBeNull();
  expect(screen.getByRole("status").textContent).toContain("cleared");
  expect(request).toHaveBeenCalledTimes(calls);
});

it("keeps edits when its parent renders again", async () => {
  setup();
  const input = await screen.findByRole("textbox");
  fireEvent.change(input, { target: { value: "edited" } });
  fireEvent.click(screen.getByRole("button", { name: "Parent 0" }));
  expect(screen.getByRole("button", { name: "Parent 1" })).toBeTruthy();
  expect(screen.getByRole("textbox")).toHaveProperty("value", "edited");
});

it("opens again after a failed account check", async () => {
  const { request } = setup();
  request.mockRejectedValueOnce(new TypeError("network"));
  fireEvent.click(await screen.findByRole("button", { name: "Open draft again" }));
  expect(await screen.findByRole("textbox")).toHaveProperty("value", draft);
});
