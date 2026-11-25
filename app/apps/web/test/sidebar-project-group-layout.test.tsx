import type { Project, Snapshot } from "@codeden/contracts";
import { cleanup, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ProjectGroup } from "@/components/shell/sidebar/project-group";
import { createMockClient } from "@/lib/api/mock";
import { useLayoutStore } from "@/stores/layout";
import { renderWithClient } from "./utils";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useLayoutStore.setState({ expandedProjects: {} });
});

describe("ProjectGroup sidebar narrow layout", () => {
  it("separates project title row from wrapping afKit sub-row", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const template = baseSnap.projects[0] as Project;
    const project: Project = {
      ...template,
      id: "proj-narrow-kit",
      name: "Very Long AgentFlow Project Name",
      slug: "proj-narrow-kit",
      path: "/repos/proj-narrow-kit",
      archivedAt: null,
      pinned: false,
    };
    const snapshot: Snapshot = {
      ...baseSnap,
      projects: [project],
      sessions: [],
      inbox: [],
      af: {
        hold: null,
        projects: [
          {
            id: project.id,
            path: project.path,
            kit: {
              version: "2.0.0-alpha.2",
              digest: "abc123",
              capabilities: [],
              differs_from_machine: true,
            },
            cards: [],
            runs: [],
          },
        ],
        cards: [],
        runs: [],
      },
    };

    const client = {
      ...baseClient,
      getSnapshot: async () => snapshot,
    };

    const { container } = renderWithClient(
      <ProjectGroup project={project} sessions={[]} position={{ index: 0, count: 1 }} />,
      client,
      { withRouter: true },
    );

    const version = await screen.findByTestId("sidebar-af-kit-version");
    const differs = screen.getByTestId("sidebar-af-kit-differs");
    const install = screen.getByTestId("sidebar-af-kit-install");

    expect(version.textContent).toBe("v2.0.0-alpha.2");
    expect(differs.textContent).toBe("기계와 다름");
    expect(install.textContent).toContain("kit 올리기");

    const projectWrapper = container.querySelector(`[data-project-id="${project.id}"]`);
    expect(projectWrapper).not.toBeNull();

    const toggleButton = within(projectWrapper as HTMLElement).getByRole("button", {
      expanded: false,
    });
    const titleSpan = within(toggleButton).getByText(project.name);
    expect(titleSpan.className).toContain("truncate");
    expect(titleSpan.className).toContain("min-w-0");
    expect(titleSpan.className).toContain("flex-1");

    const subRow = version.parentElement;
    expect(subRow).not.toBeNull();
    expect(subRow).not.toBe(toggleButton);
    expect(subRow).not.toBe(titleSpan.parentElement);
    expect(toggleButton.contains(subRow)).toBe(false);
    expect(subRow?.className).toContain("flex-wrap");
    expect(subRow?.contains(differs)).toBe(true);
    expect(subRow?.contains(install)).toBe(true);

    expect(version.className).toContain("whitespace-nowrap");
    expect(version.className).toContain("shrink-0");
    expect(differs.className).toContain("whitespace-nowrap");
    expect(differs.className).toContain("shrink-0");
    expect(install.className).toContain("whitespace-nowrap");
    expect(install.className).toContain("shrink-0");
    expect(install.querySelector("svg")?.getAttribute("class")).toContain("shrink-0");
  });
});
