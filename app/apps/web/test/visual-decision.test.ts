import type { BrowserServerMessage } from "@codeden/contracts";
import { afterEach, expect, it, vi } from "vitest";
import {
  decisionModels,
  runBoxing,
  runVisualDecision,
} from "@/components/workbench/browser/visual-decision";
import type { BrowserChannel } from "@/lib/api/feature-apis";

const selection = {
  origin: "http://localhost",
  sessionId: "s1",
  tabId: "t1",
  botId: "bot",
  model: { provider: "codex", accountId: "host:codex", model: "test", label: "Test", efforts: [] },
  effort: "",
  goal: "Choose green",
};
const observationId = "0663625f-a809-4dfa-8cbe-4fe6ab626c5f";
const target = { botId: "bot", messageId: "answer", conversationId: "c1" };
const reply = {
  ...target,
  role: "assistant",
  phase: "done",
  isFinal: true,
  content: '{"choice":"left"}',
};
function fixture(
  mode?: "local" | "plan" | "live",
  video?: { from: number; to: number; ageMs: number },
) {
  const listeners = new Set<(msg: BrowserServerMessage) => void>();
  const emit = (msg: BrowserServerMessage) => {
    for (const listener of listeners) listener(msg);
  };
  const decision = vi.fn<BrowserChannel["decision"]>(() => true);
  const close = vi.fn();
  const channel: BrowserChannel = {
    decision,
    close,
    onMessage(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    onConnection: () => () => {},
    input: vi.fn(),
    watch: vi.fn(),
    unwatch: vi.fn(),
    open: vi.fn(),
    viewport: vi.fn(),
    dialog: vi.fn(),
  };
  const cancel = new AbortController();
  const applied = vi.fn();
  const result = mode
    ? runBoxing(
        { openChannel: () => channel },
        selection,
        mode === "plan"
          ? {
              ...selection,
              model: {
                ...selection.model,
                provider: "agy",
                model: "gemini-4-neon",
                supportsBoxing: true,
                supportsHorizontal: false,
              },
            }
          : undefined,
        cancel.signal,
        applied,
        mode === "live",
      )
    : runVisualDecision({ openChannel: () => channel }, selection, cancel.signal, applied);
  const observe = async () => {
    emit({
      type: "state",
      engine: "runner",
      open: true,
      watching: false,
      viewerId: "one",
      tabs: [{ tabId: "t1", title: "board", url: "about:blank", active: true }],
    });
    await Promise.resolve();
    emit({
      type: "decision.observed",
      observationId,
      tabId: "t1",
      mediaType: mode === "live" ? "image/jpeg" : "image/png",
      video,
      data: "AA==",
      validForMs: 15000,
      ...(mode === "local" || mode === "live" ? { prediction: "jab" as const } : {}),
    });
  };
  return { emit, observe, decision, applied, cancel, close, result };
}
afterEach(() => {
  vi.unstubAllGlobals();
});
it("uses only the matching terminal message and observation", async () => {
  const fetcher = vi
    .fn()
    .mockResolvedValueOnce(Response.json({ assistantMessage: target }))
    .mockResolvedValueOnce(
      Response.json({
        items: [
          { ...reply, messageId: "other", content: "wrong" },
          { ...reply, conversationId: "other", content: "wrong" },
          reply,
        ],
      }),
    );
  vi.stubGlobal("fetch", fetcher);
  const f = fixture();
  await f.observe();
  await vi.waitFor(() => expect(f.applied).toHaveBeenCalledOnce());
  expect(f.decision.mock.calls).toEqual([
    [{ type: "decision.observe" }],
    [{ type: "decision.apply", observationId, answer: reply.content }],
  ]);
  f.emit({ type: "decision.applied", observationId, choice: "left", sent: true });
  expect(await f.result).toMatchObject({ sent: true });
  expect(f.close).toHaveBeenCalledOnce();
  expect(fetcher).toHaveBeenCalledTimes(2);
});
it("drops a late answer after cancellation", async () => {
  const fetcher = vi
    .fn()
    .mockResolvedValueOnce(Response.json({ assistantMessage: target }))
    .mockResolvedValueOnce(Response.json({ items: [{ ...reply, isFinal: false }] }));
  vi.stubGlobal("fetch", fetcher);
  const f = fixture();
  await f.observe();
  await vi.waitFor(() => expect(fetcher).toHaveBeenCalledTimes(2));
  f.cancel.abort();
  await expect(f.result).rejects.toMatchObject({ name: "AbortError" });
  expect(f.decision).toHaveBeenCalledOnce();
  expect(f.close).toHaveBeenCalledOnce();
});
it("never applies a failed final reply", async () => {
  vi.stubGlobal(
    "fetch",
    vi
      .fn()
      .mockResolvedValueOnce(Response.json({ assistantMessage: target }))
      .mockResolvedValueOnce(Response.json({ items: [{ ...reply, phase: "failed" }] })),
  );
  const f = fixture();
  await f.observe();
  await expect(f.result).rejects.toThrow("decision_failed");
  expect(f.applied).not.toHaveBeenCalled();
  expect(f.decision).toHaveBeenCalledOnce();
});
it("does not take a screenshot of a native view", async () => {
  const f = fixture();
  f.emit({
    type: "state",
    engine: "native",
    open: true,
    watching: false,
    viewerId: "one",
    tabs: [{ tabId: "t1", title: "board", url: "about:blank", active: true }],
  });
  await expect(f.result).rejects.toThrow("stale_observation");
  expect(f.decision).not.toHaveBeenCalled();
});

it("requires fresh local predictions and stops on cancellation between keys", async () => {
  const fetcher = vi.fn();
  vi.stubGlobal("fetch", fetcher);
  const f = fixture("local");
  await f.observe();
  await vi.waitFor(() => expect(f.decision).toHaveBeenCalledTimes(2));
  expect(f.decision.mock.calls[1]?.[0]).toEqual({
    type: "decision.apply",
    observationId,
    answer: '{"choice":"jab"}',
  });
  f.emit({ type: "decision.applied", observationId, choice: "jab", sent: true });
  await vi.waitFor(() => expect(f.applied).toHaveBeenCalledWith(1, 1, "jab"));
  f.cancel.abort();
  await expect(f.result).rejects.toMatchObject({ name: "AbortError" });
  expect(f.decision).toHaveBeenCalledTimes(2);
  expect(fetcher).not.toHaveBeenCalled();
  expect(f.close).toHaveBeenCalledOnce();
});
it.each([
  '{"moves":["jab","Tab"]}',
  '{"moves":[]}',
  '{"choice":"left"}',
  JSON.stringify({ moves: Array(9).fill("jab") }),
])("rejects the entire invalid sequence %s", async (content) => {
  vi.stubGlobal(
    "fetch",
    vi
      .fn()
      .mockResolvedValueOnce(Response.json({ assistantMessage: target }))
      .mockResolvedValueOnce(Response.json({ items: [{ ...reply, content }] })),
  );
  const f = fixture("plan");
  await f.observe();
  await expect(f.result).rejects.toThrow();
  expect(f.decision).toHaveBeenCalledOnce();
  expect(f.close).toHaveBeenCalledOnce();
});
it("stops before sending any remaining moves", async () => {
  vi.stubGlobal(
    "fetch",
    vi
      .fn()
      .mockResolvedValueOnce(Response.json({ assistantMessage: target }))
      .mockResolvedValueOnce(
        Response.json({ items: [{ ...reply, content: '{"moves":["stop","jab"]}' }] }),
      ),
  );
  const f = fixture("plan");
  await f.observe();
  await vi.waitFor(() => expect(f.decision).toHaveBeenCalledTimes(2));
  expect(f.decision.mock.calls[0]?.[0]).toMatchObject({
    type: "decision.observe",
    game: "prepare",
  });
  expect(f.decision.mock.calls[1]?.[0]).toMatchObject({ type: "decision.observe", game: "plan" });
  const fresh = "162c3478-2bfe-4929-a748-5309a5a4d814";
  f.emit({
    type: "decision.observed",
    observationId: fresh,
    tabId: "t1",
    mediaType: "image/png",
    data: "AA==",
    validForMs: 15000,
  });
  await vi.waitFor(() => expect(f.decision).toHaveBeenCalledTimes(3));
  expect(f.decision.mock.calls[2]?.[0]).toMatchObject({
    type: "decision.apply",
    observationId: fresh,
  });
  f.emit({ type: "decision.applied", observationId: fresh, choice: "stop", sent: false });
  expect(await f.result).toBe(0);
  expect(f.decision).toHaveBeenCalledTimes(3);
});

it.each([
  undefined,
  { from: 1, to: 1, ageMs: 0 },
  { from: 1, to: 4, ageMs: 1 },
  { from: 1, to: 1.2, ageMs: 2200 },
])("drops invalid live frames %o before applying input", async (video) => {
  const f = fixture("live", video);
  await f.observe();
  await expect(f.result).rejects.toThrow("video_unavailable");
  expect(f.decision.mock.calls).toEqual([[{ type: "decision.observe", game: "live" }]]);
  expect(f.close).toHaveBeenCalledOnce();
});

it("filters decisionModels using server supportsBoxing and supportsHorizontal flags", async () => {
  vi.stubGlobal(
    "fetch",
    vi.fn().mockResolvedValueOnce(
      Response.json({
        models: [
          {
            provider: "aurora",
            accountId: "host:aurora",
            model: "aurora-box",
            label: "Aurora Box",
            efforts: [],
            supportsBoxing: true,
            supportsHorizontal: false,
          },
          {
            provider: "aurora",
            accountId: "host:aurora",
            model: "aurora-horiz",
            label: "Aurora Horiz",
            efforts: [],
            supportsBoxing: false,
            supportsHorizontal: true,
          },
          {
            provider: "aurora",
            accountId: "host:aurora",
            model: "aurora-text-only",
            label: "Aurora Text",
            efforts: [],
            supportsBoxing: false,
            supportsHorizontal: false,
          },
        ],
      }),
    ),
  );
  const models = await decisionModels("http://localhost", "bot", new AbortController().signal);
  expect(models.map((m) => m.model)).toEqual(["aurora-box", "aurora-horiz"]);
});

it("sends horizontal mode even when a model supports both boxing and horizontal", async () => {
  const fetcher = vi
    .fn()
    .mockResolvedValueOnce(Response.json({ assistantMessage: target }))
    .mockResolvedValueOnce(Response.json({ items: [reply] }));
  vi.stubGlobal("fetch", fetcher);
  const dual = {
    ...selection,
    model: {
      ...selection.model,
      provider: "agy",
      model: "gemini-4-neon",
      supportsBoxing: true,
      supportsHorizontal: true,
    },
  };
  const listeners = new Set<(msg: BrowserServerMessage) => void>();
  const emit = (msg: BrowserServerMessage) => {
    for (const listener of listeners) listener(msg);
  };
  const channel: BrowserChannel = {
    decision: vi.fn(() => true),
    close: vi.fn(),
    onMessage(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    onConnection: () => () => {},
    input: vi.fn(),
    watch: vi.fn(),
    unwatch: vi.fn(),
    open: vi.fn(),
    viewport: vi.fn(),
    dialog: vi.fn(),
  };
  const pending = runVisualDecision(
    { openChannel: () => channel },
    dual,
    new AbortController().signal,
    vi.fn(),
  );
  emit({
    type: "state",
    engine: "runner",
    open: true,
    watching: false,
    viewerId: "one",
    tabs: [{ tabId: "t1", title: "board", url: "about:blank", active: true }],
  });
  await Promise.resolve();
  emit({
    type: "decision.observed",
    observationId,
    tabId: "t1",
    mediaType: "image/png",
    data: "AA==",
    validForMs: 15000,
  });
  await vi.waitFor(() => expect(fetcher).toHaveBeenCalledTimes(2));
  const init = fetcher.mock.calls[0]?.[1] as RequestInit | undefined;
  expect(init?.body).toBeDefined();
  const sentBody = JSON.parse(String(init?.body));
  expect(sentBody.visualDecision).toBe("horizontal");
  emit({
    type: "decision.applied",
    observationId,
    choice: "left",
    sent: true,
  });
  await pending;
});
