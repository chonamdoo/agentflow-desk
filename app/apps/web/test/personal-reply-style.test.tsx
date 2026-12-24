import {
  type NetworkStatus,
  type PersonalAssistContext,
  PersonalStyleText,
} from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { PersonalReplyStyleSettings } from "@/components/settings/personal-reply-style";
import { NetworkSettings } from "@/components/settings/sections-network";
import { createMockClient } from "@/lib/api/mock";
import {
  openPersonalDevices,
  openPersonalStyle,
  personalStyleDevices,
  StyleSessionEnded,
} from "@/lib/api/personal-reply-style";
import { snapshotKey } from "@/lib/queries";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

vi.mock("@/lib/api/personal-suggestions", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/api/personal-suggestions")>()),
  fetchPersonalPreferencesForOwner: async ({ accountId }: PersonalAssistContext) => ({
    accountId,
    feature: "reply_style",
    optedOut: false,
    snoozedUntilMs: null,
    dismissedAtMs: null,
  }),
}));

const context = { accountId: "mine", deviceId: "browser" };
const saved = { accountId: "mine", exampleId: "saved-1", text: "Thanks!", createdAtMs: 45 };
const empty = { accountId: "mine", styleActive: false, examples: [] };
const full = { accountId: "mine", styleActive: true, examples: [saved] };

beforeEach(() => {
  vi.stubGlobal("BroadcastChannel", undefined);
  useConnectionStore.setState({ auth: "ok", disconnected: false, checkingDrafts: false });
  useLocaleStore.getState().setLanguage("en");
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  act(() => useConnectionStore.setState(useConnectionStore.getInitialState()));
});
function setup(available = true, status?: NetworkStatus) {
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
  if (status) client.network.status = async () => status;
  return renderWithClient(status ? <NetworkSettings /> : <PersonalReplyStyleSettings />, client);
}
function mockSession() {
  return vi
    .spyOn(globalThis, "fetch")
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json(empty))
    .mockResolvedValueOnce(Response.json(context));
}
it("does not query context without a capability", async () => {
  const request = vi.spyOn(globalThis, "fetch").mockRejectedValue(new Error("Unexpected"));
  const { queryClient } = setup(false);
  await waitFor(() => expect(queryClient.getQueryData(snapshotKey)).toBeDefined());
  expect(request).not.toHaveBeenCalled();
  expect(screen.queryByRole("textbox")).toBeNull();
});
it("requires a server-bound account and rejects examples outside that account", async () => {
  const request = vi
    .spyOn(globalThis, "fetch")
    .mockResolvedValueOnce(Response.json({ deviceId: "browser" }));
  await expect(openPersonalStyle(new AbortController().signal)).rejects.toThrow();
  expect(request).toHaveBeenCalledTimes(1);
  request
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(
      Response.json({ ...full, examples: [{ ...saved, accountId: "other" }] }),
    );
  await expect(openPersonalStyle(new AbortController().signal)).rejects.toThrow();
});
it("sends only on explicit save, deduplicates while saving and confirms revocation", async () => {
  const request = mockSession()
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json({ example: saved }, { status: 201 }))
    .mockResolvedValueOnce(Response.json(full))
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json({ revoked: true, deletedCount: 1 }))
    .mockResolvedValueOnce(Response.json(context));
  setup();
  const input = await screen.findByRole("textbox");
  fireEvent.change(input, { target: { value: " Thanks! " } });
  fireEvent.keyDown(input, { key: "Enter" });
  expect(request).toHaveBeenCalledTimes(3);
  const save = screen.getByRole("button", { name: "Save example" });
  fireEvent.click(save);
  fireEvent.click(save);
  expect(await screen.findByText(saved.text)).toBeTruthy();
  expect(request).toHaveBeenNthCalledWith(
    5,
    expect.stringMatching(/\/api\/personal-assist\/style\/examples$/),
    expect.objectContaining({
      method: "POST",
      body: JSON.stringify({ accountId: "mine", text: saved.text }),
    }),
  );
  fireEvent.click(screen.getByText("Stop using examples"));
  expect(request).toHaveBeenCalledTimes(7);
  fireEvent.click(screen.getByText("Delete all examples"));
  await waitFor(() => expect(screen.queryByText(saved.text)).toBeNull());
  expect(request).toHaveBeenCalledTimes(10);
  expect(request).toHaveBeenNthCalledWith(
    9,
    expect.stringMatching(/\/style\/revoke$/),
    expect.objectContaining({ method: "POST", body: JSON.stringify({ accountId: "mine" }) }),
  );
  expect(input).toHaveProperty("value", "");
});
it("deletes only a previously listed example for this account", async () => {
  const request = vi
    .spyOn(globalThis, "fetch")
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json(full))
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json({ deleted: true }))
    .mockResolvedValueOnce(Response.json(empty))
    .mockResolvedValueOnce(Response.json(context));
  setup();
  fireEvent.click(await screen.findByText("Delete example"));
  await waitFor(() => expect(screen.queryByText(saved.text)).toBeNull());
  expect(request).toHaveBeenNthCalledWith(
    5,
    expect.stringMatching(/\/style\/examples\/saved-1\?accountId=mine$/),
    expect.objectContaining({ method: "DELETE" }),
  );
});
it.each([
  { ...context, accountId: "other" },
  { ...context, deviceId: "next" },
])("discards unsaved text after context switches to %o", async (next) => {
  const request = mockSession().mockResolvedValueOnce(Response.json(next));
  setup();
  fireEvent.change(await screen.findByRole("textbox"), { target: { value: saved.text } });
  fireEvent.click(screen.getByText("Save example"));
  await waitFor(() => expect(screen.queryByRole("textbox")).toBeNull());
  expect(request).toHaveBeenCalledTimes(4);
});
it("aborts stale context checks on disconnect and reloads on reconnect", async () => {
  const deferred = Promise.withResolvers<Response>();
  const request = mockSession()
    .mockReturnValueOnce(deferred.promise)
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json(empty))
    .mockResolvedValueOnce(Response.json(context));
  setup();
  fireEvent.change(await screen.findByRole("textbox"), { target: { value: saved.text } });
  fireEvent.click(screen.getByText("Save example"));
  act(() => useConnectionStore.getState().markDisconnected(1));
  expect(screen.queryByRole("textbox")).toBeNull();
  expect(request.mock.calls[3]?.[1]?.signal?.aborted).toBe(true);
  act(() => useConnectionStore.getState().markHealthy(2));
  await act(async () => deferred.resolve(Response.json(context)));
  expect(await screen.findByRole("textbox")).toHaveProperty("value", "");
  expect(request.mock.calls.every(([, opts]) => opts?.method === "GET")).toBe(true);
});
it("counts Unicode codepoints and rejects prohibited controls before saving", () => {
  expect(PersonalStyleText.safeParse("📖".repeat(1000)).success).toBe(true);
  expect(PersonalStyleText.safeParse("📖".repeat(1001)).success).toBe(false);
  expect(PersonalStyleText.safeParse("hello\u0000").success).toBe(false);
});
it("keeps a rejected example local without displaying the server error", async () => {
  const request = mockSession()
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json({ message: "private server text" }, { status: 422 }));
  setup();
  const input = await screen.findByRole("textbox");
  fireEvent.change(input, { target: { value: "draft" } });
  fireEvent.click(screen.getByText("Save example"));
  const error = await screen.findByRole("alert");
  expect(error.textContent).not.toContain("private server text");
  expect(input).toHaveProperty("value", "draft");
  expect(request).toHaveBeenCalledTimes(5);
});
it("drops a delayed list after the server withdraws the capability", async () => {
  const deferred = Promise.withResolvers<Response>();
  const request = vi
    .spyOn(globalThis, "fetch")
    .mockResolvedValueOnce(Response.json(context))
    .mockReturnValueOnce(deferred.promise);
  const { queryClient } = setup();
  await waitFor(() => expect(request).toHaveBeenCalledTimes(2));
  act(() => {
    queryClient.setQueryData(snapshotKey, { capabilities: { schema: 1, items: {} } });
  });
  await waitFor(() => expect(request.mock.calls[1]?.[1]?.signal?.aborted).toBe(true));
  await act(async () => deferred.resolve(Response.json(full)));
  expect(screen.queryByRole("textbox")).toBeNull();
  expect(screen.queryByText(saved.text)).toBeNull();
  expect(request).toHaveBeenCalledTimes(2);
});

const mobile = {
  id: "mobile-1",
  label: "My phone",
  scope: "mobile:standard",
  platform: "ios",
  address: "tailscale-serve",
  current: false,
  createdAt: "2026-12-16T12:00:00.000Z",
  lastSeenAt: null,
  expiresAt: "2099-01-01T00:00:00.000Z",
};
const local: NetworkStatus = {
  remote: false,
  enabled: true,
  passwordSet: true,
  passwordSetAt: null,
  listening: "network",
  port: 4317,
  addresses: [],
  candidates: [],
  devices: [mobile],
};
it("offers example access only for a unique active standard mobile session on the local host", () => {
  expect(personalStyleDevices({ ...local, remote: true })).toEqual([]);
  expect(personalStyleDevices({ ...local, devices: [mobile, mobile] })).toEqual([]);
  for (const patch of [
    { current: true },
    { id: ".." },
    { id: " " },
    { scope: "mobile:readonly" },
    { scope: "desktop:attach" },
    { expiresAt: "2020-01-01T00:00:00.000Z" },
  ]) {
    expect(personalStyleDevices({ ...local, devices: [{ ...mobile, ...patch }] })).toEqual([]);
  }
});
function deviceSession() {
  return vi
    .spyOn(globalThis, "fetch")
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json({ allowed: false }))
    .mockResolvedValueOnce(Response.json(context));
}
it("grants only after confirmation and revokes access without unpairing", async () => {
  const request = deviceSession()
    .mockResolvedValueOnce(Response.json({ allowed: false }))
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json({ allowed: true }))
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json({ allowed: true }))
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json({ allowed: false }))
    .mockResolvedValueOnce(Response.json(context));
  const { client } = setup(true, local);
  const revoke = vi.spyOn(client.network, "signOutDevice");
  fireEvent.click(await screen.findByText("Allow example access"));
  expect(screen.getByText(/Paired .*2026/)).toBeTruthy();
  expect(request).toHaveBeenCalledTimes(3);
  fireEvent.click(screen.getByText("Confirm this is my device"));
  fireEvent.click(await screen.findByText("Remove example access"));
  await screen.findByText("Allow example access");
  const writes = request.mock.calls.filter(([, options]) => options?.method === "PUT");
  expect(writes).toHaveLength(2);
  for (const [index, allowed] of [true, false].entries()) {
    const [url, options] = writes[index] ?? [];
    expect(String(url)).toMatch(/\/personal-assist\/devices\/mobile-1\/access$/);
    expect(options?.body).toBe(JSON.stringify({ accountId: "mine", allowed }));
  }
  expect(revoke).not.toHaveBeenCalled();
});
it.each([
  { ...local, remote: true },
  { ...local, devices: [] },
  { ...local, devices: [{ ...mobile, createdAt: "2026-12-17T12:00:00.000Z" }] },
])("refuses a removed, remote or reused device at confirmation", async (status) => {
  const request = deviceSession();
  const access = await openPersonalDevices(local, async () => status, new AbortController().signal);
  await expect(access.change(mobile.id, true)).rejects.toThrow();
  expect(request).toHaveBeenCalledTimes(3);
});
it("blocks device writes when the owner's context changed", async () => {
  const request = deviceSession()
    .mockResolvedValueOnce(Response.json({ allowed: false }))
    .mockResolvedValueOnce(Response.json({ ...context, accountId: "other" }));
  const access = await openPersonalDevices(local, async () => local, new AbortController().signal);
  await expect(access.change(mobile.id, true)).rejects.toThrow();
  expect(request.mock.calls.every(([, opts]) => opts?.method === "GET")).toBe(true);
});
it.each([400, 422])("reports a rejected revocation separately on %i", async (status) => {
  vi.spyOn(globalThis, "fetch")
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json(full))
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json({ message: "private" }, { status }));
  setup();
  fireEvent.click(await screen.findByText("Stop using examples"));
  fireEvent.click(screen.getByText("Delete all examples"));
  expect((await screen.findByRole("alert")).textContent).toBe(
    "Could not confirm deletion. Your examples may still be in use.",
  );
  expect(screen.queryByText(saved.text)).toBeNull();
});

it.each([true, false])(
  "rechecks device access after a failed removal without writing again (%s)",
  async (allowed) => {
    const request = vi
      .spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(Response.json(context))
      .mockResolvedValueOnce(Response.json({ allowed: true }))
      .mockResolvedValueOnce(Response.json(context))
      .mockResolvedValueOnce(Response.json({ allowed: true }))
      .mockResolvedValueOnce(Response.json(context))
      .mockRejectedValueOnce(new Error("private"))
      .mockResolvedValueOnce(Response.json(context))
      .mockResolvedValueOnce(Response.json({}, { status: 503 }))
      .mockResolvedValueOnce(Response.json(context))
      .mockResolvedValueOnce(Response.json(context))
      .mockResolvedValueOnce(Response.json({ allowed }))
      .mockResolvedValueOnce(Response.json(context));
    setup(true, local);
    fireEvent.click(await screen.findByText("Remove example access"));
    expect((await screen.findByRole("alert")).textContent).not.toContain("private");
    expect(screen.getByText(/Paired .*2026/)).toBeTruthy();
    expect(screen.queryByText("Allow example access")).toBeNull();
    fireEvent.click(screen.getByText("Check access again"));
    await waitFor(() => expect(request).toHaveBeenCalledTimes(9));
    expect(screen.getByRole("alert")).toBeTruthy();
    fireEvent.click(await screen.findByRole("button", { name: "Check access again" }));
    await screen.findByText(allowed ? "Remove example access" : "Allow example access");
    expect(screen.queryByRole("alert")).toBeNull();
    expect(request.mock.calls.filter(([, opts]) => opts?.method === "PUT")).toHaveLength(1);
  },
);

it.each([401, 403, 503])("clears private data on failed example changes (%i)", async (status) => {
  const request = vi
    .spyOn(globalThis, "fetch")
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json(full))
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json({}, { status }))
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json(full))
    .mockResolvedValueOnce(Response.json(context));
  setup();
  fireEvent.change(await screen.findByRole("textbox"), { target: { value: "unsaved" } });
  fireEvent.click(screen.getByText("Save example"));
  await waitFor(() => expect(screen.queryByRole("textbox")).toBeNull());
  expect(screen.queryByText(saved.text)).toBeNull();
  if (status === 503) {
    fireEvent.click(screen.getByText("Check examples again"));
    expect(await screen.findByRole("textbox")).toHaveProperty("value", "");
    expect(screen.getByText(saved.text)).toBeTruthy();
    expect(request.mock.calls.filter(([, opts]) => opts?.method === "POST")).toHaveLength(1);
  } else {
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByText("Check examples again")).toBeNull();
  }
});
it.each([401, 403, 503])(
  "hides stale device access after a rejected permission update (%i)",
  async (status) => {
    vi.spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(Response.json(context))
      .mockResolvedValueOnce(Response.json({ allowed: true }))
      .mockResolvedValueOnce(Response.json(context))
      .mockResolvedValueOnce(Response.json({ allowed: true }))
      .mockResolvedValueOnce(Response.json(context))
      .mockResolvedValueOnce(Response.json({}, { status }));
    setup(true, local);
    fireEvent.click(await screen.findByText("Remove example access"));
    await waitFor(() => expect(screen.queryByText("Remove example access")).toBeNull());
    expect(screen.queryByText(/Paired .*2026/)).toBeNull();
    expect(!!screen.queryByText("Check access again")).toBe(status === 503);
  },
);
it("discards a revocation result if the server-side identity changed during the request", async () => {
  vi.spyOn(globalThis, "fetch")
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json(full))
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json({ revoked: true, deletedCount: 1 }))
    .mockResolvedValueOnce(Response.json({ ...context, accountId: "other" }));
  setup();
  fireEvent.click(await screen.findByText("Stop using examples"));
  fireEvent.click(screen.getByText("Delete all examples"));
  await waitFor(() => expect(screen.queryByRole("textbox")).toBeNull());
  expect(screen.queryByText(saved.text)).toBeNull();
  expect(screen.queryByRole("alert")).toBeNull();
});
it("keeps other devices available when one linked device has disappeared", async () => {
  vi.spyOn(globalThis, "fetch")
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json({}, { status: 404 }))
    .mockResolvedValueOnce(Response.json({ allowed: true }))
    .mockResolvedValueOnce(Response.json(context));
  const status = { ...local, devices: [{ ...mobile, id: "gone" }, mobile] };
  const result = await openPersonalDevices(
    status,
    async () => status,
    new AbortController().signal,
  );
  expect(result.rows).toEqual([{ device: mobile, allowed: true }]);
});

it.each(["offline", "unavailable"])(
  "recovers a partial device list on the initial request (%s)",
  async (failure) => {
    const status = { ...local, devices: [mobile, { ...mobile, id: "mobile-2", label: "Other" }] };
    const request = vi
      .spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(Response.json(context))
      .mockResolvedValueOnce(Response.json({ allowed: true }));
    if (failure === "offline") request.mockRejectedValueOnce(new Error("offline"));
    else request.mockResolvedValueOnce(Response.json({}, { status: 503 }));
    request
      .mockResolvedValueOnce(Response.json(context))
      .mockResolvedValueOnce(Response.json(context))
      .mockResolvedValueOnce(Response.json({ allowed: true }))
      .mockResolvedValueOnce(Response.json({ allowed: false }))
      .mockResolvedValueOnce(Response.json(context));
    setup(true, status);
    const retry = await screen.findByText("Check access again");
    expect(!!screen.queryByText("Remove example access")).toBe(failure === "offline");
    fireEvent.click(retry);
    await screen.findByText("Allow example access");
    expect(screen.getByText("Remove example access")).toBeTruthy();
    expect(screen.queryByText("Check access again")).toBeNull();
    expect(request.mock.calls.filter(([, opts]) => opts?.method === "PUT")).toHaveLength(0);
  },
);

it.each([401, 403])(
  "discards the whole access session when a single device loses authorization (%i)",
  async (code) => {
    vi.spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(Response.json(context))
      .mockResolvedValueOnce(Response.json({ allowed: true }))
      .mockResolvedValueOnce(Response.json({}, { status: code }))
      .mockResolvedValueOnce(Response.json(context));
    const status = { ...local, devices: [mobile, { ...mobile, id: "mobile-2", label: "Other" }] };
    await expect(
      openPersonalDevices(status, async () => status, new AbortController().signal),
    ).rejects.toBeInstanceOf(StyleSessionEnded);
  },
);

it("keeps a second device when the first disappears during a permission change", async () => {
  const status = { ...local, devices: [mobile, { ...mobile, id: "gone" }] };
  const request = vi
    .spyOn(globalThis, "fetch")
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json({ allowed: true }))
    .mockResolvedValueOnce(Response.json({ allowed: false }))
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json({ allowed: false }))
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(Response.json({}, { status: 404 }))
    .mockResolvedValueOnce(Response.json(context));
  const session = await openPersonalDevices(
    status,
    async () => status,
    new AbortController().signal,
  );
  expect(await session.change("gone", true)).toEqual([{ device: mobile, allowed: true }]);
  expect(request.mock.calls.filter(([, opts]) => opts?.method === "PUT")).toHaveLength(1);
});
