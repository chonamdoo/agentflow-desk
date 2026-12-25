import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import type { BotRoomSummary } from "@/components/bots/bot-workspace";
import type { PostStopBotRoomResult } from "@/components/bots/bots-api";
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
