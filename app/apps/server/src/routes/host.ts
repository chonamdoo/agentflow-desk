import type { HostResumeResponse, HostStatusResponse } from "@codeden/contracts";
import { type Context, Hono } from "hono";
import { getRequestMobileSession } from "../network/ingress";
import { isRemoteRequest } from "../security";
import { errorResponse } from "./validate";

export type HostRouteActorKind = "desktop_owner" | "mobile_owner" | "mobile_readonly";

export interface HostRouteActor {
  readonly kind: HostRouteActorKind;
  readonly id: string;
}

export interface HostRoutesDeps {
  readonly getStatus: () => HostStatusResponse;
  readonly resume: () => Promise<HostResumeResponse>;
  readonly resolveActor?: (c: Context) => HostRouteActor | "denied_scope" | undefined;
  readonly log?: (message: string) => void;
}

function defaultResolveHostActor(c: Context): HostRouteActor | "denied_scope" | undefined {
  const mobile = getRequestMobileSession(c.req.raw);
  if (mobile) {
    if (mobile.scope === "mobile:standard") {
      return { kind: "mobile_owner", id: mobile.id ?? "mobile-human" };
    }
    if (mobile.scope === "mobile:readonly") {
      return { kind: "mobile_readonly", id: mobile.id ?? "mobile-readonly" };
    }
    if (mobile.scope === "desktop:attach") {
      return { kind: "desktop_owner", id: mobile.id ?? "desktop-attach" };
    }
    return "denied_scope";
  }
  if (isRemoteRequest(c)) return undefined;
  return { kind: "desktop_owner", id: "local-human" };
}

export function createHostRoutes(deps: HostRoutesDeps) {
  const resolveActor = deps.resolveActor ?? defaultResolveHostActor;

  const requireReadActor = (c: Context): HostRouteActor | Response => {
    const actor = resolveActor(c);
    if (!actor) {
      return c.json({ error: { code: "unauthorized", message: "Authentication required" } }, 401);
    }
    if (actor === "denied_scope") {
      return c.json(
        {
          error: {
            code: "mobile_scope_denied",
            message: "Session scope is not allowed on /api/host",
          },
        },
        403,
      );
    }
    return actor;
  };

  const requireOwnerActor = (c: Context): HostRouteActor | Response => {
    const actor = requireReadActor(c);
    if (actor instanceof Response) return actor;
    if (actor.kind === "mobile_readonly") {
      return c.json(
        {
          error: {
            code: "mobile_scope_denied",
            message: "Read-only mobile session cannot resume the host",
          },
        },
        403,
      );
    }
    return actor;
  };

  return new Hono()
    .onError((error, c) => errorResponse(error, c, deps.log))
    .get("/status", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      return c.json(deps.getStatus());
    })
    .post("/resume", async (c) => {
      const actor = requireOwnerActor(c);
      if (actor instanceof Response) return actor;
      const status = deps.getStatus();
      if (status.mode !== "boot-hold") {
        return c.json(
          {
            error: {
              code: "host_resume_forbidden",
              message: `Host cannot resume from mode "${status.mode}"`,
            },
          },
          409,
        );
      }
      const resumed = await deps.resume();
      return c.json(resumed, 200);
    });
}
