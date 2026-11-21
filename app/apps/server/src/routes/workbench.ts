import {
  DiffScope,
  GitCommitRequest,
  GitPushRequest,
  RestoreFilesRequest,
  SpeechSummaryRequest,
} from "@codeden/contracts";
import { Hono } from "hono";
import { type AfLegacyRouteGuard, DEFAULT_AF_LEGACY_GUARD } from "../af/legacy-guard";
import type { AppServices } from "../services/container";
import { jsonBody } from "./validate";

/**
 * Per-session workbench routes under `/api/sessions/:id` (§9, §12.3): checkpoints, turn and
 * session diffs, file restore, and git status/commit/push for the session's worktree.
 */
export function workbenchRoutes(s: AppServices, guard?: AfLegacyRouteGuard) {
  const afGuard = guard ?? s.afLegacyGuard ?? DEFAULT_AF_LEGACY_GUARD;
  return new Hono()
    .get("/:id/checkpoints", (c) =>
      c.json({ checkpoints: s.workbench.checkpoints(c.req.param("id")) }),
    )
    .post("/:id/diff", jsonBody(DiffScope), async (c) =>
      c.json(await s.workbench.diff(c.req.param("id"), c.req.valid("json"))),
    )
    .post("/:id/restore", jsonBody(RestoreFilesRequest), async (c) => {
      const id = c.req.param("id");
      afGuard.assertNotAfSession(s.sessionRepo.get(id), "restore");
      return c.json(await s.workbench.restore(id, c.req.valid("json")));
    })
    .get("/:id/git/status", async (c) => c.json(await s.workbench.status(c.req.param("id"))))
    .post("/:id/git/commit", jsonBody(GitCommitRequest), async (c) => {
      const id = c.req.param("id");
      afGuard.assertNotAfSession(s.sessionRepo.get(id), "commit");
      return c.json(await s.workbench.commit(id, c.req.valid("json")));
    })
    .post("/:id/git/push", jsonBody(GitPushRequest), async (c) => {
      const id = c.req.param("id");
      afGuard.assertNotAfSession(s.sessionRepo.get(id), "push");
      return c.json(await s.workbench.push(id, c.req.valid("json")));
    });
}

/** `/api/utility`: utility-model jobs the UI asks for (§7.4). */
export function utilityRoutes(s: AppServices) {
  return new Hono().post("/speech-summary", jsonBody(SpeechSummaryRequest), async (c) =>
    c.json(await s.utility.speechSummary(c.req.valid("json").text)),
  );
}
