import type { AgentConfigFileContent } from "@codeden/contracts";
import { useMutation } from "@tanstack/react-query";
import { useState } from "react";
import { toast } from "sonner";
import { UnsupportedCapabilityReason } from "@/components/common/unsupported-capability";
import { Segmented } from "@/components/settings/settings-ui";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { providerDisplayName } from "@/lib/provider-choices";
import { useSnapshotData } from "@/lib/queries";
import {
  CONFIG_NAME,
  type NewConfigKind,
  newConfigLocation,
  newConfigTemplate,
  supportsNewConfig,
  unsupportedNewConfigReason,
} from "./config-templates";

export function NewConfigFileDialog({
  kind,
  projectId,
  open,
  onOpenChange,
  onCreated,
}: {
  kind: NewConfigKind;
  projectId: string | null;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onCreated: (file: AgentConfigFileContent) => void;
}) {
  const { lang, t } = useI18n();
  const client = useClient();
  const providers = useSnapshotData((s) => s.providers, undefined) ?? [];
  const [scope, setScope] = useState<"user" | "project">(projectId ? "project" : "user");
  const supportedProviders = providers.filter((item) => supportsNewConfig(kind, item, scope));
  const unsupportedReasons = providers.flatMap((item) => {
    const label = providerDisplayName(providers, item.id, {});
    const reason = unsupportedNewConfigReason(kind, item, scope, label, lang);
    return reason ? [reason] : [];
  });
  const [pickedProvider, setPickedProvider] = useState<string | null>(null);
  const selectedDescriptor =
    supportedProviders.find((item) => item.id === pickedProvider) ?? supportedProviders[0];
  const providerId = selectedDescriptor?.id ?? "";
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const location = newConfigLocation(kind, selectedDescriptor, scope, name || "<name>", projectId);
  const valid =
    CONFIG_NAME.test(name) && (scope === "user" || projectId !== null) && location !== null;
  const noun = kind === "skill" ? "skill" : "subagent";

  const create = useMutation({
    mutationFn: () => {
      const target = newConfigLocation(kind, selectedDescriptor, scope, name, projectId);
      if (!target) {
        return Promise.reject(new Error(`No ${noun} directory for this provider and scope.`));
      }
      return client.agentConfig.write(
        {
          ...target,
          content: newConfigTemplate(kind, selectedDescriptor?.subagentFormat, name, description),
        },
        { create: true },
      );
    },
    onSuccess: (res) => {
      const loc = newConfigLocation(kind, selectedDescriptor, scope, name, projectId);
      if (!loc) return;
      const createdFile: AgentConfigFileContent = res.file ?? {
        ...loc,
        absolutePath: loc.path,
        exists: true,
        content: newConfigTemplate(kind, selectedDescriptor?.subagentFormat, name, description),
        sha256: "sha256" in res ? res.sha256 : null,
      };
      toast.success(`Created ${name}`, { description: createdFile.absolutePath });
      onCreated(createdFile);
      onOpenChange(false);
      setName("");
      setDescription("");
    },
    onError: (e) => toast.error(`Couldn't create the ${noun}`, { description: e.message }),
  });

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>New {noun}</DialogTitle>
          <DialogDescription>
            Written to the provider's own folder, so the CLI picks it up too.
          </DialogDescription>
        </DialogHeader>
        <div className="space-y-4">
          <div className="flex flex-wrap items-center gap-3">
            {providers.length > 0 && (
              <Segmented
                wrap
                testId="new-config-provider-choice"
                value={providerId}
                onChange={(next) => {
                  const candidate = providers.find((item) => item.id === next);
                  if (supportsNewConfig(kind, candidate, scope)) setPickedProvider(next);
                }}
                options={providers.map((item) => {
                  const label = providerDisplayName(providers, item.id, {});
                  const reason = unsupportedNewConfigReason(kind, item, scope, label, lang);
                  return {
                    value: item.id,
                    label,
                    disabled: reason !== null,
                    title: reason ?? undefined,
                  };
                })}
              />
            )}
            <Segmented
              value={scope}
              onChange={setScope}
              options={[
                { value: "user", label: "Everywhere (user)" },
                ...(projectId ? [{ value: "project" as const, label: "This project" }] : []),
              ]}
            />
          </div>
          <UnsupportedCapabilityReason
            variant="list"
            testId="new-config-unsupported-reasons"
            reasons={unsupportedReasons}
          />
          <div className="space-y-1.5">
            <Label htmlFor="new-config-name">Name</Label>
            <Input
              id="new-config-name"
              value={name}
              onChange={(e) => setName(e.target.value.trim())}
              placeholder={kind === "skill" ? "release-notes" : "code-reviewer"}
              className="font-mono"
            />
          </div>
          <div className="space-y-1.5">
            <Label htmlFor="new-config-desc">Description</Label>
            <Input
              id="new-config-desc"
              value={description}
              onChange={(e) => setDescription(e.target.value)}
              placeholder="When the agent should use it"
            />
          </div>
          <p className="font-mono text-3xs break-all text-muted-foreground">
            {location
              ? `${location.root === "home" ? "~/" : "<project>/"}${location.path}`
              : `No provider declares a ${noun} folder for this scope.`}
          </p>
        </div>
        <DialogFooter>
          <Button variant="ghost" onClick={() => onOpenChange(false)}>
            {t("ambient.cancel")}
          </Button>
          <Button disabled={!valid || create.isPending} onClick={() => create.mutate()}>
            {create.isPending ? "Creating…" : `Create ${noun}`}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
