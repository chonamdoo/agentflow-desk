import {
  DismissInboxRequest,
  ListInboxQuery,
  ResolveInboxRequest,
  RestoreInboxRequest,
} from "@codeden/contracts";
import { Hono } from "hono";
import {
  type AfInboxComputeOptions,
  getMergedInboxCounts,
  getMergedInboxItem,
  isAfInboxId,
  listMergedInbox,
} from "../af/inbox";
import { type AfLegacyRouteGuard, DEFAULT_AF_LEGACY_GUARD } from "../af/legacy-guard";
import type { ProjectionDb } from "../af/projection-db";
import type { AppServices } from "../services/container";
import { notFound } from "../services/errors";
import { retryRunFailed } from "../services/inbox-retry";
import { jsonBody, queryOf } from "./validate";

export interface InboxRouteOptions {
  readonly projectionDb?: ProjectionDb | (() => ProjectionDb | null | undefined);
  readonly computeOptions?: AfInboxComputeOptions;
}

export function inboxRoutes(
  s: AppServices,
  guardOrOpts?: AfLegacyRouteGuard | InboxRouteOptions,
  opts?: InboxRouteOptions,
) {
  const afGuard =
    guardOrOpts && "assertInboxActionAllowed" in guardOrOpts
      ? guardOrOpts
      : (s.afLegacyGuard ?? DEFAULT_AF_LEGACY_GUARD);

  const options =
    opts ??
    (guardOrOpts && !("assertInboxActionAllowed" in guardOrOpts)
      ? (guardOrOpts as InboxRouteOptions)
      : undefined);
  const projectionDb = options?.projectionDb ?? s.afRuntime?.projectionDb;
  const computeOptions = {
    attachLoop: s.afRuntime?.attachLoop,
    progressLoop: s.afRuntime?.progressLoop,
    conflictTracker: s.afRuntime?.conflictTracker,
    ...options?.computeOptions,
  };

  return new Hono()
    .get("/", queryOf(ListInboxQuery), (c) =>
      c.json(listMergedInbox(s, c.req.valid("query"), projectionDb, computeOptions)),
    )
    .get("/counts", (c) => c.json(getMergedInboxCounts(s, projectionDb, computeOptions)))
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
    .get("/:id", (c) => {
      const id = c.req.param("id");
      if (!isAfInboxId(id)) {
        return c.json(s.inbox.get(id));
      }
      const item = getMergedInboxItem(s, id, projectionDb, computeOptions);
      if (!item) {
        throw notFound(`No inbox item ${id}`, "inbox_not_found");
      }
      return c.json(item);
    })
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
