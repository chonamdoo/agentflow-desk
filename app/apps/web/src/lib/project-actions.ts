import type { Project, ProjectExecutionBackend, Snapshot } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { useMemo } from "react";
import { toast } from "sonner";
import { useClient } from "./api";
import { notStoppedCount } from "./api/work-tasks-api";
import { t } from "./i18n";
import { findOpenWork, projectWorkSources } from "./open-work";
import { moveWithinGroup, restoreOrder, withOrder, withPinned } from "./project-order";
import { snapshotKey } from "./queries";
import { leftOpenWork, type OpenWork } from "./work-tasks";

const message = (error: unknown) => (error instanceof Error ? error.message : String(error));

/** A project's own defaults for new sessions (#261); see `setSessionDefaults`. */
export type ProjectSessionDefaults =
  | Pick<Project, "defaultProvider" | "defaultModel" | "defaultEffort">
  | Pick<Project, "autonomy">;

/**
 * Pin, unpin, reorder and archive projects (§13), set their defaults for new sessions, and turn
 * `CI=true` in their agent sessions on or off (§4.2). Other than archiving, changes apply to the snapshot at once and
 * are rolled back with a toast if the server rejects them; the server's event then confirms them.
 */
export function useProjectActions() {
  const client = useClient();
  const queryClient = useQueryClient();

  return useMemo(() => {
    const projects = () => queryClient.getQueryData<Snapshot>(snapshotKey)?.projects ?? [];
    const setProjects = (change: (list: Project[]) => Project[]) =>
      queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
        s ? { ...s, projects: change(s.projects) } : s,
      );

    async function optimistic(
      change: (list: Project[]) => Project[],
      save: () => Promise<unknown>,
      failure: string,
    ): Promise<boolean> {
      const before = projects();
      setProjects(change);
      try {
        await save();
        return true;
      } catch (error) {
        setProjects((list) => restoreOrder(list, before));
        toast.error(failure, { description: message(error) });
        return false;
      }
    }

    const reorder = (projectIds: string[]) =>
      optimistic(
        (list) => withOrder(list, projectIds),
        () => client.reorderProjects(projectIds),
        "Couldn't save the project order",
      );

    return {
      setPinned: (project: Project, pinned: boolean) =>
        optimistic(
          (list) => withPinned(list, project.id, pinned),
          () => client.updateProject(project.id, { pinned }),
          pinned ? `Couldn't pin ${project.name}` : `Couldn't unpin ${project.name}`,
        ),
      /**
       * The project's defaults for new sessions: provider, model and effort (set together, since
       * a model id belongs to its provider) and permissions. Null falls back to Settings.
       */
      setSessionDefaults: async (project: Project, patch: ProjectSessionDefaults) => {
        const set = (
          value: Partial<
            Pick<Project, "defaultProvider" | "defaultModel" | "defaultEffort" | "autonomy">
          >,
        ) => setProjects((list) => list.map((p) => (p.id === project.id ? { ...p, ...value } : p)));
        set(patch);
        try {
          await client.updateProject(project.id, patch);
          return true;
        } catch (error) {
          const { defaultProvider, defaultModel, defaultEffort, autonomy } = project;
          set({ defaultProvider, defaultModel, defaultEffort, autonomy });
          toast.error(`Couldn't change ${project.name}'s session defaults`, {
            description: message(error),
          });
          return false;
        }
      },
      setAgentCiEnv: async (project: Project, agentCiEnv: boolean) => {
        const set = (value: boolean) =>
          setProjects((list) =>
            list.map((p) => (p.id === project.id ? { ...p, agentCiEnv: value } : p)),
          );
        set(agentCiEnv);
        try {
          await client.updateProject(project.id, { agentCiEnv });
          return true;
        } catch (error) {
          set(project.agentCiEnv);
          toast.error(`Couldn't change ${project.name}'s agent environment`, {
            description: message(error),
          });
          return false;
        }
      },
      /** Where the project's new agent sessions run (`Project.execution`); refused with a toast. */
      setExecutionBackend: async (project: Project, backend: ProjectExecutionBackend) => {
        const set = (value: ProjectExecutionBackend) =>
          setProjects((list) =>
            list.map((p) => (p.id === project.id ? { ...p, execution: { backend: value } } : p)),
          );
        set(backend);
        try {
          await client.updateProject(project.id, { execution: { backend } });
          return true;
        } catch (error) {
          set(project.execution?.backend ?? "local");
          toast.error(`Couldn't change where ${project.name}'s sessions run`, {
            description: message(error),
          });
          return false;
        }
      },
      openWork: (project: Project) =>
        findOpenWork(
          client.workTasks,
          projectWorkSources(
            queryClient.getQueryData<Snapshot>(snapshotKey)?.sessions ?? [],
            project.id,
            { includeArchived: true },
          ),
        ),
      /**
       * Remove a project from AgentFlow without deleting local folder files: `af`-registered
       * projects go through `POST /api/af/project-remove`, legacy projects through
       * `DELETE /api/projects/:id`. Adding its folder again restores it.
       */
      archive: async (
        project: Project,
        opts?: { isAfProject?: boolean; stopping?: OpenWork },
      ): Promise<{ removed: boolean; openWork?: OpenWork }> => {
        const snapshot = queryClient.getQueryData<Snapshot>(snapshotKey);
        const isAfProject =
          opts?.isAfProject ?? Boolean(snapshot?.af?.projects.some((p) => p.id === project.id));
        const choice = opts?.stopping ? { workTasks: "stop" as const } : undefined;
        try {
          if (isAfProject) {
            await client.afOp("project-remove", { id: project.id, ...choice });
          } else {
            await (choice
              ? client.archiveProject(project.id, choice)
              : client.archiveProject(project.id));
          }
        } catch (error) {
          const left = notStoppedCount(error);
          if (opts?.stopping && left !== null) {
            return { removed: false, openWork: leftOpenWork(opts.stopping, left) };
          }
          toast.error(`${project.name} 프로젝트를 삭제하지 못했습니다`, {
            description: message(error),
          });
          return { removed: false };
        }
        queryClient.setQueryData<Snapshot>(snapshotKey, (s) => {
          if (!s) return s;
          return {
            ...s,
            projects: s.projects.filter((p) => p.id !== project.id),
            ...(s.af
              ? {
                  af: {
                    ...s.af,
                    projects: s.af.projects.filter((p) => p.id !== project.id),
                  },
                }
              : {}),
          };
        });
        await queryClient.invalidateQueries({ queryKey: snapshotKey });
        if (opts?.stopping) {
          toast.success(t("work.projectRemoved"), {
            description:
              opts.stopping.tasks.length > 0
                ? t("work.projectStopped", { count: opts.stopping.tasks.length })
                : undefined,
          });
          return { removed: true };
        }
        toast.success(`${project.name} 프로젝트가 목록에서 제거되었습니다`, {
          description: "로컬 폴더 파일은 삭제되지 않았으며, 같은 폴더를 다시 추가할 수 있습니다.",
        });
        return { removed: true };
      },
      reorder,
      /** Move a project to position `to` within its group (pinned or not). */
      moveTo: async (projectId: string, to: number) => {
        const ids = moveWithinGroup(projects(), projectId, to);
        return ids ? reorder(ids) : false;
      },
    };
  }, [client, queryClient]);
}
