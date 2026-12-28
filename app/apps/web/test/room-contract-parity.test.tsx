import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ClientProvider } from "@/lib/api";
import { readComposerText, setComposerText } from "./composer-test-helpers";
import { createMockClient } from "@/lib/api/mock";
import {
  type BotRosterItem,
  BotWorkspace,
  isBudgetHaltedRoom,
  isHaltedRoom,
  mapRoomStatusToFsm,
  resolveRoomChainMeta,
} from "../src/components/bots/bot-workspace";

afterEach(() => {
  cleanup();
});

const SAMPLE_BOTS: BotRosterItem[] = [
  {
    botId: "bot-research",
    name: "리서치 봇",
    role: "research",
    isPrimary: true,
    status: "idle",
    autonomyLevel: 1,
    soulSha256: "sha-research",
    modelLabel: "gpt-5",
    harnessLabel: "default",
    ephemeralSessions: [],
    computerState: "bot_control",
    memoryNotes: [],
    guards: [],
    capabilities: [],
    routines: [],
    deliverables: [],
    vaultCredentialRefs: [],
    usageSummary: { tokens24h: 0, costUsd24h: 0 },
  },
  {
    botId: "bot-architect",
    name: "설계 봇",
    role: "architect",
    isPrimary: false,
    status: "idle",
    autonomyLevel: 1,
    soulSha256: "sha-architect",
    modelLabel: "gpt-5",
    harnessLabel: "default",
    ephemeralSessions: [],
    computerState: "bot_control",
    memoryNotes: [],
    guards: [],
    capabilities: [],
    routines: [],
    deliverables: [],
    vaultCredentialRefs: [],
    usageSummary: { tokens24h: 0, costUsd24h: 0 },
  },
];

describe("Web Group Room wire contract parity", () => {
  it("resolves all Rust activeChainStatus values and states without crashing", () => {
    expect(resolveRoomChainMeta({ activeChainStatus: "idle" }).label).toBe("대기");
    expect(resolveRoomChainMeta({ activeChainStatus: "running" }).label).toBe("대화 중");
    expect(resolveRoomChainMeta({ activeChainStatus: "completed" }).label).toBe("완료");
    expect(resolveRoomChainMeta({ activeChainStatus: "archived" }).label).toBe("보관됨");
    expect(resolveRoomChainMeta({ activeChainStatus: "halted" }).label).toBe("중단됨");
    expect(resolveRoomChainMeta({ activeChainStatus: "halted", state: "HALTED_LOOP" }).label).toBe(
      "반복 중단",
    );
    expect(
      resolveRoomChainMeta({ activeChainStatus: "halted", state: "HALTED_BUDGET" }).label,
    ).toBe("예산 중단");
    expect(
      resolveRoomChainMeta({ activeChainStatus: "running", state: "AWAITING_OWNER" }).label,
    ).toBe("확인 필요");
    expect(resolveRoomChainMeta({ activeChainStatus: "halted_loop" }).label).toBe("반복 중단");

    expect(isHaltedRoom({ activeChainStatus: "halted" })).toBe(true);
    expect(isHaltedRoom({ activeChainStatus: "idle", state: "HALTED_BUDGET" })).toBe(true);
    expect(isBudgetHaltedRoom({ activeChainStatus: "halted", state: "HALTED_BUDGET" })).toBe(true);
    expect(isBudgetHaltedRoom({ activeChainStatus: "halted", state: "HALTED_LOOP" })).toBe(false);
    expect(mapRoomStatusToFsm("halted", "HALTED_BUDGET")).toBe("HALTED_BUDGET");
    expect(mapRoomStatusToFsm("halted", "HALTED_LOOP")).toBe("HALTED_LOOP");
    expect(mapRoomStatusToFsm("halted")).toBe("HALTED_LOOP");
    expect(mapRoomStatusToFsm("completed")).toBe("IDLE");
    expect(mapRoomStatusToFsm("archived")).toBe("IDLE");
  });

  it.each(["ARCHIVED", "HALTED_LOOP", "HALTED_BUDGET"])(
    "does not send from a closed or unversioned %s snapshot",
    (state) => {
      const onSendRoomMessage = vi.fn();
      render(
        <ClientProvider client={createMockClient()}>
          <BotWorkspace
            bots={SAMPLE_BOTS}
            rooms={[
              { roomId: "r", name: "대화", memberCount: 2, activeChainStatus: "idle", state },
            ]}
            needsYouCards={[]}
            studios={[]}
            afProjects={[]}
            selectedRoomId="r"
            onDispatchTicket={vi.fn()}
            onSendRoomMessage={onSendRoomMessage}
          />
        </ClientProvider>,
      );
      const input = screen.getByTestId("room-composer-input");
      setComposerText(input, "보관할 초안");
      fireEvent.keyDown(input, { key: "Enter" });
      fireEvent.submit(screen.getByTestId("room-composer-form"));
      expect(onSendRoomMessage).not.toHaveBeenCalled();
      expect(screen.queryByTestId("room-composer-resume-btn")).toBeNull();
      expect((screen.getByTestId("room-composer-submit-btn") as HTMLButtonElement).disabled).toBe(
        true,
      );
      expect(readComposerText(input)).toBe("보관할 초안");
    },
  );
});
