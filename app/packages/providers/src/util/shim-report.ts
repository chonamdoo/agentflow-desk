import type { ShimCategory, ShimReportInput, ShimReportOutput } from "@codeden/contracts";

export const MAX_SHIM_ZERO_DAYS = 3650;

export type ShimReportErrorCode = "invalid_args" | "invalid_report_input";

export class ShimReportError extends Error {
  readonly code: ShimReportErrorCode;

  constructor(code: ShimReportErrorCode, message: string) {
    super(message);
    this.name = "ShimReportError";
    this.code = code;
  }
}

const VALID_CATEGORIES: ReadonlySet<string> = new Set<ShimCategory>([
  "mcp_shim",
  "prompt_shim",
  "provider_quirk",
  "polyfill",
]);

function daysInMonth(year: number, month: number): number {
  switch (month) {
    case 1:
    case 3:
    case 5:
    case 7:
    case 8:
    case 10:
    case 12:
      return 31;
    case 4:
    case 6:
    case 9:
    case 11:
      return 30;
    case 2:
      return (year % 4 === 0 && year % 100 !== 0) || year % 400 === 0 ? 29 : 28;
    default:
      return 0;
  }
}

function parseDayNumber(raw: string): number {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(raw)) {
    throw new ShimReportError("invalid_report_input", `invalid date '${raw}', expected YYYY-MM-DD`);
  }
  const year = Number(raw.slice(0, 4));
  const month = Number(raw.slice(5, 7));
  const day = Number(raw.slice(8, 10));
  if (month < 1 || month > 12 || day < 1 || day > daysInMonth(year, month)) {
    throw new ShimReportError("invalid_report_input", `out-of-range calendar date '${raw}'`);
  }
  const y = year - (month <= 2 ? 1 : 0);
  const era = Math.floor((y >= 0 ? y : y - 399) / 400);
  const yoe = y - era * 400;
  const doy = Math.floor((153 * (month + (month > 2 ? -3 : 9)) + 2) / 5) + day - 1;
  const doe = yoe * 365 + Math.floor(yoe / 4) - Math.floor(yoe / 100) + doy;
  return era * 146_097 + doe - 719_468;
}

function compareAscii(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}

interface BucketEntry {
  evaluations: number;
  firings: number;
  complete: boolean;
}

export function computeShimReport(input: ShimReportInput): ShimReportOutput {
  if (
    !Number.isInteger(input.zeroDays) ||
    input.zeroDays < 1 ||
    input.zeroDays > MAX_SHIM_ZERO_DAYS
  ) {
    throw new ShimReportError(
      "invalid_args",
      `zeroDays must be between 1 and ${MAX_SHIM_ZERO_DAYS}`,
    );
  }
  if (!Number.isInteger(input.minEvaluations) || input.minEvaluations < 1) {
    throw new ShimReportError("invalid_report_input", "minEvaluations must be at least 1");
  }
  const todayDay = parseDayNumber(input.today);

  const registry = new Map<string, { capability: string; category: ShimCategory }>();
  for (const entry of input.registry) {
    if (!entry.shimId || !entry.capability || !VALID_CATEGORIES.has(entry.category)) {
      throw new ShimReportError("invalid_report_input", "invalid registry entry");
    }
    if (registry.has(entry.shimId)) {
      throw new ShimReportError(
        "invalid_report_input",
        `duplicate registry shimId '${entry.shimId}'`,
      );
    }
    registry.set(entry.shimId, { capability: entry.capability, category: entry.category });
  }

  const bucketsByShim = new Map<string, Map<number, BucketEntry>>();
  const unknownShims = new Set<string>();

  for (const row of input.rows) {
    if (!row.shimId || !row.capability || !VALID_CATEGORIES.has(row.category)) {
      throw new ShimReportError("invalid_report_input", "invalid shim firing row");
    }
    if (
      !Number.isInteger(row.evaluations) ||
      row.evaluations < 0 ||
      !Number.isInteger(row.bypassed) ||
      row.bypassed < 0 ||
      !Number.isInteger(row.firings) ||
      row.firings < 0 ||
      typeof row.bucketComplete !== "boolean"
    ) {
      throw new ShimReportError("invalid_report_input", "invalid counters in shim firing row");
    }
    if (row.lastFiredAt !== null && (!Number.isInteger(row.lastFiredAt) || row.lastFiredAt < 0)) {
      throw new ShimReportError(
        "invalid_report_input",
        "lastFiredAt must be null or non-negative integer",
      );
    }

    const bucketDay = parseDayNumber(row.bucketDay);
    const reg = registry.get(row.shimId);
    if (!reg) {
      unknownShims.add(row.shimId);
      continue;
    }
    if (reg.capability !== row.capability || reg.category !== row.category) {
      throw new ShimReportError(
        "invalid_report_input",
        `row for '${row.shimId}' disagrees with registry capability/category`,
      );
    }
    let shimBuckets = bucketsByShim.get(row.shimId);
    if (!shimBuckets) {
      shimBuckets = new Map<number, BucketEntry>();
      bucketsByShim.set(row.shimId, shimBuckets);
    }
    if (shimBuckets.has(bucketDay)) {
      throw new ShimReportError(
        "invalid_report_input",
        `duplicate row for (${row.shimId}, ${row.bucketDay})`,
      );
    }
    shimBuckets.set(bucketDay, {
      evaluations: row.evaluations,
      firings: row.firings,
      complete: row.bucketComplete,
    });
  }

  const candidates: string[] = [];
  const insufficientExposure: string[] = [];
  const sortedRegistryKeys = [...registry.keys()].sort(compareAscii);

  for (const shimId of sortedRegistryKeys) {
    const shimBuckets = bucketsByShim.get(shimId);
    let firedInWindow = false;
    if (shimBuckets) {
      for (let day = todayDay - input.zeroDays; day <= todayDay; day += 1) {
        const b = shimBuckets.get(day);
        if (b && b.firings > 0) {
          firedInWindow = true;
          break;
        }
      }
    }
    if (firedInWindow) continue;

    const qualifiesWindow = (start: number, end: number): boolean => {
      if (!shimBuckets) return false;
      for (let day = start; day <= end; day += 1) {
        const b = shimBuckets.get(day);
        if (!b?.complete || b.firings !== 0 || b.evaluations < input.minEvaluations) {
          return false;
        }
      }
      return true;
    };

    const todayComplete = shimBuckets?.get(todayDay)?.complete === true;
    const isCandidate = todayComplete
      ? qualifiesWindow(todayDay - input.zeroDays + 1, todayDay) ||
        qualifiesWindow(todayDay - input.zeroDays, todayDay - 1)
      : qualifiesWindow(todayDay - input.zeroDays, todayDay - 1);

    if (isCandidate) {
      candidates.push(shimId);
    } else {
      insufficientExposure.push(shimId);
    }
  }

  return {
    ok: true,
    windowDays: input.zeroDays,
    candidates,
    insufficientExposure,
    unknownShims: [...unknownShims].sort(compareAscii),
  };
}
