import { PersonalDraft, PersonalStyledDraft } from "@codeden/contracts";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import {
  openPersonalDraftStyle,
  type PersonalDraftPhase,
  type PersonalDraftSnapshot,
} from "@/lib/api/personal-draft-style";
import { openPersonalContext, StyleSessionEnded } from "@/lib/api/personal-reply-style";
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
  const clear = vi.fn(() => void edit(""));
  const onRead = vi.fn<() => void>();
  const onPhase = vi.fn<(phase: PersonalDraftPhase) => void>();
  const identity = vi.fn((): Response | Promise<Response> => Response.json(context));
  const fetch = vi
    .spyOn(globalThis, "fetch")
    .mockImplementation(async (url) =>
      String(url).endsWith("/personal-assist/context") ? identity() : reply(),
    );
  const style = await openPersonalDraftStyle(
    { requestId, draft },
    {
      read: () => {
        const snapshot = current;
        onRead();
        return snapshot;
      },
      replace,
      clear,
      phaseChanged: (phase) => {
        phases.push(phase);
        onPhase(phase);
      },
    },
    view.signal,
  );
  return {
    style,
    edit,
    onPhase,
    onRead,
    clear,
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
  { requestId, styledDraft: " \n\t " },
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

it("rejects blank server text and preserves surrounding whitespace", () => {
  expect(PersonalDraft.safeParse({ requestId, draft: " \n\t " }).success).toBe(false);
  expect(PersonalStyledDraft.safeParse({ requestId, styledDraft: " \n\t " }).success).toBe(false);
  const padded = `  ${draft}\n`;
  expect(PersonalDraft.parse({ requestId, draft: padded }).draft).toBe(padded);
  expect(PersonalStyledDraft.parse({ requestId, styledDraft: padded }).styledDraft).toBe(padded);
});

it.each([
  ["another account", () => Response.json({ ...context, accountId: "other" })],
  ["another device", () => Response.json({ ...context, deviceId: "other" })],
  ["revoked access", () => refuse(403, "owner_required")],
])("clears the draft when a failed request reveals %s", async (_, identity) => {
  const t = await setup(() => refuse(409, "style_pending"));
  t.identity.mockReturnValueOnce(Response.json(context)).mockReturnValueOnce(identity());
  expect(await t.style.apply()).toBe("ended");
  expect(t.body()).toBe("");
  expect(t.phases).toEqual(["pending", "ended"]);
  expect(await t.style.apply()).toBe("ignored");
  expect(t.posts()).toHaveLength(1);
  expect(t.identity).toHaveBeenCalledTimes(3);
});

it("stays locked until the account is checked again after a failure", async () => {
  const t = await setup(() => refuse(409, "style_pending"));
  const pending = Promise.withResolvers<Response>();
  t.identity
    .mockReturnValueOnce(Response.json(context))
    .mockImplementationOnce(() => pending.promise);
  const result = t.style.apply();
  await vi.waitFor(() => expect(t.identity).toHaveBeenCalledTimes(3));
  expect(t.style.phase).toBe("pending");
  expect(await t.style.apply()).toBe("ignored");
  pending.resolve(Response.json(context));
  expect(await result).toBe("style_pending");
  expect(t.style.phase).toBe("ready");
  expect(t.posts()).toHaveLength(1);
  expect(t.identity).toHaveBeenCalledTimes(3);
});

it("does not repeat a failed account check before or after the request", async () => {
  const t = await setup(ok);
  t.identity.mockImplementationOnce(() => Promise.reject(new TypeError("network")));
  expect(await t.style.apply()).toBe("unconfirmed");
  expect(t.identity).toHaveBeenCalledTimes(2);
  expect(t.posts()).toHaveLength(0);
  t.identity
    .mockReturnValueOnce(Response.json(context))
    .mockImplementationOnce(() => Promise.reject(new TypeError("network")));
  expect(await t.style.apply()).toBe("unconfirmed");
  expect(t.identity).toHaveBeenCalledTimes(4);
  expect(t.posts()).toHaveLength(1);
  expect(t.body()).toBe(draft);
});

it.each(["edited", draft])("closes after a late error when the draft became %s", async (body) => {
  const pending = Promise.withResolvers<Response>();
  const t = await setup(() => pending.promise);
  const result = t.style.apply();
  await vi.waitFor(() => expect(t.posts()).toHaveLength(1));
  t.edit(body);
  pending.resolve(refuse(409, "style_pending"));
  expect(await result).toBe("discarded");
  expect(t.body()).toBe(body);
  expect(t.phases).toEqual(["pending", "closed"]);
  expect(await t.style.apply()).toBe("ignored");
  expect(t.posts()).toHaveLength(1);
});

it.each(["before", "after"])("stays ended when access is revoked %s applying", async (when) => {
  const t = await setup(ok);
  t.replace.mockImplementationOnce((body) => {
    if (when === "before") t.style.accessRevoked();
    const snapshot = t.edit(body);
    if (when === "after") t.style.accessRevoked();
    return snapshot;
  });
  expect(await t.style.apply()).toBe("ended");
  expect(t.body()).toBe("");
  expect(t.style.undo()).toBe(false);
  expect(t.phases).toEqual(["pending", "ended"]);
});

it.each([
  ["undo", "before"],
  ["undo", "after"],
  ["examplesChanged", "before"],
  ["examplesChanged", "after"],
] as const)("stays ended when %s is revoked %s writing", async (action, when) => {
  const t = await setup(ok);
  await t.style.apply();
  t.replace.mockImplementationOnce((body) => {
    if (when === "before") t.style.accessRevoked();
    const snapshot = t.edit(body);
    if (when === "after") t.style.accessRevoked();
    return snapshot;
  });
  expect(t.style[action]()).toBe(action === "undo" ? false : undefined);
  expect(t.body()).toBe("");
  expect(t.style.undo()).toBe(false);
  expect(t.phases).toEqual(["pending", "applied", "ended"]);
});

it.each(["cancel", "examplesChanged"] as const)(
  "restores the original when %s runs while applying",
  async (action) => {
    const t = await setup(ok);
    t.replace.mockImplementationOnce((body) => {
      t.style[action]();
      return t.edit(body);
    });
    expect(await t.style.apply()).toBe("discarded");
    expect(t.body()).toBe(draft);
    expect(t.phases).toEqual(["pending", "closed"]);
  },
);

it("restores an untouched applied draft when the examples change", async () => {
  const t = await setup(ok);
  await t.style.apply();
  t.style.examplesChanged();
  expect(t.body()).toBe(draft);
  expect(t.style.undo()).toBe(false);
  expect(await t.style.apply()).toBe("ignored");
});

it.each([
  ["edited", { requestId, revision: 2, body: "edited" }],
  ["edited back", { requestId, revision: 2, body: draft }],
  ["switched", { requestId: "reply-2", revision: 1, body: draft }],
  ["removed", null],
])("refuses to open when the draft was %s during the account check", async (_, next) => {
  const pending = Promise.withResolvers<Response>();
  vi.spyOn(globalThis, "fetch").mockImplementation(() => pending.promise);
  let current: PersonalDraftSnapshot | null = { requestId, revision: 1, body: draft };
  const replace = vi.fn<(body: string) => PersonalDraftSnapshot>();
  const clear = vi.fn();
  const phaseChanged = vi.fn();
  const opening = openPersonalDraftStyle(
    { requestId, draft },
    { read: () => current, replace, clear, phaseChanged },
    view.signal,
  );
  current = next;
  pending.resolve(Response.json(context));
  await expect(opening).rejects.toThrow("Draft was edited");
  expect(replace).not.toHaveBeenCalled();
  expect(clear).not.toHaveBeenCalled();
  expect(phaseChanged).not.toHaveBeenCalled();
});

it.each([
  ["cancel", "discarded"],
  ["accessRevoked", "ended"],
] as const)("sends no request after %s during the first check", async (action, outcome) => {
  const t = await setup(ok);
  const pending = Promise.withResolvers<Response>();
  t.identity.mockImplementationOnce(() => pending.promise);
  const result = t.style.apply();
  await vi.waitFor(() => expect(t.identity).toHaveBeenCalledTimes(2));
  t.style[action]();
  pending.resolve(Response.json(context));
  expect(await result).toBe(outcome);
  expect(t.posts()).toHaveLength(0);
  expect(t.identity).toHaveBeenCalledTimes(2);
});

it.each([
  ["cancelled", "success", "discarded"],
  ["cancelled", "failure", "discarded"],
  ["ended", "success", "ended"],
  ["ended", "failure", "ended"],
  ["cancelled then ended", "success", "ended"],
  ["cancelled then ended", "failure", "ended"],
])("skips the second check once %s before a late %s", async (event, reply, outcome) => {
  const pending = Promise.withResolvers<Response>();
  const t = await setup(() => pending.promise);
  const result = t.style.apply();
  await vi.waitFor(() => expect(t.posts()).toHaveLength(1));
  if (event.startsWith("cancelled")) t.style.cancel();
  if (event.endsWith("ended")) t.style.accessRevoked();
  pending.resolve(reply === "success" ? ok() : refuse(409, "style_pending"));
  expect(await result).toBe(outcome);
  expect(t.identity).toHaveBeenCalledTimes(2);
  expect(t.replace).not.toHaveBeenCalled();
  expect(t.body()).toBe(outcome === "ended" ? "" : draft);
});

it.each([
  ["cancel", "discarded"],
  ["accessRevoked", "ended"],
] as const)("honours %s during the last check", async (action, outcome) => {
  const t = await setup(ok);
  const pending = Promise.withResolvers<Response>();
  t.identity
    .mockReturnValueOnce(Response.json(context))
    .mockImplementationOnce(() => pending.promise);
  const result = t.style.apply();
  await vi.waitFor(() => expect(t.identity).toHaveBeenCalledTimes(3));
  t.style[action]();
  pending.resolve(Response.json(context));
  expect(await result).toBe(outcome);
  expect(t.replace).not.toHaveBeenCalled();
});

it.each([200, 502])("checks the session after an unreadable %i reply", async (status) => {
  const broken = new Response("<html>", { status });
  vi.spyOn(broken, "json").mockImplementation(async () => {
    useConnectionStore.getState().setAccountScope("other");
    throw new SyntaxError("invalid JSON");
  });
  vi.spyOn(globalThis, "fetch")
    .mockResolvedValueOnce(Response.json(context))
    .mockResolvedValueOnce(broken);
  const session = await openPersonalContext(view.signal);
  const reply = session.request("drafts/reply-1/apply-style", "POST", {});
  await expect(reply).rejects.toBeInstanceOf(StyleSessionEnded);
});

it.each([
  ["cancel", "discarded"],
  ["examplesChanged", "discarded"],
  ["accessRevoked", "ended"],
] as const)("sends nothing when %s runs as the request starts", async (action, outcome) => {
  const t = await setup(ok);
  t.onPhase.mockImplementationOnce(() => t.style[action]());
  expect(await t.style.apply()).toBe(outcome);
  expect(t.identity).toHaveBeenCalledTimes(1);
  expect(t.posts()).toHaveLength(0);
});

it.each([
  ["undo", "discarded", draft],
  ["examplesChanged", "discarded", draft],
  ["accessRevoked", "ended", ""],
] as const)("reports the final state when %s runs on applied", async (action, outcome, body) => {
  const t = await setup(ok);
  t.onPhase.mockImplementation((phase) => {
    if (phase === "applied") t.style[action]();
  });
  expect(await t.style.apply()).toBe(outcome);
  expect(t.body()).toBe(body);
  expect(t.style.undo()).toBe(false);
});

it("reports ended when access is revoked as the original is restored", async () => {
  const t = await setup(ok);
  await t.style.apply();
  t.onPhase.mockImplementation((phase) => {
    if (phase === "closed") t.style.accessRevoked();
  });
  expect(t.style.undo()).toBe(false);
  expect(t.body()).toBe("");
  expect(t.phases).toEqual(["pending", "applied", "closed", "ended"]);
});

it.each([
  ["ready", "style_pending"],
  ["closed", "style_failed"],
])("reports ended when access is revoked as a failure becomes %s", async (next, code) => {
  const t = await setup(() => refuse(409, code));
  t.onPhase.mockImplementation((phase) => {
    if (phase === next) t.style.accessRevoked();
  });
  expect(await t.style.apply()).toBe("ended");
  expect(t.body()).toBe("");
});

it.each(["undo", "examplesChanged"] as const)(
  "checks access before %s restores the original",
  async (action) => {
    const t = await setup(ok);
    await t.style.apply();
    vi.spyOn(navigator, "onLine", "get").mockReturnValue(false);
    t.style[action]();
    expect(t.replace).toHaveBeenCalledTimes(1);
    expect(t.body()).toBe("");
    expect(t.phases).toEqual(["pending", "applied", "ended"]);
  },
);

it.each(["apply", "undo", "examplesChanged"] as const)(
  "erases text when %s is revoked, writes and then throws",
  async (action) => {
    const t = await setup(ok);
    if (action !== "apply") await t.style.apply();
    t.replace.mockImplementationOnce((body) => {
      t.style.accessRevoked();
      t.edit(body);
      throw new Error("editor failed");
    });
    const outcomes = { apply: "ended", undo: false, examplesChanged: undefined };
    expect(await t.style[action]()).toBe(outcomes[action]);
    expect(t.body()).toBe("");
    expect(t.style.phase).toBe("ended");
    expect(t.phases.filter((phase) => phase === "ended")).toHaveLength(1);
  },
);

it("sends one request when reading the draft applies again", async () => {
  const t = await setup(ok);
  let inner: Promise<unknown> | undefined;
  t.onRead.mockImplementationOnce(() => {
    inner = t.style.apply();
  });
  expect(await t.style.apply()).toBe("ignored");
  expect(await inner).toBe("applied");
  expect(t.posts()).toHaveLength(1);
  expect(t.phases).toEqual(["pending", "applied"]);
});

it("restores once when reading the draft restores again", async () => {
  const t = await setup(ok);
  await t.style.apply();
  t.onRead.mockImplementationOnce(() => t.style.examplesChanged());
  t.style.examplesChanged();
  expect(t.replace).toHaveBeenCalledTimes(2);
  expect(t.body()).toBe(draft);
  expect(t.phases).toEqual(["pending", "applied", "closed"]);
});

it("keeps undo available when the editor writes and then throws", async () => {
  const t = await setup(ok);
  t.replace.mockImplementationOnce((body) => {
    t.edit(body);
    throw new Error("editor failed");
  });
  expect(await t.style.apply()).toBe("applied");
  expect(t.body()).toBe(styledDraft);
  expect(t.style.undo()).toBe(true);
  expect(t.body()).toBe(draft);
});

it("closes when the editor fails to restore the original", async () => {
  const t = await setup(ok);
  await t.style.apply();
  t.replace.mockImplementationOnce(() => {
    throw new Error("editor failed");
  });
  expect(() => t.style.undo()).toThrow("editor failed");
  expect(t.body()).toBe(styledDraft);
  expect(t.style.phase).toBe("closed");
});

it.each([
  ["pending", "unconfirmed", "ready", 0],
  ["applied", "discarded", "closed", 1],
] as const)("recovers when the %s notice throws", async (notice, outcome, phase, posts) => {
  const t = await setup(ok);
  t.onPhase.mockImplementation((next) => {
    if (next === notice) throw new Error("view failed");
  });
  expect(await t.style.apply()).toBe(outcome);
  expect(t.style.phase).toBe(phase);
  expect(t.body()).toBe(draft);
  expect(t.posts()).toHaveLength(posts);
});

it("closes when the draft cannot be read after the reply", async () => {
  const pending = Promise.withResolvers<Response>();
  const t = await setup(() => pending.promise);
  const result = t.style.apply();
  await vi.waitFor(() => expect(t.posts()).toHaveLength(1));
  t.onRead.mockImplementation(() => {
    throw new Error("editor failed");
  });
  pending.resolve(ok());
  expect(await result).toBe("discarded");
  expect(t.style.phase).toBe("closed");
  expect(t.replace).not.toHaveBeenCalled();
});

it("reports ended even when clearing the draft throws", async () => {
  const t = await setup(ok);
  t.clear.mockImplementationOnce(() => {
    throw new Error("editor failed");
  });
  expect(() => t.style.accessRevoked()).toThrow("editor failed");
  expect(t.style.phase).toBe("ended");
  expect(t.phases).toEqual(["ended"]);
});

it.each(["before writing", "after writing", "before throwing"])(
  "rolls back the styled text when the view leaves %s",
  async (when) => {
    const t = await setup(ok);
    t.replace.mockImplementationOnce((body) => {
      if (when === "before writing") view.abort();
      const snapshot = t.edit(body);
      view.abort();
      if (when === "before throwing") throw new Error("editor failed");
      return snapshot;
    });
    expect(await t.style.apply()).toBe("ended");
    expect(t.body()).toBe(draft);
    expect(t.replace).toHaveBeenCalledTimes(2);
    expect(t.clear).not.toHaveBeenCalled();
    expect(t.style.phase).toBe("ended");
    expect(t.style.undo()).toBe(false);
    expect(t.phases).toEqual(["pending"]);
  },
);

it("does not write again when the view leaves and nothing was written", async () => {
  const t = await setup(ok);
  t.replace.mockImplementationOnce(() => {
    view.abort();
    throw new Error("editor failed");
  });
  expect(await t.style.apply()).toBe("ended");
  expect(t.body()).toBe(draft);
  expect(t.replace).toHaveBeenCalledTimes(1);
  expect(t.phases).toEqual(["pending"]);
});

it.each([
  { requestId, revision: 9, body: "edited" },
  { requestId: "reply-2", revision: 1, body: styledDraft },
])("keeps a newer draft when the view leaves while applying %o", async (next) => {
  const t = await setup(ok);
  t.replace.mockImplementationOnce((body) => {
    const snapshot = t.edit(body);
    t.select(next);
    view.abort();
    return snapshot;
  });
  expect(await t.style.apply()).toBe("ended");
  expect(t.body()).toBe(next.body);
  expect(t.replace).toHaveBeenCalledTimes(1);
  expect(t.clear).not.toHaveBeenCalled();
});

it("finishes the rollback when the view leaves while a cancelled write is checked", async () => {
  const t = await setup(ok);
  t.replace.mockImplementationOnce((body) => {
    t.style.cancel();
    t.onRead.mockImplementationOnce(() => view.abort());
    return t.edit(body);
  });
  expect(await t.style.apply()).toBe("ended");
  expect(t.body()).toBe(draft);
  expect(t.phases).toEqual(["pending", "closed"]);
});

it("checks access after rolling back a cancelled write", async () => {
  const t = await setup(ok);
  t.replace
    .mockImplementationOnce((body) => {
      t.style.cancel();
      return t.edit(body);
    })
    .mockImplementationOnce((body) => {
      vi.spyOn(navigator, "onLine", "get").mockReturnValue(false);
      return t.edit(body);
    });
  expect(await t.style.apply()).toBe("ended");
  expect(t.body()).toBe("");
  expect(t.phases).toEqual(["pending", "closed", "ended"]);
});

it.each([
  ["undo", false],
  ["undo", true],
  ["examplesChanged", false],
  ["examplesChanged", true],
] as const)(
  "keeps the original when the view leaves during %s (throws: %s)",
  async (action, throws) => {
    const t = await setup(ok);
    await t.style.apply();
    t.replace.mockImplementationOnce((body) => {
      view.abort();
      const snapshot = t.edit(body);
      if (throws) throw new Error("editor failed");
      return snapshot;
    });
    expect(t.style[action]()).toBe(action === "undo" ? false : undefined);
    expect(t.body()).toBe(draft);
    expect(t.style.phase).toBe("ended");
    expect(t.replace).toHaveBeenCalledTimes(2);
    expect(t.clear).not.toHaveBeenCalled();
    expect(t.phases).toEqual(["pending", "applied"]);
  },
);

it.each(["before", "after"])("restores once when actions nest %s writing", async (when) => {
  const t = await setup(ok);
  await t.style.apply();
  let inner: Promise<unknown> | undefined;
  const nest = () => {
    expect(t.style.undo()).toBe(false);
    t.style.examplesChanged();
    t.style.cancel();
    inner = t.style.apply();
    expect(t.style.phase).toBe("applied");
  };
  t.replace.mockImplementationOnce((body) => {
    if (when === "before") nest();
    const snapshot = t.edit(body);
    if (when === "after") nest();
    return snapshot;
  });
  expect(t.style.undo()).toBe(true);
  expect(await inner).toBe("ignored");
  expect(t.body()).toBe(draft);
  expect(t.replace).toHaveBeenCalledTimes(2);
  expect(t.posts()).toHaveLength(1);
  expect(t.phases).toEqual(["pending", "applied", "closed"]);
});

it.each(["undo", "examplesChanged"] as const)(
  "checks access after %s restores the original",
  async (action) => {
    const t = await setup(ok);
    await t.style.apply();
    t.replace.mockImplementationOnce((body) => {
      vi.spyOn(navigator, "onLine", "get").mockReturnValue(false);
      return t.edit(body);
    });
    expect(t.style[action]()).toBe(action === "undo" ? false : undefined);
    expect(t.body()).toBe("");
    expect(t.phases).toEqual(["pending", "applied", "ended"]);
  },
);

it.each([
  ["success", ok],
  ["401", () => refuse(401, "owner_required")],
  ["403", () => refuse(403, "owner_required")],
  ["503", () => refuse(503, "style_unavailable")],
  ["network failure", () => Promise.reject(new TypeError("network"))],
])("never touches the editor after the view left before a late %s", async (_, reply) => {
  const pending = Promise.withResolvers<void>();
  const t = await setup(() => pending.promise.then(reply));
  const result = t.style.apply();
  await vi.waitFor(() => expect(t.posts()).toHaveLength(1));
  view.abort();
  t.onRead.mockClear();
  t.style.accessRevoked();
  pending.resolve();
  expect(await result).toBe("ended");
  expect(t.onRead).not.toHaveBeenCalled();
  expect(t.replace).not.toHaveBeenCalled();
  expect(t.clear).not.toHaveBeenCalled();
  expect(t.body()).toBe(draft);
  expect(t.phases).toEqual(["pending"]);
});

it("treats a revocation reported by an earlier abort listener as leaving", async () => {
  const onAbort = vi.fn<() => void>();
  view.signal.addEventListener("abort", onAbort);
  const t = await setup(ok);
  onAbort.mockImplementation(() => t.style.accessRevoked());
  view.abort();
  expect(onAbort).toHaveBeenCalledTimes(1);
  expect(t.style.phase).toBe("ended");
  expect(t.body()).toBe(draft);
  expect(t.clear).not.toHaveBeenCalled();
  expect(t.phases).toEqual([]);
});

it("still erases text when access is revoked before the view leaves", async () => {
  const t = await setup(ok);
  t.replace.mockImplementationOnce((body) => {
    t.style.accessRevoked();
    view.abort();
    return t.edit(body);
  });
  expect(await t.style.apply()).toBe("ended");
  expect(t.body()).toBe("");
  expect(t.replace).toHaveBeenCalledTimes(1);
  expect(t.phases).toEqual(["pending", "ended"]);
});

it("sends no ended notice when the view leaves while text is erased", async () => {
  const t = await setup(ok);
  t.clear.mockImplementationOnce(() => {
    t.edit("");
    view.abort();
  });
  t.style.accessRevoked();
  expect(t.body()).toBe("");
  expect(t.style.phase).toBe("ended");
  expect(t.phases).toEqual([]);
});

it("clears applied text and the undo copy on an account change", async () => {
  const t = await setup(ok);
  await t.style.apply();
  useConnectionStore.getState().setAccountScope("other");
  expect(t.body()).toBe("");
  expect(t.style.phase).toBe("ended");
  expect(t.style.undo()).toBe(false);
});
