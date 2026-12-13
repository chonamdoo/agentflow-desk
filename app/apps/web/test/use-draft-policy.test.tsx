import type { AutonomyLevel, ExecutionDecision, ProviderInfo } from "@codeden/contracts";
import { screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { useDraftPolicy } from "@/components/project/use-draft-policy";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { buildStartRequest, type ResolvedDraft } from "@/lib/new-session";
import { renderWithClient } from "./utils";

const AGY_PROVIDER: ProviderInfo = {
  id: "agy",
  displayName: "Antigravity",
  models: [{ id: "gemini-3-pro", label: "Gemini 3 Pro", efforts: [], isDefault: true }],
  capabilities: {
    resume: true,
    steer: false,
    interrupt: true,
    approvals: true,
    userQuestions: true,
    subagents: true,
    rollback: false,
    fork: false,
    images: true,
    planMode: true,
    reasoningEffort: false,
    mcp: true,
    skills: true,
    readOnly: false,
  },
};

function makeDraft(overrides: Partial<ResolvedDraft> = {}): ResolvedDraft {
  return {
    provider: AGY_PROVIDER,
    model: "gemini-3-pro",
    effort: null,
    autonomy: "auto",
    planMode: false,
    untilChecksPass: false,
    checkRounds: 2,
    workspace: "repo_root",
    ...overrides,
  };
}

function evaluateLikeServer(input: {
  role?: string;
  provider?: string;
  autonomy?: AutonomyLevel;
  planMode?: boolean;
}): ExecutionDecision {
  const effectiveRole = input.role ?? "pm";
  const effectiveReadOnly =
    effectiveRole === "pm" || input.autonomy === "read_only" || input.planMode === true;
  if (input.provider === "agy" && effectiveReadOnly) {
    return {
      allowed: false,
      code: "capability_unavailable",
      reason: "Antigravity read-only mode is unavailable without sandbox opt-in.",
      effectiveAutonomy: null,
    };
  }
  return {
    allowed: true,
    code: null,
    reason: null,
    effectiveAutonomy: input.autonomy ?? "auto",
  };
}

function DraftPolicyProbe({
  projectId,
  resolved,
  requestedProvider,
  ready = true,
}: {
  projectId: string;
  resolved: ResolvedDraft;
  requestedProvider?: string | null;
  ready?: boolean;
}) {
  const policy = useDraftPolicy(projectId, resolved, requestedProvider, ready);
  return (
    <div>
      <output data-testid="policy-pending">{policy.pending ? "pending" : "idle"}</output>
      <output data-testid="policy-message">{policy.message ?? "ALLOWED"}</output>
    </div>
  );
}

function makeHttpTestClient(
  evaluate: NonNullable<CodeDenClient["sessionPolicy"]>["evaluate"],
): CodeDenClient {
  const base = createMockClient();
  return {
    ...base,
    kind: "http",
    sessionPolicy: {
      evaluate,
      candidates: async () => [],
    },
  };
}

describe("useDraftPolicy role and read-only enforcement", () => {
  it("evaluates new-session drafts with role agent so writable agy tasks are allowed", async () => {
    const evaluate = vi.fn(async (input) => evaluateLikeServer(input));
    const draft = makeDraft({ autonomy: "auto", planMode: false });
    renderWithClient(
      <DraftPolicyProbe projectId="p-storefront" resolved={draft} requestedProvider="agy" />,
      makeHttpTestClient(evaluate),
    );

    await waitFor(() => expect(screen.getByTestId("policy-message").textContent).toBe("ALLOWED"));
    expect(evaluate).toHaveBeenCalledWith({
      projectId: "p-storefront",
      role: "agent",
      provider: "agy",
      model: "gemini-3-pro",
      accountId: undefined,
      autonomy: "auto",
      planMode: false,
    });
    expect(buildStartRequest("p-storefront", { text: "Run task" }, draft, "")).toMatchObject({
      projectId: "p-storefront",
      role: "agent",
      provider: "agy",
      autonomy: "auto",
    });
  });

  it("keeps read-only autonomy blocked for agy without weakening server policy", async () => {
    const evaluate = vi.fn(async (input) => evaluateLikeServer(input));
    const draft = makeDraft({ autonomy: "read_only", planMode: false });
    renderWithClient(
      <DraftPolicyProbe projectId="p-storefront" resolved={draft} requestedProvider="agy" />,
      makeHttpTestClient(evaluate),
    );

    await waitFor(() =>
      expect(screen.getByTestId("policy-message").textContent).toBe(
        "Antigravity read-only mode is unavailable without sandbox opt-in.",
      ),
    );
    expect(evaluate).toHaveBeenCalledWith(
      expect.objectContaining({
        projectId: "p-storefront",
        role: "agent",
        provider: "agy",
        autonomy: "read_only",
        planMode: false,
      }),
    );
  });

  it("keeps planMode read-only drafts blocked for agy when the server rejects capability_unavailable", async () => {
    const evaluate = vi.fn(async (input) => evaluateLikeServer(input));
    const draft = makeDraft({ autonomy: "auto", planMode: true });
    renderWithClient(
      <DraftPolicyProbe projectId="p-storefront" resolved={draft} requestedProvider="agy" />,
      makeHttpTestClient(evaluate),
    );

    await waitFor(() =>
      expect(screen.getByTestId("policy-message").textContent).toBe(
        "Antigravity read-only mode is unavailable without sandbox opt-in.",
      ),
    );
    expect(evaluate).toHaveBeenCalledWith(
      expect.objectContaining({
        projectId: "p-storefront",
        role: "agent",
        provider: "agy",
        autonomy: "auto",
        planMode: true,
      }),
    );
  });
});
