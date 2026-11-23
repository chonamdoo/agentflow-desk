import { EventEnvelope, type RawEventEnvelope } from "@codeden/contracts";
import { readProjectRekeyMap } from "../events/project-rekey";
import type { AppServices } from "../services/container";
import { afProjectView } from "../services/projects/af-projects";
import type { ProjectionDb } from "./projection-db";

export function presentAfDomainEvents(
  events: RawEventEnvelope[],
  projectionDb: ProjectionDb | null,
  services: Pick<AppServices, "db" | "store"> & { projects: Pick<AppServices["projects"], "list"> },
): RawEventEnvelope[] {
  const rekeyMap = readProjectRekeyMap(services.db);
  if (!projectionDb?.isInitialized() && rekeyMap.size === 0) return events;
  const projects = afProjectView(
    services.projects.list({ includeArchived: true }),
    projectionDb,
    services.db,
    services.store,
  );
  return events.map((event) => {
    if (
      event.type !== "session.created" &&
      event.type !== "session.updated" &&
      event.type !== "project.created" &&
      event.type !== "project.updated" &&
      event.type !== "project.archived" &&
      event.type !== "inbox.created" &&
      event.type !== "inbox.updated"
    )
      return event;
    const parsed = EventEnvelope.safeParse(event);
    if (!parsed.success) return event;
    const env = parsed.data;
    if (env.type === "session.created" || env.type === "session.updated") {
      const original = env.payload.session;
      const session = projects.publicSession(original);
      const originalProjectId =
        env.type === "session.updated" && original.projectId !== session.projectId
          ? original.projectId
          : null;
      return {
        ...event,
        payload: { session, ...(originalProjectId ? { originalProjectId } : {}) },
      };
    }
    if (env.type === "project.created" || env.type === "project.updated") {
      return { ...event, payload: { project: projects.publicProject(env.payload.project) } };
    }
    if (env.type === "project.archived") {
      return {
        ...event,
        payload: { projectId: projects.publicId(env.payload.projectId) },
      };
    }
    if (env.type === "inbox.created" || env.type === "inbox.updated") {
      const projectId =
        env.payload.item.projectId !== null ? projects.publicId(env.payload.item.projectId) : null;
      if (projectId === env.payload.item.projectId) return event;
      return {
        ...event,
        payload: { item: { ...env.payload.item, projectId } },
      };
    }
    return event;
  });
}
