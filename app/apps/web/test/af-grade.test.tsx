import { type AfProjectState, InboxItem, type Snapshot } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AfCardList } from "@/components/af/af-card-list";
import { buildBuiltinCompositionItems } from "@/components/af/af-composition-helpers";
import { AfInboxCard } from "@/components/af/af-inbox-card";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { ProjectPage } from "@/routes/project";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function ProjectSwitchHarness({ initial, next }: { initial: string; next: string }) {
  const [projectId, setProjectId] = useState(initial);
  return (
    <>
      <button type="button" data-testid="switch-project-btn" onClick={() => setProjectId(next)}>
        switch
      </button>
      <AfCardList projectId={projectId} />
    </>
  );
}

const BEST_EFFORT_TEXT =
  "이 환경에서는 취소 뒤에 남는 프로세스가 없다는 것을 보증하지 않습니다. 취소는 접수되고, 새 실행은 막히고, 알려진 프로세스는 끝냅니다.";
const ABORTING_SLOW_TEXT = "남은 프로세스가 있을 수 있다. 확인하는 법";
const CLI_OK = { code: 0, stdout: "", stderr: "", timedOut: false };

function makeCompositionsJson(project: string) {
  return {
    project,
    kit: {
      version: "2.0.0-alpha.2",
      capabilities: ["afdesk/5"],
      supportsCustomWorkflows: true,
      differsFromMachine: false,
    },
    hasLiveRuns: false,
    activeRunCount: 0,
    builtins: buildBuiltinCompositionItems(),
    customs: [],
  };
}

async function buildSnapshot(
  projectId: string,
  projectState: AfProjectState,
  overrides: {
    scope?: { grade?: string; containment?: string; root?: string | null } | null;
    recovery?: { timer: boolean } | null;
    omitAf?: boolean;
  } = {},
): Promise<Snapshot> {
  const base = await createMockClient().getSnapshot();
  const baseProject = base.projects[0];
  if (!baseProject) {
    throw new Error("Expected mock client fixture to include at least one project");
  }
  const project = {
    ...baseProject,
    id: projectId,
    name: "Grade Project",
    path: projectState.path,
  };
  return {
    ...base,
    projects: [project],
    sessions: [],
    inbox: [],
    af: overrides.omitAf
      ? undefined
      : {
          projects: [projectState],
          cards: projectState.cards,
          runs: projectState.runs,
          ...(overrides.scope !== undefined ? { scope: overrides.scope } : {}),
          ...(overrides.recovery !== undefined ? { recovery: overrides.recovery } : {}),
        },
  };
}

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("M4 C23 screen grade and best-effort notices", () => {
  it("grade-badge-always-visible", async () => {
    const emptySnapshot = await buildSnapshot(
      "proj-empty",
      {
        id: "proj-empty",
        path: "/repos/proj-empty",
        cards: [],
        runs: [],
        scope: { grade: "C", containment: "none", root: null },
        recovery: { timer: false },
      },
      {
        scope: { grade: "C", containment: "none", root: null },
        recovery: { timer: false },
      },
    );
    const clientFetch = vi.fn(async (url: string) => {
      if (url.endsWith("/api/snapshot")) return Response.json(emptySnapshot);
      return Response.json(CLI_OK);
    });
    vi.stubGlobal("fetch", clientFetch);

    renderWithClient(
      <ProjectPage projectId="proj-empty" tab="overview" />,
      createHttpClient("http://desk"),
      { withRouter: true },
    );

    const badge = await screen.findByTestId("af-scope-header-badge");
    const header = badge.closest("header");
    expect(header).not.toBeNull();
    expect(within(badge).getByTestId("af-header-grade").textContent).toContain("C");
    expect(within(badge).getByTestId("af-header-containment").textContent).toContain("none");
    const timer = within(badge).getByTestId("af-header-recovery-timer");
    expect(timer.getAttribute("data-recovery-timer")).toBe("false");
    expect(timer.textContent).toBe("Recovery timer: Off");
    act(() => useLocaleStore.getState().setLanguage("ko"));
    expect(within(badge).getByTestId("af-header-grade").textContent).toContain("격리 등급: C");
    expect(within(badge).getByTestId("af-header-containment").textContent).toBe("격리 방식: none");
    expect(timer.textContent).toBe("복구 타이머: 꺼짐");
    expect(timer.getAttribute("data-recovery-timer")).toBe("false");
  });

  it("grade-badge-always-visible even when af metadata is pending", async () => {
    const pendingSnapshot = await buildSnapshot(
      "proj-pending",
      {
        id: "proj-pending",
        path: "/repos/proj-pending",
        cards: [],
        runs: [],
      },
      { omitAf: true },
    );
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(pendingSnapshot);
        return Response.json(CLI_OK);
      }),
    );

    renderWithClient(
      <ProjectPage projectId="proj-pending" tab="overview" />,
      createHttpClient("http://desk"),
      { withRouter: true },
    );

    const badge = await screen.findByTestId("af-scope-header-badge");
    const grade = within(badge).getByTestId("af-header-grade");
    const containment = within(badge).getByTestId("af-header-containment");
    const timer = within(badge).getByTestId("af-header-recovery-timer");
    expect(grade.textContent).toContain("Scope grade: Unknown");
    expect(containment.textContent).toBe("Containment: Unknown");
    expect(timer.textContent).toBe("Recovery timer: Unknown");
    expect(timer.getAttribute("data-recovery-timer")).toBe("");
    act(() => useLocaleStore.getState().setLanguage("ko"));
    expect(grade.textContent).toContain("격리 등급: 미확인");
    expect(containment.textContent).toBe("격리 방식: 미확인");
    expect(timer.textContent).toBe("복구 타이머: 미확인");
  });

  it("only checks isolation on request and rejects another project or state root", async () => {
    const project = {
      id: "proj-c",
      path: "/repos/proj-c",
      state_root: "/state/c",
      cards: [],
      runs: [],
      scope: { grade: "C" },
    };
    const snapshot = await buildSnapshot(project.id, project);
    const checks: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snapshot);
        if (!url.endsWith("/api/af/doctor")) return Response.json(CLI_OK);
        const { project: target, ...rest } = JSON.parse(String(init?.body));
        expect(rest).toEqual({});
        checks.push(target);
        const doctor = {
          project: { id: checks.length === 1 ? "other" : project.id, registered: true },
          state_root: {
            mismatch: false,
            resolved: checks.length === 2 ? "/state/other" : project.state_root,
          },
          scope: { grade: "C", containment: "none" },
          recovery: { timer: false },
        };
        return Response.json({ ...CLI_OK, stdout: JSON.stringify({ doctor }) });
      }),
    );
    renderWithClient(
      <ProjectPage projectId={project.id} tab="overview" />,
      createHttpClient("http://desk"),
      { withRouter: true },
    );
    const check = await screen.findByRole("button", { name: "Check isolation" });
    const timer = screen.getByTestId("af-header-recovery-timer");
    expect(checks).toEqual([]);
    fireEvent.click(check);
    const retry = await screen.findByRole("button", { name: "Retry isolation check" });
    expect(timer.textContent).toBe("Recovery timer: Unknown");
    fireEvent.click(retry);
    await waitFor(() => expect(checks).toHaveLength(2));
    await waitFor(() => expect(retry.hasAttribute("disabled")).toBe(false));
    expect(timer.textContent).toBe("Recovery timer: Unknown");
    fireEvent.click(retry);
    await waitFor(() => expect(timer.textContent).toBe("Recovery timer: Off"));
    expect(checks).toEqual([project.id, project.id, project.id]);
  });

  it("best-effort-notice-after-cancel", async () => {
    const gradeCSnapshot = await buildSnapshot("proj-c", {
      id: "proj-c",
      path: "/repos/proj-c",
      scope: { grade: "C", containment: "none", root: null },
      recovery: { timer: false },
      cards: [
        { key: "card:c1", origin: "card:c1", run: "run-1", card_state: "WORKING" },
        { key: "card:c2", origin: "card:c2", run: "run-2", card_state: "WORKING" },
      ],
      runs: [],
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(gradeCSnapshot);
        if (url.endsWith("/api/af/abort")) {
          return Response.json({
            code: 0,
            stdout: JSON.stringify({ accepted: true, guarantee: "best_effort" }),
            stderr: "",
            timedOut: false,
          });
        }
        return Response.json(CLI_OK);
      }),
    );

    renderWithClient(<AfCardList projectId="proj-c" />, createHttpClient("http://desk"));

    expect(screen.queryByTestId("af-best-effort-notice")).toBeNull();

    const card1 = within(await screen.findByTestId("af-card-card:c1"));
    fireEvent.click(card1.getByTestId("af-action-abort"));

    const firstNotice = await screen.findByTestId("af-best-effort-notice");
    expect(firstNotice.textContent).toContain(BEST_EFFORT_TEXT);

    fireEvent.click(within(firstNotice).getByTestId("af-best-effort-dismiss"));
    await waitFor(() => expect(screen.queryByTestId("af-best-effort-notice")).toBeNull());

    const card2 = within(screen.getByTestId("af-card-card:c2"));
    fireEvent.click(card2.getByTestId("af-action-abort"));

    const secondNotice = await screen.findByTestId("af-best-effort-notice");
    expect(secondNotice.textContent).toContain(BEST_EFFORT_TEXT);
  });

  it("shows best-effort notice once on first start under grade C and D", async () => {
    const gradeDSnapshot = await buildSnapshot("proj-d", {
      id: "proj-d",
      path: "/repos/proj-d",
      scope: { grade: "D", containment: "none", root: null },
      recovery: { timer: false },
      cards: [],
      runs: [],
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(gradeDSnapshot);
        if (url.includes("/api/af/compositions")) {
          return Response.json(makeCompositionsJson("proj-d"));
        }
        if (url.endsWith("/api/af/start")) {
          return Response.json({
            code: 0,
            stdout: "",
            stderr: "",
            timedOut: false,
            requested: "11111111-1111-4111-8111-111111111111",
            origin: "card:1",
            run: "run-1",
          });
        }
        return Response.json(CLI_OK);
      }),
    );

    renderWithClient(<AfCardList projectId="proj-d" />, createHttpClient("http://desk"));

    fireEvent.click(await screen.findByTestId("af-action-new-task"));
    const dialogNotice = await screen.findByTestId("af-start-best-effort-notice");
    expect(dialogNotice.textContent).toContain(BEST_EFFORT_TEXT);

    fireEvent.change(screen.getByTestId("af-task-title-input"), {
      target: { value: "First task" },
    });
    fireEvent.change(screen.getByTestId("af-task-desc-input"), { target: { value: "Do work" } });
    await waitFor(() =>
      expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(false),
    );
    fireEvent.click(screen.getByTestId("af-start-dialog-submit"));

    const startNotice = await screen.findByTestId("af-best-effort-notice");
    expect(startNotice.textContent).toContain(BEST_EFFORT_TEXT);

    fireEvent.click(within(startNotice).getByTestId("af-best-effort-dismiss"));
    await waitFor(() => expect(screen.queryByTestId("af-best-effort-notice")).toBeNull());

    fireEvent.click(screen.getByTestId("af-action-new-task"));
    await screen.findByTestId("af-start-dialog");
    expect(screen.queryByTestId("af-start-best-effort-notice")).toBeNull();

    fireEvent.change(screen.getByTestId("af-task-title-input"), {
      target: { value: "Second task" },
    });
    fireEvent.change(screen.getByTestId("af-task-desc-input"), { target: { value: "Do more" } });
    await waitFor(() =>
      expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(false),
    );
    fireEvent.click(screen.getByTestId("af-start-dialog-submit"));

    await waitFor(() => expect(screen.queryByTestId("af-start-dialog")).toBeNull());
    expect(screen.queryByTestId("af-best-effort-notice")).toBeNull();
  });

  it("no-notice-on-grade-a", async () => {
    const gradeASnapshot = await buildSnapshot("proj-a", {
      id: "proj-a",
      path: "/repos/proj-a",
      scope: { grade: "A", containment: "landlock", root: "/sys/fs/cgroup/afdesk" },
      recovery: { timer: true },
      cards: [{ key: "card:a1", origin: "card:a1", run: "run-a1", card_state: "WORKING" }],
      runs: [
        { run: "run-a1", card_state: "WORKING", scope: { grade: "A", containment: "landlock" } },
      ],
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(gradeASnapshot);
        if (url.includes("/api/af/compositions")) {
          return Response.json(makeCompositionsJson("proj-a"));
        }
        if (url.endsWith("/api/af/start")) {
          return Response.json({
            code: 0,
            stdout: "",
            stderr: "",
            timedOut: false,
            requested: "22222222-2222-4222-8222-222222222222",
            origin: "card:a2",
            run: "run-a2",
          });
        }
        return Response.json(CLI_OK);
      }),
    );

    renderWithClient(
      <ProjectPage projectId="proj-a" tab="overview" />,
      createHttpClient("http://desk"),
      { withRouter: true },
    );

    const badge = await screen.findByTestId("af-scope-header-badge");
    expect(within(badge).getByTestId("af-header-grade").textContent).toContain("A");
    expect(within(badge).getByTestId("af-header-containment").textContent).toContain("landlock");
    const timer = within(badge).getByTestId("af-header-recovery-timer");
    expect(timer.getAttribute("data-recovery-timer")).toBe("true");
    expect(timer.textContent).toBe("Recovery timer: On");
    act(() => useLocaleStore.getState().setLanguage("ko"));
    expect(timer.textContent).toBe("복구 타이머: 켜짐");

    fireEvent.click(screen.getByTestId("af-action-new-task"));
    expect(screen.queryByTestId("af-start-best-effort-notice")).toBeNull();
    fireEvent.change(screen.getByTestId("af-task-title-input"), {
      target: { value: "Grade A task" },
    });
    fireEvent.change(screen.getByTestId("af-task-desc-input"), { target: { value: "Run safely" } });
    await waitFor(() =>
      expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(false),
    );
    fireEvent.click(screen.getByTestId("af-start-dialog-submit"));
    await waitFor(() => expect(screen.queryByTestId("af-start-dialog")).toBeNull());
    expect(screen.queryByText(BEST_EFFORT_TEXT)).toBeNull();

    const card = within(screen.getByTestId("af-card-card:a1"));
    fireEvent.click(card.getByTestId("af-action-abort"));
    await waitFor(() => expect(screen.queryByText(BEST_EFFORT_TEXT)).toBeNull());
    expect(screen.queryByTestId("af-best-effort-notice")).toBeNull();
  });

  it("shows remaining process check guidance when ABORTING exceeds 30s", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    vi.setSystemTime(new Date("2026-11-23T12:00:00.000Z"));

    const abortingSnapshot = await buildSnapshot("proj-abort", {
      id: "proj-abort",
      path: "/repos/proj-abort",
      scope: { grade: "C", containment: "none", root: null },
      recovery: { timer: false },
      cards: [{ key: "card:ab1", origin: "card:ab1", run: "run-ab1", card_state: "ABORTING" }],
      runs: [{ run: "run-ab1", card_state: "ABORTING" }],
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(abortingSnapshot);
        return Response.json(CLI_OK);
      }),
    );

    renderWithClient(<AfCardList projectId="proj-abort" />, createHttpClient("http://desk"));

    await screen.findByTestId("af-card-card:ab1");
    expect(screen.queryByText(ABORTING_SLOW_TEXT)).toBeNull();

    await vi.advanceTimersByTimeAsync(29_000);
    expect(screen.queryByText(ABORTING_SLOW_TEXT)).toBeNull();

    await vi.advanceTimersByTimeAsync(2_000);
    const slowNotice = await screen.findByTestId("af-aborting-slow-notice");
    expect(slowNotice.textContent).toContain(ABORTING_SLOW_TEXT);
  });

  it("shows remaining process check guidance immediately when snapshot aborting_since exceeded 30s", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const now = new Date("2026-11-23T12:01:00.000Z").getTime();
    vi.setSystemTime(now);

    const abortingSnapshot = await buildSnapshot("proj-abort-srv", {
      id: "proj-abort-srv",
      path: "/repos/proj-abort-srv",
      scope: { grade: "C", containment: "none", root: null },
      recovery: { timer: false },
      cards: [
        {
          key: "card:ab2",
          origin: "card:ab2",
          run: "run-ab2",
          card_state: "ABORTING",
          aborting_since: now - 35_000,
        },
      ],
      runs: [
        {
          run: "run-ab2",
          card_state: "ABORTING",
          cleanup: { pending: ["workers"], recovery: ["af reconcile --run run-ab2"] },
        },
      ],
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(abortingSnapshot);
        return Response.json(CLI_OK);
      }),
    );

    renderWithClient(<AfCardList projectId="proj-abort-srv" />, createHttpClient("http://desk"));

    const slowNotice = await screen.findByTestId("af-aborting-slow-notice");
    expect(slowNotice.textContent).toContain(ABORTING_SLOW_TEXT);
    expect(slowNotice.textContent).toContain("af reconcile --run run-ab2");
  });

  it("resets start and cancel notice state when projectId switches", async () => {
    const base = await createMockClient().getSnapshot();
    const baseProject = base.projects[0];
    if (!baseProject) {
      throw new Error("Expected mock client fixture to include at least one project");
    }
    const proj1: AfProjectState = {
      id: "proj-switch-1",
      path: "/repos/proj-switch-1",
      scope: { grade: "C", containment: "none", root: null },
      recovery: { timer: false },
      cards: [{ key: "card:s1", origin: "card:s1", run: "run-s1", card_state: "WORKING" }],
      runs: [],
    };
    const proj2: AfProjectState = {
      id: "proj-switch-2",
      path: "/repos/proj-switch-2",
      scope: { grade: "C", containment: "none", root: null },
      recovery: { timer: false },
      cards: [],
      runs: [],
    };
    const snapshot: Snapshot = {
      ...base,
      projects: [
        { ...baseProject, id: "proj-switch-1", name: "P1", path: proj1.path },
        { ...baseProject, id: "proj-switch-2", name: "P2", path: proj2.path },
      ],
      sessions: [],
      inbox: [],
      af: {
        projects: [proj1, proj2],
        cards: [...proj1.cards, ...proj2.cards],
        runs: [],
      },
    };
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snapshot);
        return Response.json({
          code: 0,
          stdout: JSON.stringify({ accepted: true, guarantee: "best_effort" }),
          stderr: "",
          timedOut: false,
        });
      }),
    );

    renderWithClient(
      <ProjectSwitchHarness initial="proj-switch-1" next="proj-switch-2" />,
      createHttpClient("http://desk"),
    );

    const card1 = within(await screen.findByTestId("af-card-card:s1"));
    fireEvent.click(card1.getByTestId("af-action-abort"));
    expect((await screen.findByTestId("af-best-effort-notice")).textContent).toContain(
      BEST_EFFORT_TEXT,
    );

    fireEvent.click(screen.getByTestId("switch-project-btn"));
    await screen.findByTestId("af-cards-empty");
    expect(screen.queryByTestId("af-best-effort-notice")).toBeNull();

    fireEvent.click(screen.getByTestId("af-action-new-task"));
    expect((await screen.findByTestId("af-start-best-effort-notice")).textContent).toContain(
      BEST_EFFORT_TEXT,
    );
  });

  it("shows best-effort notice when cancelling via inbox card under grade C", async () => {
    const gradeCSnapshot = await buildSnapshot("proj-inbox-c", {
      id: "proj-inbox-c",
      path: "/repos/proj-inbox-c",
      scope: { grade: "C", containment: "none", root: null },
      recovery: { timer: false },
      cards: [],
      runs: [],
    });
    const item = InboxItem.parse({
      id: "af:proj-inbox-c:run-1:cleanup_failed",
      kind: "cleanup_failed",
      status: "open",
      title: "Cleanup needed",
      body: null,
      projectId: "proj-inbox-c",
      sessionId: null,
      threadId: null,
      itemId: null,
      requestId: null,
      issue: null,
      pr: null,
      automationRunId: null,
      createdAt: "2026-11-23T12:00:00.000Z",
      updatedAt: "2026-11-23T12:00:00.000Z",
      resolvedAt: null,
      resolution: {
        af: {
          op: "abort",
          endpoint: "/api/af/abort",
          body: { project: "proj-inbox-c", card: "c1" },
          project: "proj-inbox-c",
        },
      },
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(gradeCSnapshot);
        if (url.endsWith("/api/af/abort")) {
          return Response.json({
            code: 0,
            stdout: JSON.stringify({ accepted: true, guarantee: "best_effort" }),
            stderr: "",
            timedOut: false,
          });
        }
        return Response.json(CLI_OK);
      }),
    );

    renderWithClient(<AfInboxCard item={item} />, createHttpClient("http://desk"));
    fireEvent.click(screen.getByTestId("af-inbox-abort"));

    const notice = await screen.findByTestId("af-inbox-best-effort-notice");
    expect(notice.textContent).toContain(BEST_EFFORT_TEXT);
  });
});
