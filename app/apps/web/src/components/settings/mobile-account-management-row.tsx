import { useClient } from "@/lib/api";
import { mobileAccountManagementKey } from "@/lib/api/mobile-access-api";
import { MobileAccessRow } from "./mobile-access-row";

export function MobileAccountManagementRow() {
  const { mobileAccess } = useClient();
  return (
    <MobileAccessRow
      queryKey={mobileAccountManagementKey}
      read={(signal) => mobileAccess.getAccountManagement(signal)}
      write={(enabled) => mobileAccess.setAccountManagement(enabled)}
      labelKey="settings.mobileAccounts.label"
      helpKey="settings.mobileAccounts.help"
      testId="mobile-account-management-toggle"
    />
  );
}
