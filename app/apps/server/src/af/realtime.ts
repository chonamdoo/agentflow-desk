import { EventEnvelope, type RawEventEnvelope } from "@codeden/contracts";
import type { AppServices } from "../services/container";
import { afProjectView } from "../services/projects/af-projects";
import type { ProjectionDb } from "./projection-db";

export function presentAfDomainEvents(
  events: RawEventEnvelope[],
  projectionDb: ProjectionDb | null,
  services: AppServices,
): RawEventEnvelope[] {
  if (!projectionDb?.isInitialized()) return events;
  const projects = afProjectView(
    services.projects.list({ includeArchived: true }),
    projectionDb,
    services.db,
  );
  return events.map((event) => {
    if (
      event.type !== "session.created" &&
      event.type !== "session.updated" &&
      event.type !== "project.created" &&
      event.type !== "project.updated"
    )
      return event;
    const parsed = EventEnvelope.safeParse(event);
    if (!parsed.success) return event;
    const env = parsed.data;
    if (env.type === "session.created" || env.type === "session.updated") {
      return {
        ...event,
        payload: { ...env.payload, session: projects.publicSession(env.payload.session) },
      };
    }
    if (env.type === "project.created" || env.type === "project.updated") {
      return { ...event, payload: { project: projects.publicProject(env.payload.project) } };
    }
    return event;
  });
}
