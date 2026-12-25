import { describe, expect, it } from "vitest";
import { Project } from "../src";
import { sampleProject } from "./fixtures";

describe("autonomy modes and dark factory (§10.1)", () => {
  it("defaults projects to assisted with safe limits", () => {
    const {
      autonomyMode: _m,
      visionPath: _v,
      factoryLimits: _l,
      killSwitch: _k,
      ...rest
    } = sampleProject;
    const project = Project.parse(rest);
    expect(project.autonomyMode).toBe("assisted");
    expect(project.visionPath).toBe(".codeden/VISION.md");
    expect(project.killSwitch).toBe(false);
    expect(project.factoryLimits.allowDeploys).toBe(false);
    expect(project.factoryLimits.dailyBudget).toEqual({});
    expect(project.factoryLimits.protectedPaths).toEqual([]);
  });
});
