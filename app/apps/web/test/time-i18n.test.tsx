import { act, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { UserMessage } from "@/components/thread/messages";
import {
  ageShort,
  ago,
  duration,
  messageTimestamp,
  subagentStatsParts,
  subagentStatsTitle,
  until,
} from "@/lib/format";
import { translate } from "@/lib/i18n";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;
const now = new Date(2026, 11, 23, 12, 0).getTime();
const at = (ms: number) => new Date(now + ms).toISOString();

describe("times on a Korean screen", () => {
  afterEach(() => act(() => useLocaleStore.getState().setLanguage("en")));

  it.each([
    [0, "방금", "방금 전"],
    [5 * MINUTE, "5분", "5분 전"],
    [2 * HOUR, "2시간", "2시간 전"],
    [DAY, "1일", "어제"],
    [4 * DAY, "4일", "4일 전"],
  ])("names an age of %d ms", (ms, short, long) => {
    expect(ageShort(at(-ms), "ko", now)).toBe(short);
    expect(ago(at(-ms), "ko", now)).toBe(long);
  });

  it.each([
    [0, "지금"],
    [38 * MINUTE, "38분 뒤"],
    [2 * HOUR, "2시간 뒤"],
    [2.5 * HOUR, "2시간 30분 뒤"],
    [7 * HOUR, "오늘 19:00"],
    [DAY, "내일 12:00"],
    [3 * DAY, "토 12:00"],
    [7 * DAY, "12월 30일 12:00"],
  ])("names a time %d ms ahead", (ms, text) => {
    expect(until(at(ms), "ko", now)).toBe(text);
  });

  it("keeps English day names on an English screen, whatever the browser speaks", () => {
    const day = vi.spyOn(Date.prototype, "toLocaleDateString");
    expect(until(at(3 * DAY), "en", now)).toBe("Sat 12:00");
    expect(day).toHaveBeenCalledWith("en-US", { weekday: "short" });
    day.mockRestore();
  });

  it.each([
    [850, "850ms"],
    [4200, "4.2초"],
    [96_000, "1분 36초"],
    [64 * MINUTE, "1시간 4분"],
  ])("names a duration of %d ms", (ms, text) => {
    expect(duration(ms, "ko")).toBe(text);
  });

  it("names the day a message was sent", () => {
    expect(messageTimestamp(at(-DAY), "ko", now)).toBe("어제 12:00");
    expect(messageTimestamp(at(-3 * DAY), "ko", now)).toBe("12월 20일 12:00");
  });

  it.each(["inbox.resolved", "settings.network.passwordSetHelp"] as const)(
    "reads naturally after a day name in %s",
    (key) => {
      expect(translate("ko", key, { ago: ago(at(-DAY), "ko", now) })).toMatch(/^어제 [가-힣]/);
    },
  );

  it("names what a subagent used", () => {
    const stats = { totalTokens: 48_213, toolUses: 23, durationMs: 72_000 };
    expect(subagentStatsParts(stats, "ko")).toEqual(["토큰 48.2k", "도구 23번", "1분 12초"]);
    expect(subagentStatsTitle(stats, "ko")).toBe("토큰 48,213 · 도구 23번 · 1분 12초 (72,000 ms)");
  });

  it("follows the language while the message stays on screen", () => {
    const yesterday = new Date();
    yesterday.setDate(yesterday.getDate() - 1);
    yesterday.setHours(18, 45, 0, 0);
    renderWithClient(
      <UserMessage
        item={{
          id: "m1",
          kind: "user_message",
          status: "completed",
          input: { text: "안녕하세요", attachments: [] },
        }}
        timestamp={yesterday.toISOString()}
      />,
    );
    expect(screen.getByText("Yesterday 18:45")).toBeTruthy();
    act(() => useLocaleStore.getState().setLanguage("ko"));
    expect(screen.getByText("어제 18:45")).toBeTruthy();
  });
});
