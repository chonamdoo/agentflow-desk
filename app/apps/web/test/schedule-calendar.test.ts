import { describe, expect, it } from "vitest";
import { calendarDays, moveCalendar } from "@/routes/schedule-calendar";

describe("schedule calendar local days", () => {
  it("renders Monday through Sunday across the year", () => {
    const days = calendarDays(new Date(2027, 0, 1), "week");
    expect(days.map((d) => d.toDateString())).toEqual(
      Array.from({ length: 7 }, (_, i) => new Date(2026, 11, 28 + i).toDateString()),
    );
    expect(calendarDays(new Date(2027, 0, 3), "week")).toEqual(days);
  });
  it("handles four, five and six week months with leap days", () => {
    expect(calendarDays(new Date(2021, 1, 1), "month")).toHaveLength(28);
    expect(calendarDays(new Date(2024, 1, 29), "month")).toHaveLength(35);
    expect(calendarDays(new Date(2026, 7, 1), "month")).toHaveLength(42);
    expect(moveCalendar(new Date(2024, 0, 31), "month", 1)).toEqual(new Date(2024, 1, 29, 12));
    expect(moveCalendar(new Date(2026, 2, 31), "month", -1)).toEqual(new Date(2026, 1, 28, 12));
  });
  it("uses local calendar dates even across clock changes", () => {
    expect(moveCalendar(new Date(2026, 2, 8), "day", 1)).toEqual(new Date(2026, 2, 9, 12));
    expect(moveCalendar(new Date(2026, 10, 1), "week", 1)).toEqual(new Date(2026, 10, 8, 12));
    expect(calendarDays(new Date(2026, 11, 31, 23, 59), "day")).toEqual([
      new Date(2026, 11, 31, 12),
    ]);
  });
});

it("keeps whole weeks, local dates, and bounded month navigation over a Gregorian cycle", () => {
  const counts = new Set<number>();
  for (let year = 2000; year < 2400; year++) {
    for (let month = 0; month < 12; month++) {
      const last = new Date(year, month + 1, 0, 23, 59);
      const days = calendarDays(last, "month");
      counts.add(days.length);
      const dates = days.filter((d) => d.getMonth() === month);
      if (
        days[0]?.getDay() !== 1 ||
        days.at(-1)?.getDay() !== 0 ||
        dates.length !== last.getDate() ||
        dates.some((d, i) => d.getDate() !== i + 1 || d.getHours() !== 12)
      ) {
        throw new Error(last.toDateString());
      }
      const moved = moveCalendar(last, "month", 1);
      const nextEnd = new Date(year, month + 2, 0).getDate();
      if (
        moved.getDate() !== Math.min(last.getDate(), nextEnd) ||
        moved.getMonth() !== (month + 1) % 12 ||
        moved.getFullYear() !== year + Number(month === 11)
      ) {
        throw new Error(moved.toDateString());
      }
      const week = calendarDays(last, "week");
      if (
        week.length !== 7 ||
        week.some((d, i) => d.getDay() !== (i + 1) % 7) ||
        !week.some((d) => d.toDateString() === last.toDateString())
      ) {
        throw new Error(last.toDateString());
      }
    }
  }
  expect(counts).toEqual(new Set([28, 35, 42]));
});
