import type { Capabilities, Project, ProjectMode } from "@codeden/contracts";
import { isCapabilityAvailable } from "@/lib/capabilities";

export function isProjectsModesAvailable(capabilities: Capabilities | undefined): boolean {
  return isCapabilityAvailable(capabilities, "projects.modes");
}

export function isGeneralProject(
  project: Pick<Project, "projectMode"> | undefined,
  capabilities: Capabilities | undefined,
): boolean {
  return isProjectsModesAvailable(capabilities) && project?.projectMode === "general";
}

export function parseCodeScopeGlobs(
  raw: string,
): { globs: string[] } | { error: "empty" | "invalid" } {
  const globs = raw
    .split(/[\n,]/)
    .map((item) => item.trim())
    .filter((item) => item.length > 0);
  if (globs.length === 0) return { error: "empty" };
  for (const glob of globs) {
    if (
      glob.startsWith("/") ||
      glob.startsWith("\\") ||
      /^[a-zA-Z]:/.test(glob) ||
      glob.split(/[\\/]/).includes("..")
    ) {
      return { error: "invalid" };
    }
  }
  return { globs };
}

export function effectiveProjectMode(
  project: Pick<Project, "projectMode">,
): ProjectMode | undefined {
  return project.projectMode;
}
