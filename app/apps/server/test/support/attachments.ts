import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { UserInput } from "@codeden/contracts";
import { openDatabase } from "../../src/db/client";
import { EventStore } from "../../src/events/store";
import { ArtifactService } from "../../src/services/artifacts";
import { sampleSession } from "../helpers";
import { removeTree } from "./remove-tree";

export function createAttachmentFixture() {
  const dir = mkdtempSync(join(tmpdir(), "codeden-attach-"));
  const artifactsDir = join(dir, "artifacts");
  const database = openDatabase(join(dir, "codeden.db"));
  const store = new EventStore(database.db);
  store.append([{ type: "session.created", sessionId: "s1", payload: { session: sampleSession } }]);
  const artifacts = new ArtifactService(database.db, store, artifactsDir);
  return {
    dir,
    artifactsDir,
    database,
    store,
    artifacts,
    async close() {
      database.close();
      await removeTree(dir);
    },
  };
}

export const PNG_B64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

export const pasted: UserInput = {
  text: "look at this",
  attachments: [
    {
      type: "image",
      mediaType: "image/png",
      name: "image.png",
      source: { type: "base64", data: PNG_B64 },
    },
    { type: "file", path: "src/app.ts", name: "app.ts" },
  ],
};
export const owner = { sessionId: "s1", projectId: null };
export const markdown = "# Notes\n\nShip the fix.\n";
export const uploaded: UserInput = {
  text: "Read the notes",
  attachments: [
    {
      type: "file",
      name: "notes.md",
      path: "C:\\Users\\person\\notes.md",
      mediaType: "text/markdown",
      source: { type: "base64", data: Buffer.from(markdown).toString("base64") },
    },
    { type: "file", name: "README.md", path: "docs/README.md" },
  ],
};
