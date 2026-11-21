import {
  DismissInboxRequest,
  ListInboxQuery,
  ResolveInboxRequest,
  RestoreInboxRequest,
} from "@codeden/contracts";
import { Hono } from "hono";
import { type AfLegacyRouteGuard, DEFAULT_AF_LEGACY_GUARD } from "../af/legacy-guard";
import type { AppServices } from "../services/container";
import { retryRunFailed } from "../services/inbox-retry";
import { jsonBody, queryOf } from "./validate";

/**
 * `/api/inbox`: list, counts, resolve in place, retry a failed run, bulk dismiss and its undo
 * (§11.1).
 */
export function inboxRoutes(s: AppServices, guard?: AfLegacyRouteGuard) {
  const afGuard = guard ?? s.afLegacyGuard ?? DEFAULT_AF_LEGACY_GUARD;
  return new Hono()
    .get("/", queryOf(ListInboxQuery), (c) => c.json(s.inbox.list(c.req.valid("query"))))
    .get("/counts", (c) => c.json(s.inbox.counts()))
    .post("/dismiss", jsonBody(DismissInboxRequest), (c) => {
      const { ids, filter, note } = c.req.valid("json");
      if (ids) {
        const { nonAfIds, skippedAfIds } = afGuard.partitionInboxIds(ids);
        if (nonAfIds.length === 0) {
          return c.json({
            dismissed: 0,
            ids: [],
            kept: 0,
            ...(skippedAfIds.length > 0 ? { skippedAfIds } : {}),
          });
        }
        const res = s.inbox.dismissMany({ ids: nonAfIds }, note);
        return c.json(skippedAfIds.length > 0 ? { ...res, skippedAfIds } : res);
      }
      const nextFilter = filter ?? {};
      const skippedAfIds = afGuard.afInboxIdsForFilter(nextFilter);
      const res = s.inbox.dismissMany({ filter: nextFilter }, note);
      return c.json(skippedAfIds.length > 0 ? { ...res, skippedAfIds } : res);
    })
    .post("/restore", jsonBody(RestoreInboxRequest), (c) => {
      const { nonAfIds, skippedAfIds } = afGuard.partitionInboxIds(c.req.valid("json").ids);
      if (nonAfIds.length === 0) {
        return c.json({
          restored: 0,
          ids: [],
          ...(skippedAfIds.length > 0 ? { skippedAfIds } : {}),
        });
      }
      const res = s.inbox.restoreMany(nonAfIds);
      return c.json(skippedAfIds.length > 0 ? { ...res, skippedAfIds } : res);
    })
    .get("/:id", (c) => c.json(s.inbox.get(c.req.param("id"))))
    .post("/:id/resolve", jsonBody(ResolveInboxRequest), async (c) => {
      const id = c.req.param("id");
      afGuard.assertInboxActionAllowed(id, "resolve");
      return c.json(await s.inbox.resolve(id, c.req.valid("json")));
    })
    .post("/:id/retry", async (c) => {
      const id = c.req.param("id");
      afGuard.assertInboxActionAllowed(id, "retry");
      const item = await retryRunFailed(
        {
          inbox: s.inbox,
          repo: s.sessionRepo,
          sessions: s.sessions,
          runnable: (provider) => s.factory.providerRunnableNow(provider),
        },
        id,
      );
      return c.json({ item });
    });
}
