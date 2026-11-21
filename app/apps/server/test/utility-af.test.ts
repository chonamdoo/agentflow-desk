import { defaultSettings, type Session } from "@codeden/contracts";
import { describe, expect, it, vi } from "vitest";
import { type OneShotPort, ProviderUtilityService } from "../src/services/utility";
import { sampleSession } from "./helpers";

describe("ProviderUtilityService for af sessions", () => {
  const setup = () => {
    const oneShot = vi.fn(async () => "Some title");
    const port: OneShotPort = { oneShot, available: () => ["claude"] };
    const settings = defaultSettings();
    settings.utilityModel.jobs.sessionTitles = true;
    settings.utilityModel.jobs.followups = true;
    const service = new ProviderUtilityService({
      settings: () => settings,
      oneShot: port,
      warn: () => undefined,
    });
    return { service, oneShot };
  };

  const ctx = (session: Session) => ({
    session,
    finalMessage: "Done. All green.",
    firstMessage: "Add the feature",
  });

  it("never calls the provider for an af session's title or follow-ups", async () => {
    const { service, oneShot } = setup();
    const af: Session = { ...sampleSession, id: "s-af", af_run: "run-1" };

    await expect(service.sessionTitle(ctx(af))).resolves.toBeNull();
    await expect(service.suggestFollowups(ctx(af))).resolves.toBeNull();
    expect(oneShot).not.toHaveBeenCalled();
  });

  it("disable proof: a regular session's calls carry its id to the runner", async () => {
    const { service, oneShot } = setup();
    const regular: Session = { ...sampleSession, id: "s-regular" };

    await service.sessionTitle(ctx(regular));

    expect(oneShot).toHaveBeenCalledWith(
      "claude",
      expect.objectContaining({ sessionId: "s-regular" }),
    );
  });
});
