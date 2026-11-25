import type { ModelInfo } from "@codeden/contracts";
import type { AcpModel } from "../acp/config";
import { DEFAULT_MODEL_ID } from "../util/model";

const CONFIGURED_MODEL = "The model selected in Grok CLI (its own default)";

const FALLBACK_MODELS: readonly ModelInfo[] = [
  {
    id: "grok-code-fast-1",
    label: "Grok Code Fast 1",
    description: "xAI fast coding model",
    efforts: [],
  },
  {
    id: "grok-4",
    label: "Grok 4",
    description: "xAI flagship reasoning and coding model",
    efforts: [],
  },
  {
    id: "grok-4-fast",
    label: "Grok 4 Fast",
    description: "xAI low-latency Grok 4 model",
    efforts: [],
  },
  {
    id: "grok-3",
    label: "Grok 3",
    description: "xAI general purpose model",
    efforts: [],
  },
  {
    id: "grok-3-mini",
    label: "Grok 3 Mini",
    description: "xAI compact reasoning model",
    efforts: [],
  },
];

function defaultModel(note?: string): ModelInfo {
  return {
    id: DEFAULT_MODEL_ID,
    label: "Default",
    description: note ? `${CONFIGURED_MODEL}. ${note}` : CONFIGURED_MODEL,
    efforts: [],
    isDefault: true,
  };
}

export function fallbackGrokModels(note?: string): ModelInfo[] {
  return [defaultModel(note), ...FALLBACK_MODELS.map((model) => ({ ...model }))];
}

export function grokModelInfos(models: readonly AcpModel[]): ModelInfo[] {
  const seen = new Set<string>();
  const out: ModelInfo[] = [defaultModel()];
  for (const model of models) {
    if (!model.id || model.id === DEFAULT_MODEL_ID || seen.has(model.id)) continue;
    seen.add(model.id);
    out.push({
      id: model.id,
      label: model.name || model.id,
      ...(model.description ? { description: model.description } : {}),
      efforts: [],
    });
  }
  return out;
}
