import { UsageQuery, UsageSettings } from "@codeden/contracts";
import { Hono } from "hono";
import { z } from "zod";
import type { AppServices } from "../services/container";
import {
  aggregateUsageBreakdown,
  ChurnDetectionOptionsSchema,
  UsageBreakdownEventSchema,
  UsageGroupBySchema,
} from "../services/usage-breakdown";
import { jsonBody, queryOf } from "./validate";

const UsageBreakdownRequest = z
  .object({
    groupBy: UsageGroupBySchema,
    events: z.array(UsageBreakdownEventSchema).max(10_000),
    labels: z.record(z.string(), z.string()).optional(),
    unassignedLabel: z.string().min(1).max(120).optional(),
    deduplicateByEventId: z.boolean().optional(),
    churn: ChurnDetectionOptionsSchema.omit({ deduplicateByEventId: true }).partial().optional(),
  })
  .strict();

/**
 * `/api/usage` (§12.6): report for a range, CSV export, per-session and per-project spend,
 * rate-limit windows, budgets and the editable price table.
 */
export function usageRoutes(s: AppServices) {
  return new Hono()
    .get("/report", queryOf(UsageQuery), async (c) =>
      c.json(await s.usage.report(c.req.valid("query"))),
    )
    .post("/breakdown", jsonBody(UsageBreakdownRequest), (c) => {
      const req = c.req.valid("json");
      return c.json(
        aggregateUsageBreakdown(req.events, {
          groupBy: req.groupBy,
          labels: req.labels,
          unassignedLabel: req.unassignedLabel,
          deduplicateByEventId: req.deduplicateByEventId,
          churn: req.churn,
        }),
      );
    })
    .get("/export.csv", queryOf(UsageQuery), (c) => {
      const q = c.req.valid("query");
      return c.body(s.usage.csv(q), 200, {
        "content-type": "text/csv; charset=utf-8",
        "content-disposition": `attachment; filename="agentflow-usage-${q.from}-to-${q.to}.csv"`,
      });
    })
    .get("/sessions/:id", async (c) => c.json(await s.usage.sessionUsage(c.req.param("id"))))
    .get("/projects/:id", async (c) => c.json(await s.usage.projectSpend(c.req.param("id"))))
    .get("/limits", async (c) => c.json(await s.usage.limits()))
    .get("/budgets", (c) => c.json(s.usage.budgets()))
    .get("/settings", (c) => c.json(s.usage.settingsResponse()))
    .put("/settings", jsonBody(UsageSettings), (c) =>
      c.json(s.usage.saveSettings(c.req.valid("json"))),
    );
}
