import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { homedir } from "node:os";
import { dirname, extname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { runInNewContext } from "node:vm";

const repo = fileURLToPath(new URL("../",import.meta.url));
const git = (...args) => execFileSync("git",args,{cwd:repo,encoding:"utf8"}).trim();
const gitTry = (...args) => {
  try {
    return execFileSync("git",args,{cwd:repo,encoding:"utf8",stdio:["ignore","pipe","ignore"]}).trim();
  } catch {
    return "";
  }
};
const args = process.argv.slice(2);
function flag(name) {
  const index = args.indexOf(name);
  return index >= 0 && index + 1 < args.length ? args[index + 1] : "";
}
const noScreenshots = args.includes("--no-screenshots");
const nara = join(repo,"docs/design/nara");
const previewDir = join(nara,"preview");
const commonDir = gitTry("rev-parse","--git-common-dir");
const verify = commonDir ? resolve(repo,commonDir,"../.agent-flow/verify") : join(repo,".agent-flow/verify");
const output = resolve(flag("--out") || process.env.NARA_PREVIEW_OUT || join(homedir(),"Downloads/astra-unified-ui-design-preview-v2.html"));
const screenshots = noScreenshots ? "" : resolve(flag("--screenshots") || join(verify,"unified-v2-screenshots"));
const temporary = output+"."+process.pid+".tmp.html";
const { chromium } = createRequire(new URL("../app/apps/web/package.json",import.meta.url))("@playwright/test");
const revision = git("rev-parse","HEAD");
function checkBaseAncestor() {
  if (gitTry("rev-parse","--verify","origin/main")) {
    git("merge-base","--is-ancestor","origin/main","HEAD");
  }
}
checkBaseAncestor();

const hash = createHash("sha256");
function input(path) {
  const bytes = readFileSync(path);
  hash.update(String(bytes.length)+":").update(bytes);
  return bytes;
}
const read = path => input(path).toString("utf8");
const literal = value => JSON.stringify(value).replaceAll("<","\\u003c");
const script = source => "<script>"+source.replace(/<\/script/gi,"<\\/script")+"</script>";
function image(path) {
  const ext = extname(path).slice(1);
  const type = ext === "svg" ? "svg+xml" : ext;
  return "data:image/"+type+";base64,"+input(join(nara,path)).toString("base64");
}
function css(file) {
  return read(file).replace(/@import url\("([^"]+)"\) layer\((\w+)\);/g,
    (_,path,layer) => "@layer "+layer+"{"+css(resolve(dirname(file),path))+"}");
}
function replace(source, pattern, value) {
  const result = source.replace(pattern,()=>value);
  assert.notEqual(result,source,"입력 구조 변경 "+pattern);
  return result;
}
function bundle() {
  input(fileURLToPath(import.meta.url));
  const system = runInNewContext(read(join(nara,"system/index.js"))+"\nNaraSystem");
  const scripts = path => script(read(join(nara,path)).replace(/gallery\/images\/[\w.-]+\.(?:svg|webp|png)/g,image));
  const frame = system.frame("NARA_QUERY")
    .replaceAll(/<link rel="stylesheet" href="([^"]+)">/g,(_,path)=>"<style>"+css(join(nara,path))+"</style>")
    .replaceAll(/<script defer src="[^"]+"><\/script>/g,"")
    .replaceAll(/<script src="([^"]+)"><\/script>/g,(_,path)=>path==="gallery/main.js"?"NARA_ENTRY":scripts(path));
  const main = scripts("gallery/main.js")+system.deferred.map(scripts).join("");
  const inbox = replace(read(join(previewDir,"inbox.html")),"location.search",'"INBOX_QUERY"');
  let source = read(join(previewDir,"batch.js"));
  source = replace(source,/const NativeAgents=[\s\S]+?(?=function App\(\))/, "");
  source = replace(source,"updateState:'current'","updateState:'cli'");
  source = replace(source,"usage:{remaining:[72,48]}","usage:{remaining:[0,48]}");
  source = replace(source,"function Chat({model,open,showPanel,behind}){","function Chat({model,open,showPanel,behind}){const earlier=useEarlierTurns()");
  source = replace(source,"box(behind?'bChat bBehind':'bChat',box('scroll',h('article',null,",
    "box(behind?'bChat bBehind historyWrap':'bChat historyWrap',earlier.control,box('scroll historyLog',h('article',null,earlier.messages,");
  source = replace(source,"src:'../../../inbox.html?bare=1&theme='","srcDoc:inboxDocument('bare=1&theme='");
  source = replace(source,"'&collapsed=1':'')}):","'&collapsed=1':''))}):");
  const batchEntry = "<style>"+css(join(previewDir,"flow.css"))+css(join(previewDir,"batch.css"))+"</style>"+
    script(read(join(previewDir,"flow.js")))+script(read(join(previewDir,"tokens.js")))+
    script("const inboxDocument=query=>"+literal(inbox)+".replace('INBOX_QUERY',query);\n"+source);
  const remote = replace(read(join(previewDir,"remote.html")),"location.search",'"NARA_QUERY"')
    .replace("</body>",script(`document.addEventListener("click",event=>{
      const link=event.target.closest("a[href]");
      if(!link)return;
      event.preventDefault();
      parent.postMessage({screen:new URLSearchParams(link.getAttribute("href").split("?")[1]).get("screen")},"*");
    })`)+"</body>");
  const scenes = {
    shell:["정본 대화","대화와 스레드","이전 턴 재시도","관찰 전용","사용량","계정 관리"],
    ...JSON.parse(read(join(previewDir,"scenes.json"))),
  };
  const remoteStates = [...remote.match(/const scenarios=\{([^}]+)\}/)[1].matchAll(/(\w+):'([^']+)'/g)];
  scenes.remote = ["원격·환경",...remoteStates.map(match=>match[2])];
  assert.deepEqual(Object.keys(scenes),["shell","thread","tasks","skills","trial","delete","inbox","remote"]);
  return {frame,main,batchEntry,remote,scenes,remoteKeys:remoteStates.map(match=>match[1]),logo:image("gallery/images/nara-logo.svg")};
}

function preview({frame,main,batchEntry,remote,scenes,remoteKeys}) {
  const get = id => document.getElementById(id);
  const area = get("area"), sample = get("sample"), theme = get("theme"), width = get("width"), view = get("view");
  for (const [key,[title]] of Object.entries(scenes)) area.add(new Option(title,key));
  function render(screen) {
    const key = area.value, state = sample.selectedIndex;
    const params = new URLSearchParams({area:key,state,theme:theme.value,mode:"overlay",usageState:"exhausted",updateState:"cli"});
    const mobile = width.value !== "auto" || innerWidth < 600;
    view.style.width = width.value === "auto" ? "100%" : width.value+"px";
    let html = frame;
    if (key === "remote") {
      params.set("scene",remoteKeys[state]);
      params.set("width",mobile ? width.value : "1280");
      params.set("embed","1");
      html = remote;
    } else if (key === "shell") {
      if (mobile) params.set("phone","ios");
      params.set("screen",screen || ["pinned","pinned","pinned","byLimits","accounts"][state]);
      params.set("botRoom","1");
      if (state===1) params.set("historyCase","failure");
      if (state===2) params.set("readOnly","1");
      html = html.replace("NARA_ENTRY",()=>main);
    } else {
      html = html.replace("NARA_ENTRY",()=>batchEntry);
    }
    const stamp = key+"-"+state;
    view.srcdoc = html.replace("NARA_QUERY",()=>params.toString()).replace('<html lang="ko"', '<html lang="ko" data-example-id="'+stamp+'"');
  }
  function choose(key,index=0,screen) {
    area.value = key;
    sample.replaceChildren(...scenes[key].slice(1).map((label,i)=>new Option(label,i)));
    sample.selectedIndex = index;
    render(screen);
  }
  area.onchange = ()=>choose(area.value);
  for (const control of [theme,sample,width]) control.onchange = ()=>render();
  get("reset").onclick = ()=>render();
  addEventListener("message",({source,data})=>{
    if (source!==view.contentWindow) return;
    if (Object.hasOwn(scenes,data?.area) && Number.isInteger(data.state)) choose(data.area,data.state);
    if (typeof data?.screen==="string") choose("shell",0,data.screen);
  });
  choose("shell");
}

function documentFor(data) {
  const digest = hash.digest("hex");
  return `<!doctype html><html lang="ko"><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="revision" content="${revision}"><meta name="input-sha256" content="${digest}">
<title>Nara · 통합 시안</title>
<style>
*{box-sizing:border-box}body{margin:0;height:100dvh;display:flex;flex-direction:column;background:#202125;color:#eee;font:14px system-ui}
nav{display:flex;align-items:center;gap:8px;flex-wrap:wrap;padding:10px 16px}b{margin-right:auto}
select,button{font:inherit;color:inherit;background:#303136;padding:6px 10px;border:1px solid #47484e;border-radius:8px}
iframe{display:block;border:0;max-width:100%;margin:auto;flex:1;min-height:0;background:white}
</style><body>
<nav><img width="24" alt="" src="${data.logo}"><b title="${revision} · SHA-256 ${digest}">Nara · 통합 시안</b>
<select id="area" aria-label="영역"></select><select id="sample" aria-label="화면"></select>
<select id="theme" aria-label="테마"><option value="dark">다크</option><option value="light">라이트</option></select>
<select id="width" aria-label="너비"><option value="auto">창에 맞춤</option><option>375</option><option>320</option></select>
<button id="reset">다시 보기</button></nav>
<iframe title="시안" id="view" sandbox="allow-scripts allow-forms allow-modals"></iframe>
${script("("+preview.toString()+")("+literal(data)+")")}</body></html>`;
}

async function verifyOffline(file) {
  const browser = await chromium.launch();
  try {
    const page = await browser.newPage({offline:true,viewport:{width:1440,height:960},reducedMotion:"reduce"});
    page.setDefaultTimeout(12000);
    const errors = [];
    page.on("pageerror",error=>errors.push(error.message.slice(0,180)));
    page.on("request",request=>{if (/^https?:/.test(request.url())) errors.push(request.url())});
    await page.goto(pathToFileURL(file).href);
    const root = page.frameLocator("#view");
    const capture = async name => {
      if (!screenshots) return;
      await root.locator("body").evaluate(async body=>{
        await body.ownerDocument.fonts.ready;
        await Promise.all([...body.ownerDocument.images].map(img=>img.decode()));
      });
      await page.screenshot({path:join(screenshots,name+".png")});
    };
    await root.locator(".earlierTurns").waitFor();
    assert.ok(await root.locator('[data-part="input"] button[aria-label="첨부"]').isVisible());
    assert.match(await root.locator('[data-part="reply-target"]').innerText(),/^답장:/);
    assert.equal(await root.locator("footer .usageIndicator").innerText(),"1개 소진");
    assert.ok(await root.locator('footer [data-update="cli"]').isVisible());
    const pinRow = root.locator(".pinrow.saved .conversation");
    assert.ok(await pinRow.evaluate(el=>parseFloat(getComputedStyle(el).paddingInlineEnd)>=8));
    const pinRowBox = await pinRow.boundingBox();
    const pinTimeBox = await pinRow.locator("time").boundingBox();
    assert.ok(pinRowBox && pinTimeBox && pinRowBox.x + pinRowBox.width - (pinTimeBox.x + pinTimeBox.width) >= 8);
    assert.ok(await root.getByText("스레드 자동화",{exact:true}).isVisible());
    assert.equal(await root.getByText("대화 고정").count(),0);
    await root.locator(".htmlResult").last().evaluate(el=>el.scrollIntoView({block:"start"}));
    await capture("01-shell");
    await root.locator(".earlierTurns button").click();
    await root.locator('.earlierTurns[data-state="success"]').waitFor();
    await root.getByText("작업 중인 에이전트",{exact:true}).click();
    await root.locator(".agentList").waitFor();
    await capture("02-agents");
    await root.getByText("검색 시간 측정",{exact:true}).click();
    await root.locator(".threadAgentDetail textarea").waitFor();
    await capture("03-detail");
    await root.getByRole("button",{name:"에이전트 목록으로 돌아가기"}).click();
    await root.locator(".agentList").waitFor();
    for (const [area,selector] of Object.entries({thread:".bChat",tasks:".bColumn",skills:".bChat",trial:".bColumn",delete:"dialog",inbox:".bInbox",remote:"#app > *"})) {
      await page.selectOption("#area",area);
      await root.locator('html[data-example-id="'+area+'-0"]').waitFor({state:"attached"});
      await root.locator(selector).first().waitFor();
      if (area==="remote") assert.equal(await root.locator(".bar").count(),0,"중복 원격 도구 막대 금지");
      if (area==="inbox") await root.frameLocator(".bInbox").locator("#screen > *").first().waitFor();
      if (["tasks","inbox","remote"].includes(area)) await capture(({tasks:"04-tasks",inbox:"05-inbox",remote:"06-remote"})[area]);
      if (area==="inbox") {
        await page.selectOption("#sample","1");
        await root.locator('html[data-example-id="inbox-1"]').waitFor({state:"attached"});
        const approval = root.frameLocator(".bInbox");
        const toast = await approval.locator(".notice").boundingBox();
        const actions = await approval.locator(".dock .actions").boundingBox();
        assert.ok(toast && actions && toast.y + toast.height <= actions.y,"확인 알림과 승인 동작 겹침");
      }
      assert.deepEqual(errors,[]);
    }
    await page.selectOption("#area","shell");
    await page.selectOption("#width","375");
    await root.locator(".phone .earlierTurns").waitFor();
    assert.deepEqual(errors,[]);
  } finally {
    await browser.close();
  }
}

mkdirSync(dirname(output),{recursive:true});
if (screenshots) mkdirSync(screenshots,{recursive:true});
try {
  writeFileSync(temporary,documentFor(bundle()),{flag:"wx"});
  await verifyOffline(temporary);
  assert.equal(git("rev-parse","HEAD"),revision);
  checkBaseAncestor();
  renameSync(temporary,output);
  console.log("오프라인 통합 시안 통과",revision,output);
} finally {
  rmSync(temporary,{force:true});
}
