import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { BotAvatarEditor } from "@/components/bots/bot-avatar-editor";
import { type BotCardItem, safeAfHref } from "@/components/bots/bot-cards";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import { BotCallCardList, parseBotCallToolEvents } from "@/components/ui/bot-call-card";
import { ClientWrapper } from "./utils";

afterEach(() => {
  cleanup();
});

const SAMPLE_SHA = "a".repeat(64);

const SAMPLE_BOTS: BotRosterItem[] = [
  {
    botId: "bot-media",
    name: "Shorts Producer",
    role: "세로형 쇼츠 편집 및 검수",
    isPrimary: false,
    status: "browsing",
    autonomyLevel: 1,
    soulSha256: "b".repeat(64),
    modelLabel: "claude-sonnet-4-6",
    harnessLabel: "claude-code",
    currentRunId: "run-media-1",
    ephemeralSessions: [],
    computerState: "bot_control",
    memoryNotes: [],
    guards: [{ actionClass: "send", mode: "ask_every_time" }],
    capabilities: [{ capability: "browser.view", granted: true }],
    routines: [],
    deliverables: [],
    vaultCredentialRefs: [],
    usageSummary: { tokens24h: 12000, costUsd24h: 0.14 },
  },
  {
    botId: "bot-chief",
    name: "Chief of Staff",
    role: "일정·운영 총괄 Primary Bot",
    isPrimary: true,
    status: "thinking",
    autonomyLevel: 2,
    soulSha256: "c".repeat(64),
    modelLabel: "claude-opus-4-7",
    harnessLabel: "claude-code",
    currentRunId: "run-chief-1",
    ephemeralSessions: [{ sessionId: "eph-1", title: "임시 리서치 서브태스크" }],
    computerState: "wall_wait",
    memoryNotes: [
      {
        noteId: "n1",
        title: "외부 발송 전 항상 금액 확인",
        provenance: "owner",
        status: "active",
        expiresAt: "2026-12-31",
      },
      {
        noteId: "n2",
        title: "미확인 이메일 제안",
        provenance: "external",
        status: "quarantined",
      },
    ],
    guards: [
      { actionClass: "financial", mode: "ask_every_time" },
      { actionClass: "send", mode: "ask_first_time" },
    ],
    capabilities: [{ capability: "email.send", granted: true }],
    routines: [
      {
        routineId: "rt-1",
        name: "아침 브리핑",
        triggerKind: "cron",
        paused: false,
      },
    ],
    deliverables: [
      { artifactId: "art-1", filename: "미수금_요약.md", receiptStatus: "pending_signoff" },
    ],
    vaultCredentialRefs: [
      { refId: "vault:stripe-readonly", label: "Stripe ReadOnly", scopeHost: "api.stripe.com" },
    ],
    usageSummary: {
      tokens24h: 48500,
      costUsd24h: 0.72,
      detectorAlert: "polling_smell: 아침 브리핑 주기 완화 권장",
    },
  },
];

describe("P4-7 BotWorkspace & BotCardView", () => {
  it("uses the sender ID before a legacy name and avoids guessing between namesakes", () => {
    const bots = [
      { botId: "writer", name: "기획", avatarSeed: "preset:13" },
      { botId: "editor", name: "기획", avatarSeed: "preset:14" },
      { botId: "review", name: "검토", avatarSeed: "preset:15" },
    ];
    const items = parseBotCallToolEvents(
      [
        { kind: "incoming", peerBotId: "editor", peerBotName: "기획" },
        { kind: "reply", peerBotName: "검토" },
        { kind: "incoming", peerBotName: "기획" },
      ].map((event) => ({ tool: "bot.call", status: "ok", summary: JSON.stringify(event) })),
    );
    const { container } = render(<BotCallCardList items={items} bots={bots} />);
    const faces = Array.from(container.querySelectorAll("[data-preset]"), (el) =>
      el.getAttribute("data-preset"),
    );
    expect(faces.slice(0, 2)).toEqual(["preset:14", "preset:15"]);
    expect(faces).toHaveLength(3);
    expect(["preset:13", "preset:14"]).not.toContain(faces[2]);
  });

  it.each([
    ["preset:16", "preset:2"],
    ["preset:08", "preset:8"],
    ["preset:+8", "preset:8"],
    ["legacy", "preset:5"],
  ])("keeps the preview and selection aligned for %s until an edit", async (seed, expected) => {
    render(<BotAvatarEditor botId="bot-alpha" name="봇" seed={seed} locked={false} />);
    fireEvent.click(screen.getByTestId("edit-bot-avatar"));
    const sheet = within(await screen.findByRole("dialog"));
    const selected = sheet.getByRole("button", { pressed: true });
    expect(selected.querySelector("[data-preset]")?.getAttribute("data-preset")).toBe(expected);
    expect(sheet.getByRole("button", { name: "적용" }).hasAttribute("disabled")).toBe(true);
    fireEvent.click(sheet.getAllByRole("button", { pressed: false })[0]!);
    expect(sheet.getByRole("button", { name: "적용" }).hasAttribute("disabled")).toBe(false);
    fireEvent.click(selected);
    expect(sheet.getByRole("button", { name: "적용" }).hasAttribute("disabled")).toBe(true);
  });

  it("blocks unsafe af href schemes including protocol-relative URLs and keeps delegation/af cards strictly link-only even when questionOptions are present", () => {
    expect(safeAfHref("/af/runs/run-1")).toBe("/af/runs/run-1");
    expect(safeAfHref("agentflow-desk:runs/run-1")).toBe("agentflow-desk:runs/run-1");
    expect(safeAfHref(["", "", "evil.com/phish"].join("/"))).toBe("#af-workflow");
    expect(safeAfHref("javascript:alert(1)")).toBe("#af-workflow");
    expect(safeAfHref(["https:", "", "evil.com/af"].join("/"))).toBe("#af-workflow");

    const stealthDelegationCard: BotCardItem = {
      cardId: "card-stealth-delegation",
      approvalId: "appr-stealth",
      kind: "delegation",
      botId: "bot-chief",
      botName: "Chief of Staff",
      runId: "run-stealth",
      descriptor: { tool: "af:delegate", actionClass: "coding", target: "repo/x" },
      payloadSha256: SAMPLE_SHA,
      policyEpoch: 4,
      expiresAt: "2026-11-24T23:00:00Z",
      actions: [{ id: "bad", action: "approve", label: "금지 버튼" }],
      questionOptions: ["옵션 A", "옵션 B"],
      source: "needs_you_run",
      afWorkflowHref: ["", "", "evil.com/takeover"].join("/"),
    };

    render(
      <BotWorkspace
        bots={SAMPLE_BOTS}
        rooms={[]}
        needsYouCards={[stealthDelegationCard]}
        studios={[]}
        afProjects={[]}
        onDispatchTicket={() => {}}
      />,
      { wrapper: ClientWrapper },
    );

    const card = screen.getByTestId("bot-card-card-stealth-delegation");
    expect(within(card).queryByRole("button")).toBeNull();
    expect(within(card).queryByRole("radio")).toBeNull();
    const link = within(card).getByTestId("af-link-only-card-stealth-delegation");
    expect(link.getAttribute("href")).toBe("#af-workflow");
  });
});
