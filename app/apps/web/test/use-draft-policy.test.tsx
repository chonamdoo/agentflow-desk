import type { AutonomyLevel, ExecutionDecision, ProviderInfo } from "@codeden/contracts";
import { act, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useDraftPolicy } from "@/components/project/use-draft-policy";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import type { ResolvedDraft } from "@/lib/new-session";
import { useConnectionStore } from "@/stores/connection";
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
      <output data-testid="policy-scope-status">{policy.permissionScope.status}</output>
      <output data-testid="policy-scope-reason">
        {policy.permissionScope.status === "unconfirmed"
          ? policy.permissionScope.unconfirmedReason
          : policy.permissionScope.status === "confirmed"
            ? `${policy.permissionScope.requestedAutonomySource}:${policy.permissionScope.effectiveAutonomy}`
            : (policy.permissionScope.code ?? "denied")}
      </output>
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
  afterEach(() => {
    useConnectionStore.getState().resetHostConnection();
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

  it("exposes server autonomy explanation and marks legacy or offline states unconfirmed", async () => {
    const evaluate = vi.fn(
      async (): Promise<ExecutionDecision> => ({
        allowed: true,
        code: null,
        reason: null,
        effectiveAutonomy: "supervised",
        requestedAutonomy: "auto",
        requestedAutonomySource: "request",
        autonomyRestrictions: [{ reason: "owner_cap", cap: "supervised" }],
      }),
    );
    const draft = makeDraft({ autonomy: "auto", planMode: false });
    renderWithClient(
      <DraftPolicyProbe projectId="p-storefront" resolved={draft} requestedProvider="agy" />,
      makeHttpTestClient(evaluate),
    );

    await waitFor(() =>
      expect(screen.getByTestId("policy-scope-status").textContent).toBe("confirmed"),
    );
    expect(screen.getByTestId("policy-scope-reason").textContent).toBe("request:supervised");

    act(() => {
      useConnectionStore.getState().markDisconnected(Date.now());
    });
    await waitFor(() => {
      expect(screen.getByTestId("policy-scope-status").textContent).toBe("unconfirmed");
      expect(screen.getByTestId("policy-scope-reason").textContent).toBe("offline");
    });
  });

  it("treats legacy 4-field evaluate responses as unconfirmed explanation", async () => {
    const evaluate = vi.fn(
      async (): Promise<ExecutionDecision> => ({
        allowed: true,
        code: null,
        reason: null,
        effectiveAutonomy: "auto",
      }),
    );
    const draft = makeDraft({ autonomy: "auto", planMode: false });
    renderWithClient(
      <DraftPolicyProbe projectId="p-storefront" resolved={draft} requestedProvider="agy" />,
      makeHttpTestClient(evaluate),
    );

    await waitFor(() =>
      expect(screen.getByTestId("policy-scope-reason").textContent).toBe("legacy_server"),
    );
    expect(screen.getByTestId("policy-scope-status").textContent).toBe("unconfirmed");
  });

  it("drops stale draft permission on boot-hold and account switch and ignores late responses", async () => {
    const base = createMockClient();
    const snapshot = await base.getSnapshot();
    let resolveBootHoldAcctA: ((value: ExecutionDecision) => void) | null = null;
    let resolveBootHoldAcctB: ((value: ExecutionDecision) => void) | null = null;
    let callCount = 0;
    const evaluate = vi.fn(async (): Promise<ExecutionDecision> => {
      callCount += 1;
      if (callCount === 1) {
        return {
          allowed: true,
          code: null,
          reason: null,
          effectiveAutonomy: "auto",
          requestedAutonomy: "auto",
          requestedAutonomySource: "request",
          autonomyRestrictions: [],
        };
      }
      if (callCount === 2) {
        return new Promise<ExecutionDecision>((resolve) => {
          resolveBootHoldAcctA = resolve;
        });
      }
      return new Promise<ExecutionDecision>((resolve) => {
        resolveBootHoldAcctB = resolve;
      });
    });
    const client: CodeDenClient = {
      ...base,
      kind: "http",
      getSnapshot: async () => snapshot,
      sessionPolicy: {
        evaluate,
        candidates: async () => [],
      },
    };
    const draft = makeDraft({ autonomy: "auto", planMode: false });

    useConnectionStore.getState().setHostMode("normal", "server-a");
    useConnectionStore.getState().setAccountScope("acct-a");
    renderWithClient(
      <DraftPolicyProbe projectId="p-storefront" resolved={draft} requestedProvider="agy" />,
      client,
    );

    await waitFor(() =>
      expect(screen.getByTestId("policy-scope-status").textContent).toBe("confirmed"),
    );

    act(() => {
      useConnectionStore.getState().setHostMode("boot-hold", "server-a");
    });
    await waitFor(() => {
      expect(screen.getByTestId("policy-scope-status").textContent).toBe("unconfirmed");
      expect(screen.getByTestId("policy-scope-reason").textContent).toBe("loading");
    });

    act(() => {
      useConnectionStore.getState().setAccountScope("acct-b");
    });
    await waitFor(() => expect(resolveBootHoldAcctB).not.toBeNull());

    act(() => {
      resolveBootHoldAcctA?.({
        allowed: true,
        code: null,
        reason: null,
        effectiveAutonomy: "full",
        requestedAutonomy: "full",
        requestedAutonomySource: "request",
        autonomyRestrictions: [],
      });
    });
    await Promise.resolve();
    await Promise.resolve();
    expect(screen.getByTestId("policy-scope-status").textContent).toBe("unconfirmed");

    act(() => {
      resolveBootHoldAcctB?.({
        allowed: false,
        code: "host_boot_hold",
        reason: "Host is in boot-hold mode; resume the host before starting new work.",
        effectiveAutonomy: null,
        requestedAutonomy: "auto",
        requestedAutonomySource: "request",
        autonomyRestrictions: [],
      });
    });
    await waitFor(() => {
      expect(screen.getByTestId("policy-scope-status").textContent).toBe("denied");
      expect(screen.getByTestId("policy-scope-reason").textContent).toBe("host_boot_hold");
    });
  });
});
