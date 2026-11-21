import { beforeEach, describe, expect, it } from "vitest";
import { reduceProcessEvent } from "../src/events/reducer/process";
import { sampleSession } from "./helpers";
import { MemoryProjection } from "./support/memory-projection";

describe("process reducer af_run and afScope handling", () => {
  let p: MemoryProjection;

  beforeEach(() => {
    p = new MemoryProjection();
  });

  it("af session exit is not run_failed on process crash", () => {
    p.addSession({ ...sampleSession, id: "s-af-crash", af_run: "run-test-1", status: "running" });
    const mutations = p.applyProcess(
      {
        kind: "session.process",
        sessionId: "s-af-crash",
        state: "crashed",
        error: { code: "crash", message: "SIGKILL" },
      },
      1,
    );
    expect(mutations.length).toBeGreaterThan(0);
    const session = p.session("s-af-crash");
    expect(session.status).toBe("stopped");
    expect(session.status).not.toBe("failed");
    const inboxItems = [...p.inbox.values()].filter((item) => item.sessionId === "s-af-crash");
    expect(inboxItems.length).toBe(0);
  });

  it("af session exit is not run_failed on process exit", () => {
    p.addSession({
      ...sampleSession,
      id: "s-af-exit",
      afScope: { run: "r2", task: "t1", attempt: 1, statusFile: "/tmp/status.json" },
      status: "running",
    });
    p.applyProcess(
      { kind: "session.process", sessionId: "s-af-exit", state: "exited", exitCode: 0 },
      2,
    );
    const session = p.session("s-af-exit");
    expect(session.status).toBe("stopped");
    expect(session.status).not.toBe("failed");
    const inboxItems = [...p.inbox.values()].filter((item) => item.sessionId === "s-af-exit");
    expect(inboxItems.length).toBe(0);
  });

  it("regular non-af session crash fails and creates run_failed inbox item", () => {
    p.addSession({ ...sampleSession, id: "s-normal", status: "running" });
    p.applyProcess(
      {
        kind: "session.process",
        sessionId: "s-normal",
        state: "crashed",
        error: { code: "crash", message: "OOM" },
      },
      3,
    );
    const session = p.session("s-normal");
    expect(session.status).toBe("failed");
    const inboxItems = [...p.inbox.values()].filter((item) => item.sessionId === "s-normal");
    expect(inboxItems.length).toBe(1);
    expect(inboxItems[0]?.kind).toBe("run_failed");
  });

  it("disable proof: non-af handling turns crash into failure and inbox notice", () => {
    const nonAfSession = {
      ...sampleSession,
      id: "s-proof",
      af_run: undefined,
      afScope: undefined,
      status: "running" as const,
    };
    p.addSession(nonAfSession);
    const mutations = reduceProcessEvent(
      p,
      {
        kind: "session.process",
        sessionId: "s-proof",
        state: "crashed",
        error: { code: "err", message: "boom" },
      },
      4,
      new Date().toISOString(),
    );
    const sessionMutation = mutations.find(
      (m) => m.type === "session" && m.session.id === "s-proof",
    );
    expect(sessionMutation).toBeDefined();
    if (sessionMutation && sessionMutation.type === "session") {
      expect(sessionMutation.session.status).toBe("failed");
    }
    const inboxMutation = mutations.find((m) => m.type === "inbox");
    expect(inboxMutation).toBeDefined();
    if (inboxMutation && inboxMutation.type === "inbox") {
      expect(inboxMutation.item.kind).toBe("run_failed");
    }
  });
});
