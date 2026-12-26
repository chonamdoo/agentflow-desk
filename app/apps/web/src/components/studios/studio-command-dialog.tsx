import { AlertTriangle, CheckCircle2, Play, Terminal } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { ApiRequestError } from "@/lib/api/http";
import type { StudiosApi } from "@/lib/api/studios-api";
import {
  type StudioBotCommandRequest,
  StudioBotCommandRequestSchema,
  type StudioBotCommandResponse,
} from "@/lib/api/studios-wire";
import { useI18n } from "@/lib/i18n";

export interface StudioCommandDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  studiosApi: Pick<StudiosApi, "executeStudioBotCommand">;
  canRunBotCommand: boolean;
  readOnly?: boolean;
  initialCommand?: string;
  initialExpectedSha256?: string;
  onMutated?: () => void | Promise<void>;
}

type BotCommandVerb = "recipes" | "create" | "run" | "status" | "vault" | "approve";

const MUTATING_VERBS = new Set<BotCommandVerb>(["create", "run", "approve"]);

const COMMAND_PRESETS: ReadonlyArray<{ label: string; template: string }> = [
  { label: "/bot recipes", template: "/bot recipes" },
  { label: "/bot status", template: "/bot status" },
  { label: "/bot vault", template: "/bot vault" },
  { label: "/bot create", template: "/bot create " },
  { label: "/bot run", template: "/bot run " },
  { label: "/bot approve", template: "/bot approve " },
];

function extractVerb(command: string): BotCommandVerb | null {
  const parts = command.trim().split(/\s+/);
  if (parts[0] !== "/bot" || parts.length < 2) return null;
  const verb = parts[1];
  if (
    verb === "recipes" ||
    verb === "create" ||
    verb === "run" ||
    verb === "status" ||
    verb === "vault" ||
    verb === "approve"
  ) {
    return verb;
  }
  return null;
}

function StudioCommandDialogBody({
  studiosApi,
  canRunBotCommand,
  readOnly = false,
  initialCommand = "",
  initialExpectedSha256 = "",
  onMutated,
}: Omit<StudioCommandDialogProps, "open" | "onOpenChange">) {
  const { t } = useI18n();
  const [command, setCommand] = useState(initialCommand);
  const [expectedSha256, setExpectedSha256] = useState(initialExpectedSha256);
  const [note, setNote] = useState("");
  const [pendingConfirm, setPendingConfirm] = useState<{
    verb: BotCommandVerb;
    request: StudioBotCommandRequest;
  } | null>(null);
  const [running, setRunning] = useState(false);
  const [result, setResult] = useState<StudioBotCommandResponse | null>(null);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [digestBlocked, setDigestBlocked] = useState(false);

  const verb = extractVerb(command);
  const isApprove = verb === "approve";
  const isMutating = verb !== null && MUTATING_VERBS.has(verb);

  const buildRequest = (): StudioBotCommandRequest | null => {
    const trimmedCommand = command.trim();
    const trimmedNote = note.trim();
    const raw: StudioBotCommandRequest = {
      command: trimmedCommand,
      ...(isApprove
        ? {
            confirmedHuman: true,
            expectedSha256: expectedSha256.trim(),
          }
        : {}),
      ...(trimmedNote.length > 0 ? { note: trimmedNote } : {}),
    };
    const parsed = StudioBotCommandRequestSchema.safeParse(raw);
    if (!parsed.success) {
      setErrorMessage(t("studios.command.failed"));
      return null;
    }
    return parsed.data;
  };

  const executeRequest = async (request: StudioBotCommandRequest) => {
    if (!canRunBotCommand || running) return;
    setRunning(true);
    setErrorMessage(null);
    setResult(null);
    try {
      const response = await studiosApi.executeStudioBotCommand(request);
      setResult(response);
      setPendingConfirm(null);
      setDigestBlocked(false);
      if (response.mutating) {
        await onMutated?.();
      }
    } catch (error) {
      if (error instanceof ApiRequestError) {
        if (error.status === 409 && error.code === "sha256_mismatch") {
          setDigestBlocked(true);
          setPendingConfirm(null);
          setErrorMessage(t("studios.command.digestChanged"));
        } else if (error.code === "plaintext_secret_forbidden") {
          setErrorMessage(t("studios.command.secretBlocked"));
        } else if (
          error.code === "capability_unavailable" ||
          error.status === 501 ||
          error.status === 503
        ) {
          setErrorMessage(t("studios.command.unavailable"));
        } else {
          setErrorMessage(error.message || t("studios.command.failed"));
        }
      } else {
        setErrorMessage(t("studios.command.failed"));
      }
    } finally {
      setRunning(false);
    }
  };

  const handleSubmit = () => {
    if (!canRunBotCommand || running) return;
    if (isMutating && readOnly) return;
    if (isApprove && digestBlocked) return;
    setErrorMessage(null);
    const request = buildRequest();
    if (!request) return;

    if (verb && MUTATING_VERBS.has(verb)) {
      setPendingConfirm({ verb, request });
      return;
    }
    void executeRequest(request);
  };

  const confirmImpactText = (targetVerb: BotCommandVerb): string => {
    if (targetVerb === "create") return t("studios.command.confirmImpactCreate");
    if (targetVerb === "run") return t("studios.command.confirmImpactRun");
    return t("studios.command.confirmImpactApprove");
  };

  if (!canRunBotCommand) {
    return (
      <p
        data-testid="studio-command-unavailable"
        className="rounded-[var(--r-md)] bg-[var(--sunk)] px-3 py-2 text-xs text-muted-foreground"
      >
        {t("studios.command.unavailable")}
      </p>
    );
  }

  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap gap-1.5">
        {COMMAND_PRESETS.map((preset) => (
          <button
            key={preset.label}
            type="button"
            disabled={running}
            onClick={() => {
              setCommand(preset.template);
              setPendingConfirm(null);
              setErrorMessage(null);
              setDigestBlocked(false);
            }}
            className="rounded-full border border-border bg-[var(--s2)] px-2.5 py-0.5 font-mono text-[length:var(--t-2xs)] text-foreground transition-colors hover:bg-accent disabled:opacity-50"
          >
            {preset.label}
          </button>
        ))}
      </div>

      <div className="flex flex-col gap-1.5">
        <label htmlFor="studio-bot-command-input" className="text-xs font-medium text-foreground">
          {t("studios.command.inputLabel")}
        </label>
        <input
          id="studio-bot-command-input"
          type="text"
          data-testid="studio-command-input"
          value={command}
          disabled={running}
          onChange={(event) => {
            setCommand(event.target.value);
            setPendingConfirm(null);
            setDigestBlocked(false);
          }}
          placeholder={t("studios.command.inputPlaceholder")}
          className="h-8 rounded-[var(--r-md)] border border-border bg-[var(--sunk)] px-2.5 font-mono text-xs outline-none focus-visible:border-ring"
        />
      </div>

      {isApprove && (
        <div className="grid gap-2 sm:grid-cols-2">
          <div className="flex flex-col gap-1">
            <label
              htmlFor="studio-bot-expected-sha"
              className="text-[length:var(--t-2xs)] font-medium text-muted-foreground"
            >
              {t("studios.command.expectedShaLabel")}
            </label>
            <input
              id="studio-bot-expected-sha"
              type="text"
              data-testid="studio-command-sha-input"
              value={expectedSha256}
              disabled={running}
              onChange={(event) => {
                setExpectedSha256(event.target.value);
                setPendingConfirm(null);
                setDigestBlocked(false);
              }}
              placeholder="64-character lowercase SHA-256"
              className="h-8 rounded-[var(--r-md)] border border-border bg-[var(--sunk)] px-2.5 font-mono text-xs outline-none focus-visible:border-ring"
            />
          </div>
          <div className="flex flex-col gap-1">
            <label
              htmlFor="studio-bot-note"
              className="text-[length:var(--t-2xs)] font-medium text-muted-foreground"
            >
              {t("studios.command.noteLabel")}
            </label>
            <input
              id="studio-bot-note"
              type="text"
              data-testid="studio-command-note-input"
              value={note}
              disabled={running}
              onChange={(event) => {
                setNote(event.target.value);
                setPendingConfirm(null);
              }}
              className="h-8 rounded-[var(--r-md)] border border-border bg-[var(--sunk)] px-2.5 text-xs outline-none focus-visible:border-ring"
            />
          </div>
        </div>
      )}

      {errorMessage && (
        <div
          role="alert"
          data-testid="studio-command-error"
          className="flex flex-col gap-1 rounded-[var(--r-md)] border border-status-failed/40 bg-status-failed/10 px-3 py-2 text-xs text-status-failed"
        >
          <span className="font-medium">{errorMessage}</span>
          {digestBlocked && (
            <span className="text-[length:var(--t-2xs)] text-foreground">
              {t("studios.command.digestChangedHint")}
            </span>
          )}
        </div>
      )}

      {pendingConfirm && (
        <div
          data-testid="studio-command-confirm-panel"
          className="flex flex-col gap-2 rounded-[var(--r-md)] border border-status-waiting/50 bg-status-waiting/10 p-3 text-xs"
        >
          <div className="flex items-start gap-2">
            <AlertTriangle className="mt-0.5 size-4 shrink-0 text-status-waiting" />
            <div className="min-w-0 flex-1">
              <p className="font-semibold text-foreground">{t("studios.command.confirm")}</p>
              <p className="mt-0.5 text-muted-foreground">
                {confirmImpactText(pendingConfirm.verb)}
              </p>
              <p className="mt-1 break-all font-mono text-[length:var(--t-2xs)] text-foreground">
                {pendingConfirm.request.command}
              </p>
              {pendingConfirm.request.expectedSha256 && (
                <p
                  data-testid="studio-command-confirm-sha"
                  className="mt-1 break-all font-mono text-[length:var(--t-2xs)] text-muted-foreground"
                >
                  SHA-256: {pendingConfirm.request.expectedSha256}
                </p>
              )}
              {pendingConfirm.request.note && (
                <p className="mt-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                  {pendingConfirm.request.note}
                </p>
              )}
            </div>
          </div>
          <div className="flex justify-end gap-2">
            <Button
              type="button"
              size="xs"
              variant="ghost"
              data-testid="studio-command-confirm-cancel"
              disabled={running}
              onClick={() => setPendingConfirm(null)}
            >
              {t("studios.command.confirmCancel")}
            </Button>
            <Button
              type="button"
              size="xs"
              data-testid="studio-command-confirm-submit"
              disabled={running || digestBlocked}
              onClick={() => {
                void executeRequest(pendingConfirm.request);
              }}
            >
              {running ? t("studios.command.running") : t("studios.command.confirm")}
            </Button>
          </div>
        </div>
      )}

      <div className="flex justify-end">
        <Button
          type="button"
          size="sm"
          data-testid="studio-command-submit"
          disabled={
            running ||
            command.trim().length === 0 ||
            (isMutating && readOnly) ||
            (isApprove && digestBlocked)
          }
          onClick={handleSubmit}
        >
          <Play className="size-3.5" />
          {running ? t("studios.command.running") : t("studios.command.run")}
        </Button>
      </div>

      {result && (
        <div
          data-testid="studio-command-result"
          className="flex flex-col gap-2 rounded-[var(--r-md)] border border-border bg-[var(--sunk)] p-3 text-xs"
        >
          <div className="flex items-center gap-1.5 font-semibold text-status-done">
            <CheckCircle2 className="size-4" />
            <span>/bot {result.verb}</span>
          </div>

          {result.verb === "recipes" && (
            <ul className="flex flex-col gap-1">
              {result.recipes.map((recipe) => {
                const id = recipe.recipeId ?? recipe.id ?? recipe.name;
                return (
                  <li key={id} className="font-mono text-[length:var(--t-2xs)]">
                    {id} — {recipe.name}
                  </li>
                );
              })}
            </ul>
          )}

          {result.verb === "create" && (
            <p>
              {result.studio.name} ({result.studio.id}) · {result.platforms.join(", ")} ·{" "}
              {result.locales.join(", ")}
            </p>
          )}

          {result.verb === "run" && (
            <div className="flex flex-col gap-1">
              <p className="font-medium">
                {result.session.title} ({result.session.id}) — {result.session.status}
              </p>
              <p className="text-[length:var(--t-2xs)] text-status-waiting">
                {result.session.status === "not_executed"
                  ? t("studios.command.notExecutedSessionNote")
                  : t("studios.command.runningSessionNote")}
              </p>
              <ul className="flex flex-col gap-0.5 font-mono text-[length:var(--t-2xs)] text-muted-foreground">
                {result.artifacts.map((art) => (
                  <li key={art.artifactId ?? art.id}>
                    {art.filename} ({art.artifactId ?? art.id})
                  </li>
                ))}
              </ul>
            </div>
          )}

          {result.verb === "status" && "studios" in result && (
            <p>{result.studios.map((s) => `${s.name} (${s.id})`).join(", ") || "0"}</p>
          )}

          {result.verb === "status" && "sessions" in result && (
            <p>
              {result.studio.name} ({result.studio.id}) — {result.sessions.length}
            </p>
          )}

          {result.verb === "status" && "session" in result && (
            <p>
              {result.studio.name} / {result.session.title} ({result.session.status})
            </p>
          )}

          {result.verb === "vault" && (
            <ul className="flex flex-col gap-0.5 font-mono text-[length:var(--t-2xs)]">
              {result.items.map((item) => (
                <li key={item.artifactId ?? item.id}>
                  {item.filename} ({item.verified ? "verified" : "unverified"})
                </li>
              ))}
            </ul>
          )}

          {result.verb === "approve" && (
            <p>
              {result.deliverable.filename} (
              {result.deliverable.artifactId ?? result.deliverable.id})
            </p>
          )}
        </div>
      )}
    </div>
  );
}

export function StudioCommandDialog({
  open,
  onOpenChange,
  studiosApi,
  canRunBotCommand,
  readOnly = false,
  initialCommand = "",
  initialExpectedSha256 = "",
  onMutated,
}: StudioCommandDialogProps) {
  const { t } = useI18n();
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent data-testid="studio-command-dialog" className="sm:max-w-xl">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <Terminal className="size-4" />
            <span>{t("studios.command.title")}</span>
          </DialogTitle>
          <DialogDescription>{t("studios.command.description")}</DialogDescription>
        </DialogHeader>
        {open ? (
          <StudioCommandDialogBody
            key={`${initialCommand}:${initialExpectedSha256}`}
            studiosApi={studiosApi}
            canRunBotCommand={canRunBotCommand}
            readOnly={readOnly}
            initialCommand={initialCommand}
            initialExpectedSha256={initialExpectedSha256}
            onMutated={onMutated}
          />
        ) : null}
      </DialogContent>
    </Dialog>
  );
}
