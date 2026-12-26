import type { ProviderInfo, Session, SetupCheck } from "@codeden/contracts";
import { act } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { providerAvailability } from "@/components/composer/model-picker/logic";
import { initialReviewChoice, reviewTargetProblem } from "@/components/thread/review-dialog";
import { sessions as fixtureSessions } from "@/lib/api/mock/fixtures/sessions";
import { providers } from "@/lib/api/mock/fixtures/world";
import { useUiStore } from "@/stores/ui";

/** "Review with another agent" (§9, #356): a read-only second opinion on a session's changes. */

const toast = vi.hoisted(() =>
  Object.assign(vi.fn(), {
    success: vi.fn(),
    error: vi.fn(),
    warning: vi.fn(),
    loading: vi.fn(() => "loading-1"),
  }),
);
vi.mock("sonner", () => ({ toast }));

afterEach(() => act(() => useUiStore.getState().setReview(null)));

/** A fixture agent session that has done some work and isn't running. */
const finished = (() => {
  const found = fixtureSessions.find(
    (s) => s.role === "agent" && s.status === "completed" && s.branch && s.rootThreadId,
  );
  if (!found) throw new Error("no finished fixture session");
  return found;
})();

const idle: Session = { ...finished, status: "idle", forkedFrom: null };
const provider = (id: string) => providers.find((p) => p.id === id) as ProviderInfo;
const withoutReadOnly = (p: ProviderInfo, name = "Plain"): ProviderInfo => ({
  ...p,
  id: name.toLowerCase(),
  displayName: name,
  capabilities: { ...p.capabilities, readOnly: false },
});
const signedOut = (id: string): SetupCheck => ({
  id: id as SetupCheck["id"],
  label: id,
  state: "missing",
  installed: true,
  version: null,
  executablePath: null,
  loggedIn: false,
  authMethod: null,
  account: null,
  loginExpiresAt: null,
  message: "",
  fix: null,
  durationMs: 1,
});

describe("reviewing a session with another agent", () => {
  it("starts on another provider that can run and enforce read-only, else the session's own", () => {
    const claude = { ...idle, provider: "claude", model: "opus", effort: "high" as const };
    const others = providers.filter((p) => p.id !== "claude");
    const [first, second] = others;
    if (!first || !second) throw new Error("need two other providers");
    expect(initialReviewChoice(claude, providers, null).provider).not.toBe("claude");
    const plain = withoutReadOnly(first);
    const list = [provider("claude"), plain, ...others.slice(1)];
    expect(initialReviewChoice(claude, list, null).provider).toBe(second.id);
    expect(initialReviewChoice(claude, list, plain.id).provider).not.toBe(plain.id);
    expect(initialReviewChoice(claude, providers, null, [signedOut(first.id)]).provider).toBe(
      second.id,
    );
    expect(initialReviewChoice(claude, [provider("claude"), plain], null)).toEqual({
      provider: "claude",
      model: "opus",
      effort: "high",
    });
  });

  it("refuses a provider that can't start or can't enforce read-only, with the reason", () => {
    const codex = provider("codex");
    expect(reviewTargetProblem(codex, providerAvailability("codex", [signedOut("codex")]))).toBe(
      "Codex can't start sessions: not signed in.",
    );
    expect(reviewTargetProblem(codex, providerAvailability("codex", []))).toBeNull();
    expect(reviewTargetProblem(withoutReadOnly(codex))).toBe(
      "Plain can't run read-only sessions, so it can't review.",
    );
  });
});
