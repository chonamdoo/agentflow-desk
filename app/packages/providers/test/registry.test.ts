import { ProviderInfo } from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import {
  AcpFlavorAdapter,
  AgyAdapter,
  GenericAcpAdapter,
  getProvider,
  listProviders,
  ProviderRegistry,
  ProviderSessionError,
  providerInfo,
} from "../src";

describe("provider registry", () => {
  it("lists the built-in providers with honest capabilities including agy and without retired gemini", () => {
    expect(listProviders().map((p) => p.id)).toEqual([
      "claude",
      "codex",
      "agy",
      "opencode",
      "cursor",
      "grok",
    ]);
    expect(getProvider("gemini")).toBeUndefined();
    const claude = getProvider("claude");
    const codex = getProvider("codex");
    expect(claude?.capabilities()).toMatchObject({ subagents: true, planMode: true, steer: true });
    expect(codex?.capabilities()).toMatchObject({ subagents: true, planMode: false, steer: true });
    const agy = getProvider("agy");
    expect(agy?.displayName).toBe("Antigravity (agy)");
    expect(agy).toBeInstanceOf(AcpFlavorAdapter);
    expect(agy?.capabilities()).toMatchObject({
      resume: true,
      userQuestions: true,
      planMode: true,
      steer: false,
      readOnly: true,
      oneShot: true,
      liveAutonomy: true,
    });
    expect(getProvider("opencode")?.capabilities()).toMatchObject({
      subagents: true,
      planMode: false,
      steer: true,
      liveAutonomy: true,
    });
    expect(getProvider("cursor")?.capabilities()).toMatchObject({
      subagents: false,
      planMode: true,
      steer: false,
      readOnly: true,
      liveAutonomy: true,
    });
    const grok = getProvider("grok");
    expect(grok?.displayName).toBe("Grok");
    expect(grok).toBeInstanceOf(AcpFlavorAdapter);
    expect(grok?.capabilities()).toMatchObject({
      userQuestions: true,
      planMode: true,
      steer: false,
      readOnly: true,
      liveAutonomy: true,
    });
    for (const p of listProviders()) {
      ProviderInfo.parse(providerInfo(p));
      if (p.utilityModel) expect(p.utilityModel().providerId).toBe(p.id);
    }
    expect(getProvider("nope")).toBeUndefined();
  });

  it("registers declarative generic ACP adapters via registerGenericAcp", () => {
    const registry = new ProviderRegistry();
    const registered = registry.registerGenericAcp({
      id: "local-acp",
      displayName: "Local ACP",
      command: "local-acp",
      args: ["serve"],
    });
    expect(registered).toBeInstanceOf(GenericAcpAdapter);
    expect(registry.get("local-acp")).toBe(registered);
    expect(() =>
      registry.registerGenericAcp({
        id: "local-acp",
        displayName: "Duplicate",
        command: "local-acp",
        args: ["serve"],
      }),
    ).toThrow(/already registered/);

    const agyAdapter = new AgyAdapter();
    registry.register(agyAdapter);
    expect(registry.get("agy")).toBe(agyAdapter);
    for (const reservedId of [
      "claude",
      "codex",
      "grok",
      "cursor",
      "opencode",
      "agy",
      "fake",
      "AGY",
    ]) {
      expect(() =>
        registry.registerGenericAcp({
          id: reservedId,
          displayName: "Reserved",
          command: "custom-acp",
          args: ["serve"],
        }),
      ).toThrow(ProviderSessionError);
    }
    expect(() =>
      registry.registerGenericAcp({
        id: "custom-acp",
        displayName: "Agy Shadow",
        command: "/usr/local/bin/agy",
        args: ["acp"],
      }),
    ).toThrow(ProviderSessionError);
  });
});
