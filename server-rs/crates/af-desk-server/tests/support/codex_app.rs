pub fn script(provider: Option<&str>) -> String {
    provider.unwrap_or(CLI).replace("__APP_SERVER__", HANDSHAKE)
}

const HANDSHAKE: &str = r#"
def send(**msg):
    print(json.dumps(msg),flush=True)
def begin(sid,scenario=""):
    init=json.loads(sys.stdin.readline())
    assert init["method"]=="initialize"
    send(id=init["id"],result={"userAgent":"fixture"})
    assert json.loads(sys.stdin.readline())["method"]=="initialized"
    thread=json.loads(sys.stdin.readline())
    if thread["method"]=="thread/unarchive":
        assert scenario=="archived" and thread["params"]["threadId"]==sid
        (here/"scenario").write_text("unarchived")
        send(id=thread["id"],result={})
        sys.exit(0)
    assert thread["method"] in ("thread/start","thread/resume")
    p=thread["params"]
    assert "sandbox" not in p and p["approvalsReviewer"]=="user"
    assert 'sandbox_mode="read-only"' in sys.argv or 'sandbox_mode="workspace-write"' in sys.argv
    if scenario=="archived":
        send(id=thread["id"],error={"code":-32600,"message":"thread is archived, unarchive it"})
        sys.exit(0)
    if scenario=="stale":
        send(id=thread["id"],error={"code":-32600,"message":"thread not found"})
        sys.exit(0)
    send(id=thread["id"],result={"thread":{"id":sid}})
    turn=json.loads(sys.stdin.readline())
    assert turn["method"]=="turn/start" and turn["params"]["threadId"]==sid
    return p,turn
def started(turn):
    send(id=turn["id"],result={"turn":{"id":"t","status":"inProgress","items":[]}})
def end(thread,turn,status):
    send(method="turn/completed",params={"threadId":thread,"turn":{"id":turn,"items":[],"status":status}})
"#;

const CLI: &str = r#"#!/usr/bin/env python3
import json,sys,os,time
from pathlib import Path
here=Path(sys.argv[0]).parent
__APP_SERVER__
scenario=(here/"scenario").read_text() if (here/"scenario").exists() else ""
if "exec" in sys.argv:
    assert "--json" in sys.argv and "resume" not in sys.argv
    sys.stdin.read()
    send(type="thread.started",thread_id="leader")
    send(type="turn.started")
    send(type="item.completed",item={"id":"spawn","type":"collab_tool_call","tool":"spawn_agent","sender_thread_id":"leader","receiver_thread_ids":["mate"],"status":"completed","agents_states":{}})
    send(type="item.completed",item={"type":"agent_message","id":"answer","text":"fresh exec" if scenario=="stale" else "team ready"})
    send(type="turn.completed",usage={"input_tokens":47,"output_tokens":3})
    sys.exit(0)
assert "app-server" in sys.argv
def note(key,text):
    (here/key).write_text(text)
def start(thread,turn):
    send(method="turn/started",params={"threadId":thread,"turn":{"id":turn,"status":"inProgress","items":[]}})
def answer(text):
    send(method="item/completed",params={"threadId":"leader","turnId":"t","item":{"type":"agentMessage","id":"a","text":text}})
thread,turn=begin("leader",scenario)
approval=thread["approvalPolicy"]
print('{"broken":',flush=True)
if approval=="on-request":
    assert thread["threadId"]=="leader"
    started(turn)
    start("leader","t")
    if scenario=="unarchived":
        answer("restored thread")
        end("leader","t","completed")
        sys.exit(0)
    if scenario=="stderr":
        sys.exit("usage_limit_reached")
    if scenario=="limit":
        send(method="error",params={"threadId":"leader","turnId":"t","willRetry":False,"error":{"message":"limit","codexErrorInfo":"usageLimitExceeded"}})
        sys.exit(0)
    start("mate","child")
    if scenario=="side-effect":
        send(method="item/started",params={"threadId":"mate","turnId":"child","item":{"id":"write","type":"commandExecution","command":"echo test"}})
        send(method="turn/completed",params={"threadId":"leader","turn":{"id":"t","status":"failed","error":{"message":"thread not found"}}})
        sys.exit(0)
    send(id=0,method="item/commandExecution/requestApproval",params={"threadId":"mate","turnId":"child","itemId":"cmd","command":"echo test","cwd":os.getcwd(),"startedAtMs":1})
    send(id=1,method="item/commandExecution/requestApproval",params={"threadId":"leader","turnId":"t","itemId":"blocked","command":"cat ~/.ssh/id_rsa","cwd":os.getcwd(),"startedAtMs":2})
else:
    assert approval=="never"
    start("early","t1")
    if (here/"delay").exists():
        note("reached","before-leader")
        while not (here/"release-leader").exists():
            time.sleep(0.005)
    started(turn)
    start("leader","t")
    send(method="thread/tokenUsage/updated",params={"threadId":"leader","turnId":"t","tokenUsage":{"total":{"inputTokens":49997,"cachedInputTokens":10,"outputTokens":3,"reasoningOutputTokens":0,"totalTokens":50000}}})
    send(method="thread/tokenUsage/updated",params={"threadId":"early","turnId":"t1","tokenUsage":{"total":{"inputTokens":14990,"cachedInputTokens":300,"outputTokens":10,"reasoningOutputTokens":0,"totalTokens":15000}}})
    if scenario in ("foreign","compact","item"):
        send(method="thread/compacted",params={"threadId":"early","turnId":"t1"})
        send(method="thread/compacted",params={"threadId":"leader","turnId":"old"})
        if scenario=="compact":
            send(method="thread/compacted",params={"threadId":"leader","turnId":"t"})
        if scenario=="item":
            send(method="item/completed",params={"threadId":"leader","turnId":"t","item":{"type":"contextCompaction","id":"c"}})
        end("early","t1","completed")
        answer("done")
        end("leader","t","completed")
        sys.exit(0)
    note("reached","running")
for line in sys.stdin:
    r=json.loads(line)
    method=r.get("method")
    p=r.get("params")
    if method=="turn/steer":
        assert p["threadId"]=="leader" and p["expectedTurnId"]=="t"
        assert p["input"]==[{"type":"text","text":"change course"}]
        send(id=r["id"],result={"turnId":"t"})
        if scenario=="unanswered":
            end("leader","t","completed")
            break
    elif method=="turn/interrupt":
        key=(p["threadId"],p["turnId"])
        with (here/"stops").open("a") as f:
            f.write("/".join(key)+"\n")
        send(id=r["id"],result={})
        end(*key,"interrupted")
        if key==("leader","t"):
            print('{"malformed"',flush=True)
            start("late","t2")
        if key==("late","t2"):
            note("reached","stopped")
            break
    elif r.get("id")==1:
        assert r["result"]["decision"]=="decline"
        blocked=True
    elif r.get("id")==0:
        assert blocked
        time.sleep(0.1)
        answer(r["result"]["decision"])
        end("leader","t","completed")
        break
    else:
        raise RuntimeError(method)
"#;
