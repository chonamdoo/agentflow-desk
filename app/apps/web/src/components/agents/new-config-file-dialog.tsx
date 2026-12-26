import {
  type AgentConfigFileContent,
  type AgentConfigProvider,
  providersWith,
} from "@codeden/contracts";
import { useMutation } from "@tanstack/react-query";
import { useState } from "react";
import { toast } from "sonner";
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
import { useProviderChoices } from "@/lib/provider-choices";
import {
  CONFIG_NAME,
  type NewConfigKind,
  newConfigLocation,
  newConfigTemplate,
} from "./config-templates";

/** Create a skill or subagent in the provider's own folder, from a small template. */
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
  const { t } = useI18n();
  const client = useClient();
  const choices = useProviderChoices({});
  const providerIds =
    kind === "skill"
      ? choices.ids
      : choices.ids.filter((id) =>
          (providersWith("skillSwitches") as readonly string[]).includes(id),
        );
  const [pickedProvider, setPickedProvider] = useState<string | null>(null);
  const defaultProvider = providerIds[0] ?? choices.first;
  const providerId =
    pickedProvider && providerIds.includes(pickedProvider) ? pickedProvider : defaultProvider;
  const provider = providerId as AgentConfigProvider;
  const [scope, setScope] = useState<"user" | "project">(projectId ? "project" : "user");
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const valid = CONFIG_NAME.test(name) && (scope === "user" || projectId !== null);
  const location = newConfigLocation(kind, provider, scope, name || "<name>", projectId);
  const noun = kind === "skill" ? "skill" : "subagent";

  const create = useMutation({
    mutationFn: () =>
      client.agentConfig.write(
        {
          ...newConfigLocation(kind, provider, scope, name, projectId),
          content: newConfigTemplate(kind, provider, name, description),
        },
        { create: true },
      ),
    onSuccess: (res) => {
      const loc = newConfigLocation(kind, provider, scope, name, projectId);
      const createdFile: AgentConfigFileContent = res.file ?? {
        ...loc,
        absolutePath: loc.path,
        exists: true,
        content: newConfigTemplate(kind, provider, name, description),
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
            <Segmented
              value={providerId}
              onChange={(next) => setPickedProvider(next)}
              options={providerIds.map((value) => ({
                value,
                label: choices.label(value),
              }))}
            />
            <Segmented
              value={scope}
              onChange={setScope}
              options={[
                { value: "user", label: "Everywhere (user)" },
                ...(projectId ? [{ value: "project" as const, label: "This project" }] : []),
              ]}
            />
          </div>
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
            {location.root === "home" ? "~/" : "<project>/"}
            {location.path}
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
