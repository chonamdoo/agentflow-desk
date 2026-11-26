import type { RateLimitWindow } from "@codeden/contracts";

interface CooldownEntry {
  readonly accountId: string;
  readonly providerId: string;
  readonly untilMs: number;
  readonly untilIso: string;
}

export function isWindowExhausted(w: RateLimitWindow): boolean {
  if (w.stale) return false;
  return w.status === "limited" || (w.usedPercent !== null && w.usedPercent >= 100);
}

export function proactiveQuotaExhaustion(
  accountId: string,
  providerId: string,
  windows: readonly RateLimitWindow[],
): { readonly exhausted: boolean; readonly resetsAt: string | null } {
  const matching = windows.filter((w) =>
    w.accountId
      ? w.accountId === accountId
      : accountId === `default:${w.provider}` && w.provider === providerId,
  );
  const exhaustedWindows = matching.filter(isWindowExhausted);
  if (exhaustedWindows.length === 0) {
    return { exhausted: false, resetsAt: null };
  }
  const resets = exhaustedWindows
    .map((w) => w.resetsAt)
    .filter((r): r is string => r !== null)
    .sort();
  return {
    exhausted: true,
    resetsAt: resets[resets.length - 1] ?? null,
  };
}

export class QuotaCooldownRegistry {
  private readonly entries = new Map<string, CooldownEntry>();

  constructor(private readonly now: () => number = Date.now) {}

  markLimited(
    accountId: string,
    providerId: string,
    retryAtIso: string | null | undefined,
    fallbackCooldownMs: number,
  ): string {
    const now = this.now();
    const parsed = retryAtIso ? Date.parse(retryAtIso) : Number.NaN;
    const untilMs =
      Number.isFinite(parsed) && parsed > now ? parsed : now + Math.max(60_000, fallbackCooldownMs);
    const untilIso = new Date(untilMs).toISOString();
    this.entries.set(accountId, { accountId, providerId, untilMs, untilIso });
    return untilIso;
  }

  clear(accountId: string): void {
    this.entries.delete(accountId);
  }

  cooldownUntil(accountId: string): string | null {
    const entry = this.entries.get(accountId);
    if (!entry) return null;
    if (entry.untilMs <= this.now()) {
      this.entries.delete(accountId);
      return null;
    }
    return entry.untilIso;
  }

  isCoolingDown(accountId: string): boolean {
    return this.cooldownUntil(accountId) !== null;
  }

  earliestReset(accountIds: readonly string[]): string | null {
    const times: number[] = [];
    const now = this.now();
    for (const id of accountIds) {
      const entry = this.entries.get(id);
      if (entry && entry.untilMs > now) times.push(entry.untilMs);
    }
    if (times.length === 0) return null;
    return new Date(Math.min(...times)).toISOString();
  }
}
