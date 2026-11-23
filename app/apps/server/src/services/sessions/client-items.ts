import type {
  AgentEvent,
  Attachment,
  ItemRecord,
  RawEventEnvelope,
  UserInput,
} from "@codeden/contracts";
import { previewRecord } from "./preview";

/** Finds the artifact behind a file path (`ArtifactService.artifactForPath`). */
export interface ArtifactLookup {
  artifactForPath(path: string): { id: string; name: string } | undefined;
}

/** The last segment of a path, whichever separator it uses. */
const fileName = (path: string) => path.split(/[\\/]/).pop() || "image";

/**
 * Input as the browser sees it. Providers echo resolved paths back. A path into the artifacts
 * folder becomes an artifact reference the UI can load from `/api/artifacts/:id`. Other
 * image paths keep only the file name, and workspace file references keep their path.
 */
export function clientInput(input: UserInput, artifacts: ArtifactLookup): UserInput {
  const attachments = input.attachments.map((a): Attachment => {
    if (a.type === "file") {
      if (a.source?.type === "artifact" || a.source?.type === "base64") return a;
      const artifact = artifacts.artifactForPath(a.path);
      return artifact
        ? { ...a, path: artifact.name, source: { type: "artifact", artifactId: artifact.id } }
        : a;
    }
    if (a.source.type !== "path") return a;
    const artifact = artifacts.artifactForPath(a.source.path);
    if (artifact) return { ...a, source: { type: "artifact" as const, artifactId: artifact.id } };
    return { ...a, source: { type: "path" as const, path: fileName(a.source.path) } };
  });
  return attachments.some((a, i) => a !== input.attachments[i]) ? { ...input, attachments } : input;
}

/** An item record as served to the browser: large outputs previewed, attachments mapped. */
export function clientItemRecord(record: ItemRecord, artifacts: ArtifactLookup): ItemRecord {
  const previewed = previewRecord(record);
  const { item } = previewed;
  if (item.kind !== "user_message") return previewed;
  const input = clientInput(item.input, artifacts);
  return input === item.input ? previewed : { ...previewed, item: { ...item, input } };
}

/** A stored event as streamed to the browser: agent items carry mapped attachments too. */
export function clientEvent(event: RawEventEnvelope, artifacts: ArtifactLookup): RawEventEnvelope {
  if (
    event.type !== "agent.item.started" &&
    event.type !== "agent.item.updated" &&
    event.type !== "agent.item.completed"
  ) {
    return event;
  }
  const payload = event.payload as AgentEvent;
  if (!("item" in payload) || payload.item.kind !== "user_message") return event;
  const { item } = payload;
  const input = clientInput(item.input, artifacts);
  if (input === item.input) return event;
  return {
    ...event,
    payload: { ...payload, item: { ...item, input } },
  };
}
