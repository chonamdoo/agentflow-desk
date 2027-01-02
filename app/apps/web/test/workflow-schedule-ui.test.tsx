import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  formatRoutineNextRun,
  normalizeRoutineTimezone,
  RoutineEditor,
} from "@/components/bots/routine-editor";
import { WorkflowBuilder } from "@/components/bots/workflow-builder";
import { createMockClient } from "@/lib/api/mock";
import { localTimezone } from "@/lib/cron";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useLocaleStore.getState().setLanguage("en");
});

describe("WF-3 Web Workflow & Schedule UI", () => {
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
            paused: true,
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
            paused: true,
            cron: "0 9 * * *",
          },
          {
            routineId: "rt-2",
            name: "두 번째 루틴",
            triggerKind: "cron",
            paused: true,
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
          definition: {
            steps: [
              {
                kind: "check",
                stepName: "c",
                predicate: { stateKey: "ready", op: "equals", expected: true },
                outputKey: "c",
              },
            ],
          },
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

  it("distinguishes explicit null from string 'null', preserves falsy/container values, and strips expected on unary ops (#2335)", async () => {
    const savedBodies: Array<{ method: string; body: Record<string, unknown> }> = [];
    const stored: Array<Record<string, unknown>> = [];

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = new URL(String(input), "http://127.0.0.1:4317");
      const method = init?.method ?? "GET";
      if (url.pathname === "/api/bots/bot-1/workflows" && method === "GET") {
        return Response.json({ workflows: stored });
      }
      if (url.pathname === "/api/bots/workflows" && method === "GET") {
        return Response.json({ workflows: [] });
      }
      if (url.pathname === "/api/bots/bot-1/workflows" && method === "POST") {
        const body = JSON.parse(String(init?.body)) as Record<string, unknown>;
        savedBodies.push({ method, body });
        const created = {
          workflowId: "wf_pred_1",
          botId: "bot-1",
          version: 1,
          definitionSha256: "b".repeat(64),
          name: body.name,
          description: "",
          enabled: false,
          trigger: { type: "manual" },
          skillIds: [],
          definition: {
            workflowId: "wf_pred_1",
            version: 1,
            botId: "bot-1",
            steps: body.steps,
          },
          createdAt: 1,
          updatedAt: 1,
        };
        stored.splice(0, stored.length, created);
        return Response.json({ workflow: created }, { status: 201 });
      }
      if (url.pathname === "/api/bots/bot-1/workflows/wf_pred_1" && method === "PATCH") {
        const body = JSON.parse(String(init?.body)) as Record<string, unknown>;
        savedBodies.push({ method, body });
        const updated = {
          ...stored[0],
          version: Number(stored[0]?.version ?? 1) + 1,
          name: body.name ?? stored[0]?.name,
          definition: {
            ...(stored[0]?.definition as Record<string, unknown>),
            steps:
              body.steps ??
              (stored[0]?.definition as { steps?: unknown[] } | undefined)?.steps ??
              [],
          },
        };
        stored.splice(0, stored.length, updated);
        return Response.json({ workflow: updated }, { status: 200 });
      }
      return Response.json({});
    });

    renderWithClient(<WorkflowBuilder botId="bot-1" bootHold={false} estopActive={false} />);
    fireEvent.click(screen.getByTestId("workflow-create-btn"));
    fireEvent.change(screen.getByTestId("workflow-name-input"), {
      target: { value: "Null Predicate Flow" },
    });

    const step0 = screen.getByTestId("workflow-step-0");
    fireEvent.change(within(step0).getByTestId("workflow-predicate-op"), {
      target: { value: "not_equals" },
    });
    fireEvent.change(within(step0).getByTestId("workflow-predicate-type"), {
      target: { value: "null" },
    });
    fireEvent.click(screen.getByTestId("workflow-save-btn"));

    await screen.findByTestId("workflow-card-wf_pred_1");
    const firstPred = (
      savedBodies[0]?.body.steps as Array<{ predicate: Record<string, unknown> }> | undefined
    )?.[0]?.predicate;
    expect(firstPred && Object.hasOwn(firstPred, "expected")).toBe(true);
    expect(firstPred).toEqual({
      stateKey: "ready",
      op: "not_equals",
      expected: null,
    });

    fireEvent.click(screen.getByRole("button", { name: "편집" }));
    const reopenStep0 = screen.getByTestId("workflow-step-0");
    expect(
      (within(reopenStep0).getByTestId("workflow-predicate-type") as HTMLSelectElement).value,
    ).toBe("null");

    fireEvent.change(within(reopenStep0).getByTestId("workflow-predicate-type"), {
      target: { value: "string" },
    });
    fireEvent.change(within(reopenStep0).getByTestId("workflow-predicate-value"), {
      target: { value: "null" },
    });
    fireEvent.click(screen.getByTestId("workflow-save-btn"));
    await waitFor(() => expect(savedBodies).toHaveLength(2));
    const secondPred = (
      savedBodies[1]?.body.steps as Array<{ predicate: Record<string, unknown> }> | undefined
    )?.[0]?.predicate;
    expect(secondPred?.expected).toBe("null");

    fireEvent.click(screen.getByRole("button", { name: "편집" }));
    const unaryStep0 = screen.getByTestId("workflow-step-0");
    fireEvent.change(within(unaryStep0).getByTestId("workflow-predicate-op"), {
      target: { value: "exists" },
    });
    expect(within(unaryStep0).queryByTestId("workflow-predicate-type")).toBeNull();
    expect(within(unaryStep0).queryByTestId("workflow-predicate-value")).toBeNull();
    fireEvent.click(screen.getByTestId("workflow-save-btn"));
    await waitFor(() => expect(savedBodies).toHaveLength(3));
    const thirdPred = (
      savedBodies[2]?.body.steps as Array<{ predicate: Record<string, unknown> }> | undefined
    )?.[0]?.predicate;
    expect(thirdPred && Object.hasOwn(thirdPred, "expected")).toBe(false);
    expect(thirdPred).toEqual({ stateKey: "ready", op: "exists" });

    fireEvent.click(screen.getByRole("button", { name: "편집" }));
    const backStep0 = screen.getByTestId("workflow-step-0");
    fireEvent.change(within(backStep0).getByTestId("workflow-predicate-op"), {
      target: { value: "not_equals" },
    });
    expect(
      (within(backStep0).getByTestId("workflow-predicate-type") as HTMLSelectElement).value,
    ).toBe("missing");
    fireEvent.click(screen.getByTestId("workflow-save-btn"));
    expect(within(backStep0).getByTestId("workflow-predicate-error")).toBeTruthy();
    expect(savedBodies).toHaveLength(3);
  });

  it("blocks invalid numeric/JSON inputs, preserves drafts across step reorder, refuses legacy auto-null, and surfaces runtime predicate errors (#2335)", async () => {
    useLocaleStore.getState().setLanguage("en");
    let writeRequests = 0;
    const legacyDef = {
      workflowId: "wf_legacy",
      botId: "bot-1",
      version: 1,
      definitionSha256: "c".repeat(64),
      name: "Legacy Flow",
      description: "",
      enabled: false,
      trigger: { type: "manual" },
      skillIds: [],
      definition: {
        workflowId: "wf_legacy",
        version: 1,
        botId: "bot-1",
        steps: [
          {
            kind: "check",
            stepName: "legacy_check",
            predicate: { stateKey: "flag", op: "not_equals" },
            outputKey: "out_1",
          },
        ],
      },
      createdAt: 1,
      updatedAt: 1,
    };

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = new URL(String(input), "http://127.0.0.1:4317");
      const method = init?.method ?? "GET";
      if (url.pathname === "/api/bots/bot-1/workflows" && method === "GET") {
        return Response.json({ workflows: [legacyDef] });
      }
      if (url.pathname === "/api/bots/workflows" && method === "GET") {
        return Response.json({
          workflows: [
            {
              workflowRunId: "run_fail_1",
              workflowId: "wf_legacy",
              definitionVersion: 1,
              botId: "bot-1",
              status: "FAILED",
              stepCount: 1,
              completedSteps: 0,
              currentStepIndex: 0,
              updatedAt: 1,
            },
          ],
        });
      }
      if (url.pathname === "/api/bots/workflows/run_fail_1/steps" && method === "GET") {
        return Response.json({
          workflowRun: {
            workflowRunId: "run_fail_1",
            workflowId: "wf_legacy",
            definitionVersion: 1,
            botId: "bot-1",
            status: "FAILED",
            stepCount: 1,
            completedSteps: 0,
            currentStepIndex: 0,
            updatedAt: 1,
          },
          steps: [
            {
              stepIndex: 0,
              attempt: 1,
              kind: "check",
              status: "failed",
              llmCalls: 0,
              outputJson: JSON.stringify({
                errorCode: "E_WORKFLOW_PREDICATE_STATE_MISSING",
                stateKey: "flag",
                op: "not_equals",
              }),
              output: {
                errorCode: "E_WORKFLOW_PREDICATE_STATE_MISSING",
                stateKey: "flag",
                op: "not_equals",
              },
              startedAt: 1,
              endedAt: 2,
            },
          ],
          handoffs: [],
        });
      }
      if (method === "POST" || method === "PATCH") {
        writeRequests += 1;
        return Response.json({ workflow: legacyDef }, { status: 200 });
      }
      return Response.json({});
    });

    renderWithClient(<WorkflowBuilder botId="bot-1" bootHold={false} estopActive={false} />);
    await screen.findByTestId("workflow-card-wf_legacy");

    fireEvent.click(screen.getByRole("button", { name: "단계 보기" }));
    const failureBox = await screen.findByTestId("workflow-step-failure");
    expect(failureBox.textContent).toContain("E_WORKFLOW_PREDICATE_STATE_MISSING");
    expect(failureBox.textContent).toContain("Required workflow state key is missing.");

    fireEvent.click(screen.getByRole("button", { name: "편집" }));
    const step0 = screen.getByTestId("workflow-step-0");
    expect(within(step0).getByTestId("workflow-predicate-error")).toBeTruthy();
    expect((within(step0).getByTestId("workflow-predicate-type") as HTMLSelectElement).value).toBe(
      "missing",
    );

    fireEvent.click(screen.getByTestId("workflow-save-btn"));
    expect(writeRequests).toBe(0);

    fireEvent.change(within(step0).getByTestId("workflow-predicate-op"), {
      target: { value: "gte" },
    });
    for (const badNum of ["", "   ", "NaN", "Infinity", "1e999"]) {
      fireEvent.change(within(step0).getByTestId("workflow-predicate-value"), {
        target: { value: badNum },
      });
      fireEvent.click(screen.getByTestId("workflow-save-btn"));
      expect(within(step0).getByTestId("workflow-predicate-error")).toBeTruthy();
      expect(writeRequests).toBe(0);
    }

    fireEvent.change(within(step0).getByTestId("workflow-predicate-op"), {
      target: { value: "equals" },
    });
    fireEvent.change(within(step0).getByTestId("workflow-predicate-type"), {
      target: { value: "json" },
    });
    fireEvent.change(within(step0).getByTestId("workflow-predicate-value"), {
      target: { value: "not-json" },
    });
    fireEvent.click(screen.getByTestId("workflow-save-btn"));
    expect(within(step0).getByTestId("workflow-predicate-error")).toBeTruthy();
    expect(writeRequests).toBe(0);

    fireEvent.change(within(step0).getByTestId("workflow-predicate-value"), {
      target: { value: '{"ok":true}' },
    });
    fireEvent.change(screen.getByTestId("workflow-add-step-kind"), {
      target: { value: "ask_owner" },
    });
    fireEvent.click(screen.getByTestId("workflow-add-step-btn"));
    fireEvent.click(
      within(screen.getByTestId("workflow-step-1")).getByRole("button", { name: "위" }),
    );
    const movedStep1 = screen.getByTestId("workflow-step-1");
    expect(
      (within(movedStep1).getByTestId("workflow-predicate-value") as HTMLInputElement).value,
    ).toBe('{"ok":true}');

    fireEvent.click(screen.getByTestId("workflow-save-btn"));
    await waitFor(() => expect(writeRequests).toBe(1));
  });

  it("remaps decide_rule branch targets by step id on reorder and requires explicit re-selection on delete, invalid move, or out-of-range targets (#2335)", async () => {
    const savedBodies: Array<Record<string, unknown>> = [];
    const storedDef = {
      workflowId: "wf_branch_recover",
      botId: "bot-1",
      version: 1,
      definitionSha256: "d".repeat(64),
      name: "Branch Recover",
      description: "",
      enabled: false,
      trigger: { type: "manual" },
      skillIds: [],
      definition: {
        workflowId: "wf_branch_recover",
        version: 1,
        botId: "bot-1",
        steps: [
          {
            kind: "decide_rule",
            stepName: "gate_1",
            predicate: { stateKey: "ready", op: "equals", expected: true },
            thenNextIndex: 0,
            elseNextIndex: 2,
          },
          {
            kind: "ask_owner",
            stepName: "step_b",
            question: "Step B?",
            inputStateKeys: [],
            outputKey: "ans_b",
          },
          {
            kind: "ask_owner",
            stepName: "step_c",
            question: "Step C?",
            inputStateKeys: [],
            outputKey: "ans_c",
          },
        ],
      },
      createdAt: 1,
      updatedAt: 1,
    };

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = new URL(String(input), "http://127.0.0.1:4317");
      const method = init?.method ?? "GET";
      if (url.pathname === "/api/bots/bot-1/workflows" && method === "GET") {
        return Response.json({ workflows: [storedDef] });
      }
      if (url.pathname === "/api/bots/workflows" && method === "GET") {
        return Response.json({ workflows: [] });
      }
      if (method === "PATCH") {
        savedBodies.push(JSON.parse(String(init?.body)) as Record<string, unknown>);
        return Response.json({ workflow: storedDef }, { status: 200 });
      }
      return Response.json({});
    });

    renderWithClient(<WorkflowBuilder botId="bot-1" bootHold={false} estopActive={false} />);
    await screen.findByTestId("workflow-card-wf_branch_recover");
    fireEvent.click(screen.getByRole("button", { name: "편집" }));

    const step0 = screen.getByTestId("workflow-step-0");
    expect((within(step0).getByTestId("workflow-then-next") as HTMLSelectElement).value).toBe("");
    expect((within(step0).getByTestId("workflow-else-next") as HTMLSelectElement).value).toBe("2");

    fireEvent.click(
      within(screen.getByTestId("workflow-step-2")).getByRole("button", { name: "위" }),
    );
    expect((within(step0).getByTestId("workflow-then-next") as HTMLSelectElement).value).toBe("");
    expect((within(step0).getByTestId("workflow-else-next") as HTMLSelectElement).value).toBe("1");

    fireEvent.click(screen.getByTestId("workflow-save-btn"));
    expect(within(step0).getByTestId("workflow-predicate-error")).toBeTruthy();
    expect(savedBodies).toHaveLength(0);

    fireEvent.change(within(step0).getByTestId("workflow-then-next"), {
      target: { value: "2" },
    });

    fireEvent.click(
      within(screen.getByTestId("workflow-step-1")).getByRole("button", { name: "제거" }),
    );
    expect((within(step0).getByTestId("workflow-then-next") as HTMLSelectElement).value).toBe("1");
    expect((within(step0).getByTestId("workflow-else-next") as HTMLSelectElement).value).toBe("");

    fireEvent.click(screen.getByTestId("workflow-save-btn"));
    expect(within(step0).getByTestId("workflow-predicate-error")).toBeTruthy();
    expect(savedBodies).toHaveLength(0);

    fireEvent.click(within(step0).getByRole("button", { name: "아래" }));
    const movedGate = screen.getByTestId("workflow-step-1");
    expect((within(movedGate).getByTestId("workflow-then-next") as HTMLSelectElement).value).toBe(
      "",
    );
    expect((within(movedGate).getByTestId("workflow-else-next") as HTMLSelectElement).value).toBe(
      "",
    );

    fireEvent.change(within(movedGate).getByTestId("workflow-then-next"), {
      target: { value: "2" },
    });
    fireEvent.change(within(movedGate).getByTestId("workflow-else-next"), {
      target: { value: "2" },
    });

    fireEvent.change(screen.getByTestId("workflow-add-step-kind"), {
      target: { value: "ask_owner" },
    });
    fireEvent.click(screen.getByTestId("workflow-add-step-btn"));
    expect((within(movedGate).getByTestId("workflow-then-next") as HTMLSelectElement).value).toBe(
      "3",
    );
    expect((within(movedGate).getByTestId("workflow-else-next") as HTMLSelectElement).value).toBe(
      "3",
    );

    fireEvent.click(screen.getByTestId("workflow-save-btn"));
    await waitFor(() => expect(savedBodies).toHaveLength(1));
    const savedSteps = savedBodies[0]?.steps as Array<{
      thenNextIndex?: number;
      elseNextIndex?: number;
    }>;
    expect(savedSteps[1]?.thenNextIndex).toBe(3);
    expect(savedSteps[1]?.elseNextIndex).toBe(3);
  });

  it("saves new workflow schedules with browser timezone and no timezoneRule (#5226)", async () => {
    const definitions: unknown[] = [];
    const savedBodies: Array<Record<string, unknown>> = [];
    const previewRequests: Array<Record<string, unknown>> = [];
    const expectedTz = normalizeRoutineTimezone(localTimezone());
    const sampleRunsMs = [
      Date.parse("2027-01-04T00:00:00Z"),
      Date.parse("2027-01-05T00:00:00Z"),
      Date.parse("2027-01-06T00:00:00Z"),
    ];
    const expectedPreviewText = `Next 3 runs: ${sampleRunsMs
      .map((ms) => formatRoutineNextRun(ms, expectedTz, "en"))
      .join(" · ")}`;

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = new URL(String(input), "http://127.0.0.1:4317");
      const method = init?.method ?? "GET";
      if (url.pathname === "/api/bots/bot-1/workflows" && method === "GET") {
        return Response.json({ workflows: definitions });
      }
      if (url.pathname === "/api/bots/workflows" && method === "GET") {
        return Response.json({ workflows: [] });
      }
      if (url.pathname === "/api/schedules/preview" && method === "POST") {
        const body = JSON.parse(String(init?.body)) as Record<string, unknown>;
        previewRequests.push(body);
        return Response.json({
          timezone: body.timezone,
          timezoneRule: "local",
          nextRunsMs: sampleRunsMs,
        });
      }
      if (url.pathname === "/api/bots/bot-1/workflows" && method === "POST") {
        const body = JSON.parse(String(init?.body)) as Record<string, unknown>;
        savedBodies.push(body);
        const created = {
          workflowId: "wf_tz_new",
          botId: "bot-1",
          version: 1,
          definitionSha256: "e".repeat(64),
          name: body.name,
          description: "",
          enabled: false,
          trigger: body.trigger,
          skillIds: [],
          definition: {
            workflowId: "wf_tz_new",
            version: 1,
            botId: "bot-1",
            steps: body.steps,
          },
          createdAt: 1,
          updatedAt: 1,
        };
        definitions.push(created);
        return Response.json({ workflow: created }, { status: 201 });
      }
      return Response.json({});
    });

    const base = createMockClient();
    const baseSnapshot = await base.getSnapshot();
    const client = {
      ...base,
      getSnapshot: async () => ({
        ...baseSnapshot,
        capabilities: {
          schema: 1 as const,
          items: { "bots.workflow_triggers_skills": { state: "available" as const } },
        },
      }),
    };
    renderWithClient(
      <WorkflowBuilder botId="bot-1" bootHold={false} estopActive={false} />,
      client,
    );
    fireEvent.click(screen.getByTestId("workflow-create-btn"));
    fireEvent.change(screen.getByTestId("workflow-name-input"), {
      target: { value: "Weekday Local Flow" },
    });
    const triggerSection = await screen.findByTestId("workflow-trigger-section");
    fireEvent.change(within(triggerSection).getAllByRole("combobox")[0] as HTMLSelectElement, {
      target: { value: "schedule" },
    });
    const tzSelect = screen.getByTestId("workflow-timezone-select") as HTMLSelectElement;
    expect(tzSelect.value).toBe(expectedTz);
    expect(screen.queryByTestId("workflow-timezone-rule-select")).toBeNull();
    await waitFor(() => {
      const preview = screen.getByTestId("workflow-schedule-preview");
      expect(preview.getAttribute("role")).toBe("status");
      expect(preview.textContent).toBe(expectedPreviewText);
    });

    fireEvent.change(tzSelect, { target: { value: "America/New_York" } });
    expect(screen.getByTestId("workflow-schedule-dst-note")).toBeTruthy();
    await waitFor(() =>
      expect(previewRequests.some((r) => r.timezone === "America/New_York")).toBe(true),
    );
    fireEvent.change(tzSelect, { target: { value: expectedTz } });
    await waitFor(() => {
      expect(screen.getByTestId("workflow-schedule-preview").textContent).toBe(expectedPreviewText);
    });

    fireEvent.click(screen.getByTestId("workflow-save-btn"));
    await screen.findByTestId("workflow-card-wf_tz_new");
    expect(savedBodies).toHaveLength(1);
    expect(savedBodies[0]?.trigger).toEqual({
      type: "schedule",
      cron: "0 9 * * 1-5",
      timezone: expectedTz,
    });
  });

  it("shows server timezone notice for unset schedules without wrong preview, omits trigger on rename, and saves chosen timezone (#5226)", async () => {
    const patchBodies: Array<Record<string, unknown>> = [];
    const sampleRunsMs = [
      Date.parse("2027-01-04T00:00:00Z"),
      Date.parse("2027-01-05T00:00:00Z"),
      Date.parse("2027-01-06T00:00:00Z"),
    ];
    const expectedSeoulPreview = `Next 3 runs: ${sampleRunsMs
      .map((ms) => formatRoutineNextRun(ms, "Asia/Seoul", "en"))
      .join(" · ")}`;
    let currentDef: Record<string, unknown> = {
      workflowId: "wf_tz_unset",
      botId: "bot-1",
      version: 1,
      definitionSha256: "f".repeat(64),
      name: "Unset Schedule",
      description: "",
      enabled: false,
      trigger: { type: "schedule", cron: "0 9 * * 1-5" },
      skillIds: [],
      definition: {
        workflowId: "wf_tz_unset",
        version: 1,
        botId: "bot-1",
        steps: [
          {
            kind: "check",
            stepName: "ready_check",
            predicate: { stateKey: "ready", op: "equals", expected: true },
            outputKey: "c1",
          },
        ],
      },
      createdAt: 1,
      updatedAt: 1,
    };

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = new URL(String(input), "http://127.0.0.1:4317");
      const method = init?.method ?? "GET";
      if (url.pathname === "/api/bots/bot-1/workflows" && method === "GET") {
        return Response.json({ workflows: [currentDef] });
      }
      if (url.pathname === "/api/bots/workflows" && method === "GET") {
        return Response.json({ workflows: [] });
      }
      if (url.pathname === "/api/schedules/preview" && method === "POST") {
        const body = JSON.parse(String(init?.body)) as Record<string, unknown>;
        return Response.json({
          timezone: body.timezone,
          timezoneRule: "local",
          nextRunsMs: sampleRunsMs,
        });
      }
      if (method === "PATCH") {
        const body = JSON.parse(String(init?.body)) as Record<string, unknown>;
        patchBodies.push(body);
        currentDef = {
          ...currentDef,
          ...(body.name ? { name: body.name } : {}),
          ...(body.trigger ? { trigger: body.trigger, version: 2 } : {}),
        };
        return Response.json({ workflow: currentDef }, { status: 200 });
      }
      return Response.json({});
    });

    const base = createMockClient();
    const baseSnapshot = await base.getSnapshot();
    const client = {
      ...base,
      getSnapshot: async () => ({
        ...baseSnapshot,
        capabilities: {
          schema: 1 as const,
          items: { "bots.workflow_triggers_skills": { state: "available" as const } },
        },
      }),
    };
    renderWithClient(
      <WorkflowBuilder botId="bot-1" bootHold={false} estopActive={false} />,
      client,
    );
    await screen.findByTestId("workflow-card-wf_tz_unset");
    fireEvent.click(screen.getByRole("button", { name: "편집" }));
    await screen.findByTestId("workflow-trigger-section");

    expect((screen.getByTestId("workflow-timezone-select") as HTMLSelectElement).value).toBe("");
    expect(screen.queryByTestId("workflow-timezone-rule-select")).toBeNull();
    expect(screen.getByTestId("workflow-schedule-server-tz-note")).toBeTruthy();
    const unsetPreview = screen.getByTestId("workflow-schedule-preview");
    expect(unsetPreview.getAttribute("role")).toBe("status");
    expect(unsetPreview.textContent).toContain("server timezone");
    expect(unsetPreview.textContent).not.toContain("09:00");

    fireEvent.change(screen.getByTestId("workflow-name-input"), {
      target: { value: "Unset Schedule Renamed" },
    });
    fireEvent.click(screen.getByTestId("workflow-save-btn"));
    await waitFor(() => expect(patchBodies).toHaveLength(1));
    expect(Object.hasOwn(patchBodies[0] ?? {}, "trigger")).toBe(false);
    expect(patchBodies[0]).toEqual({ name: "Unset Schedule Renamed" });

    fireEvent.click(screen.getByRole("button", { name: "편집" }));
    fireEvent.change(screen.getByTestId("workflow-timezone-select"), {
      target: { value: "Asia/Seoul" },
    });
    await waitFor(() => {
      const seoulPreview = screen.getByTestId("workflow-schedule-preview");
      expect(seoulPreview.getAttribute("role")).toBe("status");
      expect(seoulPreview.textContent).toBe(expectedSeoulPreview);
    });
    fireEvent.click(screen.getByTestId("workflow-save-btn"));
    await waitFor(() => expect(patchBodies).toHaveLength(2));
    expect(patchBodies[1]?.trigger).toEqual({
      type: "schedule",
      cron: "0 9 * * 1-5",
      timezone: "Asia/Seoul",
    });
  });

  it("keeps stored timezone selectable and shows calm notice for non-IANA stored values (#5226)", async () => {
    const previewCalls: string[] = [];
    const defs = [
      {
        workflowId: "wf_berlin",
        botId: "bot-1",
        version: 1,
        definitionSha256: "1".repeat(64),
        name: "Berlin Flow",
        description: "",
        enabled: false,
        trigger: { type: "schedule", cron: "0 9 * * 1-5", timezone: "Europe/Berlin" },
        skillIds: [],
        definition: {
          workflowId: "wf_berlin",
          version: 1,
          botId: "bot-1",
          steps: [
            {
              kind: "check",
              stepName: "c",
              predicate: { stateKey: "ready", op: "equals", expected: true },
              outputKey: "o",
            },
          ],
        },
        createdAt: 1,
        updatedAt: 1,
      },
      {
        workflowId: "wf_fixed",
        botId: "bot-1",
        version: 1,
        definitionSha256: "2".repeat(64),
        name: "Fixed Offset Flow",
        description: "",
        enabled: false,
        trigger: { type: "schedule", cron: "0 9 * * 1-5", timezone: "UTC+09:00" },
        skillIds: [],
        definition: {
          workflowId: "wf_fixed",
          version: 1,
          botId: "bot-1",
          steps: [
            {
              kind: "check",
              stepName: "c",
              predicate: { stateKey: "ready", op: "equals", expected: true },
              outputKey: "o",
            },
          ],
        },
        createdAt: 1,
        updatedAt: 1,
      },
      {
        workflowId: "wf_lowercase",
        botId: "bot-1",
        version: 1,
        definitionSha256: "3".repeat(64),
        name: "Lowercase Zone Flow",
        description: "",
        enabled: false,
        trigger: { type: "schedule", cron: "0 9 * * 1-5", timezone: "america/new_york" },
        skillIds: [],
        definition: {
          workflowId: "wf_lowercase",
          version: 1,
          botId: "bot-1",
          steps: [
            {
              kind: "check",
              stepName: "c",
              predicate: { stateKey: "ready", op: "equals", expected: true },
              outputKey: "o",
            },
          ],
        },
        createdAt: 1,
        updatedAt: 1,
      },
    ];

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = new URL(String(input), "http://127.0.0.1:4317");
      if (url.pathname === "/api/bots/bot-1/workflows") {
        return Response.json({ workflows: defs });
      }
      if (url.pathname === "/api/bots/workflows") {
        return Response.json({ workflows: [] });
      }
      if (url.pathname === "/api/schedules/preview" && init?.method === "POST") {
        const body = JSON.parse(String(init?.body)) as { timezone: string };
        previewCalls.push(body.timezone);
        if (body.timezone === "america/new_york") {
          return Response.json(
            { error: { code: "invalid_timezone", message: "unknown timezone" } },
            { status: 400 },
          );
        }
        return Response.json({
          timezone: body.timezone,
          timezoneRule: "local",
          nextRunsMs: [
            Date.parse("2027-01-04T08:00:00Z"),
            Date.parse("2027-01-05T08:00:00Z"),
            Date.parse("2027-01-06T08:00:00Z"),
          ],
        });
      }
      return Response.json({});
    });

    const base = createMockClient();
    const baseSnapshot = await base.getSnapshot();
    const client = {
      ...base,
      getSnapshot: async () => ({
        ...baseSnapshot,
        capabilities: {
          schema: 1 as const,
          items: { "bots.workflow_triggers_skills": { state: "available" as const } },
        },
      }),
    };
    renderWithClient(
      <WorkflowBuilder botId="bot-1" bootHold={false} estopActive={false} />,
      client,
    );

    const berlinCard = await screen.findByTestId("workflow-card-wf_berlin");
    fireEvent.click(within(berlinCard).getByRole("button", { name: "편집" }));
    await screen.findByTestId("workflow-trigger-section");
    const tzSelect = screen.getByTestId("workflow-timezone-select") as HTMLSelectElement;
    fireEvent.change(tzSelect, { target: { value: "Asia/Seoul" } });
    expect(Array.from(tzSelect.options).some((opt) => opt.value === "Europe/Berlin")).toBe(true);
    fireEvent.change(tzSelect, { target: { value: "Europe/Berlin" } });
    expect(tzSelect.value).toBe("Europe/Berlin");
    await screen.findByTestId("workflow-schedule-dst-note");
    fireEvent.click(screen.getByRole("button", { name: "취소" }));

    previewCalls.length = 0;
    const fixedCard = screen.getByTestId("workflow-card-wf_fixed");
    fireEvent.click(within(fixedCard).getByRole("button", { name: "편집" }));
    await screen.findByTestId("workflow-trigger-section");
    const fixedPreview = screen.getByTestId("workflow-schedule-preview");
    expect(fixedPreview.getAttribute("role")).toBe("status");
    expect(fixedPreview.textContent).toContain("UTC+09:00");
    expect(fixedPreview.textContent).toContain("server computer's timezone");
    expect(fixedPreview.textContent).not.toContain("Invalid timezone");
    expect(previewCalls).toHaveLength(0);
    fireEvent.click(screen.getByRole("button", { name: "취소" }));

    const lowercaseCard = screen.getByTestId("workflow-card-wf_lowercase");
    fireEvent.click(within(lowercaseCard).getByRole("button", { name: "편집" }));
    expect(screen.getByTestId("workflow-schedule-preview").textContent).toContain("calculating");
    expect(screen.queryByTestId("workflow-schedule-dst-note")).toBeNull();
    await waitFor(() => {
      expect(screen.getByTestId("workflow-schedule-preview").textContent).toContain(
        "preview is unavailable for stored timezone (america/new_york)",
      );
    });
    expect(screen.getByTestId("workflow-schedule-preview").getAttribute("role")).toBe("status");
    expect(screen.queryByTestId("workflow-schedule-dst-note")).toBeNull();
    expect(previewCalls).toEqual(["america/new_york"]);
  });
});
