import type { CapabilityId, CapabilityState } from "@codeden/contracts";
import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { WorkflowBuilder } from "@/components/bots/workflow-builder";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function makeClientWithHandoffCapability(enabled: boolean) {
  const client = createMockClient();
  const origSnapshot = client.getSnapshot.bind(client);
  let resolvedCount = 0;
  vi.spyOn(client, "getSnapshot").mockImplementation(async () => {
    const snap = await origSnapshot();
    const items: Record<string, CapabilityState> = {
      ...(snap.capabilities?.items ?? {}),
      "bots.workflow_handoff_steps": enabled
        ? { state: "available" }
        : { state: "unavailable", reason: "disabled" },
    } satisfies Record<string, CapabilityState> & Partial<Record<CapabilityId, CapabilityState>>;
    resolvedCount += 1;
    return {
      ...snap,
      capabilities: { schema: 1, items },
    };
  });
  return {
    client,
    waitLoaded: async () => {
      await waitFor(() => {
        expect(resolvedCount).toBeGreaterThanOrEqual(1);
      });
    },
  };
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("WorkflowBuilder Phase B B10 delegate_af cleanup", () => {
  it("never renders done tone for past delegate_af SUCCEEDED runs or forged outputJson", async () => {
    const delegateSha = "a".repeat(64);
    const normalSha = "b".repeat(64);
    const changedSha = "c".repeat(64);
    const oldSha = "d".repeat(64);

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const { pathname } = new URL(String(input), "http://localhost");
        if (pathname === "/api/bots/bot-1/workflows") {
          return jsonResponse({
            workflows: [
              {
                workflowId: "wf-delegate",
                botId: "bot-1",
                version: 1,
                definitionSha256: delegateSha,
                name: "위임 흐름",
                description: "",
                enabled: false,
                trigger: { type: "manual" },
                skillIds: [],
                definition: {
                  workflowId: "wf-delegate",
                  version: 1,
                  botId: "bot-1",
                  steps: [
                    {
                      kind: "delegate_af",
                      stepName: "delegate_1",
                      repoId: "repo-1",
                      taskSummary: "코드 수정",
                      inputStateKeys: [],
                      outputKey: "af_1",
                      approvalLabel: "run.done 완료 검증",
                    },
                  ],
                },
                createdAt: 1,
                updatedAt: 1,
              },
              {
                workflowId: "wf-normal",
                botId: "bot-1",
                version: 1,
                definitionSha256: normalSha,
                name: "일반 흐름",
                description: "",
                enabled: true,
                trigger: { type: "manual" },
                skillIds: [],
                definition: {
                  workflowId: "wf-normal",
                  version: 1,
                  botId: "bot-1",
                  steps: [{ kind: "check", stepName: "check_1", outputKey: "c1" }],
                },
                createdAt: 1,
                updatedAt: 1,
              },
              {
                workflowId: "wf-changed",
                botId: "bot-1",
                version: 2,
                definitionSha256: changedSha,
                name: "변경된 흐름",
                description: "",
                enabled: true,
                trigger: { type: "manual" },
                skillIds: [],
                definition: {
                  workflowId: "wf-changed",
                  version: 2,
                  botId: "bot-1",
                  steps: [{ kind: "check", stepName: "check_1", outputKey: "c1" }],
                },
                createdAt: 1,
                updatedAt: 1,
              },
            ],
          });
        }
        if (pathname === "/api/bots/workflows") {
          return jsonResponse({
            workflows: [
              {
                workflowRunId: "run-delegate-past",
                workflowId: "wf-delegate",
                definitionVersion: 1,
                definitionSha256: delegateSha,
                botId: "bot-1",
                status: "SUCCEEDED",
                stepCount: 1,
                completedSteps: 1,
                currentStepIndex: 1,
                updatedAt: 10,
              },
              {
                workflowRunId: "run-normal-past",
                workflowId: "wf-normal",
                definitionVersion: 1,
                definitionSha256: normalSha,
                botId: "bot-1",
                status: "SUCCEEDED",
                stepCount: 1,
                completedSteps: 1,
                currentStepIndex: 1,
                updatedAt: 9,
              },
              {
                workflowRunId: "run-stale-def",
                workflowId: "wf-changed",
                definitionVersion: 1,
                definitionSha256: oldSha,
                botId: "bot-1",
                status: "SUCCEEDED",
                stepCount: 1,
                completedSteps: 1,
                currentStepIndex: 1,
                updatedAt: 8,
              },
            ],
          });
        }
        if (pathname === "/api/bots/workflows/run-delegate-past/steps") {
          return jsonResponse({
            workflowRun: {
              workflowRunId: "run-delegate-past",
              workflowId: "wf-delegate",
              definitionVersion: 1,
              definitionSha256: delegateSha,
              botId: "bot-1",
              status: "SUCCEEDED",
              stepCount: 1,
              completedSteps: 1,
              currentStepIndex: 1,
              updatedAt: 10,
            },
            steps: [
              {
                stepIndex: 0,
                attempt: 1,
                kind: "delegate_af",
                status: "succeeded",
                llmCalls: 0,
                outputJson: JSON.stringify({
                  approved: true,
                  verified: true,
                  afRunId: "forged-run-id",
                  runDoneVerified: true,
                }),
                startedAt: 1,
                endedAt: 2,
              },
            ],
            handoffs: [],
          });
        }
        return jsonResponse({});
      }),
    );

    const { client, waitLoaded } = makeClientWithHandoffCapability(false);
    renderWithClient(<WorkflowBuilder botId="bot-1" />, client);
    await waitLoaded();

    const delegateBadge = await screen.findByTestId("workflow-run-badge-run-delegate-past");
    expect(delegateBadge.textContent).toBe("기록상 완료 · 코딩 검증 미확인");
    expect(delegateBadge.getAttribute("data-tone")).toBe("needs");

    const normalBadge = screen.getByTestId("workflow-run-badge-run-normal-past");
    expect(normalBadge.textContent).toBe("SUCCEEDED");
    expect(normalBadge.getAttribute("data-tone")).toBe("done");

    const staleBadge = screen.getByTestId("workflow-run-badge-run-stale-def");
    expect(staleBadge.textContent).toBe("기록상 완료 · 검증 정보 없음");
    expect(staleBadge.getAttribute("data-tone")).toBe("needs");

    const delegateRow = screen.getByTestId("workflow-run-row-run-delegate-past");
    fireEvent.click(delegateRow.querySelector("button") as HTMLButtonElement);

    const stepBadge = await screen.findByTestId("workflow-step-badge-0-1");
    expect(stepBadge.textContent).toBe("승인 기록 · 코딩 검증 미확인");
    expect(stepBadge.getAttribute("data-tone")).toBe("needs");
    expect(
      screen.getByTestId("workflow-run-badge-run-delegate-past").getAttribute("data-tone"),
    ).toBe("needs");
  });

  it("blocks saved delegate_af run & handoff approval while keeping dry-run, edit, delete, reject, and cancel available", async () => {
    const delegateSha = "e".repeat(64);
    const calls: string[] = [];
    const bodies: unknown[] = [];

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const { pathname } = new URL(String(input), "http://localhost");
        const method = init?.method ?? "GET";
        calls.push(`${method} ${pathname}`);
        if (init?.body) {
          bodies.push(JSON.parse(String(init.body)));
        }
        if (method === "GET" && pathname === "/api/bots/bot-1/workflows") {
          return jsonResponse({
            workflows: [
              {
                workflowId: "wf-del",
                botId: "bot-1",
                version: 1,
                definitionSha256: delegateSha,
                name: "위임 저장본",
                description: "",
                enabled: false,
                trigger: { type: "manual" },
                skillIds: [],
                definition: {
                  workflowId: "wf-del",
                  version: 1,
                  botId: "bot-1",
                  steps: [
                    {
                      kind: "delegate_af",
                      stepName: "del_1",
                      repoId: "repo-1",
                      taskSummary: "작업",
                      inputStateKeys: [],
                      outputKey: "af_1",
                    },
                  ],
                },
                createdAt: 1,
                updatedAt: 1,
              },
            ],
          });
        }
        if (method === "GET" && pathname === "/api/bots/workflows") {
          return jsonResponse({
            workflows: [
              {
                workflowRunId: "run-wait-del",
                workflowId: "wf-del",
                definitionVersion: 1,
                definitionSha256: delegateSha,
                botId: "bot-1",
                status: "WAITING_HANDOFF",
                stepCount: 1,
                completedSteps: 0,
                currentStepIndex: 0,
                updatedAt: 10,
              },
            ],
          });
        }
        if (method === "GET" && pathname === "/api/bots/workflows/run-wait-del/steps") {
          return jsonResponse({
            workflowRun: {
              workflowRunId: "run-wait-del",
              workflowId: "wf-del",
              definitionVersion: 1,
              definitionSha256: delegateSha,
              botId: "bot-1",
              status: "WAITING_HANDOFF",
              stepCount: 1,
              completedSteps: 0,
              currentStepIndex: 0,
              updatedAt: 10,
            },
            steps: [],
            handoffs: [
              {
                handoffId: "h-del-1",
                workflowRunId: "run-wait-del",
                stepIndex: 0,
                generation: 2,
                kind: "delegate_af",
                goalJson: "{}",
                deadlineAt: 9999999999,
                state: "dispatched",
                resultJson: null,
              },
            ],
          });
        }
        if (method === "POST" && pathname === "/api/bots/bot-1/workflows/wf-del/run") {
          return jsonResponse({
            dryRun: true,
            workflowId: "wf-del",
            stepsPlanned: [
              {
                stepIndex: 0,
                stepName: "del_1",
                kind: "delegate_af",
                requiresApproval: true,
                approvalLabel: "코딩 위임 실행 승인",
              },
            ],
          });
        }
        if (
          method === "POST" &&
          pathname === "/api/bots/workflows/run-wait-del/handoffs/h-del-1/complete"
        ) {
          return jsonResponse({
            workflowRun: {
              workflowRunId: "run-wait-del",
              workflowId: "wf-del",
              definitionVersion: 1,
              definitionSha256: delegateSha,
              botId: "bot-1",
              status: "CANCELLED",
              stepCount: 1,
              completedSteps: 0,
              currentStepIndex: 0,
              updatedAt: 11,
            },
          });
        }
        if (method === "POST" && pathname === "/api/bots/workflows/run-wait-del/cancel") {
          return jsonResponse({
            workflowRun: { workflowRunId: "run-wait-del", status: "CANCELLED" },
          });
        }
        if (method === "DELETE" && pathname === "/api/bots/bot-1/workflows/wf-del") {
          return jsonResponse({ ok: true, workflowId: "wf-del" });
        }
        return jsonResponse({});
      }),
    );

    const { client, waitLoaded } = makeClientWithHandoffCapability(false);
    renderWithClient(<WorkflowBuilder botId="bot-1" />, client);
    await waitLoaded();

    const runBtn = (await screen.findByTestId("workflow-run-wf-del")) as HTMLButtonElement;
    expect(runBtn.disabled).toBe(true);
    expect(screen.getByTestId("workflow-delegate-blocked-wf-del").textContent).toContain(
      "코딩 위임을 아직 실행할 수 없습니다.",
    );

    fireEvent.click(screen.getByTestId("workflow-dry-run-wf-del"));
    expect((await screen.findByTestId("workflow-dry-run-banner")).textContent).toContain(
      "총 1단계",
    );

    fireEvent.click(screen.getByRole("button", { name: "편집" }));
    expect(screen.getByTestId("workflow-step-0").textContent).toContain("코딩 위임 승인");
    expect(screen.getByTestId("workflow-step-0").textContent).not.toContain("run.done");
    expect(screen.getByTestId("workflow-delegate-disabled-note").textContent).toContain(
      "코딩 위임을 아직 실행할 수 없습니다.",
    );

    const runRow = screen.getByTestId("workflow-run-row-run-wait-del");
    fireEvent.click(runRow.querySelector("button") as HTMLButtonElement);
    const handoffRow = await screen.findByTestId("workflow-handoff-row-h-del-1");
    expect(handoffRow.textContent).toContain("코딩 위임을 아직 실행할 수 없습니다.");
    expect(screen.queryByTestId("handoff-approve-h-del-1")).toBeNull();
    expect(screen.getByTestId("handoff-reject-h-del-1")).toBeTruthy();

    fireEvent.click(screen.getByTestId("handoff-reject-h-del-1"));
    await waitFor(() => {
      expect(calls).toContain("POST /api/bots/workflows/run-wait-del/handoffs/h-del-1/complete");
    });
    expect(bodies).toContainEqual({ output: { approved: false, generation: 2 } });

    fireEvent.click(screen.getByRole("button", { name: "실행 중단" }));
    await waitFor(() => {
      expect(calls).toContain("POST /api/bots/workflows/run-wait-del/cancel");
    });

    fireEvent.click(screen.getByRole("button", { name: "삭제" }));
    await waitFor(() => {
      expect(calls).toContain("DELETE /api/bots/bot-1/workflows/wf-del");
    });
  });

  it.each([
    {
      name: "503 capability_unavailable for bots.workflow_handoff_steps",
      status: 503,
      error: {
        code: "capability_unavailable",
        message: "disabled",
        capability: "bots.workflow_handoff_steps",
        reason: "disabled",
      },
      expected: "코딩 위임을 아직 실행할 수 없습니다.",
    },
    {
      name: "503 af_delegate_not_implemented",
      status: 503,
      error: {
        code: "af_delegate_not_implemented",
        message: "not implemented",
      },
      expected: "코딩 위임을 아직 실행할 수 없습니다.",
    },
    {
      name: "409 handoff_stale_step",
      status: 409,
      error: { code: "handoff_stale_step", message: "stale step" },
      expected: "작업 흐름이 변경되었습니다. 새 실행을 시작해 주세요.",
    },
    {
      name: "409 handoff_stale_generation",
      status: 409,
      error: { code: "handoff_stale_generation", message: "stale gen" },
      expected: "이 승인 요청은 더 이상 유효하지 않습니다.",
    },
    {
      name: "409 workflow_state_conflict",
      status: 409,
      error: { code: "workflow_state_conflict", message: "corrupt" },
      expected: "저장된 실행 상태를 확인할 수 없습니다. 실행 기록을 확인해 주세요.",
    },
    {
      name: "400 invalid_workflow_run",
      status: 400,
      error: { code: "invalid_workflow_run", message: "bad input" },
      expected: "실행 입력을 확인해 주세요.",
    },
    {
      name: "409 workflow_run_terminal",
      status: 409,
      error: { code: "workflow_run_terminal", message: "terminal" },
      expected: "이미 종료된 실행입니다.",
    },
  ])("surfaces mapped server refusal message for $name", async ({ status, error, expected }) => {
    const sha = "f".repeat(64);
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const { pathname } = new URL(String(input), "http://localhost");
        const method = init?.method ?? "GET";
        if (method === "GET" && pathname === "/api/bots/bot-1/workflows") {
          return jsonResponse({
            workflows: [
              {
                workflowId: "wf-ask",
                botId: "bot-1",
                version: 1,
                definitionSha256: sha,
                name: "승인 흐름",
                description: "",
                enabled: true,
                trigger: { type: "manual" },
                skillIds: [],
                definition: {
                  workflowId: "wf-ask",
                  version: 1,
                  botId: "bot-1",
                  steps: [
                    { kind: "ask_owner", stepName: "ask_1", question: "진행?", outputKey: "a" },
                  ],
                },
                createdAt: 1,
                updatedAt: 1,
              },
            ],
          });
        }
        if (method === "GET" && pathname === "/api/bots/workflows") {
          return jsonResponse({
            workflows: [
              {
                workflowRunId: "run-err",
                workflowId: "wf-ask",
                definitionVersion: 1,
                definitionSha256: sha,
                botId: "bot-1",
                status: "WAITING_HANDOFF",
                stepCount: 1,
                completedSteps: 0,
                currentStepIndex: 0,
                updatedAt: 10,
              },
            ],
          });
        }
        if (method === "GET" && pathname === "/api/bots/workflows/run-err/steps") {
          return jsonResponse({
            workflowRun: {
              workflowRunId: "run-err",
              workflowId: "wf-ask",
              definitionVersion: 1,
              definitionSha256: sha,
              botId: "bot-1",
              status: "WAITING_HANDOFF",
              stepCount: 1,
              completedSteps: 0,
              currentStepIndex: 0,
              updatedAt: 10,
            },
            steps: [],
            handoffs: [
              {
                handoffId: "h-err",
                workflowRunId: "run-err",
                stepIndex: 0,
                generation: 1,
                kind: "ask_owner",
                goalJson: "{}",
                deadlineAt: 9999999999,
                state: "dispatched",
                resultJson: null,
              },
            ],
          });
        }
        if (method === "POST") {
          return jsonResponse({ error }, status);
        }
        return jsonResponse({});
      }),
    );

    const { client, waitLoaded } = makeClientWithHandoffCapability(true);
    renderWithClient(<WorkflowBuilder botId="bot-1" />, client);
    await waitLoaded();

    const row = await screen.findByTestId("workflow-run-row-run-err");
    fireEvent.click(row.querySelector("button") as HTMLButtonElement);
    const approveBtn = await screen.findByTestId("handoff-approve-h-err");
    fireEvent.click(approveBtn);

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe(expected);
  });
});
