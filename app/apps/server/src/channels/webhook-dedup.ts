import { WebhookIngressError } from "./webhook-crypto";

export function requireIntOption(
  value: number | undefined,
  defaultValue: number,
  minValue: number,
  name: string,
): number {
  const resolved = value === undefined ? defaultValue : value;
  if (typeof resolved !== "number" || !Number.isInteger(resolved) || resolved < minValue) {
    throw new WebhookIngressError(
      400,
      "invalid_webhook_config",
      `Webhook option ${name} must be an integer >= ${minValue}`,
    );
  }
  return resolved;
}

export function normalizeStringListOption(
  items: readonly string[] | undefined,
  name: string,
): readonly string[] | undefined {
  if (items === undefined) return undefined;
  if (!Array.isArray(items)) {
    throw new WebhookIngressError(
      400,
      "invalid_webhook_config",
      `Webhook option ${name} must be an array of non-empty strings`,
    );
  }
  const normalized: string[] = [];
  for (const item of items) {
    if (typeof item !== "string" || item.trim().length === 0) {
      throw new WebhookIngressError(
        400,
        "invalid_webhook_config",
        `Webhook option ${name} must contain only non-empty strings`,
      );
    }
    normalized.push(item.trim().toLowerCase());
  }
  return Object.freeze(normalized);
}

export class WebhookDeliveryDeduplicator {
  private readonly seenDeliveries = new Map<string, number>();
  private readonly inFlightDeliveries = new Set<string>();

  constructor(
    private readonly dedupTtlMs: number,
    private readonly maxSeenDeliveries: number,
  ) {}

  checkState(dedupKey: string, nowMs: number): "fresh" | "completed" | "in_flight" {
    this.pruneExpired(nowMs);
    if (this.inFlightDeliveries.has(dedupKey)) return "in_flight";
    const existingExpiry = this.seenDeliveries.get(dedupKey);
    if (existingExpiry !== undefined && nowMs < existingExpiry) return "completed";
    return "fresh";
  }

  reserveInFlight(dedupKey: string, nowMs: number): void {
    this.pruneExpired(nowMs);
    if (this.seenDeliveries.size + this.inFlightDeliveries.size >= this.maxSeenDeliveries) {
      throw new WebhookIngressError(
        429,
        "webhook_dedup_capacity_exceeded",
        "Signed webhook deduplication window is at capacity",
      );
    }
    this.inFlightDeliveries.add(dedupKey);
  }

  releaseInFlight(dedupKey: string): void {
    this.inFlightDeliveries.delete(dedupKey);
  }

  commit(dedupKey: string, nowMs: number): void {
    this.pruneExpired(nowMs);
    this.inFlightDeliveries.delete(dedupKey);
    if (
      !this.seenDeliveries.has(dedupKey) &&
      this.seenDeliveries.size + this.inFlightDeliveries.size >= this.maxSeenDeliveries
    ) {
      throw new WebhookIngressError(
        429,
        "webhook_dedup_capacity_exceeded",
        "Signed webhook deduplication window is at capacity",
      );
    }
    this.seenDeliveries.set(dedupKey, nowMs + this.dedupTtlMs);
  }

  private pruneExpired(nowMs: number): void {
    for (const [key, expiresAtMs] of this.seenDeliveries.entries()) {
      if (nowMs >= expiresAtMs) {
        this.seenDeliveries.delete(key);
      }
    }
  }
}
