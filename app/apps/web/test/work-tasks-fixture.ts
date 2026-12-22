import { readFileSync } from "node:fs";
import { join } from "node:path";

interface ServerSample {
  list: { sessionId: string; projectId: string; tasks: { id: string }[] };
  event: Record<string, unknown>;
  details: Record<string, { task: { id: string; status: string }; request: unknown }>;
}

export const serverSample = JSON.parse(
  readFileSync(
    join(import.meta.dirname, "../../../../design/fixtures/pm-work-tasks/responses.json"),
    "utf8",
  ),
) as ServerSample;
