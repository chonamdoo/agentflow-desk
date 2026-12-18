import { PersonalDraft, PersonalStyledDraft } from "@codeden/contracts";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { serverOrigin } from "@/lib/api";
import { openPersonalDraft } from "@/lib/api/personal-draft-style";
import {
  openPersonalContext,
  openPersonalStyle,
  StyleChangeRejected,
  StyleSessionEnded,
} from "@/lib/api/personal-reply-style";
import { useConnectionStore } from "@/stores/connection";
import { FakeBroadcastChannel } from "./fake-broadcast-channel";

const owner = { accountId: "mine", deviceId: "browser" };
const requestId = "reply-1";
const draft = "목요일 오후 2시에 뵙겠습니다";
const styledDraft = "좋아요, 목요일 오후 2시에 뵐게요!";
const ok = () => Response.json({ requestId, styledDraft });
const refuse = (status: number, code: string) =>
  Response.json({ error: { code, message: "private server text" } }, { status });

const styleWith = (...ids: string[]) =>
  Response.json({
    accountId: owner.accountId,
    styleActive: ids.length > 0,
    examples: ids.map((exampleId) => ({
      accountId: owner.accountId,
      exampleId,
      text: "Thanks",
      createdAtMs: 1,
    })),
  });
const peerTab = () => new FakeBroadcastChannel(`agentflow.personal-examples:${serverOrigin}`);

let view: AbortController;
beforeEach(() => {
  view = new AbortController();
  FakeBroadcastChannel.reset();
  vi.stubGlobal("BroadcastChannel", FakeBroadcastChannel);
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
  const examples = vi.fn((): Response | Promise<Response> => styleWith("saved"));
  const fetch = vi.spyOn(globalThis, "fetch").mockImplementation(async (url) => {
    if (String(url).endsWith("/personal-assist/context")) return identity();
    return String(url).includes("/personal-assist/style?") ? examples() : reply();
  });
  const session = await openPersonalDraft({ requestId, draft }, owner, view.signal);
  return {
    session,
    identity,
    examples,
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
  ["an expired login", () => refuse(401, "owner_required")],
  ["revoked access", () => refuse(403, "owner_required")],
  ["an unavailable service", () => refuse(503, "owner_required")],
])("erases the draft when the last check reveals %s", async (_, identity) => {
  for (const reply of [
    ok,
    () => refuse(409, "style_pending"),
    () => refuse(404, "draft_not_found"),
    () => refuse(409, "style_changed"),
  ]) {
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

it("accepts rapid edits and refuses a delayed one", async () => {
  const t = await setup(ok);
  const first = t.session.read().version;
  for (const body of ["a", "ab", "abc"]) t.edit(body);
  t.session.edit(first, "delayed");
  expect(t.session.read()).toMatchObject({ body: "abc", phase: "closed" });
});

const lateReplies = [
  ["success", ok],
  ["refusal", () => refuse(409, "style_pending")],
  ["network failure", () => Promise.reject(new TypeError("network"))],
] as const;
const stops = ["edit", "cancel"] as const;
const lateCases = stops.flatMap((stop) =>
  lateReplies.map(([name, reply]) => [stop, name, reply] as const),
);

it.each(lateCases)("verifies the account after %s then a late %s", async (stop, _, reply) => {
  for (const valid of [true, false]) {
    const pending = Promise.withResolvers<void>();
    const t = await setup(() => pending.promise.then(reply));
    const result = t.apply();
    await vi.waitFor(() => expect(t.posts().length).toBeGreaterThan(0));
    if (stop === "edit") t.edit("edited");
    else t.session.cancel();
    const settled = t.session.read();
    if (!valid) t.identity.mockReturnValue(Response.json({ ...owner, accountId: "other" }));
    pending.resolve();
    await result;
    expect(t.identity).toHaveBeenCalledTimes(3);
    if (valid) expect(t.session.read()).toBe(settled);
    else expect(t.session.read()).toMatchObject({ body: "", original: null, phase: "ended" });
    t.fetch.mockClear();
  }
});

const unverifiedReplies = [
  ["success", ok],
  ["draft_not_found", () => refuse(404, "draft_not_found")],
  ["style_changed", () => refuse(409, "style_changed")],
  ["style_pending", () => refuse(409, "style_pending")],
  ["invalid reply", () => Response.json({ requestId: "other", styledDraft })],
] as const;
const transientChecks = [
  ["502", () => new Response("<html>", { status: 502 })],
  ["network failure", () => Promise.reject(new TypeError("network"))],
] as const;
const unverifiedCases = unverifiedReplies.flatMap(([name, reply]) =>
  transientChecks.map(([failure, check]) => [name, failure, reply, check] as const),
);

it.each(unverifiedCases)(
  "leaves a %s unconfirmed when the last check hits a %s",
  async (_, _failure, reply, check) => {
    const t = await setup(reply);
    t.identity.mockReturnValueOnce(Response.json(owner)).mockImplementationOnce(check);
    await t.apply();
    expect(t.session.read()).toMatchObject({ body: draft, phase: "ready", notice: "unconfirmed" });
    expect(t.identity).toHaveBeenCalledTimes(3);
    expect(t.posts()).toHaveLength(1);
  },
);

it.each(["draft_not_found", "style_changed"])(
  "reports %s once a manual retry is verified",
  async (code) => {
    const t = await setup(() => refuse(code === "draft_not_found" ? 404 : 409, code));
    t.identity
      .mockReturnValueOnce(Response.json(owner))
      .mockReturnValueOnce(new Response("<html>", { status: 502 }));
    await t.apply();
    expect(t.session.read()).toMatchObject({ phase: "ready", notice: "unconfirmed" });
    await t.apply();
    expect(t.session.read()).toMatchObject({ body: draft, phase: "closed", notice: code });
    await t.apply();
    expect(t.posts()).toHaveLength(2);
  },
);

it("keeps an edit made while an unverified refusal is checked", async () => {
  const t = await setup(() => refuse(404, "draft_not_found"));
  const pending = Promise.withResolvers<Response>();
  t.identity
    .mockReturnValueOnce(Response.json(owner))
    .mockImplementationOnce(() => pending.promise);
  const result = t.apply();
  await vi.waitFor(() => expect(t.identity).toHaveBeenCalledTimes(3));
  t.edit("edited");
  const settled = t.session.read();
  pending.resolve(new Response("<html>", { status: 502 }));
  await result;
  expect(t.session.read()).toBe(settled);
  expect(settled).toMatchObject({ body: "edited", phase: "closed", notice: null });
  await t.apply();
  expect(t.posts()).toHaveLength(1);
});

it("announces a change to other tabs without any data", async () => {
  const peer = peerTab();
  const seen: unknown[] = [];
  peer.onmessage = (event) => seen.push(event.data);
  await expect(changeExample(422)).rejects.toBeInstanceOf(StyleChangeRejected);
  expect(seen).toEqual([]);
  await changeExample(201);
  expect(seen).toEqual([null]);
  expect([...FakeBroadcastChannel.open]).toEqual([peer]);
});

it("restores an applied draft and drops a pending one on another tab's change", async () => {
  const applied = await setup(ok);
  await applied.apply();
  peerTab().postMessage(null);
  expect(applied.session.read()).toMatchObject({ body: draft, notice: "style_changed" });

  const pending = Promise.withResolvers<Response>();
  const t = await setup(() => pending.promise);
  const result = t.apply();
  await vi.waitFor(() => expect(t.posts()).toHaveLength(2));
  peerTab().postMessage(null);
  pending.resolve(ok());
  await result;
  expect(t.session.read()).toMatchObject({ body: draft, phase: "closed", notice: "style_changed" });
});

it("keeps newer text on another tab's change but erases it for another account", async () => {
  const t = await setup(ok);
  await t.apply();
  t.edit("edited");
  peerTab().postMessage(null);
  await vi.waitFor(() => expect(t.identity).toHaveBeenCalledTimes(4));
  expect(t.session.read()).toMatchObject({ body: "edited", phase: "closed" });
  t.identity.mockImplementation(() => Response.json({ ...owner, accountId: "other" }));
  peerTab().postMessage(null);
  await vi.waitFor(() => expect(t.session.read()).toMatchObject({ body: "", phase: "ended" }));
});

it("refuses a result when examples changed during the request without a broadcast", async () => {
  vi.stubGlobal("BroadcastChannel", undefined);
  const t = await setup(ok);
  t.examples.mockReturnValueOnce(styleWith("saved")).mockReturnValueOnce(styleWith());
  await t.apply();
  expect(t.session.read()).toMatchObject({ body: draft, phase: "closed", notice: "style_changed" });
});

const resume = {
  focus: () => window.dispatchEvent(new Event("focus")),
  pageshow: () => window.dispatchEvent(new Event("pageshow")),
  visibility: () => document.dispatchEvent(new Event("visibilitychange")),
  socket: () => {
    useConnectionStore.getState().setSocket("closed");
    useConnectionStore.getState().setSocket("open");
  },
};

it.each(Object.entries(resume))("rechecks examples without a broadcast on %s", async (_, wake) => {
  vi.stubGlobal("BroadcastChannel", undefined);
  const t = await setup(ok);
  await t.apply();
  wake();
  await vi.waitFor(() => expect(t.examples).toHaveBeenCalledTimes(3));
  expect(t.session.read()).toMatchObject({ body: styledDraft, phase: "applied" });
  t.examples.mockImplementation(() => styleWith("replaced"));
  wake();
  await vi.waitFor(() =>
    expect(t.session.read()).toMatchObject({ body: draft, notice: "style_changed" }),
  );
  expect(t.posts()).toHaveLength(1);
});

it("restores the original when a recheck cannot confirm the examples", async () => {
  const t = await setup(ok);
  await t.apply();
  t.examples.mockImplementation(() => Promise.reject(new TypeError("network")));
  resume.focus();
  await vi.waitFor(() =>
    expect(t.session.read()).toMatchObject({
      body: draft,
      phase: "closed",
      notice: "recheck_failed",
    }),
  );
});

it("keeps text typed during a recheck and repeats a check requested meanwhile", async () => {
  const t = await setup(ok);
  await t.apply();
  const pending = Promise.withResolvers<Response>();
  t.examples.mockImplementationOnce(() => pending.promise);
  resume.focus();
  await vi.waitFor(() => expect(t.examples).toHaveBeenCalledTimes(3));
  t.edit("edited");
  resume.focus();
  expect(t.identity).toHaveBeenCalledTimes(4);
  pending.resolve(styleWith());
  await vi.waitFor(() => expect(t.identity).toHaveBeenCalledTimes(5));
  expect(t.session.read()).toMatchObject({ body: "edited", phase: "closed" });
});

const settle = () => new Promise<void>((resolve) => setTimeout(resolve, 0));
const otherAccount = () => Response.json({ ...owner, accountId: "other" });
const badGateway = () => new Response("<html>", { status: 502 });
const offline = () => Promise.reject(new TypeError("network"));

async function holdLastCheck() {
  vi.stubGlobal("BroadcastChannel", undefined);
  const t = await setup(ok);
  const held = Promise.withResolvers<Response>();
  t.identity.mockReturnValueOnce(Response.json(owner)).mockImplementationOnce(() => held.promise);
  const bodies: string[] = [];
  t.session.subscribe(() => bodies.push(t.session.read().body));
  const result = t.apply();
  await vi.waitFor(() => expect(t.identity).toHaveBeenCalledTimes(3));
  expect(t.examples).toHaveBeenCalledTimes(2);
  return {
    ...t,
    bodies,
    finish() {
      held.resolve(Response.json(owner));
      return result;
    },
  };
}

it.each(Object.entries(resume))(
  "never shows a stale style when %s is rechecked during the last check",
  async (_, wake) => {
    const t = await holdLastCheck();
    t.examples.mockImplementation(() => styleWith());
    wake();
    await vi.waitFor(() => expect(t.identity).toHaveBeenCalledTimes(4));
    await settle();
    expect(t.session.read().phase).toBe("pending");
    await t.finish();
    expect(t.session.read()).toMatchObject({
      body: draft,
      phase: "closed",
      notice: "style_changed",
    });
    expect(t.bodies).not.toContain(styledDraft);
    expect(t.posts()).toHaveLength(1);
  },
);

it("confirms once more after a burst of wakes during the last check", async () => {
  const t = await holdLastCheck();
  for (let round = 0; round < 3; round += 1) {
    resume.focus();
    resume.visibility();
  }
  await vi.waitFor(() => expect(t.identity).toHaveBeenCalledTimes(5));
  await settle();
  await t.finish();
  await settle();
  expect(t.session.read()).toMatchObject({ body: styledDraft, phase: "applied" });
  expect(t.examples).toHaveBeenCalledTimes(3);
  expect(t.posts()).toHaveLength(1);
});

const unconfirmedDraft = { body: draft, phase: "ready", notice: "unconfirmed" };
const erasedDraft = { body: "", original: null, phase: "ended" };

it.each([
  ["examples lookup fails", "examples", offline, unconfirmedDraft],
  ["examples access is revoked", "examples", () => refuse(403, "owner_required"), erasedDraft],
  ["account check fails", "identity", badGateway, unconfirmedDraft],
  ["account changes", "identity", otherAccount, erasedDraft],
] as const)(
  "withholds the styled text when the repeated %s",
  async (_, source, response, expected) => {
    const t = await holdLastCheck();
    resume.focus();
    await vi.waitFor(() => expect(t.identity).toHaveBeenCalledTimes(4));
    await settle();
    t[source].mockImplementation(response);
    await t.finish();
    expect(t.session.read()).toMatchObject(expected);
    expect(t.bodies).not.toContain(styledDraft);
    expect(t.posts()).toHaveLength(1);
  },
);

it("stops confirming when every check is interrupted by another wake", async () => {
  const t = await holdLastCheck();
  t.examples.mockImplementation(() => {
    resume.focus();
    return styleWith("saved");
  });
  resume.focus();
  await t.finish();
  await settle();
  expect(t.session.read()).toMatchObject(unconfirmedDraft);
  expect(t.bodies).not.toContain(styledDraft);
  expect(t.examples).toHaveBeenCalledTimes(4);
  expect(t.posts()).toHaveLength(1);
});

it.each(["edit", "cancel"])("honours %s during the repeated check", async (event) => {
  const t = await holdLastCheck();
  const repeated = Promise.withResolvers<Response>();
  t.examples.mockImplementationOnce(() => repeated.promise);
  resume.focus();
  const result = t.finish();
  await vi.waitFor(() => expect(t.examples).toHaveBeenCalledTimes(3));
  if (event === "edit") t.edit("edited");
  else t.session.cancel();
  const settled = t.session.read();
  repeated.resolve(styleWith("saved"));
  await result;
  expect(t.session.read()).toBe(settled);
  expect(settled).toMatchObject({ body: event === "edit" ? "edited" : draft, phase: "closed" });
  expect(t.posts()).toHaveLength(1);
});

async function applyDuringRecheck() {
  vi.stubGlobal("BroadcastChannel", undefined);
  const reply = Promise.withResolvers<Response>();
  const t = await setup(() => reply.promise);
  const recheck = Promise.withResolvers<Response>();
  t.identity
    .mockReturnValueOnce(Response.json(owner))
    .mockImplementationOnce(() => recheck.promise);
  const result = t.apply();
  await vi.waitFor(() => expect(t.posts()).toHaveLength(1));
  resume.focus();
  await vi.waitFor(() => expect(t.identity).toHaveBeenCalledTimes(3));
  reply.resolve(ok());
  await result;
  expect(t.session.read()).toMatchObject({ body: styledDraft, phase: "applied" });
  return { ...t, recheck };
}

const recheckFailed = { body: draft, phase: "closed", notice: "recheck_failed" };

it.each([
  ["examples lookup fails", () => Response.json(owner), offline, recheckFailed],
  ["account check fails", badGateway, () => styleWith("saved"), recheckFailed],
  [
    "examples changed",
    () => Response.json(owner),
    () => styleWith(),
    { body: draft, phase: "closed", notice: "style_changed" },
  ],
  ["account changed", otherAccount, () => styleWith("saved"), erasedDraft],
] as const)(
  "withdraws the style when a recheck begun while pending finds %s",
  async (_, identity, examples, expected) => {
    const t = await applyDuringRecheck();
    t.examples.mockImplementation(examples);
    t.recheck.resolve(identity());
    await vi.waitFor(() => expect(t.session.read()).toMatchObject(expected));
    expect(t.posts()).toHaveLength(1);
  },
);

it("keeps an edit when a recheck begun while pending fails", async () => {
  const t = await applyDuringRecheck();
  const lookup = Promise.withResolvers<Response>();
  t.examples.mockImplementationOnce(() => lookup.promise);
  t.recheck.resolve(Response.json(owner));
  await vi.waitFor(() => expect(t.examples).toHaveBeenCalledTimes(3));
  t.edit("edited");
  const settled = t.session.read();
  lookup.reject(new TypeError("network"));
  await settle();
  expect(t.session.read()).toBe(settled);
  expect(settled).toMatchObject({ body: "edited", phase: "closed", notice: null });
});

const wakeFailures = (["focus", "pageshow"] as const).flatMap((wake) =>
  transientChecks.map(([failure, check]) => [wake, failure, check] as const),
);

it.each(wakeFailures)("keeps a ready draft usable when %s hits a %s", async (wake, _, check) => {
  const t = await setup(ok);
  const ready = t.session.read();
  t.identity.mockImplementationOnce(check);
  resume[wake]();
  await vi.waitFor(() => expect(t.identity).toHaveBeenCalledTimes(2));
  await settle();
  expect(t.session.read()).toBe(ready);
  expect(t.posts()).toHaveLength(0);
  await t.apply();
  expect(t.session.read()).toMatchObject({ body: styledDraft, phase: "applied" });
  expect(t.posts()).toHaveLength(1);
});

it.each(wakeFailures)("keeps a pending request when %s hits a %s", async (wake, _, check) => {
  const reply = Promise.withResolvers<Response>();
  const t = await setup(() => reply.promise);
  t.identity.mockReturnValueOnce(Response.json(owner)).mockImplementationOnce(check);
  const result = t.apply();
  await vi.waitFor(() => expect(t.posts()).toHaveLength(1));
  const pending = t.session.read();
  resume[wake]();
  await vi.waitFor(() => expect(t.identity).toHaveBeenCalledTimes(3));
  await settle();
  expect(t.session.read()).toBe(pending);
  expect(pending.phase).toBe("pending");
  reply.resolve(ok());
  await result;
  expect(t.session.read()).toMatchObject({ body: styledDraft, phase: "applied" });
  expect(t.posts()).toHaveLength(1);
});

it.each([
  ["still match", () => styleWith("saved"), { body: styledDraft, phase: "applied", notice: null }],
  ["changed", () => styleWith(), { body: draft, phase: "closed", notice: "style_changed" }],
  ["cannot be read", offline, unconfirmedDraft],
] as const)(
  "lets the final confirmation decide after a failed recheck when examples %s",
  async (_, examples, expected) => {
    const t = await holdLastCheck();
    t.identity.mockImplementationOnce(badGateway);
    t.examples.mockImplementation(examples);
    resume.focus();
    await vi.waitFor(() => expect(t.identity).toHaveBeenCalledTimes(4));
    await settle();
    expect(t.session.read().phase).toBe("pending");
    expect(t.examples).toHaveBeenCalledTimes(2);
    await t.finish();
    await settle();
    expect(t.session.read()).toMatchObject(expected);
    expect(t.examples).toHaveBeenCalledTimes(3);
    if (expected.phase !== "applied") expect(t.bodies).not.toContain(styledDraft);
    expect(t.posts()).toHaveLength(1);
  },
);

it.each(stops)("keeps the state after %s when a pending recheck fails late", async (stop) => {
  const reply = Promise.withResolvers<Response>();
  const recheck = Promise.withResolvers<Response>();
  const t = await setup(() => reply.promise);
  t.identity
    .mockReturnValueOnce(Response.json(owner))
    .mockImplementationOnce(() => recheck.promise);
  const result = t.apply();
  await vi.waitFor(() => expect(t.posts()).toHaveLength(1));
  resume.focus();
  await vi.waitFor(() => expect(t.identity).toHaveBeenCalledTimes(3));
  if (stop === "edit") t.edit("edited");
  else t.session.cancel();
  const settled = t.session.read();
  recheck.reject(new TypeError("network"));
  await settle();
  expect(t.session.read()).toBe(settled);
  reply.resolve(ok());
  await result;
  expect(t.session.read()).toBe(settled);
  expect(settled).toMatchObject({ body: stop === "edit" ? "edited" : draft, phase: "closed" });
  expect(t.posts()).toHaveLength(1);
});

it.each(stops)("handles a late recheck failure after apply then %s", async (stop) => {
  const t = await applyDuringRecheck();
  if (stop === "edit") t.edit("edited");
  else t.session.cancel();
  const before = t.session.read();
  t.recheck.reject(new TypeError("network"));
  await settle();
  if (stop === "edit") {
    expect(t.session.read()).toBe(before);
    expect(before).toMatchObject({ body: "edited", phase: "closed", notice: null });
  } else {
    expect(before).toMatchObject({ body: styledDraft, phase: "applied" });
    expect(t.session.read()).toMatchObject(recheckFailed);
  }
  expect(t.posts()).toHaveLength(1);
});

it.each([
  ["ready", "account change", otherAccount],
  ["ready", "revoked access", () => refuse(403, "owner_required")],
  ["pending", "account change", otherAccount],
  ["pending", "revoked access", () => refuse(403, "owner_required")],
] as const)("erases a %s draft when a recheck finds %s", async (phase, _, identity) => {
  const reply = Promise.withResolvers<Response>();
  const t = await setup(() => reply.promise);
  const posts = phase === "pending" ? 1 : 0;
  const result = phase === "pending" ? t.apply() : Promise.resolve();
  await vi.waitFor(() => expect(t.posts()).toHaveLength(posts));
  expect(t.session.read().phase).toBe(phase);
  t.identity.mockImplementation(identity);
  resume.focus();
  await vi.waitFor(() => expect(t.session.read()).toMatchObject(erasedDraft));
  reply.resolve(ok());
  await result;
  expect(t.session.read()).toMatchObject(erasedDraft);
  expect(t.posts()).toHaveLength(posts);
});

it("stops listening and checking after the view left", async () => {
  const t = await setup(ok);
  view.abort();
  expect(FakeBroadcastChannel.open.size).toBe(0);
  const calls = t.fetch.mock.calls.length;
  for (const wake of Object.values(resume)) wake();
  expect(t.fetch).toHaveBeenCalledTimes(calls);
});

it("rejects blank server text and preserves surrounding whitespace", () => {
  expect(PersonalDraft.safeParse({ requestId, draft: " \n\t " }).success).toBe(false);
  expect(PersonalStyledDraft.safeParse({ requestId, styledDraft: " \n\t " }).success).toBe(false);
  const padded = `  ${draft}\n`;
  expect(PersonalDraft.parse({ requestId, draft: padded }).draft).toBe(padded);
  expect(PersonalStyledDraft.parse({ requestId, styledDraft: padded }).styledDraft).toBe(padded);
});
