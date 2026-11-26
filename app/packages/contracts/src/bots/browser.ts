import { z } from "zod";
import { Timestamp } from "../common";

export const BOT_BROWSER_READ_CAPABILITY = "browser.read" as const;
export const BOT_BROWSER_INTERACT_CAPABILITY = "browser.interact" as const;
export const BOT_BROWSER_CONNECTOR_ID = "builtin:bot-browser" as const;

export const BOT_BROWSER_READ_TOOLS = [
  "browser_open",
  "browser_snapshot",
  "browser_screenshot",
  "browser_extract",
  "browser_close",
] as const;

export const BOT_BROWSER_INTERACT_TOOLS = ["browser_click", "browser_type"] as const;

export const BOT_BROWSER_ALL_TOOLS = [
  ...BOT_BROWSER_READ_TOOLS,
  ...BOT_BROWSER_INTERACT_TOOLS,
] as const;

export type BotBrowserReadToolName = (typeof BOT_BROWSER_READ_TOOLS)[number];
export type BotBrowserInteractToolName = (typeof BOT_BROWSER_INTERACT_TOOLS)[number];
export type BotBrowserToolName = (typeof BOT_BROWSER_ALL_TOOLS)[number];

export const BotBrowserStepKindSchema = z.enum([
  "open",
  "snapshot",
  "screenshot",
  "extract",
  "click",
  "type",
  "close",
]);
export type BotBrowserStepKind = z.infer<typeof BotBrowserStepKindSchema>;

export const BotBrowserStepStatusSchema = z.enum([
  "running",
  "succeeded",
  "failed",
  "waiting_approval",
  "blocked_wall",
]);
export type BotBrowserStepStatus = z.infer<typeof BotBrowserStepStatusSchema>;

export const BotBrowserWallKindSchema = z.enum([
  "interstitial",
  "captcha",
  "sign_in",
  "two_factor",
]);
export type BotBrowserWallKind = z.infer<typeof BotBrowserWallKindSchema>;

export const BotBrowserExtractModeSchema = z.enum(["text", "links", "table"]);
export type BotBrowserExtractMode = z.infer<typeof BotBrowserExtractModeSchema>;

export const BotBrowserCapabilityConfigSchema = z
  .object({
    enabled: z.boolean().default(false),
    allowInteract: z.boolean().default(false),
    dedicatedProfile: z.boolean().default(false),
    headed: z.boolean().default(false),
    allowedOrigins: z.array(z.string().min(1).max(256)).max(32).default([]),
  })
  .strict();
export type BotBrowserCapabilityConfig = z.infer<typeof BotBrowserCapabilityConfigSchema>;

export const BotBrowserStepEventSchema = z
  .object({
    botId: z.string().min(1).max(128),
    runId: z.string().min(1).max(128).nullable().optional(),
    stepId: z.string().min(1).max(128),
    kind: BotBrowserStepKindSchema,
    url: z.string().max(2048),
    origin: z.string().max(512),
    title: z.string().max(240).optional(),
    status: BotBrowserStepStatusSchema,
    summary: z.string().max(512).optional(),
    artifactId: z.string().min(1).max(128).optional(),
    wallKind: BotBrowserWallKindSchema.optional(),
    at: Timestamp,
  })
  .strict();
export type BotBrowserStepEvent = z.infer<typeof BotBrowserStepEventSchema>;

export const BotBrowserScreenshotEventSchema = z
  .object({
    botId: z.string().min(1).max(128),
    runId: z.string().min(1).max(128).nullable().optional(),
    artifactId: z.string().min(1).max(128),
    url: z.string().max(2048),
    origin: z.string().max(512),
    width: z.int().positive().max(8192),
    height: z.int().positive().max(8192),
    redacted: z.boolean(),
    capturedAt: Timestamp,
  })
  .strict();
export type BotBrowserScreenshotEvent = z.infer<typeof BotBrowserScreenshotEventSchema>;

export const BotBrowserWallEventSchema = z
  .object({
    botId: z.string().min(1).max(128),
    runId: z.string().min(1).max(128).nullable().optional(),
    wallKind: BotBrowserWallKindSchema,
    url: z.string().max(2048),
    origin: z.string().max(512),
    siteEtld1: z.string().min(1).max(256),
    signal: z.string().min(1).max(256),
    artifactId: z.string().min(1).max(128).nullable().optional(),
    message: z.string().min(1).max(512),
    at: Timestamp,
  })
  .strict();
export type BotBrowserWallEvent = z.infer<typeof BotBrowserWallEventSchema>;
