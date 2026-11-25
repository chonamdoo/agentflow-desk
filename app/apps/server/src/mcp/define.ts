import type { Role, ToolContext, ToolScope } from "@codeden/contracts";
import type { z } from "zod";
import type { AppServices } from "../services/container";

export type ServerToolContext<S extends ToolScope = ToolScope> = ToolContext<S> & {
  services: AppServices;
  mcpMethod?: string;
  mcpName?: string;
  mcpSessionId?: string;
  mcpProtocolVersion?: string;
  requestMeta?: Record<string, unknown>;
  requestState?: string;
  extensionHost?: unknown;
};

export interface ServerTool<TInput extends z.ZodType = z.ZodType, S extends ToolScope = ToolScope> {
  name: string;
  description: string;
  roles: readonly Role[];
  scope: S;
  input: TInput;
  alwaysLoad?: boolean;
  isAvailable?: (services: AppServices, caller?: ToolAvailabilityContext, role?: Role) => boolean;
  describeInput?: (
    services: AppServices,
    caller?: ToolAvailabilityContext,
  ) => Promise<Record<string, string>>;
  handler: (input: z.output<TInput>, ctx: ServerToolContext<S>) => Promise<unknown>;
}

export interface ToolAvailabilityContext {
  projectId: string | null;
  sessionId: string | null;
}

export function defineTool<TInput extends z.ZodType, S extends ToolScope>(
  tool: ServerTool<TInput, S>,
): ServerTool<TInput, S> {
  return tool;
}

// biome-ignore lint/suspicious/noExplicitAny: registries hold heterogeneous tools.
export type AnyServerTool = ServerTool<any, ToolScope>;

export interface ToolImage {
  data: string;
  mediaType: string;
}

export class ToolOutput {
  readonly _meta?: Record<string, unknown>;
  readonly structuredContent?: Record<string, unknown>;

  constructor(
    readonly text: string,
    readonly images: ToolImage[] = [],
    opts?: {
      readonly _meta?: Record<string, unknown>;
      readonly structuredContent?: Record<string, unknown>;
    },
  ) {
    if (opts?._meta !== undefined) this._meta = opts._meta;
    if (opts?.structuredContent !== undefined) this.structuredContent = opts.structuredContent;
  }
}

export class ToolError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "ToolError";
  }
}
