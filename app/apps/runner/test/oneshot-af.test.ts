import { FakeProvider, ProviderRegistry, type UtilityModel } from "@codeden/providers";
import { describe, expect, it, vi } from "vitest";
import { executeCommand, type RunnerCore } from "../src/commands";
import { SessionHost } from "../src/session-host";

describe("provider.oneShot for af sessions", () => {
  const runOneShot = vi.fn(async () => "a title");

  class UtilityProvider extends FakeProvider {
    utilityModel(): UtilityModel {
      return { providerId: "fake", defaultModel: "small", runOneShot };
    }
  }

  const setup = () => {
    runOneShot.mockClear();
    const registry = new ProviderRegistry([new UtilityProvider()]);
    const host = new SessionHost(registry, () => {});
    const core = { host, registry } as unknown as RunnerCore;
    return { host, core };
  };

  const oneShot = (core: RunnerCore, sessionId?: string) =>
    executeCommand(core, {
      name: "provider.oneShot",
      providerId: "fake",
      prompt: "name this",
      ...(sessionId ? { sessionId } : {}),
    });

  it("answers an af session's utility call with nothing and never starts the provider", async () => {
    const { host, core } = setup();
    host.registerAfSession("s-af");

    await expect(oneShot(core, "s-af")).resolves.toEqual({ text: "", model: "small" });
    expect(runOneShot).not.toHaveBeenCalled();
  });

  it("disable proof: a regular session and an unscoped call still reach the utility model", async () => {
    const { core } = setup();

    await expect(oneShot(core, "s-regular")).resolves.toEqual({ text: "a title", model: "small" });
    await expect(oneShot(core)).resolves.toEqual({ text: "a title", model: "small" });
    expect(runOneShot).toHaveBeenCalledTimes(2);
  });
});
