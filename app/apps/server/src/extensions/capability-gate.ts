import {
  type CapabilityGateResult,
  CapabilityGateResultSchema,
  type ExtensionCapability,
  type ExtensionManifest,
} from "@codeden/contracts";

export interface DiscoveredServerCapabilities {
  readonly protocolVersion?: string;
  readonly providerMcp?: boolean;
  readonly capabilities?: {
    readonly tasks?: unknown;
    readonly skills?: unknown;
    readonly files?: unknown;
    readonly tools?: unknown;
    readonly resources?: unknown;
    readonly extensions?: Readonly<Record<string, unknown>>;
  };
}

export interface LoadedExtensionDescriptor {
  readonly manifest: ExtensionManifest;
  readonly rootDir: string;
  readonly entryPath: string;
  readonly shimId: string;
  readonly metadata: Record<string, unknown>;
  readonly invoke: (request: Record<string, unknown>) => Promise<Record<string, unknown>>;
}

export interface CapabilityGateInput {
  readonly capability: ExtensionCapability;
  readonly discovered: DiscoveredServerCapabilities;
  readonly extensions: ReadonlyMap<ExtensionCapability, LoadedExtensionDescriptor>;
  readonly classBEnabled?: boolean;
  readonly env?: Readonly<Record<string, string | undefined>>;
}

const CAPABILITY_KEY_BY_URI: Readonly<Record<ExtensionCapability, "tasks" | "skills" | "files">> =
  Object.freeze({
    "io.modelcontextprotocol/tasks": "tasks",
    "io.modelcontextprotocol/skills": "skills",
    "io.modelcontextprotocol/files": "files",
  });

export function isExtensionNegotiatedValue(value: unknown): boolean {
  if (value === true) return true;
  if (!value || typeof value !== "object" || Array.isArray(value)) return false;
  const obj = value as { enabled?: unknown; supported?: unknown };
  if (obj.enabled === false || obj.supported === false) return false;
  return true;
}

export function isNativeCapabilityNegotiated(
  capability: ExtensionCapability,
  discovered: DiscoveredServerCapabilities,
): boolean {
  const caps = discovered.capabilities;
  if (!caps) return false;
  const shortKey = CAPABILITY_KEY_BY_URI[capability];
  if (isExtensionNegotiatedValue(caps[shortKey])) {
    return true;
  }
  const extRecord = caps.extensions;
  if (extRecord && Object.hasOwn(extRecord, capability)) {
    return isExtensionNegotiatedValue(extRecord[capability]);
  }
  return false;
}

export function evaluateCapabilityGate(input: CapabilityGateInput): CapabilityGateResult {
  if (isNativeCapabilityNegotiated(input.capability, input.discovered)) {
    return CapabilityGateResultSchema.parse({
      mode: "native",
      capability: input.capability,
    });
  }
  const env = input.env ?? process.env;
  const classBAllowed = input.classBEnabled ?? env.AFDESK_B_OFF !== "1";
  if (classBAllowed) {
    const ext = input.extensions.get(input.capability);
    if (ext) {
      return CapabilityGateResultSchema.parse({
        mode: "extension",
        capability: input.capability,
        extensionId: ext.manifest.id,
        shimId: ext.shimId,
      });
    }
  }
  return CapabilityGateResultSchema.parse({
    mode: "unavailable",
    capability: input.capability,
    code: "capability_unavailable",
  });
}
