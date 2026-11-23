import { lstat } from "node:fs/promises";
import { z } from "zod";
import { conflict, ServiceError } from "../services/errors";
import { parsePrUrl } from "./pr-observer-github";
import type { AfInvokerLike } from "./routes-table";

const PrBoard = z.object({
  schema: z.literal("af-board/1").optional(),
  prs: z.array(z.object({ url: z.string(), number: z.number().int().positive().optional() })),
  error: z.never().optional(),
});
const ProjectBoard = PrBoard.extend({ schema: z.literal("af-board/1") });
const AllBoards = z.object({
  schema: z.literal("af-board/1"),
  error: z.never().optional(),
  projects: z
    .array(
      z.object({
        id: z.string().min(1),
        path: z.string().min(1),
        board: PrBoard,
        error: z.never().optional(),
      }),
    )
    .refine((projects) => new Set(projects.map(({ id }) => id)).size === projects.length),
});
const RunId = z.uuidv7();
const PrHead = z.object({
  ref: z.string().refine(isGitBranchRef),
  sha: z.string().regex(/^[0-9a-f]{40}$/i),
});

type PrIdentity = NonNullable<ReturnType<typeof parsePrUrl>>;

function isGitBranchRef(ref: string): boolean {
  if (ref.endsWith(".") || ref.includes("..") || ref.includes("@{") || /[~^:?*[\\]/.test(ref)) {
    return false;
  }
  for (const character of ref) {
    const code = character.charCodeAt(0);
    if (code <= 32 || code === 127) return false;
  }
  return ref
    .split("/")
    .every((part) => part.length > 0 && !part.startsWith(".") && !part.endsWith(".lock"));
}

function containsPr(board: z.infer<typeof PrBoard>, target: PrIdentity): boolean {
  return board.prs.some((row) => {
    const pr = parsePrUrl(row.url);
    if (!pr || (row.number !== undefined && row.number !== pr.number)) {
      throw new Error("Invalid AF PR identity");
    }
    return (
      pr.number === target.number &&
      pr.owner.toLowerCase() === target.owner.toLowerCase() &&
      pr.repo.toLowerCase() === target.repo.toLowerCase()
    );
  });
}

async function readBoard(invoker: AfInvokerLike, cwd: string, argv: string[]): Promise<unknown> {
  const call = { argv, cwd, kind: "read" as const };
  const result = await (typeof invoker === "function" ? invoker(call) : invoker.af(call));
  if (result.code !== 0 || result.timedOut) throw new Error("AF status failed");
  return JSON.parse(result.stdout) as unknown;
}

async function checkoutPresent(path: string): Promise<boolean> {
  try {
    await lstat(path);
    return true;
  } catch (error) {
    if (error instanceof Error && "code" in error && error.code === "ENOENT") return false;
    throw error;
  }
}

export async function assertGenericPrMergeAllowed(
  invoker: AfInvokerLike,
  paths: { globalCwd: string; checkout: string },
  target: PrIdentity,
): Promise<void> {
  let owned: boolean;
  try {
    const { globalCwd, checkout } = paths;
    const all = AllBoards.parse(
      await readBoard(invoker, globalCwd, ["status", "--all", "--board"]),
    );
    owned =
      all.projects.some(({ board }) => containsPr(board, target)) ||
      ((await checkoutPresent(checkout)) &&
        containsPr(
          ProjectBoard.parse(await readBoard(invoker, checkout, ["status", "--board"])),
          target,
        ));
  } catch {
    throw new ServiceError(
      503,
      "af_pr_ownership_unavailable",
      "Could not verify AgentFlow ownership of this pull request.",
    );
  }
  if (owned) throw afPrMergeRequired();
}

export function requireGenericPrHeadSha(head: unknown): string {
  const parsed = PrHead.safeParse(head);
  if (!parsed.success) {
    throw new ServiceError(
      502,
      "github_pr_head_unavailable",
      "Could not verify the GitHub pull request head.",
    );
  }
  const { ref, sha } = parsed.data;
  if (ref.startsWith("af/") && RunId.safeParse(ref.slice(3)).success) throw afPrMergeRequired();
  return sha;
}

function afPrMergeRequired(): ServiceError {
  return conflict(
    "Use af merge --run <run> --expect <sha> with the recorded completion SHA.",
    "af_pr_merge_required",
  );
}
