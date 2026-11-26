---
section: added
---

- **The mobile app gets the server support its v2.1 design needs.** Approval cards now carry the tool, target and amount the server itself recorded (never bot prose), a deny reason is passed to the bot as a rework instruction, and a paired phone can list the devices paired to this computer, disconnect itself and read the captured before/after images of a run's visual evidence (checked against the recorded SHA-256).
- **Bot-drawn forms and progress bars.** A bot's form, choice list, progress group, table, preview card or toggle group is sent to the phone as a `genui` activity; submitting a form becomes a pending approval for the owner instead of reaching the bot directly.
- **Push notifications for new approvals (off until configured).** Set the APNs and/or FCM credential paths in the environment and paired phones get "{bot}: {kind} 승인 필요", with no amount, recipient or hash in the text.
- **Approve and release from the phone with a biometric challenge.** A paired phone can approve a money or delete action, or release the global halt, in two steps (a one-time challenge, then the biometric confirmation); a request that only claims a biometric check is still refused.
- **The host check shows the `af` version.** The environment endpoint the phone reads before pairing now includes it when known.
