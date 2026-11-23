import { createHash, randomUUID } from "node:crypto";
import { closeSync, mkdirSync, openSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { extname, join, resolve, win32 } from "node:path";
import {
  type Artifact,
  type ArtifactKind,
  type Attachment,
  type ItemOf,
  MAX_ATTACHMENT_BYTES,
  type NewEvent,
  type UserInput,
} from "@codeden/contracts";
import { and, desc, eq, type SQL } from "drizzle-orm";
import type { Db } from "../db/client";
import { rowToArtifact } from "../db/rows";
import { artifacts } from "../db/schema";
import type { EventStore } from "../events/store";
import { badRequest, notFound } from "./errors";
import { realPathOf, resolveInside } from "./files/path-guard";

const EXTENSIONS = new Map([
  ["image/png", ".png"],
  ["image/jpeg", ".jpg"],
  ["image/gif", ".gif"],
  ["image/webp", ".webp"],
  ["text/plain", ".txt"],
]);

export { MAX_ATTACHMENT_BYTES };

export interface SaveArtifactInput {
  bytes: Buffer;
  name: string;
  mediaType: string;
  kind: ArtifactKind;
  projectId?: string | null;
  sessionId?: string | null;
}

type ArtifactCreated = Extract<NewEvent, { type: "artifact.created" }>;

function artifactCreated(artifact: Artifact): ArtifactCreated {
  return { type: "artifact.created", sessionId: artifact.sessionId, payload: { artifact } };
}

/** Files under `<home>/artifacts` (§6): screenshots, uploads and full tool outputs. */
export class ArtifactService {
  constructor(
    private readonly db: Db,
    private readonly store: EventStore,
    private readonly dir: string,
  ) {}

  save(input: SaveArtifactInput): Artifact {
    const artifact = this.write(input);
    this.store.append([artifactCreated(artifact)]);
    return artifact;
  }

  private write(input: SaveArtifactInput): Artifact {
    const id = randomUUID();
    const folder = input.sessionId ?? "shared";
    const extension = input.kind === "file" ? extname(input.name) : "";
    const suffix = /^\.[a-z0-9]{1,12}$/i.test(extension)
      ? extension
      : (EXTENSIONS.get(input.mediaType) ?? "");
    const relative = `${folder}/${id}${suffix}`;
    const absolute = resolveInside(this.dir, relative);
    mkdirSync(join(this.dir, folder), { recursive: true });
    const fd = openSync(absolute, "wx");
    try {
      try {
        writeFileSync(fd, input.bytes);
      } finally {
        closeSync(fd);
      }
    } catch (error) {
      rmSync(absolute, { force: true });
      throw error;
    }
    return {
      id,
      kind: input.kind,
      name: input.name,
      mediaType: input.mediaType,
      path: relative,
      sizeBytes: input.bytes.length,
      sha256: createHash("sha256").update(input.bytes).digest("hex"),
      projectId: input.projectId ?? null,
      sessionId: input.sessionId ?? null,
      threadId: null,
      itemId: null,
      createdAt: new Date().toISOString(),
    };
  }

  /** The artifacts folder (`<home>/artifacts`). */
  get rootDir(): string {
    return this.dir;
  }

  /**
   * A session's own artifacts folder (`<home>/artifacts/<session>`): its screenshots and
   * uploads. Tools that read files a session points at accept paths in it.
   */
  sessionDir(sessionId: string): string {
    return resolveInside(this.dir, sessionId);
  }

  get(id: string): Artifact {
    const artifact = this.find(id);
    if (!artifact) throw notFound(`No artifact ${id}`, "artifact_not_found");
    return artifact;
  }

  list(filter: { sessionId?: string; projectId?: string } = {}): Artifact[] {
    const conditions: SQL[] = [];
    if (filter.sessionId) conditions.push(eq(artifacts.sessionId, filter.sessionId));
    if (filter.projectId) conditions.push(eq(artifacts.projectId, filter.projectId));
    return this.db
      .select()
      .from(artifacts)
      .where(and(...conditions))
      .orderBy(desc(artifacts.createdAt))
      .limit(500)
      .all()
      .map(rowToArtifact);
  }

  /** Absolute path of an artifact's file, guaranteed to be inside the artifacts folder. */
  filePath(artifact: Artifact): string {
    return resolveInside(this.dir, artifact.path);
  }

  /**
   * The real path of an artifact's file (symlinks, junctions and Windows short names resolved),
   * still inside the artifacts folder. Tools that publish or share an artifact check and read
   * this file, never the alias `filePath` returns.
   */
  realFilePath(artifact: Artifact): string {
    const real = realPathOf(this.filePath(artifact));
    if (!real) throw notFound(`Artifact ${artifact.id} has no file`, "artifact_file_missing");
    return real;
  }

  /**
   * The artifact stored in `file`, comparing real paths, so a symlink or junction in or above
   * the artifacts folder can't hide which artifact a file is (and so its original name). Reads
   * the file system, unlike `artifactForPath`.
   */
  artifactForFile(file: string): Artifact | undefined {
    const real = realPathOf(file);
    if (!real) return undefined;
    for (const candidate of new Set([file, real])) {
      const id = artifactIdOf(candidate);
      const artifact = id ? this.find(id) : undefined;
      if (!artifact) continue;
      const stored = realPathOf(resolve(this.dir, artifact.path));
      if (stored && comparable(stored) === comparable(real)) return artifact;
    }
    return undefined;
  }

  /**
   * Store base64 uploads as artifacts and point the attachment at the artifact, so
   * large payloads never land in the event log and stored input (queued messages, pending
   * starts, conflict records) never carries a filesystem path. `resolveAttachments` turns the
   * reference into a file path when the input is handed to the runner. Input that belongs to no
   * session yet (a conflicting start) goes to the shared folder. Shared file uploads are
   * copied into the session's readable folder when the start is retried.
   */
  externalizeAttachments(
    input: UserInput,
    owner: { sessionId: string | null; projectId: string | null },
  ): UserInput {
    const prepared = this.prepareAttachments(input, owner);
    try {
      this.store.append(prepared.events);
    } catch (error) {
      this.discardUncommitted(prepared.events);
      throw error;
    }
    return prepared.input;
  }

  /** Prepare files before the caller commits their events with the owning session. */
  prepareAttachments(
    input: UserInput,
    owner: { sessionId: string | null; projectId: string | null },
  ): { input: UserInput; events: ArtifactCreated[] } {
    const uploads = input.attachments.map((a): SaveArtifactInput | undefined => {
      if (a.source?.type === "artifact" && owner.sessionId) {
        const artifact = this.attachmentArtifact(a.source.artifactId);
        const own = artifact.sessionId === owner.sessionId;
        const shared = artifact.sessionId === null && artifact.projectId === owner.projectId;
        if (!own && !shared) {
          throw badRequest(`No artifact ${artifact.id}`, "unknown_artifact");
        }
        const path = this.realFilePath(artifact);
        if (own || a.type !== "file") return undefined;
        return {
          bytes: readFileSync(path),
          name: artifact.name,
          mediaType: artifact.mediaType,
          kind: "file",
          ...owner,
        };
      }
      if (a.source?.type !== "base64") return undefined;
      const bytes = Buffer.from(a.source.data, "base64");
      const mediaType = a.mediaType || "application/octet-stream";
      const name =
        a.type === "file"
          ? win32.basename(a.name || a.path) || "attachment"
          : (a.name ?? `pasted${EXTENSIONS.get(mediaType) ?? ""}`);
      return { bytes, name, mediaType, kind: a.type, ...owner };
    });
    if (!uploads.some(Boolean)) return { input, events: [] };
    for (const upload of uploads) {
      if (upload && upload.bytes.length > MAX_ATTACHMENT_BYTES) {
        throw badRequest("Attachment is larger than 20 MB", "attachment_too_large");
      }
    }
    const events: ArtifactCreated[] = [];
    try {
      const attachments = input.attachments.map((a, i): Attachment => {
        const upload = uploads[i];
        if (!upload) return a;
        const artifact = this.write(upload);
        events.push(artifactCreated(artifact));
        const source = { type: "artifact" as const, artifactId: artifact.id };
        return a.type === "file"
          ? { ...a, path: artifact.name, name: artifact.name, source }
          : { ...a, source };
      });
      return { input: { ...input, attachments }, events };
    } catch (error) {
      this.discardUncommitted(events);
      throw error;
    }
  }

  discardUncommitted(events: ArtifactCreated[]): void {
    for (const {
      payload: { artifact },
    } of events) {
      if (!this.find(artifact.id)) rmSync(this.filePath(artifact), { force: true });
    }
  }

  /**
   * Point stored attachments at their files when handing input to the runner.
   */
  resolveAttachments(input: UserInput, prepared: ArtifactCreated[] = []): UserInput {
    if (!input.attachments.some((a) => a.source?.type === "artifact")) return input;
    const staged = new Map(prepared.map(({ payload: { artifact } }) => [artifact.id, artifact]));
    const attachments = input.attachments.map((a): Attachment => {
      if (a.source?.type !== "artifact") return a;
      const id = a.source.artifactId;
      const path = this.filePath(staged.get(id) ?? this.attachmentArtifact(id));
      const source = { type: "path" as const, path };
      return a.type === "file" ? { ...a, path, source } : { ...a, source };
    });
    return { ...input, attachments };
  }

  private attachmentArtifact(id: string): Artifact {
    const artifact = this.find(id);
    if (!artifact) throw badRequest(`No artifact ${id}`, "unknown_artifact");
    return artifact;
  }

  /**
   * The artifact whose own file is `path`, or `undefined`. Providers echo the input they were
   * given, so a user message's attachment comes back as the resolved path (and older transcripts
   * stored it that way); this maps it back to the artifact the browser can load. Only an exact
   * match with an artifact's file inside the artifacts folder counts; nothing is read from disk.
   */
  artifactForPath(path: string): Artifact | undefined {
    const id = artifactIdOf(path);
    if (!id) return undefined;
    const artifact = this.find(id);
    if (!artifact) return undefined;
    const expected = resolve(this.dir, artifact.path);
    return comparable(resolve(path)) === comparable(expected) ? artifact : undefined;
  }

  private find(id: string): Artifact | undefined {
    const row = this.db.select().from(artifacts).where(eq(artifacts.id, id)).get();
    return row ? rowToArtifact(row) : undefined;
  }
}

/**
 * The transcript notice that shows a stored artifact inline (`shared_artifact`): images as a
 * picture with the caption under it, other files as a download.
 */
export function sharedArtifactNotice(
  artifact: Artifact,
  caption?: string,
  id = `share-${randomUUID()}`,
): ItemOf<"notice"> {
  return {
    id,
    kind: "notice",
    status: "completed",
    level: "info",
    code: "shared_artifact",
    message: caption ?? artifact.name,
    data: {
      artifactId: artifact.id,
      name: artifact.name,
      mediaType: artifact.mediaType,
      sizeBytes: artifact.sizeBytes,
      url: `/api/artifacts/${artifact.id}`,
    },
  };
}

const caseInsensitive = process.platform === "win32" || process.platform === "darwin";
const comparable = (p: string) => (caseInsensitive ? p.toLowerCase() : p);

/** The artifact id a stored file is named after (`<id>.<ext>`). */
const artifactIdOf = (path: string) => (path.split(/[\\/]/).pop() ?? "").replace(/\.[^.]*$/, "");
