import { describe, expect, it } from "vitest";
import { FactoryLimits, Project } from "../src";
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

describe("fix attempts saved by an older server", () => {
  it.each([3, 5, 9])("reads maxFixAttempts %i as 2 and still refuses to write it", (saved) => {
    const project = Project.parse({ ...sampleProject, factoryLimits: { maxFixAttempts: saved } });
    expect(project.factoryLimits.maxFixAttempts).toBe(2);
    expect(FactoryLimits.safeParse({ maxFixAttempts: saved }).success).toBe(false);
  });
});
