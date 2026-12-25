import { describe, expect, it } from "vitest";
import { fromCron, type ScheduleChoice, schedulePreview, toCron } from "@/lib/schedule";

describe("human schedule choices", () => {
  const cases: [ScheduleChoice, string, string][] = [
    [{ kind: "minutes", every: 15 }, "*/15 * * * *", "Every 15 minutes"],
    [{ kind: "hours", every: 1, minute: 30 }, "30 * * * *", "Every hour at :30"],
    [{ kind: "hours", every: 6, minute: 0 }, "0 */6 * * *", "Every 6 hours at :00"],
    [{ kind: "daily", time: "03:00" }, "0 3 * * *", "Every day at 03:00"],
    [{ kind: "weekdays", time: "09:00" }, "0 9 * * 1-5", "Every weekday at 09:00"],
    [{ kind: "weekly", day: 1, time: "08:15" }, "15 8 * * 1", "Every Monday at 08:15"],
    [{ kind: "monthly", day: 15, time: "04:00" }, "0 4 15 * *", "Monthly on the 15th at 04:00"],
  ];

  it("turns each choice into cron, a plain-English summary, and back", () => {
    for (const [choice, cron, summary] of cases) {
      expect(toCron(choice)).toBe(cron);
      expect(fromCron(cron)).toEqual(choice);
      expect(schedulePreview(cron, "UTC").summary).toBe(summary);
    }
  });
});
