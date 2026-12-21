import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PersonalActionsPanel } from "@/components/channels/personal-actions-panel";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

function jsonResp(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function makeAction(overrides: Partial<Record<string, unknown>> = {}) {
  return {
    actionId: "act_1",
    approvalId: "appr_1",
    owner: "desktop_owner:local-human",
    deviceScope: "local_only",
    botId: "bot-1",
    conversationId: "conv-1",
    connectionId: "conn-1",
    connectorId: "personal-gmail",
    serviceKind: "gmail",
    accountId: "acct-1",
    actionKind: "mail.send",
    state: "pending_approval",
    canonicalPayloadSha256: "a".repeat(64),
    effectFingerprint: "b".repeat(64),
    effectId: "eff_1",
    permissionVersion: 3,
    policyEpoch: 1,
    expiresAt: 1900000000000,
    confirmRepeat: false,
    targetRef: "user@example.com",
    preview: { subject: "Hello" },
    approvedAt: 1700000000000,
    approvedBy: "desktop_owner:local-human",
    approvedDevice: "desktop_owner:local-human",
    claimedAt: null,
    dispatchAttemptedAt: null,
    completedAt: null,
    outcomeCode: null,
    externalRef: null,
    externalLink: null,
    confirmedStart: null,
    confirmedEnd: null,
    createdAt: 1700000000000,
    updatedAt: 1700000000000,
    ...overrides,
  };
}

function makeClientWithPersonalActionCap(available: boolean) {
  const client = createMockClient();
  const baseGetSnapshot = client.getSnapshot.bind(client);
  client.getSnapshot = async () => {
    const snap = await baseGetSnapshot();
    return {
      ...snap,
      capabilities: {
        schema: 1,
        generatedAt: new Date().toISOString(),
        items: {
          "personal_assist.action": available
            ? { state: "available" }
            : { state: "unavailable", reason: "disabled" },
        },
      },
    };
  };
  return client;
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("PersonalActionsPanel", () => {
  it("fails closed with 0 requests when personal_assist.action capability is unavailable", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    renderWithClient(<PersonalActionsPanel />, makeClientWithPersonalActionCap(false));
    await screen.findByTestId("personal-actions-unavailable");
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("wires execute (preserving 502 uncertain result), reconcile (preserving 503 inconclusive), and audit", async () => {
    let action = makeAction();

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = new URL(String(input), "http://127.0.0.1:4317");
      const method = init?.method ?? "GET";

      if (method === "GET" && url.pathname === "/api/personal-connections/actions") {
        return jsonResp({ actions: [action] });
      }
      if (method === "GET" && url.pathname === "/api/personal-connections/actions/act_1") {
        return jsonResp({ action });
      }
      if (method === "POST" && url.pathname === "/api/personal-connections/actions/act_1/execute") {
        action = makeAction({
          state: "outcome_uncertain",
          outcomeCode: "upstream_timeout",
        });
        return jsonResp(
          {
            ok: false,
            state: action.state,
            actionId: action.actionId,
            effectId: action.effectId,
            externalRef: null,
            externalLink: null,
            confirmedStart: null,
            confirmedEnd: null,
            outcomeCode: "upstream_timeout",
            reconcileRequired: true,
            action,
          },
          502,
        );
      }
      if (
        method === "POST" &&
        url.pathname === "/api/personal-connections/actions/act_1/reconcile"
      ) {
        return jsonResp(
          {
            reconciled: false,
            state: "outcome_uncertain",
            actionId: action.actionId,
            effectId: action.effectId,
            externalRef: null,
            externalLink: null,
            confirmedStart: null,
            confirmedEnd: null,
            outcomeCode: "reconcile_inconclusive",
            action,
          },
          503,
        );
      }
      if (method === "GET" && url.pathname === "/api/personal-connections/actions/act_1/audit") {
        return jsonResp({
          audit: [
            {
              auditId: "aud-1",
              actionId: "act_1",
              effectId: "eff_1",
              eventKind: "execute",
              actor: "desktop_owner:local-human",
              deviceId: "desktop_owner:local-human",
              recordedAt: 1700000001000,
              actionKind: "mail.send",
              connectionId: "conn-1",
              targetRef: "user@example.com",
              outcome: "uncertain",
              outcomeCode: "upstream_timeout",
              externalRef: null,
              permissionVersion: 3,
            },
          ],
        });
      }
      return jsonResp({ error: { code: "not_found" } }, 404);
    });

    renderWithClient(<PersonalActionsPanel />, makeClientWithPersonalActionCap(true));
    await screen.findByTestId("personal-action-execute-btn");

    fireEvent.click(screen.getByTestId("personal-action-execute-btn"));
    await waitFor(() =>
      expect(screen.getByTestId("personal-actions-status").textContent).toContain(
        "outcome_uncertain (upstream_timeout)",
      ),
    );
    await screen.findByTestId("personal-action-reconcile-btn");
    expect(screen.queryByTestId("personal-action-execute-btn")).toBeNull();

    fireEvent.change(screen.getByTestId("personal-action-provider-result-input"), {
      target: { value: "msg_123" },
    });
    fireEvent.click(screen.getByTestId("personal-action-reconcile-btn"));
    await waitFor(() =>
      expect(screen.getByTestId("personal-actions-status").textContent).toContain(
        "reconcile_inconclusive",
      ),
    );

    fireEvent.click(screen.getByTestId("personal-action-audit-btn"));
    await screen.findByTestId("personal-action-audit-list");
    expect(screen.getByTestId("personal-action-audit-list").textContent).toContain(
      "upstream_timeout",
    );
  });
});
