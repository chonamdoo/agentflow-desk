import { FolderGit2, FolderOpen } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { platform } from "@/lib/platform";
import { FolderBrowser } from "./folder-browser";

/**
 * Folder choice with the OS's own picker (when the platform has one, §13), plus the
 * server-side browser as a fallback for folders the dialog can't reach.
 */
export function NativeFolderField({
  value,
  onChange,
}: {
  value: string | null;
  onChange: (path: string) => void;
}) {
  const [browse, setBrowse] = useState(false);
  const [picking, setPicking] = useState(false);
  const choose = async () => {
    setPicking(true);
    try {
      const path = await platform.pickFolder({
        title: "Choose a project folder",
        defaultPath: value ?? undefined,
      });
      if (path) onChange(path);
    } finally {
      setPicking(false);
    }
  };

  if (browse) {
    return (
      <div className="space-y-2">
        <FolderBrowser value={value} onChange={onChange} />
        <Button
          variant="link"
          size="xs"
          className="px-0 text-[var(--ember,var(--primary))]"
          onClick={() => setBrowse(false)}
        >
          Use the system folder picker instead
        </Button>
      </div>
    );
  }
  const folderName = value ? (value.split(/[/\\]/).filter(Boolean).at(-1) ?? value) : null;
  return (
    <div className="space-y-2.5" data-testid="native-folder-field">
      <div className="wlist">
        <div className="wrow">
          <FolderGit2 className="ic size-5 shrink-0" aria-hidden="true" />
          <div className="min-w-0 flex-1">
            {value ? (
              <>
                <div className="t-ui truncate font-medium text-foreground">{folderName}</div>
                <div className="t-2xs ink3 mono mt-0.5 truncate" title={value}>
                  {value}
                </div>
              </>
            ) : (
              <div className="t-ui text-muted-foreground">No folder chosen yet</div>
            )}
          </div>
          <Button size="sm" variant="outline" onClick={() => void choose()} disabled={picking}>
            <FolderOpen /> {value ? "Change..." : "Choose folder..."}
          </Button>
        </div>
      </div>
      <Button
        variant="link"
        size="xs"
        className="px-0 text-[var(--ember,var(--primary))]"
        onClick={() => setBrowse(true)}
      >
        Browse folders in AgentFlow instead
      </Button>
    </div>
  );
}
