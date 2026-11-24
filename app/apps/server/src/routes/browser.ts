import {
  BrowserDevServerRequest,
  BrowserHistoryRequest,
  BrowserNavigateRequest,
  BrowserNewTabRequest,
  BrowserOpenRequest,
  BrowserViewportRequest,
  type DevServersResponse,
} from "@codeden/contracts";
import { Hono } from "hono";
import { z } from "zod";
import { ComputerBrowserStepSchema } from "../mcp/tools/computer-commit-gate";
import { isRemoteRequest } from "../security";
import {
  assertDestinationAllowed,
  DEFAULT_RESERVED_PORTS,
  SsrfBlockedError,
} from "../security/ssrf-policy";
import type { AppServices } from "../services/container";
import { forbidden, notFound } from "../services/errors";
import { jsonBody, queryOf } from "./validate";

export interface SessionBrowserRouteOptions {
  readonly reservedPorts?: () => readonly number[];
}

const BrowserCommitApprovalRequest = z
  .object({
    step: ComputerBrowserStepSchema,
    runId: z.string().min(1).max(160).nullable().optional(),
  })
  .strict();

const BrowserCommitDecisionRequest = z
  .object({
    confirmedHuman: z.literal(true),
  })
  .strict();

function normalizeBrowserCandidateUrl(rawUrl: string): string {
  const trimmed = rawUrl.trim();
  if (/^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(trimmed)) return trimmed;
  return `http://${trimmed}`;
}

async function assertPanelBrowserUrlAllowed(
  rawUrl: string | undefined,
  extraReservedPorts?: readonly number[],
): Promise<string | undefined> {
  if (rawUrl === undefined || rawUrl.trim().length === 0) return rawUrl;
  const validated = await assertDestinationAllowed(normalizeBrowserCandidateUrl(rawUrl), {
    allowLoopbackNonReserved: true,
    reservedPorts: extraReservedPorts,
  });
  return validated.url.toString();
}

function assertLocalHumanBrowserApprover(c: {
  req: { header: (name: string) => string | undefined };
}): void {
  if (
    isRemoteRequest(c as never) ||
    c.req.header("x-studio-actor-kind")?.trim().toLowerCase() === "bot"
  ) {
    throw forbidden(
      "Browser commit approval decisions require a local human session",
      "human_approval_required",
    );
  }
}

/**
 * Session browser routes under `/api/sessions/:id/browser` (§12.2). The live view and human
 * input go over `/ws/browser`; these cover opening, tabs, navigation, viewport and dev servers.
 */
export function sessionBrowserRoutes(s: AppServices, opts: SessionBrowserRouteOptions = {}) {
  const b = s.browser;
  const currentReservedPorts = (): readonly number[] => opts.reservedPorts?.() ?? [];
  return new Hono()
    .post("/:id/browser/open", jsonBody(BrowserOpenRequest), async (c) => {
      const { url, native } = c.req.valid("json");
      const validatedUrl = await assertPanelBrowserUrlAllowed(url, currentReservedPorts());
      return c.json(await b.open(c.req.param("id"), validatedUrl, { native }));
    })
    .post("/:id/browser/close", async (c) => {
      await b.command({ name: "browser.close", sessionId: c.req.param("id") });
      return c.json({ ok: true as const });
    })
    .get("/:id/browser/tabs", async (c) => c.json(await b.tabs(c.req.param("id"))))
    .post("/:id/browser/tabs", jsonBody(BrowserNewTabRequest), async (c) => {
      const { url } = c.req.valid("json");
      const validatedUrl = await assertPanelBrowserUrlAllowed(url, currentReservedPorts());
      return c.json(
        await b.command({
          name: "browser.tabs.open",
          sessionId: c.req.param("id"),
          url: validatedUrl,
        }),
      );
    })
    .delete("/:id/browser/tabs/:tabId", async (c) => {
      const { id, tabId } = c.req.param();
      await b.command({ name: "browser.tabs.close", sessionId: id, tabId });
      return c.json({ ok: true as const });
    })
    .post("/:id/browser/tabs/:tabId/activate", async (c) => {
      const { id, tabId } = c.req.param();
      await b.command({ name: "browser.tabs.activate", sessionId: id, tabId });
      return c.json({ ok: true as const });
    })
    .post("/:id/browser/navigate", jsonBody(BrowserNavigateRequest), async (c) => {
      const { url, tabId } = c.req.valid("json");
      const validatedUrl = await assertPanelBrowserUrlAllowed(url, currentReservedPorts());
      return c.json(await b.navigate(c.req.param("id"), validatedUrl ?? url, tabId));
    })
    .post("/:id/browser/history", jsonBody(BrowserHistoryRequest), async (c) => {
      const { action, tabId } = c.req.valid("json");
      return c.json(
        await b.command({ name: "browser.history", sessionId: c.req.param("id"), action, tabId }),
      );
    })
    .post("/:id/browser/viewport", jsonBody(BrowserViewportRequest), async (c) => {
      const { width, height } = c.req.valid("json");
      await b.command({ name: "browser.viewport", sessionId: c.req.param("id"), width, height });
      return c.json({ ok: true as const });
    })
    .post("/:id/browser/dev-server", jsonBody(BrowserDevServerRequest), async (c) => {
      const { port, path } = c.req.valid("json");
      if (DEFAULT_RESERVED_PORTS.has(port) || currentReservedPorts().includes(port)) {
        throw new SsrfBlockedError("reserved_port");
      }
      return c.json(
        await b.command({ name: "browser.devServer", sessionId: c.req.param("id"), port, path }),
      );
    })
    .post("/:id/browser/approvals", jsonBody(BrowserCommitApprovalRequest), async (c) => {
      const sessionId = c.req.param("id");
      const { step, runId } = c.req.valid("json");
      await assertDestinationAllowed(step.url, { reservedPorts: currentReservedPorts() });
      const record = s.computerCommitGate.requestApproval(step, { sessionId, runId });
      return c.json({ approval: record }, 201);
    })
    .get("/:id/browser/approvals/:approvalId", (c) => {
      const record = s.computerCommitGate.get(c.req.param("approvalId"));
      if (!record || record.sessionId !== c.req.param("id")) {
        throw notFound("Browser commit approval not found", "approval_not_found");
      }
      return c.json({ approval: record });
    })
    .post(
      "/:id/browser/approvals/:approvalId/approve",
      jsonBody(BrowserCommitDecisionRequest),
      (c) => {
        assertLocalHumanBrowserApprover(c);
        const existing = s.computerCommitGate.get(c.req.param("approvalId"));
        if (!existing || existing.sessionId !== c.req.param("id")) {
          throw notFound("Browser commit approval not found", "approval_not_found");
        }
        const approved = s.computerCommitGate.approve(existing.approvalId);
        return c.json({ approval: approved.record, approvalToken: approved.approvalToken });
      },
    )
    .post("/:id/browser/approvals/:approvalId/deny", (c) => {
      assertLocalHumanBrowserApprover(c);
      const existing = s.computerCommitGate.get(c.req.param("approvalId"));
      if (!existing || existing.sessionId !== c.req.param("id")) {
        throw notFound("Browser commit approval not found", "approval_not_found");
      }
      const denied = s.computerCommitGate.deny(existing.approvalId);
      return c.json({ approval: denied });
    });
}

const ProbeQuery = z.object({
  /** Comma-separated ports to probe in addition to the runner's own child processes. */
  probe: z
    .string()
    .regex(/^\d{1,5}(,\d{1,5})*$/)
    .optional(),
});

/** `/api/browser`: dev-server discovery for the panel's one-click open. */
export function browserRoutes(s: AppServices) {
  return new Hono().get("/dev-servers", queryOf(ProbeQuery), async (c) => {
    const raw = c.req.valid("query").probe;
    const probe = raw
      ?.split(",")
      .map(Number)
      .filter((p) => p >= 1 && p <= 65535);
    const body: DevServersResponse = { servers: await s.browser.devServers(probe) };
    return c.json(body);
  });
}
