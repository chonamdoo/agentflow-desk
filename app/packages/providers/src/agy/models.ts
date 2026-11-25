import type { ModelInfo } from "@codeden/contracts";
import type { AcpModel } from "../acp/config";
import { DEFAULT_MODEL_ID } from "../util/model";

const CONFIGURED_MODEL = "The model selected in Antigravity (agy)";

const FALLBACK_MODELS: readonly ModelInfo[] = [
  {
    id: "gemini-4-neon-high",
    label: "Gemini 4 Neon (High)",
    efforts: [],
  },
  {
    id: "gemini-4-carbon-high",
    label: "Gemini 4 Carbon (High)",
    efforts: [],
  },
  {
    id: "gemini-4-hydrogen-high",
    label: "Gemini 4 Hydrogen (High)",
    efforts: [],
  },
  {
    id: "claude-opus-5-5-high",
    label: "Claude Opus 5.5 (High)",
    efforts: [],
  },
  {
    id: "claude-sonnet-5-5-high",
    label: "Claude Sonnet 5.5 (High)",
    efforts: [],
  },
  {
    id: "gemini-3.8-flash-high",
    label: "Gemini 3.8 Flash (High)",
    efforts: [],
  },
];

function defaultModel(): ModelInfo {
  return {
    id: DEFAULT_MODEL_ID,
    label: "Default",
    description: CONFIGURED_MODEL,
    efforts: [],
    isDefault: true,
  };
}

export function fallbackAgyModels(): ModelInfo[] {
  return [defaultModel(), ...FALLBACK_MODELS.map((m) => ({ ...m }))];
}

export function parseAgyModelsOutput(stdout: string): ModelInfo[] {
  const seen = new Set<string>();
  const out: ModelInfo[] = [];
  for (const rawLine of stdout.split(/\r?\n/)) {
    const tabIdx = rawLine.indexOf("\t");
    if (tabIdx <= 0) continue;
    const cols = rawLine.split("\t").map((col) => col.trim());
    const id = cols[0] ?? "";
    const label = cols[1] ?? "";
    const description = cols[2] ?? "";
    if (
      !id ||
      id === DEFAULT_MODEL_ID ||
      id.toLowerCase() === "id" ||
      /\s/.test(id) ||
      seen.has(id)
    ) {
      continue;
    }
    seen.add(id);
    out.push({
      id,
      label: label || id,
      ...(description ? { description } : {}),
      efforts: [],
    });
  }
  return out;
}

export function agyModelInfos(models: readonly (AcpModel | ModelInfo)[]): ModelInfo[] {
  const seen = new Set<string>();
  const out: ModelInfo[] = [defaultModel()];
  for (const m of models) {
    if (!m.id || m.id === DEFAULT_MODEL_ID || seen.has(m.id)) continue;
    seen.add(m.id);
    const label = "label" in m ? m.label : m.name;
    out.push({
      id: m.id,
      label: label || m.id,
      ...(m.description ? { description: m.description } : {}),
      efforts: [],
    });
  }
  return out;
}
