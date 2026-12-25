import { z } from "zod";
import { serverOrigin } from "@/lib/api";
import { botFetch } from "@/lib/view-only";
import { readApiErrorMessage } from "./bots-api";

export const MAX_HELPERS = 3;

const HelperSpec = z.looseObject({
  harness: z.string().min(1),
  model: z.string().nullish(),
  accountId: z.string().nullish(),
  role: z.string().nullish(),
  effort: z.string().nullish(),
});
export type HelperSpec = z.infer<typeof HelperSpec>;

const HelperConfig = z.looseObject({
  mode: z.enum(["off", "auto", "manual"]),
  maxConcurrency: z.int().min(1).max(MAX_HELPERS),
  failoverOnLimit: z.boolean().default(false),
  subAgents: z.array(HelperSpec).default([]),
});
export type HelperConfig = z.infer<typeof HelperConfig>;
export type HelperMode = HelperConfig["mode"];

const HelperFields = z.object({
  subagentConfig: HelperConfig.nullish(),
  subagentConfigStatus: z.enum(["missing", "valid", "corrupt"]).default("missing"),
});

const BotDetail = z.object({ bot: HelperFields });

export interface BotHelpers {
  readonly config: HelperConfig;
  readonly corrupt: boolean;
}

const EMPTY_CONFIG: HelperConfig = {
  mode: "off",
  maxConcurrency: 2,
  failoverOnLimit: false,
  subAgents: [],
};

const OWNER_ONLY_CODES: readonly string[] = [
  "subscription_owner_only_required",
  "direct_api_owner_only_chat_required",
];

export class HelpersOwnerOnlyError extends Error {}

export const botHelpersKey = (botId: string) => ["bot-helpers", botId] as const;

function readHelpers(payload: unknown): BotHelpers {
  const { subagentConfig, subagentConfigStatus } = BotDetail.parse(payload).bot;
  return {
    config: subagentConfig ?? EMPTY_CONFIG,
    corrupt: subagentConfigStatus === "corrupt",
  };
}

async function requestBot(botId: string, init: RequestInit, fallback: string): Promise<BotHelpers> {
  const res = await botFetch(`${serverOrigin}/api/bots/${encodeURIComponent(botId)}`, {
    credentials: "include",
    ...init,
  });
  if (!res.ok) {
    const body = (await res
      .clone()
      .json()
      .catch(() => null)) as { error?: { code?: string } } | null;
    const code = body?.error?.code;
    if (code && OWNER_ONLY_CODES.includes(code)) throw new HelpersOwnerOnlyError(code);
    throw new Error(await readApiErrorMessage(res, fallback));
  }
  return readHelpers(await res.json());
}

export function fetchBotHelpers(botId: string, fallback: string, signal?: AbortSignal) {
  return requestBot(botId, { signal, cache: "no-store" }, fallback);
}

export function saveBotHelpers(botId: string, config: HelperConfig | null, fallback: string) {
  return requestBot(
    botId,
    {
      method: "PATCH",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ subagentConfig: config }),
    },
    fallback,
  );
}
