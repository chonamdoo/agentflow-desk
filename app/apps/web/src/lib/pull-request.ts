import type { GitHubPrRef } from "@codeden/contracts";

/** A pull request that is still being worked on (open or draft), as opposed to merged or closed. */
export function isActivePr(pr: GitHubPrRef | null | undefined): pr is GitHubPrRef {
  return pr?.state === "open" || pr?.state === "draft";
}
