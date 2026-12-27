import type {
  SecretRequestAnswer,
  SecretRequestField,
  SecretRequestRecord,
  SecretRequestStatus,
} from "@codeden/contracts";
import { Bell, Check, CircleStop, Eye, EyeOff, Globe, Lock, X } from "lucide-react";
import { type KeyboardEvent, useId, useRef, useState } from "react";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { useI18n } from "@/lib/i18n";
import { type SecretRequestLock, secretRequestErrorKey } from "@/lib/secret-requests";
import { cn } from "@/lib/utils";

const CARD =
  "grid min-w-0 grid-cols-[minmax(0,1fr)] gap-3 rounded-[var(--r-xl)] bg-[var(--card)] p-4 text-[length:var(--t-body)] text-[var(--fg)] shadow-[var(--lift-2)]";

const RESULT_ICON = {
  saved: Check,
  declined: X,
  cancelled: CircleStop,
  timed_out: Bell,
} as const satisfies Record<Exclude<SecretRequestStatus, "pending">, typeof Check>;

function CardTitle({ children }: { children: string }) {
  return (
    <div className="grid grid-cols-[20px_minmax(0,1fr)] items-start gap-2">
      <Lock className="mt-0.5 size-5 text-[var(--fg3)]" aria-hidden="true" />
      <h2 className="break-keep text-[length:var(--t-h2)] font-semibold leading-snug [overflow-wrap:anywhere]">
        {children}
      </h2>
    </div>
  );
}

export function SecretRequestLockedCard({
  lock,
  title,
}: {
  lock: SecretRequestLock;
  title?: string;
}) {
  const { t } = useI18n();
  return (
    <section
      data-part="ask"
      data-testid="secret-request-locked"
      data-lock={lock}
      aria-label={t("secretRequest.aria")}
      className={CARD}
    >
      <CardTitle>{title ?? t("secretRequest.genericTitle")}</CardTitle>
      <p className="break-keep [overflow-wrap:anywhere]">{t(`secretRequest.lock.${lock}`)}</p>
    </section>
  );
}

export function SecretRequestCard({
  request,
  lock = null,
  blockedReason = null,
  onAnswer,
}: {
  request: SecretRequestRecord;
  lock?: SecretRequestLock | null;
  blockedReason?: string | null;
  onAnswer: (answer: SecretRequestAnswer) => Promise<void>;
}) {
  const { t } = useI18n();
  const [failure, setFailure] = useState<{ text: string; settled: boolean } | null>(null);
  const answer = async (value: SecretRequestAnswer) => {
    setFailure(null);
    try {
      await onAnswer(value);
    } catch (error) {
      const settled = error instanceof Error && "status" in error && error.status === 409;
      setFailure({ text: t(secretRequestErrorKey(error)), settled });
    }
  };
  const failureLine = (
    <p role="alert" className="break-keep text-[length:var(--t-ui)] text-[var(--failed)]">
      {failure?.text}
    </p>
  );

  if (request.status !== "pending") {
    const Icon = RESULT_ICON[request.status];
    return (
      <div
        data-part="ask"
        data-testid="secret-request-result"
        data-status={request.status}
        className="flex min-w-0 flex-col gap-1"
      >
        <p
          role="status"
          className="flex items-center gap-2 rounded-[var(--r-md)] bg-[var(--s2)] px-3 py-2 text-[length:var(--t-ui)] text-[var(--fg3)]"
        >
          <Icon className="size-4 shrink-0" aria-hidden="true" />
          <span className="min-w-0 [overflow-wrap:anywhere]">
            {t(`secretRequest.status.${request.status}`)}
          </span>
        </p>
        {failure?.settled && failureLine}
      </div>
    );
  }
  if (lock) return <SecretRequestLockedCard lock={lock} title={request.label} />;
  return (
    <section
      data-part="ask"
      data-state="waiting"
      data-testid="secret-request-card"
      data-request-id={request.requestId}
      aria-label={t("secretRequest.aria")}
      className={CARD}
    >
      <CardTitle>{request.label}</CardTitle>
      <p className="break-keep [overflow-wrap:anywhere]">{request.reason}</p>
      {request.url && <SetupPageLink url={request.url} />}
      <SecretForm fields={request.fields} blockedReason={blockedReason} onAnswer={answer} />
      {failure && failureLine}
    </section>
  );
}

function SetupPageLink({ url }: { url: string }) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  if (!url.startsWith("https://")) return null;
  return (
    <>
      <button
        type="button"
        onClick={() => setOpen(true)}
        className="nara-focus-inset inline-flex min-h-6 items-center gap-1.5 justify-self-start text-[var(--fg2)] underline underline-offset-2 hover:text-[var(--fg)] max-md:min-h-11"
      >
        <Globe className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
        {t("secretRequest.openSetup")}
      </button>
      <AlertDialog open={open} onOpenChange={setOpen}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t("secretRequest.openTitle")}</AlertDialogTitle>
            <AlertDialogDescription className="[overflow-wrap:anywhere]">
              {t("secretRequest.openBody", { url })}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t("secretRequest.cancel")}</AlertDialogCancel>
            <AlertDialogAction asChild>
              <a href={url} target="_blank" rel="noopener noreferrer">
                {t("secretRequest.open")}
              </a>
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}

function SecretForm({
  fields,
  blockedReason,
  onAnswer,
}: {
  fields: readonly SecretRequestField[];
  blockedReason: string | null;
  onAnswer: (answer: SecretRequestAnswer) => Promise<void>;
}) {
  const { t } = useI18n();
  const formId = useId();
  const [values, setValues] = useState<ReadonlyMap<string, string>>(new Map());
  const [shown, setShown] = useState<ReadonlySet<string>>(new Set());
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  const filled = (name: string) => (values.get(name) ?? "").trim().length > 0;
  const locked = busy || blockedReason !== null;
  const ready = !locked && fields.every((field) => field.optional || filled(field.name));

  const send = async (answer: SecretRequestAnswer) => {
    if (inFlight.current) return;
    inFlight.current = true;
    setValues(new Map());
    setShown(new Set());
    setBusy(true);
    await onAnswer(answer);
    inFlight.current = false;
    setBusy(false);
  };
  const save = () => {
    if (!ready) return;
    void send({
      type: "save",
      values: Object.fromEntries(
        fields
          .filter((field) => filled(field.name))
          .map((field) => [field.name, values.get(field.name) ?? ""]),
      ),
    });
  };
  const saveOnEnter = (event: KeyboardEvent) => {
    if (event.key === "Enter" && !event.nativeEvent.isComposing) save();
  };

  return (
    <>
      <div className="flex min-w-0 flex-col gap-3 max-md:gap-2">
        {fields.map((field, index) => {
          const id = `${formId}-${index}`;
          const visible = shown.has(field.name);
          return (
            <div key={field.name} className="min-w-0">
              <label
                htmlFor={id}
                className="block pb-1 text-[length:var(--t-ui)] text-[var(--fg3)] [overflow-wrap:anywhere]"
              >
                {field.label}
                {field.optional && ` ${t("secretRequest.optional")}`}
              </label>
              <div className="relative flex">
                <input
                  id={id}
                  type={field.secret && !visible ? "password" : "text"}
                  value={values.get(field.name) ?? ""}
                  placeholder={field.placeholder}
                  autoComplete="off"
                  autoCapitalize="off"
                  autoCorrect="off"
                  spellCheck={false}
                  data-1p-ignore="true"
                  data-lpignore="true"
                  data-bwignore="true"
                  aria-required={!field.optional}
                  disabled={busy}
                  onChange={(event) => {
                    const { value } = event.target;
                    setValues((prev) => new Map(prev).set(field.name, value));
                  }}
                  onKeyDown={saveOnEnter}
                  className={cn(
                    "nara-focus-inset min-h-10 w-full min-w-0 rounded-[var(--r-md)] bg-[var(--sunk)] px-3 py-2 text-[var(--fg)] placeholder:text-[var(--fg3)] max-md:min-h-11 max-md:text-base",
                    field.secret && "pr-[var(--s8u)]",
                  )}
                />
                {field.secret && (
                  <button
                    type="button"
                    aria-label={t("secretRequest.show", { label: field.label })}
                    aria-pressed={visible}
                    onClick={() =>
                      setShown((prev) => {
                        const next = new Set(prev);
                        if (!next.delete(field.name)) next.add(field.name);
                        return next;
                      })
                    }
                    className="nara-focus-inset absolute top-1/2 right-0.5 grid size-9 -translate-y-1/2 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)] max-md:right-0 max-md:size-11"
                  >
                    {visible ? (
                      <EyeOff className="size-5" aria-hidden="true" />
                    ) : (
                      <Eye className="size-5" aria-hidden="true" />
                    )}
                  </button>
                )}
              </div>
            </div>
          );
        })}
      </div>
      <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">{t("secretRequest.expiry")}</p>
      {blockedReason && (
        <p className="text-[length:var(--t-ui)] text-[var(--fg3)]">{blockedReason}</p>
      )}
      <div className="mt-1 flex justify-end gap-2 max-md:mt-0 max-md:flex-col-reverse">
        <button
          type="button"
          disabled={locked}
          onClick={() => void send({ type: "decline" })}
          className="nara-focus-inset inline-flex min-h-9 items-center justify-center rounded-[var(--r-md)] px-4 font-medium text-[var(--fg3)] shadow-[inset_0_0_0_1px_var(--line)] hover:bg-[var(--hov)] hover:text-[var(--fg)] disabled:cursor-default disabled:opacity-40 max-md:min-h-11"
        >
          {t("secretRequest.decline")}
        </button>
        <button
          type="button"
          disabled={!ready}
          onClick={save}
          className="nara-focus-inset inline-flex min-h-9 items-center justify-center rounded-[var(--r-md)] bg-[var(--action)] px-4 font-semibold text-[var(--action-ink)] disabled:cursor-default disabled:bg-[var(--s3)] disabled:text-[var(--fg3)] max-md:min-h-11"
        >
          {t("secretRequest.save")}
        </button>
      </div>
    </>
  );
}
