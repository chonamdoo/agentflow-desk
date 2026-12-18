import { PersonalDraft, PersonalStyledDraft } from "@codeden/contracts";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { openPersonalDraft } from "@/lib/api/personal-draft-style";
import {
  openPersonalContext,
  openPersonalStyle,
  StyleChangeRejected,
  StyleSessionEnded,
} from "@/lib/api/personal-reply-style";
import { useConnectionStore } from "@/stores/connection";

const owner = { accountId: "mine", deviceId: "browser" };
const requestId = "reply-1";
const draft = "목요일 오후 2시에 뵙겠습니다";
const styledDraft = "좋아요, 목요일 오후 2시에 뵐게요!";
const ok = () => Response.json({ requestId, styledDraft });
const refuse = (status: number, code: string) =>
  Response.json({ error: { code, message: "private server text" } }, { status });

let view: AbortController;
beforeEach(() => {
  view = new AbortController();
  useConnectionStore.setState({ auth: "ok", disconnected: false, checkingDrafts: false });
});
afterEach(() => {
  view.abort();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  useConnectionStore.setState(useConnectionStore.getInitialState());
});

async function setup(reply: () => Response | Promise<Response>) {
  const identity = vi.fn((): Response | Promise<Response> => Response.json(owner));
  const fetch = vi
    .spyOn(globalThis, "fetch")
    .mockImplementation(async (url) =>
      String(url).endsWith("/personal-assist/context") ? identity() : reply(),
    );
  const session = await openPersonalDraft({ requestId, draft }, owner, view.signal);
  return {
    session,
    identity,
    fetch,
    apply: () => session.apply(session.read().version),
    undo: () => session.undo(session.read().version),
    edit: (body: string) => session.edit(session.read().version, body),
    posts: () => fetch.mock.calls.filter(([, options]) => options?.method === "POST"),
  };
}

it("applies one explicit request and restores the exact original once", async () => {
  const t = await setup(ok);
  expect(t.posts()).toHaveLength(0);
  const first = t.apply();
  await t.apply();
  await first;
  expect(t.session.read()).toMatchObject({ body: styledDraft, phase: "applied" });
  expect(t.posts()).toHaveLength(1);
  const [url, options] = t.posts()[0] ?? [];
  expect(String(url)).toMatch(/\/api\/personal-assist\/drafts\/reply-1\/apply-style$/);
  expect(options?.body).toBe("{}");
  t.undo();
  expect(t.session.read()).toMatchObject({ body: draft, phase: "closed" });
  t.undo();
  await t.apply();
  expect(t.session.read().body).toBe(draft);
  expect(t.posts()).toHaveLength(1);
});

it("refuses a draft that was edited back to its original text", async () => {
  const t = await setup(ok);
  t.edit(`${draft}.`);
  t.edit(draft);
  await t.apply();
  expect(t.posts()).toHaveLength(0);
});

it.each(["edited", styledDraft])("never undoes over the newer text %s", async (body) => {
  const t = await setup(ok);
  await t.apply();
  const applied = t.session.read().version;
  t.edit(body);
  t.session.undo(applied);
  t.undo();
  expect(t.session.read()).toMatchObject({ body, phase: "closed" });
});

it("does not let one session change another session of the same draft", async () => {
  const first = await setup(ok);
  const second = await setup(ok);
  await second.apply();
  second.session.undo({ ...first.session.read().version, revision: 1 });
  second.session.edit(first.session.read().version, "foreign");
  expect(second.session.read()).toMatchObject({ body: styledDraft, phase: "applied" });
});

it.each(["edit", "same text", "cancel", "hidden"])(
  "discards a late reply after %s",
  async (event) => {
    const pending = Promise.withResolvers<Response>();
    const t = await setup(() => pending.promise);
    const result = t.apply();
    await vi.waitFor(() => expect(t.posts()).toHaveLength(1));
    if (event === "edit") t.edit("edited");
    if (event === "same text") t.edit(draft);
    if (event === "cancel") t.session.cancel();
    if (event === "hidden") {
      vi.spyOn(document, "hidden", "get").mockReturnValue(true);
      document.dispatchEvent(new Event("visibilitychange"));
    }
    const settled = t.session.read();
    pending.resolve(ok());
    await result;
    expect(t.session.read()).toBe(settled);
    expect(settled).toMatchObject({ body: event === "edit" ? "edited" : draft, phase: "closed" });
    await t.apply();
    expect(t.posts()).toHaveLength(1);
  },
);

it.each([
  [400, "invalid_request"],
  [404, "draft_not_found"],
  [409, "draft_cancelled"],
  [409, "style_changed"],
  [410, "draft_expired"],
  [422, "style_facts_unverified"],
  [500, "draft_store_failed"],
  [502, "draft_failed"],
  [502, "style_failed"],
])("keeps the original and closes after %i %s", async (status, code) => {
  const t = await setup(() => refuse(status, code));
  await t.apply();
  expect(t.session.read()).toMatchObject({ body: draft, phase: "closed", notice: code });
  await t.apply();
  expect(t.posts()).toHaveLength(1);
});

it.each([
  ["draft_pending", () => refuse(409, "draft_pending")],
  ["style_pending", () => refuse(409, "style_pending")],
  ["style_unavailable", () => refuse(409, "style_unavailable")],
  ["unconfirmed", () => Promise.reject(new TypeError("network"))],
  ["unconfirmed", () => new Response("<html>", { status: 502 })],
  ["unconfirmed", () => new Response("<html>", { status: 200 })],
])("allows only a manual retry after %s", async (notice, failure) => {
  const reply = vi.fn<() => Response | Promise<Response>>(ok).mockImplementationOnce(failure);
  const t = await setup(reply);
  await t.apply();
  expect(t.session.read()).toMatchObject({ body: draft, phase: "ready", notice });
  expect(t.posts()).toHaveLength(1);
  await t.apply();
  expect(t.session.read()).toMatchObject({ body: styledDraft, phase: "applied", notice: null });
  expect(t.posts()).toHaveLength(2);
});

it.each([
  { requestId: "other", styledDraft },
  { requestId, styledDraft: "" },
  { requestId, styledDraft: " \n\t " },
  { requestId, styledDraft: draft },
  { requestId, styledDraft, recipient: "someone" },
])("rejects an invalid success reply %o", async (value) => {
  const t = await setup(() => Response.json(value));
  await t.apply();
  expect(t.session.read()).toMatchObject({ body: draft, phase: "closed", notice: "invalid_reply" });
});

it.each([401, 403, 503])("erases the draft when access is lost (%i)", async (status) => {
  const t = await setup(() => refuse(status, "owner_required"));
  await t.apply();
  expect(t.session.read()).toMatchObject({ body: "", original: null, phase: "ended" });
});

it.each([
  ["another account", () => Response.json({ ...owner, accountId: "other" })],
  ["another device", () => Response.json({ ...owner, deviceId: "other" })],
  ["revoked access", () => refuse(403, "owner_required")],
])("erases the draft when the last check reveals %s", async (_, identity) => {
  for (const reply of [ok, () => refuse(409, "style_pending")]) {
    const t = await setup(reply);
    t.identity.mockReturnValueOnce(Response.json(owner)).mockReturnValueOnce(identity());
    await t.apply();
    expect(t.session.read()).toMatchObject({ body: "", phase: "ended" });
    expect(t.posts().length).toBeGreaterThan(0);
  }
});

it("refuses to open a draft created by another account or device", async () => {
  vi.spyOn(globalThis, "fetch").mockImplementation(async () => Response.json(owner));
  for (const other of [
    { ...owner, accountId: "other" },
    { ...owner, deviceId: "other" },
  ])
    await expect(
      openPersonalDraft({ requestId, draft }, other, view.signal),
    ).rejects.toBeInstanceOf(StyleSessionEnded);
});

it.each(["cancel", "end"] as const)("sends nothing after an early %s", async (stop) => {
  const t = await setup(ok);
  const pending = Promise.withResolvers<Response>();
  t.identity.mockImplementationOnce(() => pending.promise);
  const result = t.apply();
  t.session[stop]();
  pending.resolve(Response.json(owner));
  await result;
  expect(t.posts()).toHaveLength(0);
  expect(t.session.read().body).toBe(stop === "end" ? "" : draft);
});

it.each(["cancel", "end", "edit"])("honours %s during the last check", async (event) => {
  const t = await setup(ok);
  const pending = Promise.withResolvers<Response>();
  t.identity
    .mockReturnValueOnce(Response.json(owner))
    .mockImplementationOnce(() => pending.promise);
  const result = t.apply();
  await vi.waitFor(() => expect(t.identity).toHaveBeenCalledTimes(3));
  if (event === "cancel") t.session.cancel();
  if (event === "end") t.session.end();
  if (event === "edit") t.edit("edited");
  const settled = t.session.read();
  pending.resolve(Response.json(owner));
  await result;
  expect(t.session.read()).toBe(settled);
});

it.each([
  ["success", ok],
  ["403", () => refuse(403, "owner_required")],
  ["network failure", () => Promise.reject(new TypeError("network"))],
])("ignores a late %s after the view left", async (_, reply) => {
  const pending = Promise.withResolvers<void>();
  const t = await setup(() => pending.promise.then(reply));
  const result = t.apply();
  await vi.waitFor(() => expect(t.posts()).toHaveLength(1));
  view.abort();
  const settled = t.session.read();
  expect(settled).toMatchObject({ body: "", phase: "ended" });
  pending.resolve();
  await result;
  expect(t.session.read()).toBe(settled);
});

it("erases both copies as soon as the local account changes", async () => {
  const t = await setup(ok);
  await t.apply();
  useConnectionStore.getState().setAccountScope("other");
  expect(t.session.read()).toMatchObject({ body: "", original: null, phase: "ended" });
  useConnectionStore.getState().setAccountScope(null);
  t.undo();
  t.edit("late");
  expect(t.session.read().body).toBe("");
});

it.each(["undo", "edit", "cancel"] as const)("checks the connection before %s", async (action) => {
  const t = await setup(ok);
  await t.apply();
  vi.spyOn(navigator, "onLine", "get").mockReturnValue(false);
  if (action === "undo") t.undo();
  if (action === "edit") t.edit("late");
  if (action === "cancel") t.session.cancel();
  expect(t.session.read()).toMatchObject({ body: "", phase: "ended" });
});

it.each([
  ["applied", styledDraft],
  ["closed", draft],
] as const)("keeps an edit made and thrown from the %s notice", async (phase, body) => {
  const report = vi.fn();
  vi.stubGlobal("reportError", report);
  const t = await setup(ok);
  const stop = t.session.subscribe(() => {
    if (t.session.read().phase !== phase) return;
    stop();
    t.edit(body);
    throw new Error("view failed");
  });
  await t.apply();
  const revision = t.session.read().version.revision;
  t.undo();
  if (phase === "applied") expect(t.session.read().version.revision).toBe(revision);
  t.undo();
  expect(t.session.read()).toMatchObject({ body, original: null, phase: "closed" });
  expect(report).toHaveBeenCalledTimes(1);
});

it.each([200, 502])("checks the session after an unreadable %i reply", async (status) => {
  const broken = new Response("<html>", { status });
  vi.spyOn(broken, "json").mockImplementation(async () => {
    useConnectionStore.getState().setAccountScope("other");
    throw new SyntaxError("invalid JSON");
  });
  vi.spyOn(globalThis, "fetch")
    .mockResolvedValueOnce(Response.json(owner))
    .mockResolvedValueOnce(broken);
  const session = await openPersonalContext(view.signal);
  const reply = session.request("drafts/reply-1/apply-style", "POST", {});
  await expect(reply).rejects.toBeInstanceOf(StyleSessionEnded);
});

async function changeExample(status: number, accountId = owner.accountId) {
  const context = { ...owner, accountId };
  const example = { accountId, exampleId: "saved", text: "Thanks", createdAtMs: 1 };
  const style = { accountId, styleActive: false, examples: [] };
  vi.spyOn(globalThis, "fetch").mockImplementation(async (url, options) => {
    if (String(url).endsWith("/context")) return Response.json(context);
    if (options?.method === "POST") return Response.json({ example }, { status });
    return Response.json(style);
  });
  const examples = await openPersonalStyle(view.signal);
  return examples.change({ kind: "add", text: "Thanks" });
}

it("restores only an untouched applied draft when examples change", async () => {
  const t = await setup(ok);
  await t.apply();
  await changeExample(201, "other");
  expect(t.session.read().phase).toBe("applied");
  await expect(changeExample(422)).rejects.toBeInstanceOf(StyleChangeRejected);
  expect(t.session.read().phase).toBe("applied");
  await changeExample(201);
  expect(t.session.read()).toMatchObject({ body: draft, phase: "closed", notice: "style_changed" });
});

it("keeps newer text when examples change", async () => {
  const t = await setup(ok);
  await t.apply();
  t.edit(styledDraft);
  await changeExample(201);
  expect(t.session.read()).toMatchObject({ body: styledDraft, phase: "closed" });
});

it("drops a pending result when examples change", async () => {
  const pending = Promise.withResolvers<Response>();
  const t = await setup(() => pending.promise);
  const result = t.apply();
  await vi.waitFor(() => expect(t.posts()).toHaveLength(1));
  await changeExample(201);
  pending.resolve(ok());
  await result;
  expect(t.session.read()).toMatchObject({ body: draft, phase: "closed", notice: "style_changed" });
});

it("rejects blank server text and preserves surrounding whitespace", () => {
  expect(PersonalDraft.safeParse({ requestId, draft: " \n\t " }).success).toBe(false);
  expect(PersonalStyledDraft.safeParse({ requestId, styledDraft: " \n\t " }).success).toBe(false);
  const padded = `  ${draft}\n`;
  expect(PersonalDraft.parse({ requestId, draft: padded }).draft).toBe(padded);
  expect(PersonalStyledDraft.parse({ requestId, styledDraft: padded }).styledDraft).toBe(padded);
});
