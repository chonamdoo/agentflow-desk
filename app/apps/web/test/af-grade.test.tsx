import type { AfProjectState, Snapshot } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { ProjectPage } from "@/routes/project";
import { renderWithClient } from "./utils";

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
});
