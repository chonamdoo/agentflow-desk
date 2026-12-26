import { MessageSender } from "@codeden/contracts";

const appSenders = MessageSender.exclude(["user", "orchestrator", "pm", "factory", "automation"]);

export const APP_SENDER = appSenders.options[0] as (typeof appSenders.options)[number];
