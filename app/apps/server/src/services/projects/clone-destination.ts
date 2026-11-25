import { lstatSync, readdirSync } from "node:fs";
import { conflict } from "../errors";
import type { Exec } from "../exec";
import {
  githubCloneCoordinates,
  parseGitHubRemote,
  readCheckoutOriginUrls,
  redactUrls,
} from "./detect";

export function repositoryKey(url: string): string {
  const gh = githubCloneCoordinates(url);
  if (gh) return `github.com/${gh}`;
  return url
    .trim()
    .replace(/^(\w+:\/\/)[^@\s/]+@/, "$1")
    .replace(/^file:\/\//i, "")
    .replace(/\/+$/, "")
    .replace(/\.git$/i, "");
}

function describeRemote(url: string): string {
  if (githubCloneCoordinates(url)) {
    const gh = parseGitHubRemote(url);
    if (gh) return `${gh.owner}/${gh.repo}`;
  }
  return redactUrls(url);
}

export async function cloneDestination(
  exec: Exec,
  dest: string,
  url: string,
  reuseExisting = true,
): Promise<"clone" | "reuse"> {
  const existing = lstatSync(dest, { throwIfNoEntry: false });
  if (!existing) return "clone";
  if (!existing.isDirectory()) {
    throw conflict(
      `${dest} already exists and is not an empty folder. Choose another folder, or add it as a local folder.`,
      "destination_exists",
    );
  }
  if (readdirSync(dest).length === 0) return "clone";
  const origins = await readCheckoutOriginUrls(exec, dest);
  if (
    reuseExisting &&
    origins?.length === 1 &&
    repositoryKey(origins[0] ?? "") === repositoryKey(url)
  ) {
    return "reuse";
  }
  const holds =
    origins?.length === 1 && origins[0]
      ? `holds a clone of ${describeRemote(origins[0])}`
      : "is not empty";
  throw conflict(
    `${dest} already exists and ${holds}. Choose another folder, or add it as a local folder.`,
    "destination_exists",
  );
}
