import { writeFileSync } from "node:fs";
import { join } from "node:path";

export function providerBin(
  base: string,
  provider: string,
  log: string,
  recordAs: "account" | "protocol" = "account",
) {
  const script = join(base, "account-probe.mjs");
  const home =
    provider === "claude" ? "CLAUDE_CONFIG_DIR" : provider === "codex" ? "CODEX_HOME" : "AGY_HOME";
  writeFileSync(
    script,
    `
import { appendFileSync } from "node:fs";
import { basename } from "node:path";
import { createInterface } from "node:readline";
const id = basename(process.env[${JSON.stringify(home)}] ?? "unbound");
const record = protocol => appendFileSync(${JSON.stringify(log)}, ${recordAs === "protocol" ? "protocol" : "id"} + "\\n");
const out = (value) => console.log(JSON.stringify(value));
const limited = id.endsWith("-1");
const text = "confirmed-" + id;
const error = "You've hit your limit · resets 2099-01-01T00:00:00Z";
if (process.argv.includes("acp")) {
  for await (const line of createInterface({input:process.stdin})) {
    const {method,id:rid} = JSON.parse(line);
    const rpc = {jsonrpc:"2.0", id:rid};
    const reply = result => out({...rpc,result});
    if (method === "initialize") reply({protocolVersion:1});
    else if (method === "session/new") reply({sessionId:id,modes:{availableModes:[{id:"default"},{id:"plan"}]},configOptions:[]});
    else if (method === "session/set_mode") reply({modeId:"plan"});
    else if (method === "session/prompt") {
      record("agy");
      if(limited) out({...rpc,error:{code:-32000,message:"RESOURCE_EXHAUSTED: " + error}});
      else {
        out({jsonrpc:"2.0",method:"session/update",params:{sessionId:id,update:{sessionUpdate:"agent_message_chunk",content:{type:"text",text}}}});
        reply({stopReason:"end_turn"});
      }
    } else if (method === "session/close") { reply({}); break; }
    else if (rid !== undefined) reply({});
  }
} else if (process.argv.includes("exec")) {
  record("codex");
  if (limited) { console.error("HTTP 429 Too Many Requests · resets 2099-01-01T00:00:00Z"); process.exitCode = 1; }
  else {
    out({type:"thread.started",thread_id:id});
    out({type:"item.completed",item:{id:"m1",type:"agent_message",text}});
    out({type:"turn.completed",usage:{input_tokens:1,output_tokens:1}});
  }
} else if (process.argv.includes("--print") || process.argv.includes("-p")) {
  record("claude");
  out(limited ? {type:"result",is_error:true,result:error} : {type:"result",subtype:"success",session_id:id,result:text});
}
`,
  );
  const bin = join(base, "account-probe");
  const cmd = [process.execPath, script].map((x) => `'${x.replaceAll("'", "'\\''")}'`).join(" ");
  writeFileSync(bin, `#!/bin/sh\nexec ${cmd} "$@"\n`, { mode: 0o755 });
  return bin;
}
