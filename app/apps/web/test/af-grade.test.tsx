import type { AfProjectState, Snapshot } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AfCardList } from "@/components/af/af-card-list";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { ProjectPage } from "@/routes/project";
import { renderWithClient } from "./utils";

const BEST_EFFORT_TEXT =
  "이 환경에서는 취소 뒤에 남는 프로세스가 없다는 것을 보증하지 않습니다. 취소는 접수되고, 새 실행은 막히고, 알려진 프로세스는 끝냅니다.";
const ABORTING_SLOW_TEXT = "남은 프로세스가 있을 수 있다. 확인하는 법";
const CLI_OK = { code: 0, stdout: "", stderr: "", timedOut: false };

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
});
