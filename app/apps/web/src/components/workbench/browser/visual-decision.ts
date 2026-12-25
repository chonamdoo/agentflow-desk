import {
  BoxingPlan,
  BrowserDecisionBots,
  BrowserDecisionMessages,
  type BrowserDecisionModel,
  BrowserDecisionModels,
  BrowserDecisionReceipt,
  type BrowserServerMessage,
} from "@codeden/contracts";
import type { BrowserApi, BrowserChannel } from "@/lib/api/feature-apis";
import { randomUuid } from "@/lib/random-uuid";

type Applied = Extract<BrowserServerMessage, { type: "decision.applied" }>;
type Observed = Extract<BrowserServerMessage, { type: "decision.observed" }>;

async function request(
  origin: string,
  path: string,
  signal: AbortSignal,
  body?: unknown,
): Promise<unknown> {
  signal.throwIfAborted();
  const response = await fetch(`${origin}/api/bots${path}`, {
    credentials: "include",
    signal,
    cache: "no-store",
    ...(body
      ? {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify(body),
        }
      : {}),
  });
  const json = await response.json();
  if (!response.ok) throw new Error(json?.error?.code ?? "request_failed");
  return json;
}

export async function decisionBots(origin: string, signal: AbortSignal) {
  const { bots } = BrowserDecisionBots.parse(await request(origin, "", signal));
  return bots.filter((bot) => !["archived", "paused", "deleted", "disabled"].includes(bot.state));
}

export async function decisionModels(origin: string, botId: string, signal: AbortSignal) {
  const { models } = BrowserDecisionModels.parse(
    await request(origin, `/${encodeURIComponent(botId)}/chat-models`, signal),
  );
  return models.filter(
    (m) =>
      m.provider === "codex" ||
      m.provider === "claude" ||
      (m.provider === "agy" && m.model === "gemini-4-neon"),
  );
}

function waitFor<T extends "state" | "decision.observed" | "decision.applied">(
  channel: BrowserChannel,
  type: T,
  signal: AbortSignal,
) {
  return new Promise<Extract<BrowserServerMessage, { type: T }>>((resolve, reject) => {
    signal.throwIfAborted();
    const abort = () => {
      off();
      reject(signal.reason);
    };
    const off = channel.onMessage((msg) => {
      if (msg.type !== type && msg.type !== "error") return;
      off();
      signal.removeEventListener("abort", abort);
      if (msg.type === "error") reject(new Error(msg.code));
      else resolve(msg as Extract<BrowserServerMessage, { type: T }>);
    });
    signal.addEventListener("abort", abort, { once: true });
  });
}

type Selection = {
  origin: string;
  sessionId: string;
  tabId: string;
  botId: string;
  model: BrowserDecisionModel;
  effort: string;
  goal: string;
};

async function answerFor(selection: Selection, frame: Observed, signal: AbortSignal) {
  const { origin, botId, model, effort, goal } = selection;
  const path = `/${encodeURIComponent(botId)}/messages`;
  const receipt = BrowserDecisionReceipt.parse(
    await request(origin, path, signal, {
      clientMessageId: randomUuid(),
      content: goal,
      visualDecision: model.provider === "agy" ? "boxing" : "horizontal",
      modelSelection: {
        provider: model.provider,
        accountId: model.accountId,
        model: model.model,
        ...(effort ? { effort } : {}),
      },
      attachments: [{ name: "screen.png", mimeType: frame.mediaType, dataBase64: frame.data }],
    }),
  );
  const target = receipt.assistantMessage;
  if (receipt.duplicate || target.botId !== botId) throw new Error("invalid_receipt");
  while (!signal.aborted) {
    const page = BrowserDecisionMessages.parse(
      await request(
        origin,
        `${path}?conversationId=${encodeURIComponent(target.conversationId)}&limit=10`,
        signal,
      ),
    );
    const reply = page.items.find(
      (m) =>
        m.messageId === target.messageId &&
        m.botId === botId &&
        m.conversationId === target.conversationId &&
        m.role === "assistant",
    );
    if (reply?.isFinal) {
      if (reply.phase !== "done") throw new Error(reply.reasonCode ?? "decision_failed");
      return reply.content;
    }
    await new Promise((resolve) => setTimeout(resolve, 160));
  }
  throw signal.reason;
}

export async function runBoxing(
  api: Pick<BrowserApi, "openChannel">,
  target: Pick<Selection, "sessionId" | "tabId">,
  subscription: Selection | undefined,
  cancel: AbortSignal,
  progress: (step: number, sent: number, move: Applied["choice"]) => void,
  live = false,
) {
  cancel.throwIfAborted();
  if (subscription && (live || subscription.model.provider !== "agy"))
    throw new Error("invalid_model");
  const channel = api.openChannel(target.sessionId, { native: !live });
  const stop = new AbortController();
  const signal = AbortSignal.any([cancel, stop.signal, AbortSignal.timeout(60000)]);
  const off = channel.onConnection((s) => {
    if (s === "closed") stop.abort(new Error("connection_closed"));
  });
  const offMessage = channel.onMessage((message) => {
    if (
      (message.type === "dialogs" && message.dialogs.length) ||
      ((message.type === "state" || message.type === "tabs") &&
        (message.engine !== "runner" ||
          !message.tabs.some((t) => t.active && t.tabId === target.tabId)))
    )
      stop.abort(new Error("stale_observation"));
  });
  try {
    const state = await waitFor(channel, "state", signal);
    if (!state.open || state.engine !== "runner") throw new Error("stale_observation");
    let plan: ReturnType<typeof BoxingPlan.parse> | undefined;
    if (subscription) {
      if (!channel.decision({ type: "decision.observe", game: "prepare" }))
        throw new Error("connection_closed");
      const preview = await waitFor(channel, "decision.observed", signal);
      if (preview.tabId !== target.tabId) throw new Error("stale_observation");
      plan = BoxingPlan.parse(
        JSON.parse(
          await answerFor(
            subscription,
            preview,
            AbortSignal.any([signal, AbortSignal.timeout(40000)]),
          ),
        ),
      );
    }
    let sent = 0;
    for (let i = 0; i < (plan?.moves.length ?? 8); i++) {
      if (i && !live) await new Promise((resolve) => setTimeout(resolve, 650));
      signal.throwIfAborted();
      if (
        !channel.decision({
          type: "decision.observe",
          game: subscription ? "plan" : live ? "live" : "local",
        })
      )
        throw new Error("connection_closed");
      const frame = await waitFor(channel, "decision.observed", signal);
      if (frame.tabId !== target.tabId) throw new Error("stale_observation");
      if (
        live &&
        (!frame.video ||
          frame.mediaType !== "image/jpeg" ||
          frame.video.to - frame.video.from < 0.049 ||
          frame.video.to - frame.video.from > 1.5 ||
          frame.video.ageMs >= 2200)
      )
        throw new Error("video_unavailable");
      const valid = AbortSignal.any([signal, AbortSignal.timeout(frame.validForMs)]);
      const choice = subscription ? plan?.moves[i] : frame.prediction;
      if (!choice) throw new Error("invalid_move");
      valid.throwIfAborted();
      if (
        !channel.decision({
          type: "decision.apply",
          observationId: frame.observationId,
          answer: JSON.stringify({ choice }),
        })
      )
        throw new Error("connection_closed");
      const receipt = await waitFor(channel, "decision.applied", signal);
      if (
        receipt.observationId !== frame.observationId ||
        receipt.choice !== choice ||
        receipt.sent !== (choice !== "stop" && choice !== "wait")
      )
        throw new Error("invalid_receipt");
      if (receipt.sent) sent++;
      progress(i + 1, sent, choice);
      if (choice === "stop") break;
    }
    return sent;
  } finally {
    offMessage();
    off();
    channel.close();
  }
}

export async function runVisualDecision(
  api: Pick<BrowserApi, "openChannel">,
  selection: Selection,
  cancel: AbortSignal,
  applying: () => void,
): Promise<Applied> {
  cancel.throwIfAborted();
  const channel = api.openChannel(selection.sessionId, { native: true });
  const stop = new AbortController();
  const signal = AbortSignal.any([cancel, stop.signal, AbortSignal.timeout(25000)]);
  const unsubscribe = channel.onConnection((state) => {
    if (state === "closed") stop.abort(new Error("connection_closed"));
  });
  try {
    const state = await waitFor(channel, "state", signal);
    if (
      !state.open ||
      state.engine !== "runner" ||
      !state.tabs.some((t) => t.active && t.tabId === selection.tabId)
    )
      throw new Error("stale_observation");
    const start = performance.now();
    if (!channel.decision({ type: "decision.observe" })) throw new Error("connection_closed");
    const frame = await waitFor(channel, "decision.observed", signal);
    if (frame.tabId !== selection.tabId) throw new Error("stale_observation");
    const remaining = Math.floor(frame.validForMs - (performance.now() - start));
    if (remaining <= 0) throw new Error("stale_observation");
    const valid = AbortSignal.any([signal, AbortSignal.timeout(remaining)]);
    const answer = await answerFor(selection, frame, valid);
    valid.throwIfAborted();
    if (performance.now() - start >= frame.validForMs) throw new Error("stale_observation");
    applying();
    if (!channel.decision({ type: "decision.apply", observationId: frame.observationId, answer }))
      throw new Error("connection_closed");
    const result = await waitFor(channel, "decision.applied", signal);
    if (result.observationId !== frame.observationId) throw new Error("stale_observation");
    return result;
  } finally {
    unsubscribe();
    channel.close();
  }
}
