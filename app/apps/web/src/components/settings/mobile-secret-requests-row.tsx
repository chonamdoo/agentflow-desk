import { useClient } from "@/lib/api";
import { mobileSecretRequestsKey } from "@/lib/api/mobile-access-api";
import { MobileAccessRow } from "./mobile-access-row";

export function MobileSecretRequestsRow({ ownerDevice }: { readonly ownerDevice: boolean }) {
  const { mobileAccess } = useClient();
  return (
    <MobileAccessRow
      queryKey={mobileSecretRequestsKey}
      read={(signal) => mobileAccess.getSecretRequests(signal)}
      write={(enabled) => mobileAccess.setSecretRequests(enabled)}
      labelKey="secretRequest.setting.label"
      helpKey="secretRequest.setting.help"
      testId="mobile-secret-requests-toggle"
      ownerDevice={ownerDevice}
    />
  );
}
