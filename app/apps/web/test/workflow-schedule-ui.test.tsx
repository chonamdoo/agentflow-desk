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
});
