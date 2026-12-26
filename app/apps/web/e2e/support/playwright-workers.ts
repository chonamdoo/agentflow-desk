export const DEFAULT_PLAYWRIGHT_WORKERS = 1;

export function resolvePlaywrightWorkers(raw: string | undefined): number {
  const trimmed = raw?.trim();
  if (!trimmed) {
    return DEFAULT_PLAYWRIGHT_WORKERS;
  }
  if (!/^[1-9]\d*$/.test(trimmed)) {
    throw new Error(`PLAYWRIGHT_WORKERS must be a positive integer, got ${JSON.stringify(raw)}`);
  }
  const parsed = Number(trimmed);
  if (!Number.isSafeInteger(parsed) || parsed < 1) {
    throw new Error(`PLAYWRIGHT_WORKERS must be a positive integer, got ${JSON.stringify(raw)}`);
  }
  return parsed;
}
