import { realpath } from "node:fs/promises";
import { resolve } from "node:path";
import { gitText } from "../git/exec";

const locks = new Map<string, Promise<void>>();

export async function commonGitDir(repo: string): Promise<string> {
  const raw = await gitText(repo, ["rev-parse", "--git-common-dir"]).catch(() => "");
  const target = raw ? resolve(repo, raw) : resolve(repo);
  const canonical = await realpath(target).catch(() => target);
  return process.platform === "win32" ? canonical.toLowerCase() : canonical;
}

export async function withCommonDirLock<T>(
  repo: string,
  namespace: "worktree" | "fetch",
  fn: () => Promise<T>,
): Promise<T> {
  const key = `${namespace}\0${await commonGitDir(repo)}`;
  const previous = locks.get(key) ?? Promise.resolve();
  let release: () => void = () => undefined;
  const gate = new Promise<void>((resolveGate) => {
    release = resolveGate;
  });
  const chained = previous.then(() => gate);
  locks.set(key, chained);
  await previous;
  try {
    return await fn();
  } finally {
    release();
    if (locks.get(key) === chained) {
      locks.delete(key);
    }
  }
}
