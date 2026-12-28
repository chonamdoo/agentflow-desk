import {
  CAPABILITIES_SCHEMA,
  type Capabilities,
  type Project,
  type ProjectMode,
} from "@codeden/contracts";

export function isProjectsModesAvailable(capabilities: Capabilities | undefined): boolean {
  if (capabilities?.schema !== CAPABILITIES_SCHEMA) return false;
  return (
    (capabilities.items as Record<string, { state?: string }> | undefined)?.["projects.modes"]
      ?.state === "available"
  );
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
