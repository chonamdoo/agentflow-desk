import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import type { BotRoomSummary } from "@/components/bots/bot-workspace";
import {
  type BotApiSummaryRow,
  mapApiBotToRosterItem,
  mergeBotDetailIntoRosterItem,
  normalizeRoomSummary,
  type PostStopBotRoomResult,
} from "@/components/bots/bots-api";
import { EndRoomButton, type RoomBot, RoomSettings } from "@/components/bots/room-settings";
import { useLocaleStore } from "@/stores/locale";

const bots: readonly RoomBot[] = [
  { botId: "a", name: "정리 봇", role: "회의 정리" },
  { botId: "b", name: "검토 봇", role: "글 검토" },
  { botId: "c", name: "일정 봇" },
  { botId: "r", name: "예약 봇", roomEligible: false },
];

function room(over: Partial<BotRoomSummary> = {}): BotRoomSummary {
  return {
    roomId: "r1",
    name: "모집 준비",
    memberCount: 2,
    members: ["a", "b"],
    activeChainStatus: "idle",
    turnSeq: 7,
    pipelineMaxHops: 6,
    ...over,
  };
}

function open(
  value: BotRoomSummary,
  result: PostStopBotRoomResult = { ok: true, room: null },
  list: readonly RoomBot[] = bots,
) {
  const onChange = vi.fn(async () => result);
  render(<RoomSettings room={value} bots={list} onChange={onChange} />);
  fireEvent.click(screen.getByRole("button", { name: "그룹 설정" }));
  return onChange;
}

beforeEach(() => act(() => useLocaleStore.getState().setLanguage("ko")));

it("sends the whole member list with the turn it was read at", async () => {
  const onChange = open(room());
  fireEvent.click(screen.getByRole("button", { name: "멤버 추가" }));
  fireEvent.click(screen.getByRole("button", { name: "일정 봇 넣기" }));
  await waitFor(() =>
    expect(onChange).toHaveBeenCalledWith("r1", { memberBotIds: ["a", "b", "c"], turnSeq: 7 }),
  );
  fireEvent.click(await screen.findByRole("button", { name: "검토 봇 내보내기" }));
  await waitFor(() =>
    expect(onChange).toHaveBeenLastCalledWith("r1", { memberBotIds: ["a"], turnSeq: 7 }),
  );
});

it("offers no way to remove the bot that answers first", () => {
  open(room({ coordinatorBotId: "b", pipelineMaxHops: undefined }));
  const rows = within(screen.getByRole("region", { name: "멤버 2" })).getAllByRole("listitem");
  expect(rows[1]?.textContent).toContain("먼저 답함");
  expect(screen.queryByRole("button", { name: "검토 봇 내보내기" })).toBeNull();
  expect(screen.getByRole("button", { name: "정리 봇 내보내기" })).toBeTruthy();
});

it("keeps only the answering bot in while everything else can still change", async () => {
  const onChange = open(
    room({
      activeChainStatus: "running",
      state: "TURN_ACTIVE",
      turnOwner: "b",
      members: ["a", "b", "d"],
    }),
    undefined,
    [...bots, { botId: "d", name: "d" }],
  );
  expect(screen.getByText(/답하고 있는 봇은 내보낼 수 없어요/)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "검토 봇 내보내기" })).toBeNull();
  expect(screen.getByRole("combobox")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "d 내보내기" }));
  await waitFor(() =>
    expect(onChange).toHaveBeenLastCalledWith("r1", { memberBotIds: ["a", "b"], turnSeq: 7 }),
  );
  fireEvent.click(screen.getByRole("button", { name: "멤버 추가" }));
  fireEvent.click(screen.getByRole("button", { name: "일정 봇 넣기" }));
  await waitFor(() =>
    expect(onChange).toHaveBeenLastCalledWith("r1", {
      memberBotIds: ["a", "b", "d", "c"],
      turnSeq: 7,
    }),
  );
});

it("lets every member but the first go while the group waits for a decision", () => {
  open(room({ activeChainStatus: "running", state: "AWAITING_OWNER", turnOwner: "b" }));
  expect(screen.getByRole("button", { name: "검토 봇 내보내기" })).toBeTruthy();
  expect(screen.queryByText(/답하고 있는 봇은/)).toBeNull();
});

it("says in plain words when the server keeps the answering bot in", async () => {
  open(room(), { ok: false, error: "Stop the active turn", code: "room_turn_active" });
  fireEvent.click(screen.getByRole("button", { name: "검토 봇 내보내기" }));
  expect((await screen.findByRole("alert")).textContent).toContain("답하고 있는 봇은");
});

it("says when every bot is already in, and hides turns when the group has none", () => {
  open(room({ members: ["a", "b", "c"], pipelineMaxHops: undefined }));
  expect(screen.getByText("넣을 수 있는 봇이 모두 들어 있어요.")).toBeTruthy();
  expect(screen.queryByRole("combobox")).toBeNull();
});

it("explains a refused bot in plain words", async () => {
  open(room(), { ok: false, error: "Schedule-only bot", code: "room_member_not_eligible" });
  fireEvent.click(screen.getByRole("button", { name: "멤버 추가" }));
  fireEvent.click(screen.getByRole("button", { name: "일정 봇 넣기" }));
  expect((await screen.findByRole("alert")).textContent).toContain("그룹에 넣을 수 없어요");
});

it("ends the group only after the second press and keeps the note open on failure", async () => {
  const onEnd = vi.fn(
    async (): Promise<PostStopBotRoomResult> => ({ ok: false, error: "서버 오류" }),
  );
  render(<EndRoomButton room={room()} onEnd={onEnd} />);
  fireEvent.click(screen.getByRole("button", { name: "여기서 끝내기" }));
  expect(onEnd).not.toHaveBeenCalled();
  expect(screen.getByRole("alertdialog").textContent).toContain("다시 이어갈 수 없어요");
  fireEvent.click(screen.getByRole("button", { name: "그룹 끝내기" }));
  expect((await screen.findByRole("alert")).textContent).toBe("서버 오류");
  expect(onEnd).toHaveBeenCalledExactlyOnceWith("r1");
});

it("lets every bot the group can no longer use leave at once, even the first one", async () => {
  const onChange = open(room({ members: ["gone", "b", "r"], memberCount: 3 }));
  expect(screen.getByText(/쓸 수 없는 봇이 2개/)).toBeTruthy();
  expect(screen.getAllByText("쓸 수 없음")).toHaveLength(2);
  expect(screen.getByText("목록에 없는 봇")).toBeTruthy();
  const blocked = [
    screen.getByRole("button", { name: "멤버 추가" }),
    screen.getByRole("button", { name: "검토 봇 내보내기" }),
    screen.getByRole("combobox"),
  ];
  for (const control of blocked) expect((control as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(screen.getByRole("button", { name: "쓸 수 없는 봇 내보내기" }));
  await waitFor(() =>
    expect(onChange).toHaveBeenCalledExactlyOnceWith("r1", { memberBotIds: ["b"], turnSeq: 7 }),
  );
});

it("hands the first answer to the next bot when the lead bot can no longer be used", async () => {
  const onChange = open(room({ members: ["gone", "b"], coordinatorBotId: "gone" }));
  fireEvent.click(screen.getByRole("button", { name: "쓸 수 없는 봇 내보내기" }));
  await waitFor(() =>
    expect(onChange).toHaveBeenCalledExactlyOnceWith("r1", {
      memberBotIds: ["b"],
      coordinatorBotId: "b",
      turnSeq: 7,
    }),
  );
});

it("replaces every unusable bot when a new one is added", async () => {
  const onChange = open(room({ members: ["gone", "r"] }));
  expect(screen.getByText(/모두 보관했거나/)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "쓸 수 없는 봇 내보내기" })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "멤버 추가" }));
  fireEvent.click(screen.getByRole("button", { name: "일정 봇 넣기" }));
  await waitFor(() =>
    expect(onChange).toHaveBeenCalledExactlyOnceWith("r1", { memberBotIds: ["c"], turnSeq: 7 }),
  );
});

it("offers only bots a group can take", () => {
  open(room());
  fireEvent.click(screen.getByRole("button", { name: "멤버 추가" }));
  expect(screen.getByRole("button", { name: "일정 봇 넣기" })).toBeTruthy();
  expect(screen.queryByText("예약 봇")).toBeNull();
});

it("reads who is answering", () => {
  const raw = { roomId: "r1", members: ["a", "b"], state: "TURN_ACTIVE" };
  expect(normalizeRoomSummary({ ...raw, turnOwner: "b" }).turnOwner).toBe("b");
  expect(normalizeRoomSummary({ ...raw, turnOwner: null }).turnOwner).toBeUndefined();
});

it("shows who answers first by how the group talks, not by who is saved as its lead", () => {
  const raw = { roomId: "r1", members: ["a", "b"], coordinatorBotId: "b", maxHops: 4 };
  const lead = (mode: string) => {
    open(normalizeRoomSummary({ ...raw, mode }));
    const rows = within(screen.getByRole("region", { name: "멤버 2" })).getAllByRole("listitem");
    const at = rows.findIndex((row) => row.textContent?.includes("먼저 답함"));
    cleanup();
    return at;
  };
  expect(lead("coordinator")).toBe(1);
  expect(lead("pipeline")).toBe(0);
});

it("names a new lead when the saved one leaves a group that answers in order", async () => {
  const onChange = open(
    room({ members: ["gone", "p", "b"], coordinatorBotId: "gone" }),
    undefined,
    [...bots, { botId: "p", name: "쉬는 봇", status: "paused" }],
  );
  fireEvent.click(screen.getByRole("button", { name: "쓸 수 없는 봇 내보내기" }));
  await waitFor(() =>
    expect(onChange).toHaveBeenCalledExactlyOnceWith("r1", {
      memberBotIds: ["p", "b"],
      coordinatorBotId: "b",
      turnSeq: 7,
    }),
  );
});

it("asks to turn stopped bots back on instead of removing them", () => {
  open(
    room(),
    undefined,
    bots.map((bot) => ({ ...bot, roomEligible: false, status: "paused" })),
  );
  expect(screen.getByText(/멈춘 봇이 2개/)).toBeTruthy();
  expect(screen.queryByText("쓸 수 없음")).toBeNull();
  expect(screen.queryByText("넣을 수 있는 봇이 모두 들어 있어요.")).toBeNull();
  expect(screen.queryByRole("button", { name: "쓸 수 없는 봇 내보내기" })).toBeNull();
  expect((screen.getByRole("combobox") as HTMLButtonElement).disabled).toBe(true);
});

it("lets the only stopped bot leave", async () => {
  const onChange = open(room({ members: ["a", "s"] }), undefined, [
    ...bots,
    { botId: "s", name: "멈춘 봇", roomEligible: false, status: "paused" },
  ]);
  fireEvent.click(screen.getByRole("button", { name: "멈춘 봇 내보내기" }));
  await waitFor(() =>
    expect(onChange).toHaveBeenCalledExactlyOnceWith("r1", { memberBotIds: ["a"], turnSeq: 7 }),
  );
});

it("follows the server when a bot can join groups again", () => {
  const row = { botId: "a", slug: "a", displayName: "A", role: "r", kind: "assistant" };
  const read = (roomEligible: boolean) =>
    ({ ...row, state: "active", roomEligible }) as unknown as BotApiSummaryRow;
  const stopped = mapApiBotToRosterItem(read(false));
  expect(stopped.roomEligible).toBe(false);
  expect(mergeBotDetailIntoRosterItem(stopped, { bot: read(true) }).roomEligible).toBe(true);
});
