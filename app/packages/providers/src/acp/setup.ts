import { ProviderSessionError } from "../adapter";
import { findOption, modeIds, modelsOf, optionId } from "./config";
import type { AcpConfigOption, AcpMcpServer, AcpSessionSetup } from "./protocol";
import { type AcpRpc, AcpRpcError, METHOD_NOT_FOUND } from "./rpc";

export type AcpResumeMethod = "load" | "resume";

export interface OpenedSession {
  sessionId: string;
  setup: AcpSessionSetup;
  resumed: boolean;
  notice?: string;
}

export async function openOrLoad(
  rpc: AcpRpc,
  opts: {
    cwd: string;
    mcpServers: AcpMcpServer[];
    resumeId?: string;
    canLoad: boolean;
    resumeMethod?: AcpResumeMethod;
    strictResume?: boolean;
    failClosedResume?: boolean;
    label: string;
  },
): Promise<OpenedSession> {
  const base = { cwd: opts.cwd, mcpServers: opts.mcpServers };
  let notice: string | undefined;
  if (opts.resumeId) {
    try {
      const setup = await resumeSession(rpc, base, opts);
      return {
        sessionId: setup.sessionId || opts.resumeId,
        setup,
        resumed: true,
      };
    } catch (error) {
      const why = error instanceof Error ? error.message : String(error);
      if (opts.failClosedResume || opts.strictResume) {
        throw new ProviderSessionError(
          "resume_failed",
          `Could not resume ${opts.label} session ${opts.resumeId}: ${why}`,
          "fatal",
        );
      }
      notice = `Could not resume ${opts.label} session ${opts.resumeId} (${why}); started a new one.`;
    }
  }
  const setup = (await rpc.request<AcpSessionSetup>("session/new", base)) ?? {};
  if (typeof setup.sessionId !== "string" || !setup.sessionId) {
    throw new AcpRpcError(-32000, `${opts.label} returned no session id`);
  }
  return { sessionId: setup.sessionId, setup, resumed: false, ...(notice ? { notice } : {}) };
}

async function resumeSession(
  rpc: AcpRpc,
  base: { cwd: string; mcpServers: AcpMcpServer[] },
  opts: {
    resumeId?: string;
    canLoad: boolean;
    resumeMethod?: AcpResumeMethod;
    strictResume?: boolean;
  },
): Promise<AcpSessionSetup> {
  const params = { ...base, sessionId: opts.resumeId };
  if (opts.resumeMethod === "resume") {
    try {
      return (await rpc.request<AcpSessionSetup>("session/resume", params)) ?? {};
    } catch (error) {
      const isMethodNotFound = error instanceof AcpRpcError && error.code === METHOD_NOT_FOUND;
      if (!isMethodNotFound || opts.strictResume) throw error;
    }
  }
  if (!opts.canLoad) throw new Error("the agent can't load sessions");
  return (await rpc.request<AcpSessionSetup>("session/load", params)) ?? {};
}

export function currentMode(setup: AcpSessionSetup): string | undefined {
  const value = setup.modes?.currentModeId ?? findOption(setup.configOptions, "mode")?.currentValue;
  return typeof value === "string" && value ? value : undefined;
}

export async function setMode(
  rpc: AcpRpc,
  sessionId: string,
  setup: AcpSessionSetup,
  mode: string,
): Promise<AcpSessionSetup | undefined> {
  const available = modeIds(setup);
  if (available.length && !available.includes(mode)) return undefined;
  const set = await setOption(rpc, sessionId, setup, "mode", mode);
  if (set) return set.setup;
  await rpc.request("session/set_mode", { sessionId, modeId: mode });
  return { ...setup, modes: { ...setup.modes, currentModeId: mode } };
}

type SetModelResponse = (AcpSessionSetup & { currentModelId?: string; modelId?: string }) | null;

function reportedModelFromResponse(result: SetModelResponse | undefined): string | undefined {
  if (!result || typeof result !== "object") return undefined;
  const fromSetup = modelsOf(result)?.current;
  if (fromSetup) return fromSetup;
  if (typeof result.models?.currentModelId === "string" && result.models.currentModelId) {
    return result.models.currentModelId;
  }
  if (typeof result.currentModelId === "string" && result.currentModelId) {
    return result.currentModelId;
  }
  if (typeof result.modelId === "string" && result.modelId) {
    return result.modelId;
  }
  return undefined;
}

function mergeSetModelSetup(
  setup: AcpSessionSetup,
  result: SetModelResponse | undefined,
  reportedModel: string | undefined,
): AcpSessionSetup {
  if (!result || typeof result !== "object") {
    if (!setup.models) return setup;
    if (reportedModel !== undefined) {
      return { ...setup, models: { ...setup.models, currentModelId: reportedModel } };
    }
    const { currentModelId: _stale, ...restModels } = setup.models;
    return { ...setup, models: restModels };
  }
  const configOptions = Array.isArray(result.configOptions)
    ? result.configOptions
    : setup.configOptions;
  let models: AcpSessionSetup["models"];
  if (result.models) {
    models = { ...setup.models, ...result.models };
  } else if (setup.models) {
    if (reportedModel !== undefined) {
      models = { ...setup.models, currentModelId: reportedModel };
    } else {
      const { currentModelId: _stale, ...restModels } = setup.models;
      models = restModels;
    }
  }
  return {
    ...setup,
    ...(configOptions !== undefined ? { configOptions } : {}),
    ...(models !== undefined ? { models } : {}),
  };
}

export interface SetModelOutcome {
  setup: AcpSessionSetup;
  reportedModel: string | undefined;
}

export async function setModel(
  rpc: AcpRpc,
  sessionId: string,
  setup: AcpSessionSetup,
  model: string,
  label = "Agent",
): Promise<SetModelOutcome> {
  const advertised = modelsOf(setup)?.models ?? [];
  let nextSetup: AcpSessionSetup;
  let reportedModel: string | undefined;
  try {
    const optionResult = await setOption(rpc, sessionId, setup, "model", model);
    if (optionResult) {
      nextSetup = optionResult.setup;
      reportedModel = optionResult.echoed ? modelsOf(nextSetup)?.current : undefined;
    } else {
      const result = await rpc.request<SetModelResponse>("session/set_model", {
        sessionId,
        modelId: model,
      });
      reportedModel = reportedModelFromResponse(result);
      nextSetup = mergeSetModelSetup(setup, result, reportedModel);
    }
  } catch (error) {
    if (error instanceof ProviderSessionError) throw error;
    const detail = error instanceof Error ? error.message : String(error);
    throw new ProviderSessionError(
      "model_unavailable",
      `${label} could not select model "${model}": ${detail}`,
    );
  }
  if (reportedModel !== undefined && reportedModel !== model) {
    throw new ProviderSessionError(
      "model_unavailable",
      `${label} did not switch to requested model "${model}" (reported "${reportedModel}")`,
    );
  }
  if (
    reportedModel === undefined &&
    advertised.length > 0 &&
    !advertised.some((entry) => entry.id === model)
  ) {
    throw new ProviderSessionError(
      "model_unavailable",
      `${label} did not confirm model "${model}" and it is not in the advertised model list`,
    );
  }
  return { setup: nextSetup, reportedModel };
}

async function setOption(
  rpc: AcpRpc,
  sessionId: string,
  setup: AcpSessionSetup,
  category: string,
  value: string,
): Promise<{ setup: AcpSessionSetup; echoed: boolean } | undefined> {
  const option = findOption(setup.configOptions, category);
  const id = option ? optionId(option) : undefined;
  if (!id) return undefined;
  const result = await rpc.request<{ configOptions?: unknown } | null>(
    "session/set_config_option",
    { sessionId, configId: id, value },
  );
  const options = result?.configOptions;
  if (Array.isArray(options)) {
    return {
      setup: { ...setup, configOptions: options as AcpConfigOption[] },
      echoed: true,
    };
  }
  return { setup, echoed: false };
}
