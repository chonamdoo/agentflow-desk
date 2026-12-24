import type { Project, Session } from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import {
  lastConversationTarget,
  parseLastConversation,
  visitedConversation,
} from "@/lib/last-conversation";

const project = (id: string, archivedAt: string | null = null) => ({ id, archivedAt }) as Project;
const session = (id: string, projectId: string | null, minute: number, more = {}) =>
  ({
    id,
    projectId,
    role: "agent",
    purpose: "task",
    archivedAt: null,
    forkedFrom: null,
    updatedAt: `2026-12-23T00:${String(minute).padStart(2, "0")}:00.000Z`,
    ...more,
  }) as unknown as Session;

const snapshot = {
  projects: [project("a"), project("b"), project("gone", "2026-12-01T00:00:00.000Z")],
  sessions: [
    session("home", null, 59, { role: "orchestrator" }),
    session("a1", "a", 10),
    session("a2", "a", 20),
    session("a3", "a", 30, { archivedAt: "2026-12-23T00:40:00.000Z" }),
    session("b1", "b", 40),
    session("b-pm", "b", 5, { role: "pm" }),
    session("g1", "gone", 58),
    session("a-auto", "a", 50, { role: "worker" }),
    session("b-auto", "b", 57, { role: "worker" }),
  ],
};

describe("the last conversation", () => {
  it.each([
    [
      { projectId: "a", sessionId: "a1" },
      { kind: "session", sessionId: "a1" },
    ],
    [
      { projectId: "a", sessionId: "a3" },
      { kind: "session", sessionId: "a2" },
    ],
    [{ projectId: "a" }, { kind: "session", sessionId: "a2" }],
    [
      { projectId: "a", sessionId: "a-auto" },
      { kind: "session", sessionId: "a-auto" },
    ],
    [
      { projectId: "a", sessionId: null },
      { kind: "project", projectId: "a" },
    ],
    [
      { projectId: "b", sessionId: "b-pm" },
      { kind: "project", projectId: "b" },
    ],
    [
      { projectId: "gone", sessionId: "g1" },
      { kind: "session", sessionId: "b1" },
    ],
    [null, { kind: "session", sessionId: "b1" }],
  ])("opens %j as %j", (last, target) => {
    expect(lastConversationTarget(snapshot, last)).toEqual(target);
  });

  it("opens the first project's chat when nothing was said yet, and nothing without a project", () => {
    expect(lastConversationTarget({ projects: [project("a")], sessions: [] }, null)).toEqual({
      kind: "project",
      projectId: "a",
    });
    expect(lastConversationTarget({ projects: [], sessions: snapshot.sessions }, null)).toBeNull();
  });

  it("does not pick an automation run as the recent conversation", () => {
    const sessions = [session("auto", "a", 50, { role: "worker" })];
    expect(lastConversationTarget({ projects: [project("a")], sessions }, null)).toEqual({
      kind: "project",
      projectId: "a",
    });
  });

  it("remembers conversations but not the home chat or a project's other pages", () => {
    const a = project("a");
    const last = { projectId: "a", sessionId: "a1" };
    const visit = (more: Partial<Parameters<typeof visitedConversation>[0]>) =>
      visitedConversation({ pathname: "/", last, ...more });
    expect(visit({ session: session("b1", "b", 1) })).toEqual({ projectId: "b", sessionId: "b1" });
    expect(visit({ session: session("home", null, 1, { role: "orchestrator" }) })).toBe(last);
    expect(visit({ project: a, pathname: "/projects/a" })).toEqual({
      projectId: "a",
      sessionId: null,
    });
    expect(visit({ project: a, pathname: "/projects/a", tab: "work" })).toBe(last);
    expect(visit({ project: a, pathname: "/projects/a/automations" })).toBe(last);
    expect(visit({ project: project("b"), pathname: "/projects/b/new" })).toEqual({
      projectId: "b",
    });
    expect(visit({ pathname: "/inbox" })).toBe(last);
  });

  it("still remembers an automation's conversation that was opened by hand", () => {
    expect(
      visitedConversation({
        pathname: "/sessions/b-auto",
        session: session("b-auto", "b", 1, { role: "worker" }),
        last: { projectId: "a", sessionId: "a1" },
      }),
    ).toEqual({ projectId: "b", sessionId: "b-auto" });
  });

  it("neither remembers nor reopens a split work task's conversation", () => {
    const task = session("a-task", "a", 55, {
      role: "worker",
      purpose: "work_task",
      parentSessionId: "a-pm",
    });
    const last = { projectId: "a", sessionId: "a1" };
    expect(visitedConversation({ pathname: "/sessions/a-task", session: task, last })).toBe(last);
    expect(
      lastConversationTarget(
        { projects: [project("a")], sessions: [session("a1", "a", 10), task] },
        { projectId: "a", sessionId: "a-task" },
      ),
    ).toEqual({ kind: "session", sessionId: "a1" });
  });

  it("drops a damaged saved value", () => {
    expect(parseLastConversation({ projectId: 3 })).toBeNull();
    expect(parseLastConversation("a")).toBeNull();
    expect(parseLastConversation({ projectId: "a", sessionId: 4 })).toEqual({ projectId: "a" });
  });
});
