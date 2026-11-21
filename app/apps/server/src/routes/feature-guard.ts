import type { Context, MiddlewareHandler } from "hono";
import {
  type AfdeskFeature,
  type AfdeskFlags,
  disabledFeatureBody,
  isAfdeskFeatureEnabled,
} from "../afdesk-flags";

export type DisabledHttpStatus = 404 | 409;

export function featureDisabledResponse(
  c: Context,
  feature: AfdeskFeature,
  status: DisabledHttpStatus = 404,
): Response {
  return c.json(disabledFeatureBody(feature), status);
}

export function featureGateMiddleware(
  flags: Readonly<AfdeskFlags> | undefined,
  feature: AfdeskFeature,
  status: DisabledHttpStatus = 404,
): MiddlewareHandler {
  return async (c, next) => {
    if (!isAfdeskFeatureEnabled(flags, feature)) {
      return featureDisabledResponse(c, feature, status);
    }
    return next();
  };
}
