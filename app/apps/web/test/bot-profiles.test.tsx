import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { BotCharacter } from "@/components/bots/bot-character";
import { resolveBotChatSpeaker } from "@/components/bots/bot-chat-state";
import { botProfile, botProfiles } from "@/lib/bot-profiles";

describe("bot profile identity", () => {
  it("resolves every preset to unique artwork in each theme", () => {
    expect(botProfiles).toHaveLength(16);
    const artwork = new Set<string>();
    for (const [index, profile] of botProfiles.entries()) {
      expect(profile.seed).toBe(`preset:${index}`);
      for (const url of [profile.light, profile.dark]) {
        expect(url).toBeTruthy();
        if (url) artwork.add(url);
      }
    }
    expect(artwork.size).toBe(32);
  });

  it("keeps unrecognized and legacy seeds out of preset resources", () => {
    for (const seed of [
      "preset:16",
      "preset:01",
      "preset:-1",
      "preset:3x",
      "img:custom123.png",
      "bot:ember",
    ]) {
      expect(botProfile(seed)).toBeUndefined();
      const { container, unmount } = render(<BotCharacter seed={seed} state="IDLE" />);
      expect(container.querySelector("image")).toBeNull();
      expect(container.querySelector(".af-bot-head")).toBeTruthy();
      unmount();
    }
  });

  it("uses each speaker's own avatar and preserves the status pip", () => {
    const bot = { botId: "second", name: "Other", avatarSeed: "preset:11" };
    const first = { botId: "first", name: "First", avatarSeed: "preset:1" };
    const speaker = resolveBotChatSpeaker({ role: "assistant", botId: bot.botId }, first, [bot]);
    expect(speaker.avatarSeed).toBe(bot.avatarSeed);
    const { container } = render(
      <BotCharacter seed={speaker.avatarSeed ?? ""} state="NEEDS_YOU" />,
    );
    expect(container.querySelector('[data-preset="preset:11"]')).toBeTruthy();
    expect(container.querySelector('[data-slot="bot-character-pip"]')).toBeTruthy();
  });
});
