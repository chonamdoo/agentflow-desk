import { type AgentEvent, agentEventToNewEvent, defaultSettings } from "@codeden/contracts";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { McpTokenStore } from "../src/mcp/tokens";
import { SessionLifecycle } from "../src/services/sessions/lifecycle";
import type { SessionService } from "../src/services/sessions/session-service";
import type { TurnContext, UtilityService } from "../src/services/utility";
import type { SettingsStore } from "../src/settings-store";
import { wait } from "./support/checks-env";
import { createGithubEnv, type GithubEnv } from "./support/github-env";

describe("utility hooks for af sessions", () => {
  const T = "t-root";
  let env: GithubEnv;
  let lifecycle: SessionLifecycle;
  let jobs: string[];

  const utility = {
    sessionTitle: async (ctx: TurnContext) => {
      jobs.push(`title:${ctx.session.id}`);
      return null;
    },
    suggestFollowups: async (ctx: TurnContext) => {
      jobs.push(`followups:${ctx.session.id}`);
      return [{ prompt: "Add tests for it" }];
    },
  } as unknown as UtilityService;

  beforeEach(() => {
    env = createGithubEnv();
    jobs = [];
    lifecycle = new SessionLifecycle({
      db: env.db.db,
      store: env.store,
      repo: env.repo,
      sessions: {
        hasOutbox: () => false,
        startQueued: () => undefined,
      } as unknown as SessionService,
      settings: { get: () => defaultSettings() } as unknown as SettingsStore,
      utility,
      tokens: { revokeSession: () => undefined } as unknown as McpTokenStore,
    });
    lifecycle.start();
  });

  afterEach(async () => {
    lifecycle.stop();
    await new Promise((resolve) => setImmediate(resolve));
    await env.close();
  });

  const agent = (sessionId: string, ...events: AgentEvent[]) =>
    env.store.append(events.map((e) => agentEventToNewEvent(sessionId, e)));

  const finishTurn = (sessionId: string) => {
    agent(sessionId, { type: "thread.started", thread: { id: T } });
    agent(
      sessionId,
      { type: "turn.started", threadId: T, turnId: "u1" },
      {
        type: "item.completed",
        threadId: T,
        turnId: "u1",
        item: {
          id: "u1-user",
          kind: "user_message",
          status: "completed",
          input: { text: "Do the work", attachments: [] },
        },
      },
      {
        type: "item.completed",
        threadId: T,
        turnId: "u1",
        item: { id: "u1-reply", kind: "assistant_message", status: "completed", text: "Done" },
      },
      { type: "turn.completed", threadId: T, turnId: "u1" },
    );
  };

  it("asks the utility model nothing about an af session's first message or finished turn", async () => {
    const s = env.addSession({
      status: "running",
      title: null,
      af_run: "run-1",
      afScope: { run: "run-1", task: "t1", attempt: 1, statusFile: "/tmp/status.json" },
    });
    expect(env.repo.get(s.id).af_run).toBe("run-1");

    finishTurn(s.id);
    await wait(80);

    expect(jobs).toEqual([]);
    expect(env.repo.get(s.id).title).toBeNull();
  });

  it("disable proof: a regular session gets its title and follow-up jobs", async () => {
    const s = env.addSession({ status: "running", title: null });

    finishTurn(s.id);
    await wait(80);

    expect(jobs).toEqual([`title:${s.id}`, `title:${s.id}`, `followups:${s.id}`]);
  });
});
