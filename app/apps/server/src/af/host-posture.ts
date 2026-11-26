import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { z } from "zod";

const ToolsLockSchema = z.object({ af: z.object({ version: z.string().min(1).max(64) }) });

/**
 * The pinned `af` version the phone shows when you confirm which host you are about to trust
 * (`<state>/tools.lock.json`, written by `af tools resolve`). `undefined` when unknown; nothing is
 * guessed. The execution grade is deliberately not served here: this endpoint is unauthenticated.
 */
export async function readAfVersion(
  stateRoot: () => Promise<string | null>,
): Promise<string | undefined> {
  try {
    const root = await stateRoot();
    if (!root) return undefined;
    const lock = ToolsLockSchema.safeParse(
      JSON.parse(await readFile(join(root, "tools.lock.json"), "utf8")),
    );
    return lock.success ? lock.data.af.version : undefined;
  } catch {
    return undefined;
  }
}
