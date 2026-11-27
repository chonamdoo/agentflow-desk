import type { AfdeskFeature } from "../afdesk-flags";

/** HTTP status codes services may signal. */
export type ServiceStatus =
  | 400
  | 403
  | 404
  | 409
  | 413
  | 415
  | 422
  | 423
  | 500
  | 502
  | 503
  | 504
  | 507;

export interface ServiceErrorOptions extends ErrorOptions {
  readonly diagnostic?: unknown;
}

/**
 * An expected failure with a machine-readable code. Routes turn it into
 * `{ error: { code, message } }` with `status`; anything else becomes a 500.
 */
export class ServiceError extends Error {
  readonly diagnostic?: unknown;

  constructor(
    readonly status: ServiceStatus,
    readonly code: string,
    message: string,
    options?: ServiceErrorOptions,
  ) {
    super(message, options);
    this.name = "ServiceError";
    if (options?.diagnostic !== undefined) {
      this.diagnostic = options.diagnostic;
    }
  }
}

export const badRequest = (message: string, code = "bad_request") =>
  new ServiceError(400, code, message);
export const notFound = (message: string, code = "not_found") =>
  new ServiceError(404, code, message);
export const conflict = (message: string, code = "conflict") =>
  new ServiceError(409, code, message);
export const forbidden = (message: string, code = "forbidden") =>
  new ServiceError(403, code, message);
export const payloadTooLarge = (message: string, code = "payload_too_large") =>
  new ServiceError(413, code, message);
export const insufficientStorage = (message: string, code = "insufficient_storage") =>
  new ServiceError(507, code, message);

export class FeatureDisabledError extends ServiceError {
  readonly feature: AfdeskFeature;

  constructor(feature: AfdeskFeature, message: string, status: 404 | 409 = 409) {
    super(status, "feature_disabled", message);
    this.name = "FeatureDisabledError";
    this.feature = feature;
  }
}

export const featureDisabledError = (
  feature: AfdeskFeature,
  message: string,
  status: 404 | 409 = 409,
) => new FeatureDisabledError(feature, message, status);

/** Human-readable message of any thrown value. */
export function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
