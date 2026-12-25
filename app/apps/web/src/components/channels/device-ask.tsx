import {
  capabilityState,
  DEVICE_QUERY_MAX_TIMEOUT_MS,
  type DeviceDiscoveryResponse,
  type DeviceInsertRequest,
  type DeviceQueryKind,
  type DeviceQueryRequest,
  type DeviceQueryResponse,
  type UiLanguage,
} from "@codeden/contracts";
import { skipToken, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { type ReactNode, useCallback, useId, useRef, useState } from "react";
import { NETWORK_KEY } from "@/components/settings/network-password";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { useClient } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { busyLabel, deviceCalendarScope } from "./device-ask-time";
import { loadBots, loadConversationId } from "./personal-api";

const SNAPSHOT_KEY = ["snapshot"] as const;

type Target = { deviceId: string; botId: string; conversationId: string };

const KINDS: readonly { kind: DeviceQueryKind; label: MessageKey; help: MessageKey }[] = [
  {
    kind: "calendar_busy",
    label: "channels.deviceAsk.calendar",
    help: "channels.deviceAsk.calendarHelp",
  },
  {
    kind: "contact_selected",
    label: "channels.deviceAsk.contact",
    help: "channels.deviceAsk.contactHelp",
  },
];

const FAILURES: Record<string, MessageKey> = {
  device_query_denied: "channels.deviceAsk.denied",
  device_query_timed_out: "channels.deviceAsk.timedOut",
  source_unavailable: "channels.deviceAsk.offline",
  permission_changed: "channels.deviceAsk.changed",
  personal_device_query_denied: "channels.deviceAsk.changed",
  capability_unavailable: "channels.deviceAsk.changed",
  device_not_found: "channels.deviceAsk.changed",
  unsupported_device: "channels.deviceAsk.cannot",
};

const NOT_ALLOWED_CODES = new Set(["personal_device_query_denied", "capability_unavailable"]);

const INSERT_LOST_CODES = new Set([
  "permission_changed",
  "personal_device_query_denied",
  "invalid_device_payload",
]);

const INSERT_BLOCKED_CODES = new Set(["capability_unavailable", "provider_disabled"]);

const errorCode = (error: unknown) => (error instanceof ApiRequestError ? error.code : "");

const askingRefused = (error: unknown) =>
  errorCode(error) === "capability_unavailable" &&
  (error as ApiRequestError).capability === "personal_assist.device_query";

const memoryUnknown = (error: unknown) =>
  askingRefused(error) && (error as ApiRequestError).capabilityReason === "missing_dependency";

const insertLost = (error: unknown) =>
  INSERT_LOST_CODES.has(errorCode(error)) || (askingRefused(error) && !memoryUnknown(error));

function insertFailure(error: unknown): MessageKey {
  if (memoryUnknown(error)) return "channels.deviceAsk.insertMemoryUnknown";
  return INSERT_BLOCKED_CODES.has(errorCode(error))
    ? "channels.deviceAsk.insertBlocked"
    : "channels.deviceAsk.insertFailed";
}

function askRequest(kind: DeviceQueryKind, target: Target): DeviceQueryRequest {
  const call = {
    ...target,
    requestId: crypto.randomUUID(),
    timeoutMs: DEVICE_QUERY_MAX_TIMEOUT_MS,
  };
  return kind === "calendar_busy"
    ? { ...call, queryKind: kind, scope: deviceCalendarScope(new Date()) }
    : { ...call, queryKind: kind, scope: { allowedFields: ["displayName", "phone"] } };
}

function insertRequest(answer: DeviceQueryResponse, target: Target): DeviceInsertRequest {
  const call = {
    ...target,
    requestId: answer.requestId,
    permissionVersion: answer.permissionVersion,
  };
  return answer.queryKind === "calendar_busy"
    ? { ...call, queryKind: answer.queryKind, payload: answer.result }
    : { ...call, queryKind: answer.queryKind, payload: answer.result };
}

export function DeviceAsk() {
  const client = useClient();
  const capabilities = useCapabilities();
  const { t } = useI18n();
  const [deviceChoice, setDeviceChoice] = useState("");
  const [botChoice, setBotChoice] = useState("");
  const network = useQuery({
    queryKey: NETWORK_KEY,
    queryFn: () => client.network.status(),
    refetchInterval: 15_000,
  });
  const phones = (network.data?.devices ?? []).filter((d) => d.scope === "mobile:standard");
  const phone = phones.find((d) => d.id === deviceChoice) ?? phones[0];
  const local = network.data?.remote === false;
  const bots = useQuery({
    queryKey: ["personal-connections", "device-ask", "bots"],
    queryFn: ({ signal }) => loadBots(signal),
    enabled: local && phone !== undefined,
    retry: false,
  });
  const bot = bots.data?.find((b) => b.botId === botChoice) ?? bots.data?.[0];
  const conversation = useQuery({
    queryKey: ["personal-connections", "device-ask", "conversation", bot?.botId],
    queryFn: ({ signal }) => loadConversationId(signal, bot?.botId ?? ""),
    enabled: local && phone !== undefined && bot !== undefined,
    retry: false,
  });

  const capability = capabilityState(capabilities, "personal_assist.device_query");
  if (!local || (capability.state === "unavailable" && capability.reason === "not_built"))
    return null;
  const failed = bots.isError || conversation.isError;
  return (
    <section
      className="flex min-w-0 flex-col gap-3 rounded-lg border border-line bg-s1 p-4"
      data-testid="device-ask"
      aria-label={t("channels.deviceAsk.title")}
    >
      <h2 className="font-semibold">{t("channels.deviceAsk.title")}</h2>
      <p className="text-sm text-muted-foreground">{t("channels.deviceAsk.desc")}</p>
      {!phone ? (
        <div className="flex flex-wrap items-center gap-3 text-sm">
          <span>{t("channels.deviceAsk.noPhone")}</span>
          <Button asChild size="sm" variant="outline">
            <Link to="/settings/$section" params={{ section: "updates" }}>
              {t("channels.deviceAsk.connectPhone")}
            </Link>
          </Button>
        </div>
      ) : (
        <>
          <div className="flex flex-wrap gap-3">
            <Pick
              label={t("channels.deviceAsk.phone")}
              testId="device-ask-phone"
              value={phone.id}
              options={phones.map((d) => ({
                value: d.id,
                label: d.label.trim() || d.platform || t("channels.deviceAsk.phone"),
              }))}
              onChange={setDeviceChoice}
            />
            {bot && (
              <Pick
                label={t("channels.deviceAsk.bot")}
                testId="device-ask-bot"
                value={bot.botId}
                options={(bots.data ?? []).map((b) => ({ value: b.botId, label: b.displayName }))}
                onChange={setBotChoice}
              />
            )}
          </div>
          {bots.data?.length === 0 && <p className="text-sm">{t("channels.deviceAsk.noBot")}</p>}
          {failed && (
            <Retry onRetry={() => void (bots.isError ? bots.refetch() : conversation.refetch())} />
          )}
          {bot && conversation.data && (
            <>
              <p className="t-2xs ink3">{t("channels.deviceAsk.botHelp")}</p>
              <Questions
                key={[phone.id, phone.createdAt, conversation.data].join("/")}
                target={{
                  deviceId: phone.id,
                  botId: bot.botId,
                  conversationId: conversation.data,
                }}
              />
            </>
          )}
        </>
      )}
    </section>
  );
}

function Pick({
  label,
  testId,
  value,
  options,
  onChange,
}: {
  label: string;
  testId: string;
  value: string;
  options: { value: string; label: string }[];
  onChange: (value: string) => void;
}) {
  return (
    <div className="flex min-w-0 items-center gap-2 text-sm">
      <span className="shrink-0 text-muted-foreground">{label}</span>
      <Select value={value} onValueChange={onChange}>
        <SelectTrigger aria-label={label} data-testid={testId} className="min-w-0 max-w-full">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {options.map((o) => (
            <SelectItem key={o.value} value={o.value}>
              {o.label}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </div>
  );
}

function Retry({ onRetry }: { onRetry: () => void }) {
  const { t } = useI18n();
  return (
    <div role="alert" className="flex flex-wrap items-center gap-3 text-sm">
      <span>{t("channels.deviceAsk.loadFailed")}</span>
      <Button type="button" size="sm" variant="outline" onClick={onRetry}>
        {t("channels.deviceAsk.retry")}
      </Button>
    </div>
  );
}

function Questions({ target }: { target: Target }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const open = isCapabilityAvailable(useCapabilities(), "personal_assist.device_query");
  const key = ["personal-connections", "device-ask", "ready", target] as const;
  const ready = useQuery({
    queryKey: key,
    queryFn: open
      ? async ({ signal }) => {
          try {
            return await client.network.discoverDeviceQueries(target, signal);
          } catch (error) {
            const code = errorCode(error);
            if (!NOT_ALLOWED_CODES.has(code)) throw error;
            if (code === "capability_unavailable")
              void queryClient.invalidateQueries({ queryKey: SNAPSHOT_KEY });
            return null;
          }
        }
      : skipToken,
    refetchInterval: 5_000,
    gcTime: 0,
    retry: false,
  });
  const refresh = async () => {
    await queryClient.invalidateQueries({ queryKey: SNAPSHOT_KEY });
    await queryClient.invalidateQueries({ queryKey: key });
  };

  const lost = open && ready.isError && <Retry onRetry={() => void ready.refetch()} />;
  if (lost && ready.data === undefined) return lost;
  const found = open ? (ready.data ?? null) : null;
  const preparing = found !== null && !found.online;
  return (
    <>
      {lost}
      {preparing && (
        <ul className="flex flex-col gap-1 text-sm" data-testid="device-ask-prepare">
          <li>{t("channels.deviceAsk.prepareAndroid")}</li>
          <li>{t("channels.deviceAsk.prepareIos")}</li>
        </ul>
      )}
      <ul className="flex flex-col divide-y divide-line">
        {KINDS.map((item) => (
          <Question
            key={item.kind}
            kind={item.kind}
            label={t(item.label)}
            help={t(item.help)}
            target={target}
            ready={found}
            checking={open && ready.data === undefined}
            refresh={refresh}
          />
        ))}
      </ul>
    </>
  );
}

function Question({
  kind,
  label,
  help,
  target,
  ready,
  checking,
  refresh,
}: {
  kind: DeviceQueryKind;
  label: string;
  help: string;
  target: Target;
  ready: DeviceDiscoveryResponse | null;
  checking: boolean;
  refresh: () => Promise<void>;
}) {
  const client = useClient();
  const { lang, t } = useI18n();
  const open = isCapabilityAvailable(useCapabilities(), "personal_assist.device_query");
  const [waiting, setWaiting] = useState(false);
  const [answer, setAnswer] = useState<DeviceQueryResponse | null>(null);
  const [failure, setFailure] = useState<MessageKey | null>(null);
  const ticket = useRef<AbortController | null>(null);
  const stop = useCallback(() => {
    ticket.current?.abort();
    ticket.current = null;
  }, []);
  const mount = useCallback((node: HTMLLIElement | null) => (node ? stop : undefined), [stop]);
  const clear = () => {
    stop();
    setWaiting(false);
    setAnswer(null);
    setFailure(null);
  };
  const permission = useMutation({
    mutationFn: (allow: boolean) =>
      client.network.setDeviceQueryPermission({ ...target, queryKind: kind, allow }),
    onMutate: clear,
    onError: () => setFailure("channels.deviceAsk.permissionFailed"),
    onSettled: refresh,
  });
  const allowed = ready?.allowedKinds.includes(kind) ?? false;
  if (answer && !allowed) setAnswer(null);
  const online = ready?.online ?? false;
  const available = ready?.availableKinds.includes(kind) ?? false;

  const ask = async () => {
    clear();
    const next = new AbortController();
    ticket.current = next;
    setWaiting(true);
    try {
      const data = await client.network.askDevice(askRequest(kind, target), next.signal);
      if (ticket.current === next) setAnswer(data);
    } catch (error) {
      if (ticket.current === next)
        setFailure(FAILURES[errorCode(error)] ?? "channels.deviceAsk.failed");
    } finally {
      if (ticket.current === next) {
        ticket.current = null;
        setWaiting(false);
        void refresh();
      }
    }
  };

  let state: ReactNode = null;
  if (waiting) state = <Badge tone="needs">{t("channels.deviceAsk.waiting")}</Badge>;
  else if (allowed && !online)
    state = <Badge tone="idle">{t("channels.deviceAsk.preparing")}</Badge>;
  else if (allowed && !available)
    state = <Badge tone="needs">{t("channels.deviceAsk.unsupported")}</Badge>;

  return (
    <li ref={mount} className="flex min-w-0 flex-col gap-2 py-3" data-testid={`device-ask-${kind}`}>
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0">
          <div className="t-ui font-medium">{label}</div>
          <p className="t-2xs ink3">{help}</p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          {state}
          {!allowed && !checking && (
            <Button
              type="button"
              size="sm"
              variant="outline"
              disabled={permission.isPending}
              onClick={() => permission.mutate(true)}
            >
              {t("channels.deviceAsk.allow")}
            </Button>
          )}
          {waiting && (
            <Button type="button" size="sm" variant="outline" onClick={clear}>
              {t("channels.deviceAsk.cancel")}
            </Button>
          )}
          {open && available && !waiting && (
            <Button
              type="button"
              size="sm"
              disabled={permission.isPending}
              onClick={() => void ask()}
            >
              {t("channels.deviceAsk.ask")}
            </Button>
          )}
          {allowed && !waiting && (
            <Button
              type="button"
              size="sm"
              variant="outline"
              disabled={permission.isPending}
              onClick={() => permission.mutate(false)}
            >
              {t("channels.deviceAsk.revoke")}
            </Button>
          )}
        </div>
      </div>
      {waiting && <p className="t-2xs ink3">{t("channels.deviceAsk.waitingHelp")}</p>}
      {allowed && online && !available && !waiting && (
        <p className="t-2xs ink3">
          {t(
            kind === "calendar_busy"
              ? "channels.deviceAsk.unsupportedHelp"
              : "channels.deviceAsk.cannot",
          )}
        </p>
      )}
      {failure && (
        <p role="alert" className="text-sm">
          {t(failure)}
        </p>
      )}
      {answer && (
        <div
          role="status"
          className="flex min-w-0 flex-col gap-3 rounded-md bg-sunk p-3 text-sm"
          data-testid={`device-ask-answer-${kind}`}
        >
          <div className="flex flex-wrap items-start justify-between gap-3">
            <Answer answer={answer} lang={lang} />
            <Button type="button" size="sm" variant="outline" onClick={clear}>
              {t("channels.deviceAsk.clear")}
            </Button>
          </div>
          {open && (
            <Insert
              key={answer.requestId}
              answer={answer}
              target={target}
              onLost={() => {
                clear();
                setFailure("channels.deviceAsk.insertLost");
                void refresh();
              }}
            />
          )}
        </div>
      )}
    </li>
  );
}

function Insert({
  answer,
  target,
  onLost,
}: {
  answer: DeviceQueryResponse;
  target: Target;
  onLost: () => void;
}) {
  const client = useClient();
  const { t } = useI18n();
  const notice = useId();
  const insert = useMutation({
    mutationFn: () => client.network.insertDeviceAnswer(insertRequest(answer, target)),
  });
  const code = errorCode(insert.error);
  if (insert.isSuccess || code === "duplicate_request")
    return <p>{t("channels.deviceAsk.inserted")}</p>;
  return (
    <div className="flex min-w-0 flex-col items-start gap-2">
      <p id={notice}>{t("channels.deviceAsk.insertHelp")}</p>
      <Button
        type="button"
        size="sm"
        variant="outline"
        className="max-sm:min-h-11 pointer-coarse:min-h-11"
        aria-describedby={notice}
        disabled={insert.isPending}
        onClick={() =>
          insert.mutate(undefined, {
            onError: (error) => {
              if (insertLost(error)) onLost();
            },
          })
        }
      >
        {t(insert.isPending ? "channels.deviceAsk.inserting" : "channels.deviceAsk.insert")}
      </Button>
      {insert.isError && <p role="alert">{t(insertFailure(insert.error))}</p>}
    </div>
  );
}

function Answer({ answer, lang }: { answer: DeviceQueryResponse; lang: UiLanguage }) {
  const { t } = useI18n();
  if (answer.queryKind === "calendar_busy") {
    const { busy, timeZone } = answer.result;
    if (busy.length === 0) return <p>{t("channels.deviceAsk.free")}</p>;
    return (
      <ul className="flex min-w-0 flex-col gap-1 tabular-nums">
        {[...new Set(busy.map((slot) => busyLabel(slot, timeZone, lang)))].map((label) => (
          <li key={label}>{label}</li>
        ))}
      </ul>
    );
  }
  const { displayName, phone } = answer.result.contact;
  return (
    <dl className="grid min-w-0 grid-cols-[auto_minmax(0,1fr)] gap-x-3 gap-y-1">
      {displayName && (
        <>
          <dt className="text-muted-foreground">{t("channels.deviceAsk.name")}</dt>
          <dd className="break-all">{displayName}</dd>
        </>
      )}
      {phone && (
        <>
          <dt className="text-muted-foreground">{t("channels.deviceAsk.number")}</dt>
          <dd className="break-all">{phone}</dd>
        </>
      )}
    </dl>
  );
}
