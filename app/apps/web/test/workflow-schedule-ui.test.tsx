import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { RoutineEditor } from "@/components/bots/routine-editor";
import { WorkflowBuilder } from "@/components/bots/workflow-builder";
import { ProjectGroup } from "@/components/shell/sidebar/project-group";
import { createMockClient } from "@/lib/api/mock";
import { AutomationsPage } from "@/routes/automations";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useLocaleStore.getState().setLanguage("en");
});

describe("WF-3 Web Workflow & Schedule UI", () => {
  it("creates a bot schedule with interval preset and next-3-runs preview, and guards boot-hold", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = String(input);
      if (url.endsWith("/api/bots/bot-1/routines") && init?.method === "POST") {
        return new Response(
          JSON.stringify({
            routine: {
              routineId: "bot-1:rt_new",
              title: "PR 요약",
              paused: true,
              cron: "*/15 * * * *",
              timezone: "Asia/Seoul",
            },
          }),
          { status: 201, headers: { "content-type": "application/json" } },
        );
      }
      return new Response(JSON.stringify({ ok: true }), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });

    const onSaved = vi.fn();
    render(
      <RoutineEditor
        botId="bot-1"
        routines={[
          {
            routineId: "rt-1",
            name: "기존 점검",
            triggerKind: "cron",
            precheckStatus: "paused",
            lastTickResult: "paused",
            cron: "0 9 * * *",
          },
        ]}
        bootHold={true}
        onToggleRoutine={vi.fn()}
        onRoutineSaved={onSaved}
      />,
    );

    expect(screen.getByTestId("routine-boothold-banner").textContent).toContain("boot-hold");
    expect((screen.getByTestId("routine-test-run-rt-1") as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId("routine-toggle-rt-1") as HTMLButtonElement).disabled).toBe(true);

    fireEvent.click(screen.getByTestId("routine-create-btn"));
    fireEvent.change(screen.getByTestId("routine-title-input"), {
      target: { value: "PR 요약" },
    });
    fireEvent.change(screen.getByTestId("routine-mode-select"), {
      target: { value: "interval" },
    });
    fireEvent.change(screen.getByTestId("routine-interval-value"), {
      target: { value: "15" },
    });
    expect(screen.getByTestId("routine-next-runs-preview").textContent).toContain("*/15 * * * *");
    expect(screen.getByTestId("routine-next-runs-preview").textContent).toContain("다음 3회:");

    fireEvent.click(screen.getByTestId("routine-save-btn"));
    await waitFor(() => expect(onSaved).toHaveBeenCalledTimes(1));
    const postCall = fetchSpy.mock.calls.find(([, init]) => init?.method === "POST");
    expect(String(postCall?.[0])).toContain("/api/bots/bot-1/routines");
    expect(JSON.parse(String(postCall?.[1]?.body))).toMatchObject({
      title: "PR 요약",
      scheduleMode: "interval",
      intervalMinutes: 15,
      paused: true,
    });
  });

  it("builds a multi-step workflow with ask_owner boundary and runs dry-run", async () => {
    const definitions: unknown[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = new URL(String(input), "http://127.0.0.1:4317");
      if (
        url.pathname === "/api/bots/bot-1/workflows" &&
        (!init?.method || init.method === "GET")
      ) {
        return new Response(JSON.stringify({ workflows: definitions }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      if (url.pathname === "/api/bots/workflows" && (!init?.method || init.method === "GET")) {
        return new Response(JSON.stringify({ workflows: [] }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      if (url.pathname === "/api/bots/bot-1/workflows" && init?.method === "POST") {
        const body = JSON.parse(String(init.body)) as {
          name: string;
          steps: unknown[];
        };
        const created = {
          workflowId: "wf_created_1",
          botId: "bot-1",
          version: 1,
          definitionSha256: "a".repeat(64),
          name: body.name,
          description: "",
          enabled: false,
          trigger: { type: "manual" },
          skillIds: [],
          definition: {
            workflowId: "wf_created_1",
            version: 1,
            botId: "bot-1",
            steps: body.steps,
          },
          createdAt: 1,
          updatedAt: 1,
        };
        definitions.push(created);
        return new Response(JSON.stringify({ workflow: created }), {
          status: 201,
          headers: { "content-type": "application/json" },
        });
      }
      if (
        url.pathname === "/api/bots/bot-1/workflows/wf_created_1/run" &&
        init?.method === "POST"
      ) {
        return new Response(
          JSON.stringify({
            dryRun: true,
            workflowId: "wf_created_1",
            stepsPlanned: [
              {
                stepIndex: 0,
                stepName: "check_1",
                kind: "check",
                requiresApproval: false,
                approvalLabel: null,
              },
              {
                stepIndex: 1,
                stepName: "ask_owner_2",
                kind: "ask_owner",
                requiresApproval: true,
                approvalLabel: "승인/거절 필요",
              },
            ],
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      return new Response(JSON.stringify({}), { status: 200 });
    });

    render(<WorkflowBuilder botId="bot-1" bootHold={false} estopActive={false} />);
    fireEvent.click(screen.getByTestId("workflow-create-btn"));
    fireEvent.change(screen.getByTestId("workflow-name-input"), {
      target: { value: "배포 승인 흐름" },
    });
    expect(screen.getByTestId("workflow-step-1").textContent).toContain("승인/거절");
    fireEvent.change(screen.getByTestId("workflow-add-step-kind"), {
      target: { value: "delegate_af" },
    });
    fireEvent.click(screen.getByTestId("workflow-add-step-btn"));
    expect(screen.getByTestId("workflow-step-2").textContent).toContain("run.done");

    fireEvent.click(screen.getByTestId("workflow-save-btn"));
    const card = await screen.findByTestId("workflow-card-wf_created_1");
    expect(card.textContent).toContain("배포 승인 흐름");

    fireEvent.click(screen.getByTestId("workflow-dry-run-wf_created_1"));
    const banner = await screen.findByTestId("workflow-dry-run-banner");
    expect(banner.textContent).toContain("총 2단계");
  });

  it("renders ProjectAutomations in sidebar when snapshot features.automations is enabled and disables run in boot-hold", async () => {
    useLocaleStore.getState().setLanguage("ko");
    const client = createMockClient();
    const origSnapshot = client.getSnapshot.bind(client);
    vi.spyOn(client, "getSnapshot").mockImplementation(async () => {
      const snap = await origSnapshot();
      return {
        ...snap,
        hostMode: "boot-hold",
        features: { automations: true },
      };
    });

    const snap = await client.getSnapshot();

    renderWithClient(<AutomationsPage projectId="p-storefront" tab="automations" />, client, {
      withRouter: true,
    });
    expect(await screen.findByTestId("automations-boothold-banner")).toBeTruthy();

    const firstProject = snap.projects[0];
    if (!firstProject) {
      throw new Error("Expected mock snapshot to contain a project");
    }
    renderWithClient(
      <ProjectGroup project={firstProject} sessions={[]} position={{ index: 0, count: 1 }} />,
      client,
      { withRouter: true },
    );
    expect(await screen.findByTestId("sidebar-automations-on")).toBeTruthy();
  });

  it("sends { dryRun: true }, parses strict server payload, surfaces malformed payloads, and mutates zero query cache entries on safe dry run", async () => {
    const validDryRunPayload = {
      ok: true,
      botId: "bot-1",
      routineId: "bot-1:rt-1",
      routineRemainedPaused: true,
      externalWritesAttempted: 0,
      state: "NEEDS_YOU",
      summary: "정상(일시정지 유지 · 매일 09:00) · 외부 쓰기 0건 · 실행 없음",
      dryRun: {
        result: "정상(일시정지 유지 · 매일 09:00) · 외부 쓰기 0건 · 실행 없음",
        valid: true,
        wouldExecute: false,
        sideEffects: false,
        botRunCreated: false,
        providerInvoked: false,
        estopActive: false,
        botArchived: false,
        paused: true,
        activeRunExists: false,
        scheduleMode: "daily",
        scheduleSummary: "매일 09:00",
        cron: "0 9 * * *",
        timezone: "Asia/Seoul",
        nextRunAtMs: null,
        nextScheduledSlotMs: 1_796_601_600_000,
        nextRunLabel: "2026-12-07 09:00 Asia/Seoul",
        missedPolicy: "run_once_on_wake",
        overlapPolicy: "skip",
        quietHours: null,
        deepDrill: false,
        promptPreview: "요약 작성",
        warnings: ["routine_paused"],
        errors: [],
      },
    };

    let returnMalformed = false;
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      const payload = returnMalformed
        ? {
            ok: true,
            botId: "bot-1",
            routineId: "bot-1:rt-1",
            runId: "live-run-should-reject",
            routineRemainedPaused: true,
            externalWritesAttempted: 0,
            state: "DONE",
            summary: "live run",
          }
        : validDryRunPayload;
      return new Response(JSON.stringify(payload), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });
    const consoleErrorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    const onDryRunComplete = vi.fn();

    const { queryClient } = renderWithClient(
      <RoutineEditor
        botId="bot-1"
        routines={[
          {
            routineId: "rt-1",
            name: "일간 점검",
            triggerKind: "cron",
            precheckStatus: "paused",
            lastTickResult: "paused",
            cron: "0 9 * * *",
          },
        ]}
        onDryRunComplete={onDryRunComplete}
      />,
    );

    const setQueryDataSpy = vi.spyOn(queryClient, "setQueryData");
    const invalidateQueriesSpy = vi.spyOn(queryClient, "invalidateQueries");

    fireEvent.click(screen.getByTestId("routine-test-run-rt-1"));

    const resultBanner = await screen.findByTestId("routine-dry-run-result-rt-1");
    expect(resultBanner.textContent).toContain("외부 쓰기 0건");
    expect(resultBanner.textContent).toContain("멈춤 유지");
    expect(resultBanner.textContent).toContain("2026-12-07 09:00 Asia/Seoul");
    expect(resultBanner.textContent).toContain("routine_paused");
    expect(onDryRunComplete).toHaveBeenCalledTimes(1);
    expect(fetchSpy).toHaveBeenCalledTimes(1);

    const [reqUrl, reqInit] = fetchSpy.mock.calls[0] ?? [];
    expect(String(reqUrl)).toContain("/api/bots/bot-1/routines/rt-1/run");
    expect(reqInit?.method).toBe("POST");
    const headers = new Headers(reqInit?.headers);
    expect(headers.get("content-type")).toContain("application/json");
    expect(reqInit?.body).toBeTypeOf("string");
    expect(JSON.parse(String(reqInit?.body))).toEqual({ dryRun: true });
    expect(setQueryDataSpy).not.toHaveBeenCalled();
    expect(invalidateQueriesSpy).not.toHaveBeenCalled();

    returnMalformed = true;
    fireEvent.click(screen.getByTestId("routine-test-run-rt-1"));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("안전 테스트 응답 형식이 올바르지 않습니다.");
    expect(screen.queryByTestId("routine-dry-run-result-rt-1")).toBeNull();
    expect(onDryRunComplete).toHaveBeenCalledTimes(1);
    expect(consoleErrorSpy).toHaveBeenCalledTimes(1);
    expect(setQueryDataSpy).not.toHaveBeenCalled();
    expect(invalidateQueriesSpy).not.toHaveBeenCalled();
  });
});
