import {
  PERSONAL_STYLE_LIMIT,
  PERSONAL_TEXT_LIMIT,
  type PersonalReplyStyle,
  PersonalStyleText,
} from "@codeden/contracts";
import { useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import {
  openPersonalStyle,
  type PersonalStyleChange,
  StyleChangeRejected,
  StyleSessionEnded,
} from "@/lib/api/personal-reply-style";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { useClientDisconnected } from "@/lib/offline-guard";
import { useOptionalSnapshotData } from "@/lib/queries";
import { useConnectionStore } from "@/stores/connection";
import { SettingRow } from "./settings-ui";

function watchVisibility(notify: () => void) {
  document.addEventListener("visibilitychange", notify);
  return () => document.removeEventListener("visibilitychange", notify);
}

export function usePersonalStyleScope() {
  const scope = usePersonalAssistScope();
  const hidden = useSyncExternalStore(
    watchVisibility,
    () => document.hidden,
    () => true,
  );
  return hidden ? null : scope;
}

export function usePersonalAssistScope() {
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const connected = useConnectionStore((s) => s.auth === "ok" && !s.checkingDrafts);
  const instance = useConnectionStore((s) => s.hostInstanceId);
  const scope = useConnectionStore((s) => s.draftScope);
  const account = useConnectionStore((s) => s.accountScope);
  const offline = useClientDisconnected();
  if (!connected || offline || !isCapabilityAvailable(capabilities, "personal_assist.reply_style"))
    return null;
  return JSON.stringify([instance, scope, account]);
}

export function PersonalReplyStyleSettings() {
  const scope = usePersonalStyleScope();
  return scope ? <PersonalStyleEditor key={scope} /> : null;
}

export function StyleRetry({
  reason,
  pending,
  retry,
}: {
  reason: "revokeFailed" | "unconfirmed" | "accessFailed";
  pending: boolean;
  retry: () => void;
}) {
  const { t } = useI18n();
  return (
    <div className="flex flex-wrap items-center gap-[var(--s2u)]">
      <p role="alert">{t(`settings.personalStyle.${reason}`)}</p>
      <Button type="button" size="sm" variant="outline" disabled={pending} onClick={retry}>
        {t(
          reason === "accessFailed"
            ? "settings.personalStyle.retryAccess"
            : "settings.personalStyle.retry",
        )}
      </Button>
    </div>
  );
}

type Session = Awaited<ReturnType<typeof openPersonalStyle>>;
function PersonalStyleEditor() {
  const { t } = useI18n();
  const [style, setStyle] = useState<PersonalReplyStyle | null>(null);
  const [draft, setDraft] = useState("");
  const [confirm, setConfirm] = useState(false);
  const [pending, setPending] = useState(false);
  const [rejected, setRejected] = useState(false);
  const [failure, setFailure] = useState<"revokeFailed" | "unconfirmed" | null>(null);
  const [reload, setReload] = useState(0);
  const session = useRef<Session | null>(null);

  useLayoutEffect(() => {
    const controller = new AbortController();
    void openPersonalStyle(controller.signal)
      .then((current) => {
        if (!controller.signal.aborted) {
          session.current = current;
          setStyle(current.style);
          setFailure(null);
          setPending(false);
        }
      })
      .catch((error) => {
        if (controller.signal.aborted) return;
        if (reload > 0 && error instanceof StyleSessionEnded) setFailure(null);
        setPending(false);
      });
    return () => {
      session.current = null;
      controller.abort();
    };
  }, [reload]);

  async function submit(change: PersonalStyleChange) {
    const current = session.current;
    if (!current || pending) return;
    session.current = null;
    setPending(true);
    setRejected(false);
    setConfirm(false);
    try {
      const next = await current.change(change);
      setStyle(next);
      if (change.kind !== "remove") setDraft("");
      session.current = current;
    } catch (error) {
      if (error instanceof StyleChangeRejected) {
        session.current = current;
        setRejected(true);
      } else {
        if (!(error instanceof StyleSessionEnded))
          setFailure(change.kind === "revoke" ? "revokeFailed" : "unconfirmed");
        setStyle(null);
        setDraft("");
      }
    } finally {
      setPending(false);
    }
  }

  if (failure)
    return (
      <SettingRow label={t("settings.personalStyle.title")} stacked>
        <StyleRetry
          reason={failure}
          pending={pending}
          retry={() => {
            setPending(true);
            setReload((n) => n + 1);
          }}
        />
      </SettingRow>
    );
  if (!style) return null;
  const valid = PersonalStyleText.safeParse(draft).success;
  const limit = style.examples.length >= PERSONAL_STYLE_LIMIT;
  return (
    <SettingRow
      label={t("settings.personalStyle.title")}
      help={t("settings.personalStyle.help")}
      stacked
    >
      <div className="space-y-[var(--s3u)]">
        {style.examples.map((example) => (
          <div
            key={example.exampleId}
            className="flex items-start justify-between gap-[var(--s2u)]"
          >
            <span className="min-w-0 whitespace-pre-wrap break-words text-sm">{example.text}</span>
            <Button
              type="button"
              variant="outline"
              size="sm"
              disabled={pending || confirm}
              onClick={() => void submit({ kind: "remove", exampleId: example.exampleId })}
            >
              {t("settings.personalStyle.delete")}
            </Button>
          </div>
        ))}
        <Textarea
          rows={3}
          value={draft}
          disabled={pending || confirm || limit}
          autoComplete="off"
          spellCheck={false}
          aria-label={t("settings.personalStyle.input")}
          placeholder={t("settings.personalStyle.input")}
          aria-invalid={!!draft && !valid}
          onChange={(event) => {
            setDraft(event.target.value);
            setRejected(false);
          }}
        />
        <div className="flex flex-wrap items-center gap-[var(--s2u)]">
          <span className="text-2xs ink3">
            {t("settings.personalStyle.count", {
              chars: Array.from(draft.trim()).length,
              max: PERSONAL_TEXT_LIMIT,
              count: style.examples.length,
              limit: PERSONAL_STYLE_LIMIT,
            })}
          </span>
          <Button
            type="button"
            size="sm"
            disabled={pending || confirm || limit || !valid}
            onClick={() => void submit({ kind: "add", text: draft })}
          >
            {t("settings.personalStyle.save")}
          </Button>
          {style.styleActive && !confirm && (
            <Button
              type="button"
              size="sm"
              variant="outline"
              disabled={pending}
              onClick={() => setConfirm(true)}
            >
              {t("settings.personalStyle.revoke")}
            </Button>
          )}
        </div>
        {confirm && (
          <div className="flex flex-wrap items-center gap-[var(--s2u)]">
            <span>{t("settings.personalStyle.confirm")}</span>
            <Button type="button" size="sm" variant="outline" onClick={() => setConfirm(false)}>
              {t("settings.personalStyle.cancel")}
            </Button>
            <Button
              type="button"
              size="sm"
              variant="destructive"
              onClick={() => void submit({ kind: "revoke" })}
            >
              {t("settings.personalStyle.erase")}
            </Button>
          </div>
        )}
        {rejected && <p role="alert">{t("settings.personalStyle.rejected")}</p>}
      </div>
    </SettingRow>
  );
}
