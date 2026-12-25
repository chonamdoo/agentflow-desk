import { PASSWORD_MAX_LENGTH, PASSWORD_MIN_LENGTH, passwordProblem } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Check, Copy, KeyRound, Sparkles } from "lucide-react";
import { type FormEvent, useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useClient } from "@/lib/api";
import { copyWithFeedback } from "@/lib/copy";
import { type MessageKey, useI18n } from "@/lib/i18n";

export const NETWORK_KEY = ["network"] as const;

const PROBLEM_KEYS: readonly (readonly [string, MessageKey])[] = [
  ["Use at least", "settings.network.pw.tooShort"],
  ["Use at most", "settings.network.pw.tooLong"],
  ["That repeats", "settings.network.pw.repeats"],
  ["That is a simple sequence", "settings.network.pw.sequence"],
  ["That is too close", "settings.network.pw.common"],
];

/** A generated passphrase, shown once with a copy button. */
function GeneratedPassword({ value, onDone }: { value: string; onDone: () => void }) {
  const { t } = useI18n();
  const [copied, setCopied] = useState(false);
  return (
    <div
      className="rounded-[var(--r-lg,12px)] border border-[color-mix(in_oklch,var(--ember,var(--primary))_35%,var(--border))] bg-[color-mix(in_oklch,var(--ember,var(--primary))_7%,var(--s1,var(--card)))] p-3.5 shadow-[var(--lift-1,inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),0_1px_2px_oklch(0_0_0/18%))]"
      data-testid="generated-password"
    >
      <div className="text-2xs font-medium text-[var(--ember,var(--primary))]">
        {t("settings.network.pw.yours")}
      </div>
      <div className="mt-1.5 flex flex-wrap items-center gap-2">
        <code className="min-w-0 flex-1 font-mono text-[15px] break-all select-all">{value}</code>
        <Button
          size="sm"
          variant="outline"
          onClick={() =>
            void copyWithFeedback(value, t("settings.network.pw.copiedToast")).then((ok) =>
              setCopied(ok),
            )
          }
        >
          {copied ? <Check /> : <Copy />}{" "}
          {t(copied ? "settings.network.pw.copied" : "settings.network.pw.copy")}
        </Button>
      </div>
      <p className="mt-2 text-2xs text-muted-foreground">
        {t("settings.network.pw.saveNow")}{" "}
        <button type="button" className="underline underline-offset-2" onClick={onDone}>
          {t("settings.network.pw.saved")}
        </button>
      </p>
    </div>
  );
}

/** Set or generate the network access password (this computer only). */
export function NetworkPassword({
  passwordSet,
  off = false,
}: {
  passwordSet: boolean;
  off?: boolean;
}) {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const [password, setPassword] = useState("");
  const [generated, setGenerated] = useState<string | null>(null);
  const problem = password ? passwordProblem(password) : null;
  const problemKey = problem && PROBLEM_KEYS.find(([start]) => problem.startsWith(start))?.[1];
  const limits = { min: PASSWORD_MIN_LENGTH, max: PASSWORD_MAX_LENGTH, count: password.length };

  const save = useMutation({
    mutationFn: (input: { password: string } | { generate: true }) =>
      client.network.setPassword(input),
    onSuccess: (res) => {
      queryClient.setQueryData(NETWORK_KEY, res.status);
      setPassword("");
      setGenerated(res.generated);
      toast.success(
        t(passwordSet ? "settings.network.pw.changedToast" : "settings.network.pw.setToast"),
      );
    },
    onError: (e) => toast.error(t("settings.network.pw.failed"), { description: e.message }),
  });

  function submit(e: FormEvent) {
    e.preventDefault();
    if (off || !password || problem) return;
    save.mutate({ password });
  }

  return (
    <div className="space-y-3">
      {generated && <GeneratedPassword value={generated} onDone={() => setGenerated(null)} />}
      <form onSubmit={submit} className="flex flex-col gap-2 sm:flex-row">
        <Input
          type="password"
          autoComplete="new-password"
          disabled={off}
          placeholder={t(passwordSet ? "settings.network.pw.new" : "settings.network.pw.choose")}
          value={password}
          onChange={(e) => setPassword(e.target.value)}
          aria-label={t("settings.network.pw.title")}
          aria-invalid={problem ? true : undefined}
          className="sm:flex-1"
          data-testid="network-password-input"
        />
        <div className="flex gap-2">
          <Button
            type="submit"
            className="flex-1 sm:flex-none"
            disabled={off || !password || Boolean(problem) || save.isPending}
          >
            <KeyRound /> {t(passwordSet ? "settings.network.pw.change" : "settings.network.pw.set")}
          </Button>
          <Button
            type="button"
            variant="outline"
            className="flex-1 sm:flex-none"
            disabled={off || save.isPending}
            onClick={() => save.mutate({ generate: true })}
          >
            <Sparkles /> {t("settings.network.pw.generate")}
          </Button>
        </div>
      </form>
      {!off && (
        <p
          className={problem ? "text-2xs text-destructive" : "text-2xs text-muted-foreground"}
          role={problem ? "alert" : undefined}
        >
          {problem
            ? problemKey
              ? t(problemKey, limits)
              : problem
            : t("settings.network.pw.rule", limits)}
          {!problem && passwordSet && ` ${t("settings.network.pw.signsOut")}`}
        </p>
      )}
    </div>
  );
}
