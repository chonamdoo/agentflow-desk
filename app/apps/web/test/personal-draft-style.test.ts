import { afterEach, beforeEach, expect, it, vi } from "vitest";
import {
  openPersonalDraftStyle,
  type PersonalDraftPhase,
  type PersonalDraftSnapshot,
} from "@/lib/api/personal-draft-style";
import { useConnectionStore } from "@/stores/connection";

const context = { accountId: "mine", deviceId: "browser" };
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
  useConnectionStore.setState(useConnectionStore.getInitialState());
});

async function setup(reply: () => Response | Promise<Response>) {
  let current: PersonalDraftSnapshot = { requestId, revision: 1, body: draft };
  const phases: PersonalDraftPhase[] = [];
  const edit = (body: string) => {
    current = { ...current, revision: current.revision + 1, body };
    return current;
  };
  const replace = vi.fn(edit);
  const identity = vi.fn(() => Response.json(context));
  const fetch = vi
    .spyOn(globalThis, "fetch")
    .mockImplementation(async (url) =>
      String(url).endsWith("/personal-assist/context") ? identity() : reply(),
    );
  const style = await openPersonalDraftStyle(
    { requestId, draft },
    {
      read: () => current,
      replace,
      clear: () => void edit(""),
      phaseChanged: (phase) => void phases.push(phase),
    },
    view.signal,
  );
  return {
    style,
    edit,
    replace,
    identity,
    phases,
    body: () => current.body,
    select: (next: PersonalDraftSnapshot) => {
      current = next;
    },
    posts: () => fetch.mock.calls.filter(([, options]) => options?.method === "POST"),
  };
}

it("applies one explicit request and restores the exact original once", async () => {
  const t = await setup(ok);
  expect(t.posts()).toHaveLength(0);
  const first = t.style.apply();
  expect(await t.style.apply()).toBe("ignored");
  expect(await first).toBe("applied");
  expect(t.body()).toBe(styledDraft);
  expect(t.posts()).toHaveLength(1);
  const [url, options] = t.posts()[0] ?? [];
  expect(String(url)).toMatch(/\/api\/personal-assist\/drafts\/reply-1\/apply-style$/);
  expect(options?.body).toBe("{}");
  expect(t.style.undo()).toBe(true);
  expect(t.body()).toBe(draft);
  expect(t.style.undo()).toBe(false);
  expect(await t.style.apply()).toBe("ignored");
  expect(t.posts()).toHaveLength(1);
  expect(t.phases).toEqual(["pending", "applied", "closed"]);
});

it("refuses a draft that was already edited", async () => {
  const t = await setup(ok);
  t.edit(`${draft}.`);
  t.edit(draft);
  expect(await t.style.apply()).toBe("ignored");
  expect(t.posts()).toHaveLength(0);
});

it("never overwrites edits made after the style was applied", async () => {
  const t = await setup(ok);
  await t.style.apply();
  t.edit("edited");
  expect(t.style.undo()).toBe(false);
  t.style.examplesChanged();
  expect(t.body()).toBe("edited");
  expect(t.replace).toHaveBeenCalledTimes(1);
});

it.each(["edit", "cancel", "examples", "switch", "leave"])(
  "discards a late reply after %s",
  async (event) => {
    const pending = Promise.withResolvers<Response>();
    const t = await setup(() => pending.promise);
    const result = t.style.apply();
    await vi.waitFor(() => expect(t.posts()).toHaveLength(1));
    if (event === "edit") t.edit("edited");
    if (event === "cancel") t.style.cancel();
    if (event === "examples") t.style.examplesChanged();
    if (event === "switch") t.select({ requestId: "reply-2", revision: 1, body: draft });
    if (event === "leave") view.abort();
    pending.resolve(ok());
    expect(await result).toBe(event === "leave" ? "ended" : "discarded");
    expect(t.body()).toBe(event === "edit" ? "edited" : draft);
    expect(t.replace).not.toHaveBeenCalled();
    expect(await t.style.apply()).toBe("ignored");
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
  [502, "style_failed"],
])("keeps the original and closes after %i %s", async (status, code) => {
  const t = await setup(() => refuse(status, code));
  expect(await t.style.apply()).toBe(code);
  expect(t.body()).toBe(draft);
  expect(t.replace).not.toHaveBeenCalled();
  expect(await t.style.apply()).toBe("ignored");
  expect(t.posts()).toHaveLength(1);
});

it.each([
  ["style_pending", () => refuse(409, "style_pending")],
  ["style_unavailable", () => refuse(409, "style_unavailable")],
  ["unconfirmed", () => Promise.reject(new TypeError("network"))],
  ["unconfirmed", () => new Response("<html>", { status: 502 })],
])("allows only a manual retry after %s", async (code, failure) => {
  const reply = vi.fn<() => Response | Promise<Response>>(ok).mockImplementationOnce(failure);
  const t = await setup(reply);
  expect(await t.style.apply()).toBe(code);
  expect(t.body()).toBe(draft);
  expect(t.posts()).toHaveLength(1);
  expect(await t.style.apply()).toBe("applied");
  expect(t.posts()).toHaveLength(2);
});

it.each([
  { requestId: "other", styledDraft },
  { requestId, styledDraft: "" },
  { requestId, styledDraft: draft },
  { requestId, styledDraft, recipient: "someone" },
])("rejects an invalid success reply %o", async (value) => {
  const t = await setup(() => Response.json(value));
  expect(await t.style.apply()).toBe("discarded");
  expect(t.body()).toBe(draft);
  expect(t.style.phase).toBe("closed");
});

it.each([401, 403, 503])("clears the temporary draft when access is lost (%i)", async (status) => {
  const t = await setup(() => refuse(status, "owner_required"));
  expect(await t.style.apply()).toBe("ended");
  expect(t.body()).toBe("");
  expect(t.style.undo()).toBe(false);
});

it("discards a reply when the server identity changed", async () => {
  const t = await setup(ok);
  t.identity
    .mockReturnValueOnce(Response.json(context))
    .mockReturnValueOnce(Response.json({ ...context, accountId: "other" }));
  expect(await t.style.apply()).toBe("ended");
  expect(t.replace).not.toHaveBeenCalled();
  expect(t.body()).toBe("");
});

it("restores an untouched applied draft when the examples change", async () => {
  const t = await setup(ok);
  await t.style.apply();
  t.style.examplesChanged();
  expect(t.body()).toBe(draft);
  expect(t.style.undo()).toBe(false);
  expect(await t.style.apply()).toBe("ignored");
});

it("clears applied text and the undo copy on an account change", async () => {
  const t = await setup(ok);
  await t.style.apply();
  useConnectionStore.getState().setAccountScope("other");
  expect(t.body()).toBe("");
  expect(t.style.phase).toBe("ended");
  expect(t.style.undo()).toBe(false);
});
