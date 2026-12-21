import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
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

    renderWithClient(<WorkflowBuilder botId="bot-1" bootHold={false} estopActive={false} />);
    fireEvent.click(screen.getByTestId("workflow-create-btn"));
    fireEvent.change(screen.getByTestId("workflow-name-input"), {
      target: { value: "배포 승인 흐름" },
    });
    expect(screen.getByTestId("workflow-step-1").textContent).toContain("승인/거절");
    await waitFor(() => {
      const select = screen.getByTestId("workflow-add-step-kind") as HTMLSelectElement;
      expect(Array.from(select.options).some((opt) => opt.value === "delegate_af")).toBe(true);
    });
    fireEvent.change(screen.getByTestId("workflow-add-step-kind"), {
      target: { value: "delegate_af" },
    });
    fireEvent.click(screen.getByTestId("workflow-add-step-btn"));
    expect(screen.getByTestId("workflow-step-2").textContent).toContain("코딩 위임 승인");
    expect(screen.getByTestId("workflow-step-2").textContent).not.toContain("run.done");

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
        botPaused: false,
        paused: true,
        activeRunExists: false,
        inQuietHoursNow: false,
        firstChatPending: false,
        firstChatTriggered: false,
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
        critical: false,
        workflowId: null,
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
    expect(resultBanner.textContent).toContain("안전 테스트 완료");
    expect(resultBanner.textContent).toContain("외부 쓰기 0건");
    expect(resultBanner.textContent).toContain("멈춤 유지");
    expect(resultBanner.textContent).toContain("2026-12-07 09:00 Asia/Seoul");
    expect(resultBanner.textContent).toContain("스케줄 일시정지 상태");
    expect(resultBanner.textContent).not.toContain("routine_paused");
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

  it("guards double-click per routine, isolates concurrent multi-routine runs, and derives heading and Korean labels from dry-run state", async () => {
    const createDeferred = () => {
      let resolve!: (res: Response) => void;
      const promise = new Promise<Response>((r) => {
        resolve = r;
      });
      return { promise, resolve };
    };
    const deferredByUrl = new Map<string, ReturnType<typeof createDeferred>>();

    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation((input) => {
      const url = String(input);
      const d = createDeferred();
      deferredByUrl.set(url, d);
      return d.promise;
    });

    renderWithClient(
      <RoutineEditor
        botId="bot-1"
        routines={[
          {
            routineId: "rt-1",
            name: "첫 번째 루틴",
            triggerKind: "cron",
            precheckStatus: "paused",
            lastTickResult: "paused",
            cron: "0 9 * * *",
          },
          {
            routineId: "rt-2",
            name: "두 번째 루틴",
            triggerKind: "cron",
            precheckStatus: "paused",
            lastTickResult: "paused",
            cron: "bad",
          },
        ]}
      />,
    );

    const btn1 = screen.getByTestId("routine-test-run-rt-1") as HTMLButtonElement;
    const btn2 = screen.getByTestId("routine-test-run-rt-2") as HTMLButtonElement;

    fireEvent.click(btn1);
    fireEvent.click(btn1);
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    expect(btn1.disabled).toBe(true);
    expect(btn1.textContent).toBe("테스트 중...");
    expect(btn2.disabled).toBe(false);

    fireEvent.click(btn2);
    expect(fetchSpy).toHaveBeenCalledTimes(2);
    expect(btn1.disabled).toBe(true);
    expect(btn2.disabled).toBe(true);
    expect(btn2.textContent).toBe("테스트 중...");

    const rt2Url = Array.from(deferredByUrl.keys()).find((u) => u.includes("/rt-2/run"));
    const rt1Url = Array.from(deferredByUrl.keys()).find((u) => u.includes("/rt-1/run"));
    if (!rt1Url || !rt2Url) {
      throw new Error("Expected both rt-1 and rt-2 dry-run requests to be in flight");
    }

    deferredByUrl.get(rt2Url)?.resolve(
      new Response(
        JSON.stringify({
          ok: false,
          botId: "bot-1",
          routineId: "bot-1:rt-2",
          routineRemainedPaused: true,
          externalWritesAttempted: 0,
          state: "FAILED",
          summary: "점검 실패 · 외부 쓰기 0건 · 실행 없음",
          dryRun: {
            result: "점검 실패 · 외부 쓰기 0건 · 실행 없음",
            valid: false,
            wouldExecute: false,
            sideEffects: false,
            botRunCreated: false,
            providerInvoked: false,
            estopActive: false,
            botArchived: false,
            botPaused: false,
            paused: true,
            activeRunExists: false,
            inQuietHoursNow: false,
            firstChatPending: false,
            firstChatTriggered: false,
            scheduleMode: "custom",
            scheduleSummary: "bad",
            cron: "bad",
            timezone: "Asia/Seoul",
            nextRunAtMs: null,
            nextScheduledSlotMs: null,
            nextRunLabel: null,
            missedPolicy: "skip",
            overlapPolicy: "skip",
            quietHours: null,
            critical: false,
            workflowId: null,
            deepDrill: false,
            promptPreview: "요약",
            warnings: [],
            errors: ["invalid_cron"],
          },
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      ),
    );

    const card2 = await screen.findByTestId("routine-dry-run-result-rt-2");
    expect(card2.textContent).toContain("안전 테스트 실패");
    expect(card2.textContent).toContain("잘못된 Cron 표현식");
    expect(card2.textContent).not.toContain("invalid_cron");
    expect(btn2.disabled).toBe(false);
    expect(btn2.textContent).toBe("안전 테스트 실행");
    expect(btn1.disabled).toBe(true);
    expect(btn1.textContent).toBe("테스트 중...");

    deferredByUrl.get(rt1Url)?.resolve(
      new Response(
        JSON.stringify({
          ok: true,
          botId: "bot-1",
          routineId: "bot-1:rt-1",
          routineRemainedPaused: true,
          externalWritesAttempted: 0,
          state: "ESTOPPED",
          summary: "차단(긴급 정지 활성) · 외부 쓰기 0건 · 실행 없음",
          dryRun: {
            result: "차단(긴급 정지 활성) · 외부 쓰기 0건 · 실행 없음",
            valid: true,
            wouldExecute: false,
            sideEffects: false,
            botRunCreated: false,
            providerInvoked: false,
            estopActive: true,
            botArchived: false,
            botPaused: false,
            paused: true,
            activeRunExists: false,
            inQuietHoursNow: false,
            firstChatPending: false,
            firstChatTriggered: false,
            scheduleMode: "daily",
            scheduleSummary: "매일 09:00",
            cron: "0 9 * * *",
            timezone: "Asia/Seoul",
            nextRunAtMs: null,
            nextScheduledSlotMs: 1_796_601_600_000,
            nextRunLabel: "2026-12-07 09:00 Asia/Seoul",
            missedPolicy: "skip",
            overlapPolicy: "skip",
            quietHours: null,
            critical: false,
            workflowId: null,
            deepDrill: false,
            promptPreview: "요약",
            warnings: ["estop_active"],
            errors: [],
          },
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      ),
    );

    const card1 = await screen.findByTestId("routine-dry-run-result-rt-1");
    expect(card1.textContent).toContain("실행 차단됨");
    expect(card1.textContent).toContain("긴급 정지 활성");
    expect(card1.textContent).not.toContain("estop_active");
    expect(btn1.disabled).toBe(false);
    expect(screen.getByTestId("routine-dry-run-result-rt-2").textContent).toContain(
      "안전 테스트 실패",
    );
  });

  it("loads once per bot however often the parent renders, and drops the answer of an earlier bot", async () => {
    const paths: string[] = [];
    const pending = new Map<string, (response: Response) => void>();
    vi.spyOn(globalThis, "fetch").mockImplementation((input) => {
      const { pathname } = new URL(String(input), "http://localhost");
      paths.push(pathname);
      if (pathname === "/api/bots/workflows") {
        return Promise.resolve(Response.json({ workflows: [] }));
      }
      return new Promise((resolve) => {
        pending.set(pathname, resolve);
      });
    });
    const answer = (botId: string) =>
      act(async () => {
        pending.get(`/api/bots/${botId}/workflows`)?.(
          Response.json({
            workflows: [
              {
                workflowId: `wf-${botId}`,
                name: `Flow ${botId}`,
                description: "",
                enabled: false,
                version: 1,
                trigger: { type: "manual" },
                skillIds: [],
                definition: { steps: [] },
              },
            ],
          }),
        );
        await new Promise((resolve) => setTimeout(resolve, 0));
      });
    const reports: string[] = [];
    const ui = (botId: string) => (
      <WorkflowBuilder
        botId={botId}
        onDefinitionsChanged={(workflows) =>
          reports.push(workflows.map((workflow) => workflow.name).join())
        }
      />
    );
    const { rerender } = render(ui("bot-1"));
    rerender(ui("bot-1"));
    await answer("bot-1");
    rerender(ui("bot-1"));
    expect(paths.sort()).toEqual(["/api/bots/bot-1/workflows", "/api/bots/workflows"]);
    expect(reports).toEqual(["", "Flow bot-1"]);

    paths.length = 0;
    rerender(ui("bot-2"));
    rerender(ui("bot-3"));
    await answer("bot-3");
    await answer("bot-2");
    expect(reports).toEqual(["", "Flow bot-1", "", "", "Flow bot-3"]);
    expect(screen.getByText("Flow bot-3")).toBeTruthy();
    expect(screen.queryByText("Flow bot-2")).toBeNull();
    expect(paths.filter((path) => path !== "/api/bots/workflows")).toEqual([
      "/api/bots/bot-2/workflows",
      "/api/bots/bot-3/workflows",
    ]);
  });

  it.each([200, 500])(
    "keeps a save answered with %i after a bot change away from the new bot",
    async (status) => {
      const saves: ((response: Response) => void)[] = [];
      const reads: string[] = [];
      vi.spyOn(globalThis, "fetch").mockImplementation((input, init) => {
        const { pathname } = new URL(String(input), "http://localhost");
        if (init?.method === "PATCH") {
          return new Promise((resolve) => {
            saves.push(resolve);
          });
        }
        reads.push(pathname);
        const botId = pathname.split("/")[3];
        const workflow = {
          workflowId: `wf-${botId}`,
          name: `Flow ${botId}`,
          description: "",
          enabled: false,
          version: 1,
          trigger: { type: "manual" },
          skillIds: [],
          definition: { steps: [{ kind: "check", stepName: "c", outputKey: "c" }] },
        };
        return Promise.resolve(
          Response.json({ workflows: pathname === "/api/bots/workflows" ? [] : [workflow] }),
        );
      });
      const reports: string[] = [];
      const ui = (botId: string) => (
        <WorkflowBuilder
          botId={botId}
          onDefinitionsChanged={(workflows) =>
            reports.push(workflows.map((workflow) => workflow.name).join())
          }
        />
      );
      const { rerender } = render(ui("bot-1"));
      await screen.findByText("Flow bot-1");
      fireEvent.click(screen.getByRole("button", { name: "편집" }));
      fireEvent.click(screen.getByTestId("workflow-save-btn"));
      expect(saves).toHaveLength(1);
      rerender(ui("bot-2"));
      await screen.findByText("Flow bot-2");
      expect(screen.queryByTestId("workflow-editor-panel")).toBeNull();
      reads.length = 0;
      reports.length = 0;
      await act(async () => {
        saves[0]?.(Response.json({ error: { message: "save refused" } }, { status }));
        await new Promise((resolve) => setTimeout(resolve, 20));
      });
      expect(reads).toEqual([]);
      expect(reports).toEqual([]);
      expect(screen.getByText("Flow bot-2")).toBeTruthy();
      expect(screen.queryByText("save refused")).toBeNull();
      expect((screen.getByTestId("workflow-create-btn") as HTMLButtonElement).disabled).toBe(false);
    },
  );

  it("keeps a non-zero flex minimum on the workflow card title block so action buttons wrap instead of collapsing the name (#1894)", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation((input) => {
      const url = typeof input === "string" ? input : input.toString();
      if (url.includes("/api/bots/bot-1/workflows")) {
        return Promise.resolve(
          Response.json({
            workflows: [
              {
                workflowId: "wf_1894",
                name: "매일 아침 요약",
                description: "",
                enabled: true,
                version: 1,
                trigger: { type: "manual" },
                skillIds: [],
                definition: { steps: [{ kind: "check", stepName: "c", outputKey: "c" }] },
              },
            ],
          }),
        );
      }
      return Promise.resolve(Response.json({ workflows: [] }));
    });

    renderWithClient(<WorkflowBuilder botId="bot-1" bootHold={false} estopActive={false} />);
    const nameEl = await screen.findByTestId("workflow-name-wf_1894");
    expect(nameEl.textContent).toBe("매일 아침 요약");
    expect(nameEl.className.split(/\s+/)).toContain("min-w-0");
    expect(nameEl.className.split(/\s+/)).toContain("truncate");

    const titleRow = nameEl.parentElement;
    const titleBlock = titleRow?.parentElement;
    expect(titleRow?.className.split(/\s+/)).toContain("min-w-0");
    expect(titleBlock?.className.split(/\s+/)).toContain("min-w-[min(100%,11rem)]");
    expect(titleBlock?.className.split(/\s+/)).toContain("max-w-full");
    expect(titleBlock?.className.split(/\s+/)).toContain("flex-1");
    expect(titleBlock?.className.split(/\s+/)).not.toContain("min-w-0");
  });
});
