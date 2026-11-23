import { z } from "zod";
import { conflict, ServiceError } from "../services/errors";
import { parsePrUrl } from "./pr-observer-github";
import type { AfInvokerLike } from "./routes-table";

const PrBoard = z.object({
  prs: z.array(z.object({ url: z.string(), number: z.number().int().positive().optional() })),
});
const ProjectBoard = PrBoard.extend({ schema: z.literal("af-board/1") });
const AllBoards = z.object({
  schema: z.literal("af-board/1"),
  projects: z.array(z.object({ board: PrBoard })),
});

type PrIdentity = NonNullable<ReturnType<typeof parsePrUrl>>;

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

export async function assertGenericPrMergeAllowed(
  invoker: AfInvokerLike,
  cwd: string,
  target: PrIdentity,
): Promise<void> {
  let owned: boolean;
  try {
    const all = AllBoards.parse(await readBoard(invoker, cwd, ["status", "--all", "--board"]));
    owned =
      all.projects.some(({ board }) => containsPr(board, target)) ||
      containsPr(ProjectBoard.parse(await readBoard(invoker, cwd, ["status", "--board"])), target);
  } catch {
    throw new ServiceError(
      503,
      "af_pr_ownership_unavailable",
      "Could not verify AgentFlow ownership of this pull request.",
    );
  }
  if (owned) {
    throw conflict(
      "Use af merge --run <run> --expect <sha> with the recorded completion SHA.",
      "af_pr_merge_required",
    );
  }
}
