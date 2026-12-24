import { readFileSync } from "node:fs";
import { join } from "node:path";
import { createMockClient } from "@/lib/api/mock";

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

export async function workClient() {
  const client = createMockClient();
  await client.updateSettings({ sessions: { pmWorkTasks: true } });
  return client;
}
