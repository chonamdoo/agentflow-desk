import type { ProviderInfo, Session } from "@codeden/contracts";
import { act } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { handoffTargetProblem, initialHandoffChoice } from "@/components/thread/handoff-dialog";
import { sessions as fixtureSessions } from "@/lib/api/mock/fixtures/sessions";
import { providers } from "@/lib/api/mock/fixtures/world";
import { handoffBlocked, NOT_A_REPO_ACTION_REASON } from "@/lib/session-actions";
import { useUiStore } from "@/stores/ui";

/** Renders `useHandoffBlocked` and reports what it says. */

const toast = vi.hoisted(() =>
  Object.assign(vi.fn(), {
    success: vi.fn(),
    error: vi.fn(),
    warning: vi.fn(),
    loading: vi.fn(() => "loading-1"),
  }),
);
vi.mock("sonner", () => ({ toast }));

afterEach(() => act(() => useUiStore.getState().setHandoff(null)));

/** A fixture agent session that has done some work and isn't running. */
const finished = (() => {
  const found = fixtureSessions.find(
    (s) => s.role === "agent" && s.status === "completed" && s.branch && s.rootThreadId,
  );
  if (!found) throw new Error("no finished fixture session");
  return found;
})();

const idle: Session = { ...finished, status: "idle", rootThreadId: "t-root" };
const provider = (id: string) => providers.find((p) => p.id === id) as ProviderInfo;

/** A setup check for a provider; ready unless overridden. */

describe("handing a session off", () => {
  it("never hands off in a project whose folder isn't a git repository, and says so first (#424)", () => {
    const notGit = { isGitRepo: false };
    expect(handoffBlocked(idle, 2, notGit)).toBe(NOT_A_REPO_ACTION_REASON);
    expect(handoffBlocked({ ...idle, status: "running" }, 2, notGit)).toBe(
      NOT_A_REPO_ACTION_REASON,
    );
    expect(handoffBlocked({ ...idle, branch: null }, 0, notGit)).toBe(NOT_A_REPO_ACTION_REASON);
    expect(handoffBlocked(idle, 2, { isGitRepo: true })).toBeNull();
    expect(handoffBlocked(idle, 0, undefined)).toMatch(/Nothing to hand off/);
  });

  it("starts on the provider asked for, else another one; the same keeps the model", () => {
    const claude = { ...idle, provider: "claude", model: "opus", effort: "high" as const };
    expect(initialHandoffChoice(claude, providers, "codex")).toEqual({
      provider: "codex",
      model: null,
      effort: null,
    });
    expect(initialHandoffChoice(claude, providers, null).provider).not.toBe("claude");
    expect(initialHandoffChoice(claude, providers, "claude")).toEqual({
      provider: "claude",
      model: "opus",
      effort: "high",
    });
    expect(initialHandoffChoice(claude, providers, "gone").provider).not.toBe("gone");
  });

  it("refuses providers that can't keep the session's permissions", () => {
    const plain = {
      ...provider("claude"),
      displayName: "Plain",
      capabilities: { ...provider("claude").capabilities, readOnly: false, planMode: false },
    };
    expect(handoffTargetProblem(idle, plain)).toBeNull();
    expect(handoffTargetProblem({ ...idle, autonomy: "read_only" }, plain)).toMatch(
      /Plain can't run read-only sessions/,
    );
    expect(handoffTargetProblem({ ...idle, planMode: true }, plain)).toMatch(
      /Plain has no plan mode/,
    );
    expect(handoffTargetProblem({ ...idle, planMode: true }, provider("claude"))).toBeNull();
  });
});
