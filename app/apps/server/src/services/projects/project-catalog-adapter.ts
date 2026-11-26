import type { ProjectionDb } from "../../af/projection-db";
import type {
  ProjectCatalogPort,
  RegisteredProjectCatalogItem,
  RegisteredProjectRootInfo,
  RegisteredProjectStatusSnapshot,
} from "../../bots/runtime/project-discovery";
import type { Db } from "../../db/client";
import type { EventStore } from "../../events/store";
import { afProjectView } from "./af-projects";
import type { ProjectService } from "./project-service";

export interface ProjectCatalogAdapterDeps {
  readonly projects: Pick<ProjectService, "list" | "get">;
  readonly db: Db;
  readonly store?: EventStore;
  readonly getProjectionDb: () => ProjectionDb | null | undefined;
}

export function createProjectCatalogPort(deps: ProjectCatalogAdapterDeps): ProjectCatalogPort {
  const buildView = () => {
    const projectionDb = deps.getProjectionDb() ?? null;
    const storedAll = deps.projects.list({ includeArchived: true });
    return {
      projectionDb,
      view: afProjectView(storedAll, projectionDb, deps.db, deps.store),
    };
  };

  return {
    isProjectionInitialized(): boolean {
      const projectionDb = deps.getProjectionDb();
      return Boolean(projectionDb?.isInitialized());
    },

    listRegisteredProjects(): readonly RegisteredProjectCatalogItem[] {
      const { view } = buildView();
      const visible = view.active ? view.list() : deps.projects.list();
      return visible.map((project) => ({
        id: project.id,
        name: project.name,
      }));
    },

    getProjectStatus(projectId: string): RegisteredProjectStatusSnapshot | null {
      const { projectionDb, view } = buildView();
      if (view.active && projectionDb) {
        const projected = projectionDb.getProjects().find((p) => p.id === projectId);
        if (!projected) return null;
        const pub = view.get(projectId);
        const cards = projectionDb.getCards(projectId);
        const runs = projectionDb.getRuns(projectId);
        const meta = projectionDb.getBoardMeta(projectId);
        const cardCounts: Record<string, number> = {};
        let waitingHuman = 0;
        for (const card of cards) {
          cardCounts[card.card_state] = (cardCounts[card.card_state] ?? 0) + 1;
          if (card.card_state === "NEEDS_YOU") {
            waitingHuman += 1;
          }
        }
        const activeRuns = runs.filter(
          (run) =>
            run.card_state !== "DONE" &&
            run.card_state !== "ABORTED" &&
            run.card_state !== "CANCELLED",
        ).length;
        const hold = meta?.control?.hold ?? null;
        return {
          id: projected.id,
          name: pub?.name ?? projected.id,
          active: true,
          cardCounts,
          totalCards: cards.length,
          activeRuns,
          waitingHuman,
          held: hold !== null,
          holdMode: hold?.mode ?? null,
        };
      }
      const local = deps.projects.list().find((p) => p.id === projectId);
      if (!local) return null;
      return {
        id: local.id,
        name: local.name,
        active: true,
        cardCounts: {},
        totalCards: 0,
        activeRuns: 0,
        waitingHuman: 0,
        held: false,
        holdMode: null,
      };
    },

    resolveProjectRoot(projectId: string): RegisteredProjectRootInfo | null {
      const { projectionDb, view } = buildView();
      if (view.active && projectionDb) {
        const projected = projectionDb.getProjects().find((p) => p.id === projectId);
        if (!projected) return null;
        const pub = view.get(projectId);
        return {
          id: projected.id,
          name: pub?.name ?? projected.id,
          rootPath: projected.path,
        };
      }
      const local = deps.projects.list().find((p) => p.id === projectId);
      if (!local) return null;
      return {
        id: local.id,
        name: local.name,
        rootPath: local.path,
      };
    },
  };
}
