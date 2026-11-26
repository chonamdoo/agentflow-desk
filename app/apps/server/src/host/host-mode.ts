import type { HostMode } from "@codeden/contracts";

const SESSION_SPAWN_PATH_RE = /^\/sessions\/[^/]+\/(?:fork|handoff|review|side-chat)$/;
const BOT_RUN_START_PATH_RE = /^\/bots\/[^/]+\/runs$/;
const BOT_ROUTINE_RUN_PATH_RE = /^\/bots\/[^/]+\/routines\/[^/]+\/run$/;
const BOT_MESSAGE_PATH_RE = /^\/bots\/[^/]+\/messages$/;
const BOT_WORKFLOW_RUN_PATH_RE = /^\/bots\/[^/]+\/workflows\/[^/]+\/run$/;
const AUTOMATION_RUN_PATH_RE = /^\/automations\/[^/]+\/run$/;

export function isBootHoldBlockedStartPath(method: string, path: string): boolean {
  if (method.toUpperCase() !== "POST") return false;
  const subPath = path.startsWith("/api/") ? path.slice(4) : path;
  if (subPath === "/sessions" || subPath === "/sessions/") return true;
  if (subPath === "/af/start") return true;
  if (SESSION_SPAWN_PATH_RE.test(subPath)) return true;
  if (BOT_RUN_START_PATH_RE.test(subPath)) return true;
  if (BOT_ROUTINE_RUN_PATH_RE.test(subPath)) return true;
  if (BOT_MESSAGE_PATH_RE.test(subPath)) return true;
  if (subPath === "/bots/workflows" || BOT_WORKFLOW_RUN_PATH_RE.test(subPath)) return true;
  if (subPath === "/bots/watches") return true;
  if (AUTOMATION_RUN_PATH_RE.test(subPath)) return true;
  return false;
}

export function isHostModeAutoTriggerBlocked(mode: HostMode | undefined): boolean {
  return mode !== undefined && mode !== "normal";
}
