import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { RoutineEditor } from "@/components/bots/routine-editor";
import { timezoneOffsetMinutes } from "@/lib/cron";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";

type Sent = { url: string; body: Record<string, unknown> };

const PARSED = {
  title: "PR 요약",
  promptMd: "평일 오전 9시 30분 PR 요약",
  scheduleMode: "weekdays",
  timeOfDay: "09:30",
  daysOfWeek: [1, 2, 3, 4, 5],
  dayOfMonth: null,
  cron: "30 9 * * 1-5",
  timezone: "Asia/Seoul",
  deepDrill: false,
  scheduleSummary: "평일 09:30",
  relativeMinutes: null,
};

function serve(reply: () => Response | Promise<Response>) {
  const sent: Sent[] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    sent.push({ url, body: JSON.parse(String(init?.body)) });
    return url.endsWith("/schedules/parse") ? reply() : json({ routine: { routineId: "r" } }, 201);
  });
  return sent;
}

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });

const input = (id: string) => screen.getByTestId<HTMLInputElement>(id);

function openCreator() {
  render(<RoutineEditor botId="bot-1" routines={[]} />);
  fireEvent.click(screen.getByTestId("routine-create-btn"));
}

function say(text: string) {
  fireEvent.change(input("routine-say-input"), { target: { value: text } });
  fireEvent.click(screen.getByTestId("routine-say-fill"));
}

async function save(sent: Sent[]) {
  fireEvent.click(screen.getByTestId("routine-save-btn"));
  await waitFor(() => expect(sent.at(-1)?.url).toContain("/api/bots/bot-1/routines"));
  return sent.at(-1)?.body;
}

describe("RoutineSayField", () => {
  beforeEach(() => {
    act(() => useLocaleStore.getState().setLanguage("ko"));
  });

  afterEach(() => {
    vi.restoreAllMocks();
    act(() => {
      useLocaleStore.getState().setLanguage("en");
      useConnectionStore.setState({ viewOnly: false });
    });
  });

  it("locks the sentence when the device becomes view-only", () => {
    serve(() => json(PARSED));
    openCreator();
    fireEvent.change(input("routine-say-input"), { target: { value: "매일 점검" } });
    act(() => useConnectionStore.setState({ viewOnly: true }));
    expect(input("routine-say-input").matches(":disabled")).toBe(true);
    expect(screen.getByTestId("routine-say-fill").matches(":disabled")).toBe(true);
  });

  it("fills the fields from the sentence and saves nothing until the person adds it", async () => {
    const sent = serve(() => json(PARSED));
    openCreator();
    say("  평일 오전 9시 30분 PR 요약 ");
    await screen.findByTestId("routine-say-filled");
    expect(sent).toHaveLength(1);
    expect(sent[0]?.body.text).toBe("평일 오전 9시 30분 PR 요약");
    expect(input("routine-title-input").value).toBe("PR 요약");
    expect(input("routine-prompt-input").value).toBe("평일 오전 9시 30분 PR 요약");
    expect(input("routine-mode-select").value).toBe("weekly");
    const body = await save(sent);
    expect(body).toMatchObject({
      title: "PR 요약",
      scheduleMode: "weekly",
      timeOfDay: "09:30",
      daysOfWeek: ["mon", "tue", "wed", "thu", "fri"],
      paused: true,
    });
    expect(body).not.toHaveProperty("deepDrill");
  });

  it("carries Sunday, a monthly day and an interval into the matching fields", async () => {
    const replies = [
      { ...PARSED, scheduleMode: "weekly", daysOfWeek: [0, 6], cron: "30 9 * * 0,6" },
      { ...PARSED, scheduleMode: "monthly", daysOfWeek: null, dayOfMonth: 15, cron: "30 9 15 * *" },
      {
        ...PARSED,
        scheduleMode: "custom",
        daysOfWeek: null,
        timeOfDay: null,
        cron: "*/30 * * * *",
      },
    ];
    serve(() => json(replies.shift()));
    openCreator();
    const preview = () => screen.getByTestId("routine-next-runs-preview").textContent;
    say("매주 토,일");
    await waitFor(() => expect(preview()).toContain("30 9 * * 0,6"));
    say("매월 15일");
    await waitFor(() => expect(preview()).toContain("30 9 15 * *"));
    say("30분마다");
    await waitFor(() => expect(preview()).toContain("*/30 * * * *"));
  });

  it("keeps a name and a request the person wrote, and replaces only what it filled", async () => {
    const replies = [PARSED, { ...PARSED, title: "비용 점검", promptMd: "매일 비용 점검" }];
    serve(() => json(replies.shift()));
    openCreator();
    fireEvent.change(input("routine-title-input"), { target: { value: "내가 쓴 이름" } });
    say("평일 오전 9시 30분 PR 요약");
    await waitFor(() =>
      expect(input("routine-prompt-input").value).toBe("평일 오전 9시 30분 PR 요약"),
    );
    say("매일 비용 점검");
    await waitFor(() => expect(input("routine-prompt-input").value).toBe("매일 비용 점검"));
    expect(input("routine-title-input").value).toBe("내가 쓴 이름");
  });

  it("says that a one-time wish repeats every day", async () => {
    serve(() =>
      json({ ...PARSED, scheduleMode: "daily", timeOfDay: "14:30", relativeMinutes: 10 }),
    );
    openCreator();
    say("10분 뒤에 점검");
    const note = await screen.findByTestId("routine-say-filled");
    expect(note.textContent).toContain("한 번이 아니라 매일 14:30에 되풀이하게 채웠어요.");
  });

  it("sends the deep look only when the sentence asked for it", async () => {
    const sent = serve(() => json({ ...PARSED, deepDrill: true }));
    openCreator();
    say("평일 딥드릴로 PR 요약");
    const note = await screen.findByTestId("routine-say-filled");
    expect(note.textContent).toContain("모델을 두 번 써요");
    expect(await save(sent)).toMatchObject({ deepDrill: true });
  });

  it("keeps saying what is still filled in while another sentence is read or fails", async () => {
    let answer = (_response: Response) => {};
    const replies: Array<Response | Promise<Response>> = [
      json({ ...PARSED, deepDrill: true }),
      new Promise<Response>((resolve) => {
        answer = resolve;
      }),
      json({ ...PARSED, title: "비용 점검" }),
    ];
    const sent = serve(() => replies.shift() ?? json(PARSED));
    openCreator();
    const note = () => screen.getByTestId("routine-say-filled").textContent;
    say("평일 딥드릴로 PR 요약");
    await screen.findByTestId("routine-say-filled");
    say("매일 비용 점검");
    await waitFor(() => expect(sent).toHaveLength(2));
    expect(note()).toContain("모델을 두 번 써요");
    await act(async () => answer(json({ error: { code: "busy", message: "바쁨" } }, 503)));
    await screen.findByTestId("routine-say-error");
    expect(note()).toContain("모델을 두 번 써요");
    expect(note()).not.toContain("아래 칸을 채웠어요");
    say("매일 비용 점검");
    await waitFor(() => expect(note()).not.toContain("모델을 두 번 써요"));
    expect(await save(sent)).not.toHaveProperty("deepDrill");
  });

  it("explains a failure in English on an English screen", async () => {
    act(() => useLocaleStore.getState().setLanguage("en"));
    serve(() => json({ ...PARSED, scheduleMode: "yearly" }));
    openCreator();
    say("every year");
    expect((await screen.findByTestId("routine-say-error")).textContent).toContain(
      "Could not read the schedule sentence.",
    );
  });

  it.each([
    [
      "a refusal",
      () => json({ error: { code: "invalid_schedule_text", message: "못 읽음" } }, 400),
      "못 읽음",
    ],
    ["an unknown shape", () => json({ ...PARSED, scheduleMode: "yearly" }), "직접 채우세요"],
    ["a lost connection", () => Promise.reject(new TypeError("Failed to fetch")), "직접 채우세요"],
  ])("shows %s and leaves the fields alone", async (_name, reply, message) => {
    serve(reply);
    openCreator();
    say("아무 말");
    expect((await screen.findByTestId("routine-say-error")).textContent).toContain(message);
    expect(input("routine-title-input").value).toBe("");
    expect(input("routine-mode-select").value).toBe("daily");
    expect(input("routine-say-input").value).toBe("아무 말");
  });

  it("ignores an answer that arrives after the form was closed and opened again", async () => {
    let answer = (_response: Response) => {};
    serve(
      () =>
        new Promise<Response>((resolve) => {
          answer = resolve;
        }),
    );
    openCreator();
    say("평일 오전 9시 30분 PR 요약");
    await waitFor(() =>
      expect(screen.getByTestId("routine-say-fill").textContent).toBe("채우는 중"),
    );
    fireEvent.click(screen.getByTestId("routine-create-btn"));
    await act(async () => {
      answer(json(PARSED));
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    expect(input("routine-title-input").value).toBe("");
    expect(input("routine-say-input").value).toBe("");
  });

  it("asks once per press and not for an empty sentence or while composing", async () => {
    const sent = serve(() => json(PARSED));
    openCreator();
    const box = input("routine-say-input");
    fireEvent.keyDown(box, { key: "Enter" });
    fireEvent.change(box, { target: { value: "매일 점검" } });
    fireEvent.keyDown(box, { key: "Enter", isComposing: true });
    expect(sent).toHaveLength(0);
    fireEvent.keyDown(box, { key: "Enter" });
    fireEvent.keyDown(box, { key: "Enter" });
    await screen.findByTestId("routine-say-filled");
    expect(sent).toHaveLength(1);
  });
});

describe("timezoneOffsetMinutes", () => {
  const winter = new Date("2026-12-23T00:00:00Z");
  it.each([
    ["Asia/Seoul", 540],
    ["UTC", 0],
    ["America/New_York", -300],
    ["Asia/Kolkata", 330],
    ["America/St_Johns", -210],
  ])("reads %s as %i minutes", (zone, minutes) => {
    expect(timezoneOffsetMinutes(zone, winter)).toBe(minutes);
  });

  it("follows summer time", () => {
    expect(timezoneOffsetMinutes("America/New_York", new Date("2026-07-01T00:00:00Z"))).toBe(-240);
  });
});
