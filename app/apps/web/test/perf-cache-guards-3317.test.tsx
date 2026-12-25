import {
  CAPABILITIES_SCHEMA,
  type Project,
  type ProjectMaterialItem,
  type ProjectMaterialsListResponse,
} from "@codeden/contracts";
import { act, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ProjectMaterialsPanel } from "@/components/project-materials-panel";
import { ProviderDiagnosticsSection } from "@/components/settings/provider-diagnostics";
import type { CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

function makeMaterial(id: string, title: string, shaChar: string): ProjectMaterialItem {
  return {
    materialId: id,
    projectId: "p-materials",
    relPath: `docs/${id}.md`,
    title,
    kind: "document",
    sizeBytes: 120,
    mtime: "2026-12-20T00:00:00.000Z",
    sha256: shaChar.repeat(64),
    excerpt: `${title} summary`,
    truncated: false,
  };
}

beforeEach(() => {
  useConnectionStore.setState({
    auth: "ok",
    disconnected: false,
    hostInstanceId: "host-a",
    accountScope: "acct-alpha",
  });
});

afterEach(() => {
  vi.restoreAllMocks();
  useConnectionStore.setState({
    auth: "unknown",
    disconnected: false,
    hostInstanceId: null,
    accountScope: null,
  });
});

describe("issue 3317 failure and scope guards", () => {
  it("keeps showing provider contracts and the failure reason when active env fails", async () => {
    const base = createMockClient();
    const client: CodeDenClient = {
      ...base,
      diagnostics: {
        ...base.diagnostics,
        getActiveEnvSummary: vi.fn(async () => {
          throw new Error("env_unavailable");
        }),
      },
    };

    renderWithClient(<ProviderDiagnosticsSection />, client);

    const envError = await screen.findByTestId("diagnostics-active-env-error");
    expect(envError.textContent).toContain("env_unavailable");
    expect(await screen.findByTestId("diagnostics-default-skill-transport")).toBeTruthy();
  });

  it("hides the previous login's materials immediately when accountScope changes", async () => {
    const base = createMockClient();
    const baseSnap = await base.getSnapshot();
    const template = baseSnap.projects[0];
    if (!template) throw new Error("expected mock project");
    const { github: _github, ...rest } = template as Project & { github?: unknown };
    const project: Project = {
      ...rest,
      id: "p-materials",
      name: "Materials",
      kind: "local",
      archivedAt: null,
      killSwitch: false,
    };
    const alphaItem = makeMaterial("mat-alpha", "Alpha Secret", "a");
    const betaItem = makeMaterial("mat-beta", "Beta Doc", "b");
    const betaPending = Promise.withResolvers<ProjectMaterialsListResponse>();
    let callCount = 0;
    const list = vi.fn(async (): Promise<ProjectMaterialsListResponse> => {
      callCount += 1;
      if (callCount === 1) {
        return { projectId: project.id, items: [alphaItem] };
      }
      return betaPending.promise;
    });
    const client: CodeDenClient = {
      ...base,
      getSnapshot: async () => ({
        ...baseSnap,
        projects: [project],
        capabilities: {
          schema: CAPABILITIES_SCHEMA,
          items: { "projects.materials": { state: "available" } },
        },
      }),
      projectMaterials: {
        list,
        preview: async () => {
          throw new Error("unused");
        },
      },
    };

    renderWithClient(
      <ProjectMaterialsPanel
        project={project}
        draftKey="new:p-materials"
        lang="ko"
        selectedMaterial={null}
        onSelectMaterial={vi.fn()}
      />,
      client,
    );

    expect(await screen.findByTestId("project-materials-card-mat-alpha")).toBeTruthy();

    act(() => {
      useConnectionStore.setState({ accountScope: "acct-beta" });
    });

    await waitFor(() => {
      expect(screen.queryByTestId("project-materials-card-mat-alpha")).toBeNull();
    });

    await act(async () => {
      betaPending.resolve({ projectId: project.id, items: [betaItem] });
      await Promise.resolve();
    });

    expect(await screen.findByTestId("project-materials-card-mat-beta")).toBeTruthy();
    expect(screen.queryByTestId("project-materials-card-mat-alpha")).toBeNull();
  });
});
