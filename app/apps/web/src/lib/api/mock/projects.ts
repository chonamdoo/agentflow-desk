import { type BackendStatus, isActiveSession, type Project } from "@codeden/contracts";
import type { CodeDenClient } from "../client";
import { ApiRequestError } from "../http";
import { defaultFactoryLimits } from "./fixtures/ops";
import { uid } from "./live";
import type { MockWorld } from "./world";

type MockProjectApi = Pick<
  CodeDenClient,
  | "createProject"
  | "createEmptyProject"
  | "cloneProject"
  | "updateProject"
  | "executionBackends"
  | "reorderProjects"
  | "refreshProject"
  | "disconnectGithub"
  | "archiveProject"
>;

const NOT_GITHUB =
  "Docker sandboxes need a GitHub project: each container clones the repository from GitHub";

/** The mock machine has Docker; a local project still can't use it. */
function mockBackends(project?: Project): BackendStatus[] {
  const docker: BackendStatus = {
    backend: "docker",
    available: true,
    code: "ok",
    version: "29.6.1",
    reason: null,
    fix: null,
  };
  return [
    { backend: "local", available: true, code: "ok", version: null, reason: null, fix: null },
    project && project.kind !== "github"
      ? { ...docker, available: false, code: "unsupported_project", reason: NOT_GITHUB }
      : docker,
  ];
}

const later = <T>(value: T, ms: number): Promise<T> =>
  new Promise((resolve) => setTimeout(() => resolve(structuredClone(value)), ms));

function mockClonePath(url: string): string {
  const name = url
    .split("/")
    .at(-1)
    ?.replace(/\.git$/, "");
  return `C:\\Users\\leon\\Code\\${name}`;
}

export function mockProjectAtPath(world: MockWorld, path: string, label?: string): Project {
  const name = label ?? path.split(/[\\/]/).at(-1) ?? "project";
  const slug =
    name
      .toLowerCase()
      .replace(/[^a-z0-9-]+/g, "-")
      .slice(0, 40) || "project";
  const now = new Date().toISOString();
  const last = Math.max(-1, ...world.snapshot.projects.map((p) => p.sortOrder));
  return {
    id: uid("p"),
    kind: "local",
    name,
    slug,
    path,
    isGitRepo: true,
    defaultBranch: "main",
    defaultProvider: null,
    defaultModel: null,
    defaultEffort: null,
    autonomy: null,
    autonomyMode: "assisted",
    visionPath: ".codeden/VISION.md",
    factoryLimits: defaultFactoryLimits,
    killSwitch: false,
    timezone: null,
    agentCiEnv: true,
    execution: { backend: "local" },
    pinned: false,
    sortOrder: last + 1,
    createdAt: now,
    updatedAt: now,
    archivedAt: null,
  };
}

/** Projects in the mock: add, update (and pin), reorder. Mirrors the server's validation. */
export function mockProjectApi(world: MockWorld): MockProjectApi {
  const find = (id: string) => {
    const project = world.snapshot.projects.find((p) => p.id === id);
    if (!project) throw new ApiRequestError(404, "project_not_found", `No project ${id}`);
    return project;
  };

  return {
    async cloneProject(input) {
      return later({ path: input.path ?? mockClonePath(input.url) }, 180);
    },
    async createEmptyProject(input) {
      const name = input.name.trim();
      const parent = (input.parentDir?.trim() || "/Users/me/AgentFlow").replace(/[\\/]+$/, "");
      const path = `${parent}/${name}`;
      if (!name) {
        throw new ApiRequestError(400, "invalid_project_name", "Invalid project name");
      }
      if (world.snapshot.projects.some((p) => !p.archivedAt && p.path === path)) {
        throw new ApiRequestError(
          409,
          "project_folder_exists",
          `같은 이름의 폴더가 이미 있어요. 다른 이름을 써 주세요: ${path}`,
        );
      }
      const project = mockProjectAtPath(world, path, name);
      if (input.projectMode === "general") {
        const generalProject: Project = {
          ...project,
          isGitRepo: false,
          projectMode: "general",
          codeScopeGlobs: null,
        };
        world.addedProjects.set(path, generalProject);
        world.snapshot = {
          ...world.snapshot,
          generatedAt: new Date().toISOString(),
          projects: [...world.snapshot.projects, generalProject],
        };
        world.emitDomain({
          type: "project.created",
          sessionId: null,
          payload: { project: generalProject },
        });
        return later(
          {
            project: {
              id: generalProject.id,
              path,
              isGitRepo: false as const,
              projectMode: "general" as const,
              codeScopeGlobs: null,
            },
            created: true as const,
          },
          180,
        );
      }
      world.addedProjects.set(path, project);
      const kit = { action: "current" as const, version: "0.2.0", capabilities: [] };
      const projection = world.snapshot.af ?? {
        projects: world.snapshot.projects.map((entry) => ({
          id: entry.id,
          path: entry.path,
          kit: null,
          cards: [],
          runs: [],
        })),
        cards: [],
        runs: [],
      };
      world.snapshot = {
        ...world.snapshot,
        generatedAt: new Date().toISOString(),
        projects: [...world.snapshot.projects, project],
        af: {
          ...projection,
          projects: [
            ...projection.projects,
            {
              id: project.id,
              path,
              kit: { ...kit, differs_from_machine: false },
              cards: [],
              runs: [],
            },
          ],
        },
      };
      world.emitDomain({ type: "project.created", sessionId: null, payload: { project } });
      return later(
        {
          code: 0,
          stdout: "",
          stderr: "",
          timedOut: false,
          registration: { project: { id: project.id, path }, added: true, kit },
        },
        180,
      );
    },
    async createProject(input) {
      const { source } = input;
      const path =
        source.type === "local" ? source.path : (source.path ?? mockClonePath(source.url));
      const project = mockProjectAtPath(world, path, input.name);
      world.addedProjects.set(path, project);
      world.emitDomain({ type: "project.created", sessionId: null, payload: { project } });
      return later(
        {
          project,
          detected: {
            isGitRepo: true,
            gitRoot: path,
            remoteUrl: null,
            github: null,
            defaultBranch: "main",
            currentBranch: "main",
            packageManager: "pnpm" as const,
            suggestedSetupCommands: ["pnpm install"],
          },
        },
        400,
      );
    },

    async executionBackends({ projectId } = {}) {
      return later({ backends: mockBackends(projectId ? find(projectId) : undefined) }, 120);
    },

    async updateProject(id, patch) {
      if (patch.execution?.backend === "docker" && find(id).kind !== "github") {
        throw new ApiRequestError(400, "backend_unavailable", NOT_GITHUB);
      }
      const project = {
        ...find(id),
        ...Object.fromEntries(Object.entries(patch).filter(([, v]) => v !== undefined)),
        updatedAt: new Date().toISOString(),
      } as Project;
      world.emitDomain({ type: "project.updated", sessionId: null, payload: { project } });
      return later(project, 80);
    },

    async reorderProjects(projectIds) {
      const active = world.snapshot.projects.map((p) => p.id);
      const unique = new Set(projectIds);
      if (
        unique.size !== projectIds.length ||
        unique.size !== active.length ||
        active.some((id) => !unique.has(id))
      ) {
        throw new ApiRequestError(
          400,
          "invalid_order",
          "The order must list every active project exactly once",
        );
      }
      world.emitDomain({ type: "projects.reordered", sessionId: null, payload: { projectIds } });
      return later(world.snapshot.projects, 80);
    },

    // The mock has no folders to look at: every check finds the project as it is.
    async refreshProject(id) {
      const project = find(id);
      const message =
        project.kind === "github"
          ? project.remoteWarning
            ? `This folder has no GitHub remote on origin any more; GitHub features still use ${project.github.owner}/${project.github.repo}`
            : `Connected to ${project.github.owner}/${project.github.repo}`
          : "Still no GitHub remote on origin";
      const outcome = project.remoteWarning ? "github_remote_missing" : "unchanged";
      return later({ project, outcome, changed: false, message, detected: null }, 300);
    },

    async disconnectGithub(id) {
      const current = find(id);
      if (current.kind !== "github") {
        throw new ApiRequestError(409, "not_a_github_project", `${current.name} is not on GitHub`);
      }
      const { github: _github, remoteWarning: _warning, ...rest } = current;
      const project: Project = { ...rest, kind: "local", updatedAt: new Date().toISOString() };
      world.emitDomain({ type: "project.updated", sessionId: null, payload: { project } });
      return later({ project }, 80);
    },

    async archiveProject(id) {
      const { id: projectId } = find(id);
      // As the server does: refused while a session of the project is working or about to.
      if (world.snapshot.sessions.some((s) => s.projectId === projectId && isActiveSession(s))) {
        throw new ApiRequestError(
          409,
          "project_has_active_sessions",
          "Sessions of this project are still working or waiting to start. Stop them first.",
        );
      }
      world.emitDomain({ type: "project.archived", sessionId: null, payload: { projectId } });
      return later(undefined, 80);
    },
  };
}
