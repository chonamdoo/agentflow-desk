import {
  PERSONAL_STYLE_LIMIT,
  PERSONAL_TEXT_LIMIT,
  type PersonalAssistContext,
  type PersonalReplyStyle,
  PersonalStyleText,
} from "@codeden/contracts";
import { useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { isPersonalAccessLost } from "@/lib/api/personal-draft-style";
import {
  openPersonalStyle,
  type PersonalStyleChange,
  StyleChangeRejected,
  StyleSessionEnded,
} from "@/lib/api/personal-reply-style";
import { useI18n } from "@/lib/i18n";
import { onPersonalAssistAccessLost } from "@/lib/personal-assist-authority";
import {
  usePersonalAssistAccessRecheck,
  usePersonalAssistScope,
  usePersonalView,
} from "./personal-assist-scope";
import { PersonalDraftEntry } from "./personal-draft-entry";
import {
  PersonalSuggestionsSection,
  usePersonalSuggestionController,
} from "./personal-suggestions";
import { SettingRow } from "./settings-ui";

export function PersonalReplyStyleSettings() {
  usePersonalAssistAccessRecheck();
  const scope = usePersonalAssistScope();
  return scope ? <PersonalReplySettings key={scope} scope={scope} /> : null;
}

function PersonalReplySettings({ scope }: { scope: string }) {
  const view = usePersonalView();
  const [confirmed, setConfirmed] = useState<{
    owner: PersonalAssistContext;
    view: number | null;
  } | null>(null);
  const [accessCheck, setAccessCheck] = useState(0);
  const setOwner = useCallback(
    (owner: PersonalAssistContext | null) => setConfirmed(owner && { owner, view }),
    [view],
  );
  const handleAccessLost = useCallback(() => {
    setConfirmed(null);
    setAccessCheck((n) => n + 1);
  }, []);
  const accountId = confirmed?.owner.accountId;
  const deviceId = confirmed?.owner.deviceId;
  const ownerKey = useMemo(() => JSON.stringify([accountId, deviceId]), [accountId, deviceId]);
  return (
    <>
      {view !== null && <PersonalStyleEditor key={`${view}:${accessCheck}`} setOwner={setOwner} />}
      {confirmed && (
        <PersonalConfirmedFeatures
          key={ownerKey}
          owner={confirmed.owner}
          scope={scope}
          shown={view !== null && confirmed.view === view}
          onAccessLost={handleAccessLost}
        />
      )}
    </>
  );
}

function PersonalConfirmedFeatures({
  owner,
  scope,
  shown,
  onAccessLost,
}: {
  owner: PersonalAssistContext;
  scope: string;
  shown: boolean;
  onAccessLost: () => void;
}) {
  const suggestionController = usePersonalSuggestionController({
    owner,
    scope,
    onAccessLost,
  });
  return (
    <>
      <PersonalSuggestionsSection controller={suggestionController} shown={shown} />
      <PersonalDraftEntry
        owner={owner}
        shown={shown}
        onAccessLost={onAccessLost}
        onDraftCreated={suggestionController.evaluateDraft}
      />
    </>
  );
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
function PersonalStyleEditor({
  setOwner,
}: {
  setOwner: (owner: PersonalAssistContext | null) => void;
}) {
  const { t } = useI18n();
  const [style, setStyle] = useState<PersonalReplyStyle | null>(null);
  const [draft, setDraft] = useState("");
  const [confirm, setConfirm] = useState(false);
  const [pending, setPending] = useState(false);
  const [rejected, setRejected] = useState(false);
  const [failure, setFailure] = useState<"revokeFailed" | "unconfirmed" | null>(null);
  const [reload, setReload] = useState(0);
  const session = useRef<Session | null>(null);
  const lifetime = useRef<AbortSignal | null>(null);

  useLayoutEffect(() => {
    const controller = new AbortController();
    lifetime.current = controller.signal;
    const unsubscribeAccessLost = onPersonalAssistAccessLost(() => {
      session.current = null;
      controller.abort();
      setStyle(null);
      setDraft("");
      setConfirm(false);
      setRejected(false);
      setFailure(null);
      setPending(false);
      setOwner(null);
    });
    void openPersonalStyle(controller.signal)
      .then((current) => {
        if (!controller.signal.aborted) {
          session.current = current;
          setStyle(current.style);
          setOwner(current.context);
          setFailure(null);
          setPending(false);
        }
      })
      .catch((error) => {
        if (controller.signal.aborted) return;
        if (isPersonalAccessLost(error)) setOwner(null);
        if (reload > 0 && error instanceof StyleSessionEnded) setFailure(null);
        setPending(false);
      });
    return () => {
      unsubscribeAccessLost();
      session.current = null;
      controller.abort();
    };
  }, [reload, setOwner]);

  async function submit(change: PersonalStyleChange) {
    const current = session.current;
    const signal = lifetime.current;
    if (!current || pending) return;
    session.current = null;
    setPending(true);
    setRejected(false);
    setConfirm(false);
    try {
      const next = await current.change(change);
      if (signal?.aborted) return;
      setStyle(next);
      if (change.kind !== "remove") setDraft("");
      session.current = current;
    } catch (error) {
      if (signal?.aborted) return;
      if (error instanceof StyleChangeRejected) {
        session.current = current;
        setRejected(true);
      } else {
        if (isPersonalAccessLost(error)) setOwner(null);
        if (!(error instanceof StyleSessionEnded))
          setFailure(change.kind === "revoke" ? "revokeFailed" : "unconfirmed");
        setStyle(null);
        setDraft("");
      }
    } finally {
      if (!signal?.aborted) setPending(false);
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
