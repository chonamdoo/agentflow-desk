import {
  type BotMediaStepParams,
  BotMediaStepParamsSchema,
  type HarnessId,
  isDirectApiHarness,
  PROVIDER_ADAPTER_ID_RE,
  PROVIDER_VAULT_REF_RE,
  type ProviderAuthMode,
  type ProviderBinding,
  type ProviderBindingRequest,
  ProviderBindingRequestSchema,
  VAULT_REF_RE,
  validateProviderEndpoint,
} from "@codeden/contracts/bots";
import { type FormEvent, useEffect, useMemo, useRef, useState } from "react";
import {
  type BotRouteStepRecord,
  type BotRouteStepSlot,
  type SetBotRouteStepInput,
  type UpsertProviderBindingBody,
  useClient,
} from "@/lib/api";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useOptionalSnapshotData } from "@/lib/queries";
import type { BotAnswerView } from "./bot-answer";
import { BotAnswerNow, useBindingAnswer } from "./bot-answer-source";
import { bindingHarnessChoices, bindingHarnessLabel } from "./bot-binding-harness";
import {
  AF_BTN_ACTION,
  AF_BTN_DANGER,
  AF_BTN_SECONDARY,
  AF_INPUT_CLASS,
  AF_SURFACE_WELL,
  StatusGlyph,
  toneSurfaceStyle,
} from "./bot-design-tokens";
import {
  buildBotScopedBindingId,
  getBotRoutingCopy,
  ROUTE_ROLE_PRESETS,
  type RouteRolePreset,
} from "./bot-routing-copy";
import {
  bindingFailure,
  type LocalizedMessage,
  resolveRoutingErrorKey,
} from "./bot-routing-errors";

const BINDING_HARNESS_OPTIONS: readonly HarnessId[] = [
  "ollama",
  "lmstudio",
  "acp",
  "openai-compat",
  "http-media",
];

const ENDPOINT_ALLOWED_HARNESSES: ReadonlySet<HarnessId> = new Set([
  "ollama",
  "lmstudio",
  "acp",
  "openai-compat",
  "http-media",
]);

const HTTP_API_HARNESSES: ReadonlySet<HarnessId> = new Set(["openai-compat", "http-media"]);

const LOOPBACK_HOSTS = new Set<string>(["127.0.0.1", "localhost", "::1", "[::1]"]);

const STEP_SLOT_OPTIONS: readonly BotRouteStepSlot[] = [
  "bot_turn",
  "bot_draft",
  "bot_polish",
  "bot_media",
];

type BindingNoticeState =
  | { readonly kind: "i18n"; readonly key: MessageKey }
  | { readonly kind: "bot_copy"; readonly bindingId: string };

interface EditableRouteStep {
  readonly id: string;
  readonly stepKey: string;
  readonly slot: BotRouteStepSlot;
  readonly bindingId: string;
  readonly requiredCaps: readonly string[];
  readonly originalParamsJson: string;
  readonly originalParams: Record<string, unknown>;
  readonly mediaKind: "image" | "video";
  readonly duration: string;
  readonly resolution: string;
  readonly audio: boolean;
  readonly budgetCeilingMicros: string;
}

function isHttpApiHarness(harness: HarnessId): boolean {
  return HTTP_API_HARNESSES.has(harness);
}

function supportsEndpointHarness(harness: HarnessId): boolean {
  return ENDPOINT_ALLOWED_HARNESSES.has(harness);
}

function parseParamsObjectSafe(raw: string): Record<string, unknown> {
  try {
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed === "object" && parsed !== null && !Array.isArray(parsed)) {
      return { ...(parsed as Record<string, unknown>) };
    }
    return {};
  } catch {
    return {};
  }
}

function parseMediaParamsSafe(raw: string): Partial<BotMediaStepParams> {
  const obj = parseParamsObjectSafe(raw);
  const result = BotMediaStepParamsSchema.safeParse(obj);
  return result.success ? result.data : {};
}

function stepRecordToEditable(record: BotRouteStepRecord, index: number): EditableRouteStep {
  const originalParams = parseParamsObjectSafe(record.paramsJson);
  const media = record.slot === "bot_media" ? parseMediaParamsSafe(record.paramsJson) : {};
  return {
    id: `${record.stepKey}-${index}`,
    stepKey: record.stepKey,
    slot: record.slot,
    bindingId: record.bindingId,
    requiredCaps: [...record.requiredCaps],
    originalParamsJson: record.paramsJson,
    originalParams,
    mediaKind: media.kind ?? "image",
    duration: media.duration ?? "",
    resolution: media.resolution ?? "",
    audio: media.audio ?? false,
    budgetCeilingMicros:
      media.budgetCeilingMicros !== undefined ? String(media.budgetCeilingMicros) : "",
  };
}

function buildMediaParamsJson(step: EditableRouteStep): string | null {
  const payload: Record<string, unknown> = { ...step.originalParams };
  payload.kind = step.mediaKind;

  const duration = step.duration.trim();
  if (duration) {
    payload.duration = duration;
  } else {
    delete payload.duration;
  }

  const resolution = step.resolution.trim();
  if (resolution) {
    payload.resolution = resolution;
  } else {
    delete payload.resolution;
  }

  if (step.mediaKind === "video") {
    payload.audio = step.audio;
  } else {
    delete payload.audio;
  }

  const budgetRaw = step.budgetCeilingMicros.trim();
  if (budgetRaw !== "") {
    payload.budgetCeilingMicros = Number(budgetRaw);
  } else {
    delete payload.budgetCeilingMicros;
  }

  const parsed = BotMediaStepParamsSchema.safeParse(payload);
  return parsed.success ? JSON.stringify(parsed.data) : null;
}

function mapEndpointValidationError(
  harness: HarnessId,
  endpoint: string | null,
): LocalizedMessage | null {
  const err = validateProviderEndpoint(harness, endpoint);
  if (err === null) return null;
  if (err.startsWith("endpoint is required")) {
    return { key: "bots.routing.err.endpointRequired", params: { harness } };
  }
  if (err.startsWith("endpoint is only allowed")) {
    return { key: "bots.routing.err.endpointNotAllowed", params: { harness } };
  }
  if (err.includes("userinfo credentials")) {
    return { key: "bots.routing.err.endpointNoCredentials" };
  }
  if (err.includes("query parameters or fragments")) {
    return { key: "bots.routing.err.endpointNoQueryOrHash" };
  }
  if (err.includes("must use https://")) {
    return { key: "bots.routing.err.endpointHttpsRequired", params: { harness } };
  }
  return { key: "bots.routing.err.endpointInvalidUrl" };
}

function validateBindingInput(input: {
  readonly bindingId: string;
  readonly harness: HarnessId;
  readonly model: string;
  readonly authMode: ProviderAuthMode;
  readonly adapter: string;
  readonly endpoint: string;
  readonly vaultRef: string;
}):
  | { readonly ok: true; readonly binding: ProviderBindingRequest }
  | { readonly ok: false; readonly error: LocalizedMessage } {
  if (!input.bindingId) {
    return { ok: false, error: { key: "bots.routing.err.bindingIdRequired" } };
  }
  if (!input.model) {
    return { ok: false, error: { key: "bots.routing.err.modelRequired" } };
  }
  if (input.harness === "http-media") {
    if (!input.adapter) {
      return { ok: false, error: { key: "bots.routing.err.adapterRequired" } };
    }
    if (!PROVIDER_ADAPTER_ID_RE.test(input.adapter)) {
      return { ok: false, error: { key: "bots.routing.err.invalidAdapter" } };
    }
  }

  const resolvedEndpoint = supportsEndpointHarness(input.harness) ? input.endpoint || null : null;
  const endpointErr = mapEndpointValidationError(input.harness, resolvedEndpoint);
  if (endpointErr !== null) {
    return { ok: false, error: endpointErr };
  }

  if (isHttpApiHarness(input.harness) && input.authMode === "host_cli_login") {
    return {
      ok: false,
      error: {
        key: "bots.routing.err.authModeNotAllowed",
        params: { harness: input.harness },
      },
    };
  }

  if (isHttpApiHarness(input.harness) && resolvedEndpoint !== null) {
    const host = new URL(resolvedEndpoint).hostname.toLowerCase();
    if (!LOOPBACK_HOSTS.has(host) && input.authMode !== "vault_ref") {
      return {
        ok: false,
        error: {
          key: "bots.routing.err.remoteRequiresVaultRef",
          params: { harness: input.harness },
        },
      };
    }
  }

  if (input.authMode === "vault_ref") {
    if (!input.vaultRef) {
      return { ok: false, error: { key: "bots.routing.err.vaultRefRequired" } };
    }
    if (isHttpApiHarness(input.harness)) {
      if (!PROVIDER_VAULT_REF_RE.test(input.vaultRef)) {
        return { ok: false, error: { key: "bots.routing.err.invalidProviderVaultRef" } };
      }
    } else if (!VAULT_REF_RE.test(input.vaultRef)) {
      return { ok: false, error: { key: "bots.routing.err.invalidVaultRef" } };
    }
  }

  const candidate = {
    bindingId: input.bindingId,
    harness: input.harness,
    model: input.model,
    authMode: input.authMode,
    vaultRef: input.authMode === "vault_ref" ? input.vaultRef || null : null,
    endpoint: resolvedEndpoint,
    ...(input.harness === "http-media" ? { adapter: input.adapter || null } : {}),
  };
  const parsed = ProviderBindingRequestSchema.safeParse(candidate);
  if (!parsed.success) {
    return { ok: false, error: { key: "bots.routing.err.invalidBinding" } };
  }
  return { ok: true, binding: parsed.data };
}

function createBlankEditableStep(
  id: string,
  stepKey: string,
  slot: BotRouteStepSlot,
): EditableRouteStep {
  return {
    id,
    stepKey,
    slot,
    bindingId: "",
    requiredCaps: [],
    originalParamsJson: "{}",
    originalParams: {},
    mediaKind: "image",
    duration: "",
    resolution: "",
    audio: false,
    budgetCeilingMicros: "",
  };
}

export interface BotRoutingPanelProps {
  readonly botId: string;
  readonly answer?: BotAnswerView;
  readonly estopActive?: boolean;
  readonly onAnswerChanged?: () => void;
}

export function BotRoutingPanel({
  botId,
  answer,
  estopActive = false,
  onAnswerChanged,
}: BotRoutingPanelProps) {
  const client = useClient();
  const { lang, t } = useI18n();
  const copy = getBotRoutingCopy(lang);
  const providers = useOptionalSnapshotData((s) => s.providers, undefined);
  const harnessChoices = useMemo(
    () => bindingHarnessChoices(BINDING_HARNESS_OPTIONS, providers),
    [providers],
  );
  const [open, setOpen] = useState(false);
  const [loading, setLoading] = useState(false);
  const [loadedBotId, setLoadedBotId] = useState<string | null>(null);
  const [loadError, setLoadError] = useState<MessageKey | null>(null);

  const [bindings, setBindings] = useState<ProviderBinding[]>([]);
  const [steps, setSteps] = useState<EditableRouteStep[]>([]);

  const [bindingId, setBindingId] = useState("");
  const [harness, setHarness] = useState<HarnessId>("openai-compat");
  const [model, setModel] = useState("");
  const [authMode, setAuthMode] = useState<ProviderAuthMode>("vault_ref");
  const [adapter, setAdapter] = useState("");
  const [endpoint, setEndpoint] = useState("");
  const [vaultRef, setVaultRef] = useState("");
  const [bindingBusy, setBindingBusy] = useState(false);
  const [bindingError, setBindingError] = useState<LocalizedMessage | null>(null);
  const [bindingNotice, setBindingNotice] = useState<BindingNoticeState | null>(null);
  const [lastSavedCopyId, setLastSavedCopyId] = useState<string | null>(null);
  const answering = useBindingAnswer({
    botId,
    answer,
    disabled: estopActive || bindingBusy,
    onChanged: onAnswerChanged,
  });

  const [savingBotId, setSavingBotId] = useState<string | null>(null);
  const [stepsError, setStepsError] = useState<LocalizedMessage | null>(null);
  const [stepsNotice, setStepsNotice] = useState<MessageKey | null>(null);

  const activeBotIdRef = useRef(botId);
  activeBotIdRef.current = botId;
  const loadGenerationRef = useRef(0);
  const lastSavedGenerationRef = useRef(0);
  const stepIdCounterRef = useRef(0);

  const stepsBusy = savingBotId === botId;
  const routeDataReady = loadedBotId === botId && !loading && loadError === null;
  const visibleSteps = loadedBotId === botId ? steps : [];
  const trimmedBindingId = bindingId.trim();
  const editingExistingBinding =
    trimmedBindingId.length > 0 &&
    trimmedBindingId !== lastSavedCopyId &&
    bindings.some((item) => item.bindingId === trimmedBindingId);

  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    const fetchGeneration = ++loadGenerationRef.current;
    setLoading(true);
    setLoadedBotId(null);
    setLoadError(null);
    setSteps([]);
    setStepsError(null);
    setStepsNotice(null);
    setLastSavedCopyId(null);
    setBindingNotice(null);

    const targetBotId = botId;
    void (async () => {
      try {
        const [loadedBindings, loadedSteps] = await Promise.all([
          client.listProviderBindings(),
          client.listBotRouteSteps(targetBotId),
        ]);
        if (
          cancelled ||
          fetchGeneration !== loadGenerationRef.current ||
          fetchGeneration < lastSavedGenerationRef.current
        ) {
          return;
        }
        setBindings(loadedBindings);
        setSteps(loadedSteps.map(stepRecordToEditable));
        setLoadedBotId(targetBotId);
      } catch (err) {
        if (
          cancelled ||
          fetchGeneration !== loadGenerationRef.current ||
          fetchGeneration < lastSavedGenerationRef.current
        ) {
          return;
        }
        setLoadError(resolveRoutingErrorKey(err, "bots.routing.loadError"));
      } finally {
        if (
          !cancelled &&
          fetchGeneration === loadGenerationRef.current &&
          fetchGeneration >= lastSavedGenerationRef.current
        ) {
          setLoading(false);
        }
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [open, botId, client]);

  const handleHarnessChange = (nextHarness: HarnessId) => {
    setHarness(nextHarness);
    setBindingError(null);
    setBindingNotice(null);
    setLastSavedCopyId(null);
    if (isHttpApiHarness(nextHarness) && authMode === "host_cli_login") {
      setAuthMode("vault_ref");
    } else if (!supportsEndpointHarness(nextHarness)) {
      setAuthMode(
        harnessChoices.find((choice) => choice.harness === nextHarness)?.authMode ??
          "host_cli_login",
      );
      setEndpoint("");
      setVaultRef("");
    }
    if (nextHarness !== "http-media") {
      setAdapter("");
    }
  };

  const handleSelectBindingForEdit = (binding: ProviderBinding) => {
    setBindingId(binding.bindingId);
    setHarness(binding.harness);
    setModel(binding.model);
    setAuthMode(binding.authMode);
    setAdapter(binding.adapter ?? "");
    setEndpoint(binding.endpoint ?? "");
    setVaultRef(binding.vaultRef ?? "");
    setBindingError(null);
    setBindingNotice(null);
    setLastSavedCopyId(null);
  };

  const persistBinding = async (targetBindingId: string, mode: "in_place" | "bot_copy") => {
    setBindingError(null);
    setBindingNotice(null);
    const validation = validateBindingInput({
      bindingId: targetBindingId,
      harness,
      model: model.trim(),
      authMode,
      adapter: adapter.trim(),
      endpoint: endpoint.trim(),
      vaultRef: vaultRef.trim(),
    });
    if (!validation.ok) {
      setBindingError(validation.error);
      return;
    }
    const body: UpsertProviderBindingBody = {
      harness: validation.binding.harness,
      model: validation.binding.model,
      authMode: validation.binding.authMode,
      vaultRef: validation.binding.vaultRef ?? null,
      endpoint: validation.binding.endpoint ?? null,
      ...(validation.binding.adapter !== undefined ? { adapter: validation.binding.adapter } : {}),
    };
    setBindingBusy(true);
    try {
      const changes = isDirectApiHarness(body.harness)
        ? []
        : await client.previewProviderBinding(targetBindingId, body);
      if (changes.length > 0) {
        answering.confirmSave(targetBindingId, changes, () =>
          saveBinding(targetBindingId, body, mode),
        );
        return;
      }
    } catch (err) {
      setBindingError(bindingFailure(err, "bots.routing.err.saveBindingFailed"));
      return;
    } finally {
      setBindingBusy(false);
    }
    await saveBinding(targetBindingId, body, mode);
  };

  const saveBinding = async (
    targetBindingId: string,
    body: UpsertProviderBindingBody,
    mode: "in_place" | "bot_copy",
  ) => {
    setBindingBusy(true);
    try {
      const saved = await client.upsertProviderBinding(targetBindingId, body);
      setBindings((prev) =>
        [...prev.filter((item) => item.bindingId !== saved.bindingId), saved].sort((a, b) =>
          a.bindingId.localeCompare(b.bindingId),
        ),
      );
      if (mode === "bot_copy") {
        setBindingId(saved.bindingId);
        setLastSavedCopyId(saved.bindingId);
        setBindingNotice({ kind: "bot_copy", bindingId: saved.bindingId });
      } else {
        setLastSavedCopyId(null);
        setBindingNotice({ kind: "i18n", key: "bots.routing.bindingSaved" });
        onAnswerChanged?.();
      }
    } catch (err) {
      setBindingError(bindingFailure(err, "bots.routing.err.saveBindingFailed"));
    } finally {
      setBindingBusy(false);
    }
  };

  const handleSaveBinding = async (event: FormEvent) => {
    event.preventDefault();
    await persistBinding(bindingId.trim(), "in_place");
  };

  const handleSaveBotCopy = async () => {
    const existingIds = new Set(bindings.map((item) => item.bindingId));
    const scopedId = buildBotScopedBindingId(botId, harness, model.trim(), existingIds);
    await persistBinding(scopedId, "bot_copy");
  };

  const nextStepId = () => {
    stepIdCounterRef.current += 1;
    return `step-${stepIdCounterRef.current}`;
  };

  const handleAddStep = () => {
    if (!routeDataReady) return;
    const nextIndex = steps.length;
    const defaultSlot: BotRouteStepSlot =
      nextIndex === 0 ? "bot_turn" : nextIndex === 1 ? "bot_polish" : "bot_media";
    setSteps((prev) => [
      ...prev,
      createBlankEditableStep(nextStepId(), `step-${nextIndex + 1}`, defaultSlot),
    ]);
    setStepsError(null);
    setStepsNotice(null);
  };

  const handleApplyRolePreset = (preset: RouteRolePreset) => {
    if (!routeDataReady) return;
    setSteps(
      preset.steps.map((presetStep) =>
        createBlankEditableStep(nextStepId(), presetStep.stepKey, presetStep.slot),
      ),
    );
    setStepsError(null);
    setStepsNotice(null);
  };

  const updateStep = (id: string, patch: Partial<EditableRouteStep>) => {
    if (!routeDataReady) return;
    setSteps((prev) => prev.map((step) => (step.id === id ? { ...step, ...patch } : step)));
    setStepsError(null);
    setStepsNotice(null);
  };

  const removeStep = (id: string) => {
    if (!routeDataReady) return;
    setSteps((prev) => prev.filter((step) => step.id !== id));
    setStepsError(null);
    setStepsNotice(null);
  };

  const handleSaveSteps = async (event: FormEvent) => {
    event.preventDefault();
    if (!routeDataReady) return;
    setStepsError(null);
    setStepsNotice(null);
    const payloadSteps: SetBotRouteStepInput[] = [];
    const bindingsById = new Map(bindings.map((item) => [item.bindingId, item]));
    for (let index = 0; index < steps.length; index += 1) {
      const step = steps[index];
      if (!step) continue;
      const trimmedStepKey = step.stepKey.trim();
      if (!trimmedStepKey) {
        setStepsError({ key: "bots.routing.err.stepKeyRequired" });
        return;
      }
      if (!step.bindingId.trim()) {
        setStepsError({ key: "bots.routing.missingBinding" });
        return;
      }
      const selectedBinding = bindingsById.get(step.bindingId);
      if (selectedBinding) {
        if (step.slot === "bot_media" && selectedBinding.harness !== "http-media") {
          setStepsError({ key: "bots.routing.err.mediaSlotRequiresHttpMedia" });
          return;
        }
        if (step.slot !== "bot_media" && selectedBinding.harness === "http-media") {
          setStepsError({
            key: "bots.routing.err.textSlotRejectsHttpMedia",
            params: { slot: step.slot },
          });
          return;
        }
      }

      let paramsJson = step.originalParamsJson.trim() ? step.originalParamsJson : "{}";
      if (step.slot === "bot_media") {
        if (step.mediaKind === "video" && index !== steps.length - 1) {
          setStepsError({ key: "bots.routing.videoMustBeLast" });
          return;
        }
        const built = buildMediaParamsJson(step);
        if (built === null) {
          setStepsError({ key: "bots.routing.err.invalidMediaParams" });
          return;
        }
        paramsJson = built;
      }
      payloadSteps.push({
        seq: index + 1,
        stepKey: trimmedStepKey,
        slot: step.slot,
        bindingId: step.bindingId,
        ...(step.requiredCaps.length > 0 ? { requiredCaps: [...step.requiredCaps] } : {}),
        paramsJson,
      });
    }
    const targetBotId = botId;
    setSavingBotId(targetBotId);
    try {
      const saved = await client.setBotRouteSteps(targetBotId, { steps: payloadSteps });
      if (activeBotIdRef.current !== targetBotId) return;
      const saveGeneration = ++loadGenerationRef.current;
      lastSavedGenerationRef.current = saveGeneration;
      setSteps(saved.map(stepRecordToEditable));
      setLoadedBotId(targetBotId);
      setLoadError(null);
      setLoading(false);
      setStepsNotice("bots.routing.stepsSaved");
    } catch (err) {
      if (activeBotIdRef.current !== targetBotId) return;
      setStepsError({ key: resolveRoutingErrorKey(err, "bots.routing.err.saveStepsFailed") });
    } finally {
      setSavingBotId((prev) => (prev === targetBotId ? null : prev));
    }
  };

  const routeControlsDisabled = estopActive || !routeDataReady || stepsBusy;

  return (
    <details
      open={open}
      onToggle={(event) => setOpen(event.currentTarget.open)}
      data-testid="bot-routing-panel"
      className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3 py-2"
    >
      <summary className="flex cursor-pointer list-none items-center justify-between gap-2 text-[length:var(--t-2xs)] font-semibold text-foreground">
        <span>{t("bots.routing.title")}</span>
        <span className="font-mono text-[length:var(--t-2xs)] text-muted-foreground tabular-nums">
          {visibleSteps.length}
        </span>
      </summary>

      <div className="mt-2.5 flex flex-col gap-3">
        {loading ? (
          <p className="text-[length:var(--t-2xs)] text-muted-foreground">
            {t("bots.routing.loading")}
          </p>
        ) : null}
        {loadError ? (
          <p role="alert" className="text-[length:var(--t-2xs)] text-destructive">
            {t(loadError)}
          </p>
        ) : null}

        <div className={`${AF_SURFACE_WELL} flex flex-col gap-2 p-2.5`}>
          <p className="text-[length:var(--t-2xs)] font-bold tracking-[0.1em] text-muted-foreground uppercase">
            {t("bots.routing.bindingsHeading")}
          </p>

          {answer ? <BotAnswerNow answer={answer} /> : null}

          {bindings.length === 0 ? (
            routeDataReady ? (
              <p className="text-[length:var(--t-2xs)] text-muted-foreground">
                {t("bots.routing.noBindings")}
              </p>
            ) : null
          ) : (
            <ul className="flex flex-col gap-[var(--s2u)]" data-testid="bot-bindings-list">
              {bindings.map((item) => (
                <li
                  key={item.bindingId}
                  className="flex flex-wrap items-center gap-[var(--s1u)] rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s1u)]"
                >
                  <button
                    type="button"
                    onClick={() => handleSelectBindingForEdit(item)}
                    className="flex min-w-0 grow basis-48 flex-wrap items-center justify-between gap-x-2 rounded-[var(--r-sm)] px-2 py-1 text-left font-mono text-[length:var(--t-2xs)] hover:bg-[var(--s2,var(--secondary))]"
                  >
                    <span className="max-w-full truncate font-semibold text-foreground">
                      {item.bindingId}
                    </span>
                    <span className="max-w-full truncate text-muted-foreground">
                      {bindingHarnessLabel(harnessChoices, item.harness)} · {item.model}
                    </span>
                  </button>
                  {answering.controlFor(item.bindingId)}
                </li>
              ))}
            </ul>
          )}
          {answering.message}

          <form onSubmit={handleSaveBinding} className="flex flex-col gap-1.5 pt-1">
            <div className="grid grid-cols-2 gap-1.5">
              <label className="flex flex-col gap-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                <span>{t("bots.routing.bindingId")}</span>
                <input
                  value={bindingId}
                  onChange={(event) => {
                    setBindingId(event.target.value);
                    setLastSavedCopyId(null);
                  }}
                  placeholder="venice-video"
                  data-testid="binding-id-input"
                  className={AF_INPUT_CLASS}
                />
              </label>
              <label className="flex flex-col gap-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                <span>{t("bots.routing.harness")}</span>
                <select
                  value={harness}
                  onChange={(event) => handleHarnessChange(event.target.value)}
                  data-testid="binding-harness-select"
                  className={AF_INPUT_CLASS}
                >
                  {!harnessChoices.some((choice) => choice.harness === harness) ? (
                    <option value={harness}>{harness}</option>
                  ) : null}
                  {harnessChoices.map((choice) => (
                    <option key={choice.harness} value={choice.harness}>
                      {choice.label}
                    </option>
                  ))}
                </select>
              </label>
            </div>

            <div className="grid grid-cols-2 gap-1.5">
              <label className="flex flex-col gap-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                <span>{t("bots.routing.model")}</span>
                <input
                  value={model}
                  onChange={(event) => {
                    setModel(event.target.value);
                    setLastSavedCopyId(null);
                  }}
                  placeholder="wan-2.6-image-to-video"
                  data-testid="binding-model-input"
                  className={AF_INPUT_CLASS}
                />
              </label>
              <label className="flex flex-col gap-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                <span>{t("bots.routing.authMode")}</span>
                <select
                  value={authMode}
                  onChange={(event) => {
                    setAuthMode(event.target.value as ProviderAuthMode);
                    setLastSavedCopyId(null);
                  }}
                  data-testid="binding-auth-mode-select"
                  className={AF_INPUT_CLASS}
                >
                  {!isHttpApiHarness(harness) ? (
                    <option value="host_cli_login">host_cli_login</option>
                  ) : null}
                  <option value="vault_ref">vault_ref</option>
                  <option value="none">none</option>
                </select>
              </label>
            </div>

            {harness === "http-media" ? (
              <label className="flex flex-col gap-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                <span>{t("bots.routing.adapter")}</span>
                <input
                  value={adapter}
                  onChange={(event) => {
                    setAdapter(event.target.value);
                    setLastSavedCopyId(null);
                  }}
                  placeholder="venice"
                  data-testid="binding-adapter-input"
                  className={AF_INPUT_CLASS}
                />
              </label>
            ) : null}

            {supportsEndpointHarness(harness) ? (
              <label className="flex flex-col gap-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                <span>{t("bots.routing.endpoint")}</span>
                <input
                  value={endpoint}
                  onChange={(event) => {
                    setEndpoint(event.target.value);
                    setLastSavedCopyId(null);
                  }}
                  placeholder={
                    isHttpApiHarness(harness)
                      ? "https://api.venice.ai/api/v1"
                      : "http://127.0.0.1:11434"
                  }
                  data-testid="binding-endpoint-input"
                  className={AF_INPUT_CLASS}
                />
              </label>
            ) : null}

            {authMode === "vault_ref" ? (
              <label className="flex flex-col gap-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                <span>{t("bots.routing.vaultRef")}</span>
                <input
                  value={vaultRef}
                  onChange={(event) => {
                    setVaultRef(event.target.value);
                    setLastSavedCopyId(null);
                  }}
                  placeholder="vault:provider.venice.apiKey"
                  data-testid="binding-vault-ref-input"
                  className={AF_INPUT_CLASS}
                />
              </label>
            ) : null}

            {editingExistingBinding ? (
              <div
                role="note"
                data-testid="binding-shared-warning"
                style={toneSurfaceStyle()}
                className="flex items-start gap-2 rounded-[var(--r-md)] px-2.5 py-2 text-[length:var(--t-2xs)] leading-[1.45] text-foreground"
              >
                <StatusGlyph
                  kind="alert"
                  className="mt-0.5 size-3.5 shrink-0 text-[var(--needs,var(--status-waiting))]"
                />
                <span>{copy.sharedBindingWarning(trimmedBindingId)}</span>
              </div>
            ) : null}

            {bindingError ? (
              <p
                role="alert"
                data-testid="binding-form-error"
                className="text-[length:var(--t-2xs)] text-destructive"
              >
                {t(bindingError.key, bindingError.params)}
              </p>
            ) : null}
            {bindingNotice ? (
              <p
                data-testid="binding-form-notice"
                className="text-[length:var(--t-2xs)] text-status-done"
              >
                {bindingNotice.kind === "bot_copy"
                  ? copy.botCopySavedNotice(bindingNotice.bindingId)
                  : t(bindingNotice.key)}
              </p>
            ) : null}

            <div className="flex flex-wrap items-center justify-end gap-1.5 pt-0.5">
              {editingExistingBinding ? (
                <button
                  type="button"
                  disabled={estopActive || bindingBusy}
                  onClick={() => void handleSaveBotCopy()}
                  data-testid="binding-save-bot-copy-btn"
                  className={AF_BTN_ACTION}
                >
                  {copy.saveBotCopyButton}
                </button>
              ) : null}
              <button
                type="submit"
                disabled={estopActive || bindingBusy}
                data-testid="binding-save-btn"
                className={AF_BTN_SECONDARY}
              >
                {t("bots.routing.saveBinding")}
              </button>
            </div>
          </form>
        </div>

        <form onSubmit={handleSaveSteps} className={`${AF_SURFACE_WELL} flex flex-col gap-2 p-2.5`}>
          <div className="flex items-center justify-between gap-2">
            <p className="text-[length:var(--t-2xs)] font-bold tracking-[0.1em] text-muted-foreground uppercase">
              {t("bots.routing.stepsHeading")}
            </p>
            <button
              type="button"
              disabled={routeControlsDisabled}
              onClick={handleAddStep}
              data-testid="route-step-add-btn"
              className={AF_BTN_SECONDARY}
            >
              {t("bots.routing.addStep")}
            </button>
          </div>
          <p
            data-testid="route-steps-unused"
            className="text-[length:var(--t-2xs)] text-muted-foreground"
          >
            {t("bots.routing.stepsUnused")}
          </p>

          <div
            data-testid="route-role-presets"
            className="flex flex-col gap-1 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-2 py-1.5"
          >
            <span className="text-[length:var(--t-2xs)] font-semibold text-muted-foreground">
              {copy.presetsHeading}
            </span>
            <div className="flex flex-wrap gap-1.5">
              {ROUTE_ROLE_PRESETS.map((preset) => (
                <button
                  key={preset.id}
                  type="button"
                  disabled={routeControlsDisabled}
                  onClick={() => handleApplyRolePreset(preset)}
                  data-testid={preset.testId}
                  className="rounded-[var(--r-sm)] border border-[var(--line-2,var(--input))] bg-[var(--s2,var(--secondary))] px-2 py-1 text-[length:var(--t-2xs)] font-medium text-foreground transition-colors hover:bg-[var(--s3,var(--accent))] disabled:cursor-not-allowed disabled:opacity-40"
                >
                  {copy.presetLabels[preset.id]}
                </button>
              ))}
            </div>
          </div>

          {visibleSteps.length === 0 ? (
            <p className="text-[length:var(--t-2xs)] text-muted-foreground">
              {t("bots.routing.noSteps")}
            </p>
          ) : (
            <ol className="flex flex-col gap-2" data-testid="route-steps-list">
              {visibleSteps.map((step, index) => (
                <li
                  key={step.id}
                  data-testid={`route-step-${index}`}
                  className="flex flex-col gap-1.5 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-2"
                >
                  <div className="flex items-center justify-between gap-1.5">
                    <span className="font-mono text-[length:var(--t-2xs)] font-semibold text-muted-foreground">
                      #{index + 1}
                    </span>
                    <button
                      type="button"
                      disabled={routeControlsDisabled}
                      onClick={() => removeStep(step.id)}
                      className={AF_BTN_DANGER}
                    >
                      {t("bots.routing.removeStep")}
                    </button>
                  </div>

                  <div className="grid grid-cols-2 gap-1.5">
                    <label className="flex flex-col gap-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                      <span>{t("bots.routing.stepKey")}</span>
                      <input
                        value={step.stepKey}
                        disabled={routeControlsDisabled}
                        onChange={(event) => updateStep(step.id, { stepKey: event.target.value })}
                        data-testid={`route-step-key-${index}`}
                        className={AF_INPUT_CLASS}
                      />
                    </label>
                    <label className="flex flex-col gap-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                      <span>{t("bots.routing.slot")}</span>
                      <select
                        value={step.slot}
                        disabled={routeControlsDisabled}
                        onChange={(event) =>
                          updateStep(step.id, { slot: event.target.value as BotRouteStepSlot })
                        }
                        data-testid={`route-step-slot-${index}`}
                        className={AF_INPUT_CLASS}
                      >
                        {STEP_SLOT_OPTIONS.map((slotOption) => (
                          <option key={slotOption} value={slotOption}>
                            {copy.slotLabels[slotOption]}
                          </option>
                        ))}
                      </select>
                    </label>
                  </div>

                  <label className="flex flex-col gap-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                    <span>{t("bots.routing.binding")}</span>
                    <select
                      value={step.bindingId}
                      disabled={routeControlsDisabled}
                      onChange={(event) => updateStep(step.id, { bindingId: event.target.value })}
                      data-testid={`route-step-binding-${index}`}
                      className={AF_INPUT_CLASS}
                    >
                      <option value="">{t("bots.routing.selectBinding")}</option>
                      {bindings.map((binding) => (
                        <option key={binding.bindingId} value={binding.bindingId}>
                          {binding.bindingId} (
                          {bindingHarnessLabel(harnessChoices, binding.harness)})
                        </option>
                      ))}
                    </select>
                  </label>

                  {step.slot === "bot_media" ? (
                    <div className="grid grid-cols-2 gap-1.5 pt-0.5">
                      <label className="flex flex-col gap-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                        <span>{t("bots.routing.mediaKind")}</span>
                        <select
                          value={step.mediaKind}
                          disabled={routeControlsDisabled}
                          onChange={(event) =>
                            updateStep(step.id, {
                              mediaKind: event.target.value as "image" | "video",
                            })
                          }
                          data-testid={`route-step-media-kind-${index}`}
                          className={AF_INPUT_CLASS}
                        >
                          <option value="image">{t("bots.routing.mediaKindImage")}</option>
                          <option value="video">{t("bots.routing.mediaKindVideo")}</option>
                        </select>
                      </label>
                      <label className="flex flex-col gap-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                        <span>{t("bots.routing.duration")}</span>
                        <input
                          value={step.duration}
                          disabled={routeControlsDisabled}
                          onChange={(event) =>
                            updateStep(step.id, { duration: event.target.value })
                          }
                          placeholder="5s"
                          data-testid={`route-step-duration-${index}`}
                          className={AF_INPUT_CLASS}
                        />
                      </label>
                      <label className="flex flex-col gap-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                        <span>{t("bots.routing.resolution")}</span>
                        <input
                          value={step.resolution}
                          disabled={routeControlsDisabled}
                          onChange={(event) =>
                            updateStep(step.id, { resolution: event.target.value })
                          }
                          placeholder="720p"
                          data-testid={`route-step-resolution-${index}`}
                          className={AF_INPUT_CLASS}
                        />
                      </label>
                      <label className="flex flex-col gap-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                        <span>{t("bots.routing.budgetCeiling")}</span>
                        <input
                          type="number"
                          min={0}
                          step={1}
                          value={step.budgetCeilingMicros}
                          disabled={routeControlsDisabled}
                          onChange={(event) =>
                            updateStep(step.id, { budgetCeilingMicros: event.target.value })
                          }
                          placeholder="500000"
                          data-testid={`route-step-budget-${index}`}
                          className={AF_INPUT_CLASS}
                        />
                      </label>
                      {step.mediaKind === "video" ? (
                        <label className="col-span-2 flex items-center gap-2 pt-0.5 text-[length:var(--t-2xs)] text-foreground">
                          <input
                            type="checkbox"
                            checked={step.audio}
                            disabled={routeControlsDisabled}
                            onChange={(event) =>
                              updateStep(step.id, { audio: event.target.checked })
                            }
                            data-testid={`route-step-audio-${index}`}
                          />
                          <span>{t("bots.routing.audio")}</span>
                        </label>
                      ) : null}
                    </div>
                  ) : null}
                </li>
              ))}
            </ol>
          )}

          {stepsError ? (
            <p
              role="alert"
              data-testid="route-steps-error"
              className="text-[length:var(--t-2xs)] text-destructive"
            >
              {t(stepsError.key, stepsError.params)}
            </p>
          ) : null}
          {stepsNotice ? (
            <p className="text-[length:var(--t-2xs)] text-status-done">{t(stepsNotice)}</p>
          ) : null}

          <div className="flex justify-end pt-0.5">
            <button
              type="submit"
              disabled={routeControlsDisabled}
              data-testid="route-steps-save-btn"
              className={AF_BTN_ACTION}
            >
              {t("bots.routing.saveSteps")}
            </button>
          </div>
        </form>
      </div>
      {answering.dialog}
    </details>
  );
}
