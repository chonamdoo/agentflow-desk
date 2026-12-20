import { describe, expect, it } from "vitest";
import { calendarDays, moveCalendar } from "@/routes/schedule-calendar";

function utc(year: number, month: number, date: number, hour = 0, minute = 0) {
  return new Date(Date.UTC(year, month, date, hour, minute));
}

describe("schedule calendar date keys", () => {
  it("renders Monday through Sunday across the year", () => {
    const days = calendarDays(utc(2027, 0, 1), "week");
    expect(days.map((d) => d.toISOString().slice(0, 10))).toEqual(
      Array.from({ length: 7 }, (_, i) =>
        utc(2026, 11, 28 + i)
          .toISOString()
          .slice(0, 10),
      ),
    );
    expect(calendarDays(utc(2027, 0, 3), "week")).toEqual(days);
  });
  it("handles four, five and six week months with leap days", () => {
    expect(calendarDays(utc(2021, 1, 1), "month")).toHaveLength(28);
    expect(calendarDays(utc(2024, 1, 29), "month")).toHaveLength(35);
    expect(calendarDays(utc(2026, 7, 1), "month")).toHaveLength(42);
    expect(moveCalendar(utc(2024, 0, 31), "month", 1)).toEqual(utc(2024, 1, 29, 12));
    expect(moveCalendar(utc(2026, 2, 31), "month", -1)).toEqual(utc(2026, 1, 28, 12));
  });
  it("keeps civil dates even across clock changes", () => {
    expect(moveCalendar(utc(2026, 2, 8), "day", 1)).toEqual(utc(2026, 2, 9, 12));
    expect(moveCalendar(utc(2026, 10, 1), "week", 1)).toEqual(utc(2026, 10, 8, 12));
    expect(calendarDays(utc(2026, 11, 31, 23, 59), "day")).toEqual([utc(2026, 11, 31, 12)]);
  });
});

it("keeps whole weeks, civil dates, and bounded month navigation over a Gregorian cycle", () => {
  const counts = new Set<number>();
  for (let year = 2000; year < 2400; year++) {
    for (let month = 0; month < 12; month++) {
      const last = utc(year, month + 1, 0, 23, 59);
      const days = calendarDays(last, "month");
      counts.add(days.length);
      const dates = days.filter((d) => d.getUTCMonth() === month);
      if (
        days[0]?.getUTCDay() !== 1 ||
        days.at(-1)?.getUTCDay() !== 0 ||
        dates.length !== last.getUTCDate() ||
        dates.some((d, i) => d.getUTCDate() !== i + 1 || d.getUTCHours() !== 12)
      ) {
        throw new Error(last.toISOString().slice(0, 10));
      }
      const moved = moveCalendar(last, "month", 1);
      const nextEnd = utc(year, month + 2, 0).getUTCDate();
      if (
        moved.getUTCDate() !== Math.min(last.getUTCDate(), nextEnd) ||
        moved.getUTCMonth() !== (month + 1) % 12 ||
        moved.getUTCFullYear() !== year + Number(month === 11)
      ) {
        throw new Error(moved.toISOString().slice(0, 10));
      }
      const week = calendarDays(last, "week");
      if (
        week.length !== 7 ||
        week.some((d, i) => d.getUTCDay() !== (i + 1) % 7) ||
        !week.some((d) => d.toISOString().slice(0, 10) === last.toISOString().slice(0, 10))
      ) {
        throw new Error(last.toISOString().slice(0, 10));
      }
    }
  }
  expect(counts).toEqual(new Set([28, 35, 42]));
});
