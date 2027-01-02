import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { availableParallelism } from "node:os";

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const page0 = new URL("check-fixture.html", import.meta.url).href;
const compatibilityStyles = [
  "../../../app/apps/web/src/styles/generated-tokens.css",
  "../../../app/apps/web/src/styles/generated-spacing.css",
  ...["color", "type", "radius", "size", "motion", "shadow"].map(name => "system/tokens/" + name + ".css"),
  "composer.css", "common-parts.css", "ui.css", "system/components/selection.css",
];
const compatibilityScripts = [
  "icons", "common-parts", "data", "system/components/selection", "parts", "examples", "states", "kit",
  "live", "mirror", "activity", "host", "secret", "ux", "question", "screens", "screens-2", "screens-3",
  "screens-4", "rotate", "account-name", "remote-login", "model", "usage", "situations", "scenarios",
  "phone-lock", "app",
];
const compatibilityFixture = `<!doctype html><html lang="ko"><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover">
${compatibilityStyles.map(src => `<link rel="stylesheet" href="${src}">`).join("\n")}
<body><div class="tools" id="tools" aria-label="검토 도구"></div><div class="stage" id="stage"></div>
${compatibilityScripts.map(src => `<script src="${src}.js"></script>`).join("\n")}
</body></html>`;
const spacingSource = readFileSync(new URL("measure.js", import.meta.url), "utf8");
const widths = [["Mac", 1440], ["Mac", 1100], ["Mac", 900], ["Mac", 680], ...[1440, 1180, 1179, 1024, 900, 860, 859, 768, 680, 600, 599, 430, 390, 360, 320].map(w => ["웹", w]), ["모바일 웹", 1440], ["iPhone", 1440], ["iPhone", 360], ["Android", 1440], ["Android", 320]];
const narrow = [["Mac", 1100], ["Mac", 900], ["웹", 1100], ["웹", 900], ["웹", 768], ["웹", 390], ["Mac", 680]];
const hostViews = [["Mac", 1440], ["Mac", 1180], ["Mac", 1179], ["Mac", 1100], ["Mac", 900], ["웹", 1440], ["웹", 1100], ["웹", 900], ["웹", 768], ["웹", 390], ["웹", 320], ["iPhone", 1440], ["Android", 1440], ["모바일 웹", 1440]];
const devices = ["Mac", "웹", "iPhone", "Android", "모바일 웹"];
const measure = ()=>{const L=c=>{const v=c.map(x=>{x/=255;return x<=.03928?x/12.92:((x+.055)/1.055)**2.4});return .2126*v[0]+.7152*v[1]+.0722*v[2]};
const P=s=>{let m=s.match(/color\(srgb ([\d.]+) ([\d.]+) ([\d.]+)(?: \/ ([\d.]+))?/);if(m)return[m[1]*255,m[2]*255,m[3]*255,m[4]==null?1:+m[4]];m=s.match(/[\d.]+/g).map(Number);return[m[0],m[1],m[2],m[3]==null?1:m[3]]};
const bg=e=>{const st=[];for(let x=e;x;x=x.parentElement){const c=P(getComputedStyle(x).backgroundColor);if(c[3]>0){st.push(c);if(c[3]>=1)break}}let r=[0,0,0];for(const c of st.reverse())r=r.map((v,i)=>v*(1-c[3])+c[i]*c[3]);return r};
const o={con:[],hit:[],cut:[],left:[]},f=document.querySelector('.f'),ph=(f||(()=>{throw Error('빈 화면 '+location.search+' '+document.body.innerText.slice(0,80))})()).classList.contains('phone'),fr=f.getBoundingClientRect();
for(const e of f.querySelectorAll('*')){const s=getComputedStyle(e),q=e.getBoundingClientRect();if(!q.width||!q.height||s.visibility=='hidden')continue;const txt=[...e.childNodes].filter(x=>x.nodeType==3).map(x=>x.data.trim()).join('');
if(txt&&!e.closest('svg')){let op=1;for(let x=e;x&&x!=f;x=x.parentElement)op*=+getComputedStyle(x).opacity;const c=P(s.color),g=bg(e),a=c[3]*op,m=[0,1,2].map(i=>c[i]*a+g[i]*(1-a)),A=L(m),B=L(g),r=(Math.max(A,B)+.05)/(Math.min(A,B)+.05);if(r<4.5&&!e.closest('[disabled]'))o.con.push([(e.className&&e.className.baseVal==null?e.className:e.tagName)+'<'+(e.parentElement.className||e.parentElement.tagName),r.toFixed(2),txt.slice(0,14)]);
if(e.scrollWidth>e.clientWidth+1&&s.display!='inline'&&!(e.matches('.ovi .tx>:is(b,small),.cnl>span,.flo b,.atc b,.tn i,.ufb b')&&s.textOverflow=='ellipsis'&&e.title==txt))o.cut.push([e.className||e.tagName,e.scrollWidth-e.clientWidth,txt.slice(0,20)])}
if(e.tagName=='BUTTON'){const w=q.width,h=q.height;if(ph?(h<43.5||w<43.5):(h<28||w<28))o.hit.push([e.className+'<'+e.parentElement.className,Math.round(w)+'x'+Math.round(h),(e.textContent||e.getAttribute('aria-label')||'').slice(0,12)]);if(!e.textContent.trim()&&!e.getAttribute('aria-label')&&!e.querySelector('[aria-label],img[alt]'))o.hit.push(['이름없음 '+e.className,'',''])}
if(e.closest('.log')&&(e.matches('.rt,.say0 .nm,.adn>span,.tl0,.log>.rws .tx,.nums>*:first-child')))o.left.push([e.className||e.tagName,Math.round(q.left-fr.left)])}
return o};

const browser = await chromium.launch({ headless: true });
const waiting = [];
let free = Math.min(6, Math.max(2, availableParallelism() - 2));
const newPage = async (width, more = {}) => {
  if (free > 0) free -= 1;
  else await new Promise(done => waiting.push(done));
  const page = await browser.newPage({ viewport: { width, height: 960 }, offline: true, reducedMotion: "reduce", ...more });
  await page.route(url => url.href.split("?")[0] === page0, route =>
    route.fulfill({ contentType: "text/html; charset=utf-8", body: compatibilityFixture }));
  page.once("close", () => { if (waiting.length) waiting.shift()(); else free += 1; });
  return page;
};
const open = async (errors, width = 1440) => {
  const page = await newPage(width);
  page.on("pageerror", error => errors.push(error.message));
  await page.goto(page0);
  await page.addStyleTag({ content: "*{transition:none!important;animation-name:none!important}" });
  return page;
};

const scenarios = async (device, width = 1440) => {
  const errors = [];
  const page = await open(errors, width);
  const result = await page.evaluate(d => runAll(d), device);
  const blocked = result.flatMap(c => c.L.filter(s => !s[2]).map(s => `${device} ${width} ${c.t}: ${s[0]} ${s[4]}`));
  const depth = Math.max(...result.map(c => c.max));
  await page.close();
  assert.deepEqual(errors, []);
  assert.deepEqual(blocked, []);
  assert.ok(depth <= 12, `${device} 깊이 ${depth}`);
  return `${device} ${width} 시나리오 ${result.length}개, 단계 ${result.reduce((n, c) => n + c.L.length, 0)}개, 깊이 ${depth}`;
};

const shards = 3;
const screens = async ([device, light, shard]) => {
  const errors = [];
  const page = await open(errors);
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const result = await page.evaluate(async ([d, l, source, shard, shards]) => {
    const check = eval(`(${source})`);
    const bad = [];
    let count = 0;
    const dead = where => {
      for (const e of document.querySelectorAll(".stage button:not([data-a]):not([disabled])")) bad.push(`${where} 반응 없는 버튼 ${e.textContent.trim() || e.getAttribute("aria-label")}`);
    };
    const inspect = where => {
      count += 1;
      const found = check();
      for (const kind of ["con", "hit", "cut"]) for (const x of found[kind]) bad.push(`${where} ${kind} ${x.join("|")}`);
      const frame = document.querySelector(".f");
      for (const e of frame.querySelectorAll("[data-a]")) {
        const action = e.dataset.a;
        if (!HD[action.split(":")[0]]) bad.push(`${where} 동작 없음 ${action}`);
        const target = action.match(/^(?:go|view):(\w+)$/) || action.match(/^sheet:n_(\w+)$/);
        if (target && target[1] !== "chat" && !X[target[1]]) bad.push(`${where} 없는 화면 ${action}`);
      }
      const top = frame.querySelector("[role=alertdialog]") || frame.querySelector("[role=dialog]") || frame;
      if (top.querySelectorAll(".b.p").length > 1) bad.push(`${where} 강조 버튼 둘 이상`);
      for (const e of top.querySelectorAll(".note0 .b, .acts .b")) {
        const range = document.createRange();
        range.selectNodeContents(e);
        const [text, box] = [range.getBoundingClientRect(), e.getBoundingClientRect()];
        if (text.left < box.left || text.right > box.right) bad.push(`${where} 버튼 밖 글 ${e.textContent}`);
        if (box.height > 48) bad.push(`${where} 큰 버튼 ${e.textContent}`);
        if (e.closest(".note0") && box.width > frame.clientWidth / 2) bad.push(`${where} 큰 버튼 ${e.textContent}`);
      }
      const log = top.querySelector(".log:has(> .sxb)");
      const last = log && [...log.querySelectorAll(".sxb .b")].pop();
      if (last && S.at === "chat" && !S.pan && last.getBoundingClientRect().bottom > log.getBoundingClientRect().bottom) bad.push(`${where} 입력창에 가린 버튼 ${last.textContent}`);
      if (frame.querySelector('path[d="undefined"]')) bad.push(`${where} 없는 아이콘`);
      if (frame.querySelectorAll("[role=dialog]:not(.config-ov),[role=alertdialog]").length > 1) bad.push(`${where} 창 겹침`);
      for (const e of frame.querySelectorAll(".run time")) for (const part of e.textContent.split(" · ")) if (/^\d+(초|분|시간)/.test(part) && !/남음$/.test(part) && !/^(\d+초|\d+분 \d+초|\d+시간 \d+분)$/.test(part)) bad.push(`${where} 경과 시간 표기 ${e.textContent}`);
      if (/\d% 사용|채워짐|에 풀림/.test(frame.innerText)) bad.push(`${where} 한도가 남음 기준이 아님`);
      for (const e of frame.querySelectorAll(".nums > div")) {
        const left = e.querySelector("b").textContent.match(/^(\d+)% 남음$/);
        if (!left) continue;
        if (e.querySelector(".br i").style.width !== `${left[1]}%` || !/뒤 초기화\d\d:\d\d에 잼$/.test(e.textContent)) bad.push(`${where} 한도 막대나 시각이 다름 ${e.textContent}`);
        if (!!e.querySelector("b.wn") !== (left[1] === "0")) bad.push(`${where} 한도 색이 다름 ${e.textContent}`);
      }
      const cnlEls = frame.querySelectorAll(".cnl");
      if (cnlEls.length !== +(dis() && !X[S.at].st)) bad.push(`${where} 끊김 한 줄이 ${cnlEls.length}개`);
      for (const line of cnlEls) {
        const s = getComputedStyle(line);
        const pad = parseFloat(s.paddingTop) + parseFloat(s.paddingBottom);
        if (line.getBoundingClientRect().height > (document.querySelector(".phone.and") ? 32 : 28) + pad + 1) bad.push(`${where} 끊김 줄바꿈 ${Math.round(line.getBoundingClientRect().height)}px`);
        if (line.scrollWidth > line.clientWidth + 1) bad.push(`${where} 끊김 가로 넘침 ${line.scrollWidth - line.clientWidth}px`);
        const cy = [...line.children].map(e => e.getBoundingClientRect()).map(r => (r.top + r.bottom) / 2);
        if (cy.length > 1 && Math.max(...cy) - Math.min(...cy) > 2) bad.push(`${where} 끊김 줄 높이 어긋남`);
      }
      for (const e of frame.querySelectorAll(".spin")) if ((getComputedStyle(e).animationPlayState === "paused") !== (dis() && !e.closest(".cnl, .mst"))) bad.push(`${where} 끊김과 도는 표시가 다름 ${e.parentElement.className}`);
      dead(where);
    };
    S.x0 = 1;
    let pressed = 0;
    const start = () => { reset(); S.dev = d; S.light = l; S.tab = "job"; S.job = "J05"; S.mo = 1; };
    const settled = e => ["aria-pressed", "aria-selected", "aria-current", "aria-checked"].some(k => ["true", "page"].includes(e.getAttribute(k)));
    const press = async (where, open) => {
      open(); draw();
      const buttons = () => { const f = document.querySelector(".f"); const top = f.querySelector(":scope>[role=alertdialog]") || f.querySelector(":scope>[role=dialog]:not(.config-ov)") || f.querySelector(":scope>.config-ov") || f; return [...top.querySelectorAll("button[data-a]")]; };
      const total = buttons().length;
      for (let n = 0; n < total; n += 1) {
        open(); draw();
        const e = buttons()[n];
        if (!e || e.disabled || settled(e) || ["send", "sds", `go:${S.at}`, ...(S.setOpen ? [`go:${S.setPage}`] : []), `pan:${S.pan}`].includes(e.dataset.a) || (e.dataset.a.startsWith(`go:${S.at}:`) && !((S.at === "ask1" && e.dataset.a === "go:ask1:pay") || (S.at === "pr1" && e.dataset.a !== "go:pr1:482") || (S.at === "issue1" && e.dataset.a !== "go:issue1:118") || (S.at === "bot1" && e.dataset.a !== "go:bot1:pay") || (S.at === "pj1" && e.dataset.a !== "go:pj1:J05"))) || (S.at === "set" && e.dataset.a === "go:look")) continue;
        const look = () => document.querySelector("#stage").innerHTML + document.querySelector("#msg")?.value;
        const [before, name] = [look(), e.textContent.trim() || e.getAttribute("aria-label")];
        e.click();
        if (e.dataset.a === "toe") {
          const log = $("#log");
          const atEnd = () => log.scrollHeight - log.clientHeight - log.scrollTop <= 1 && $(".toe").disabled;
          for (let frame = 0; !atEnd() && frame < 90; frame++) await new Promise(requestAnimationFrame);
          if (!atEnd()) bad.push(`${where} 맨 아래에 도달하지 않거나 버튼이 남음`);
        }
        if (look() === before) bad.push(`${where} 눌러도 그대로 ${name} ${e.dataset.a}`);
        for (const next of document.querySelectorAll(".f [data-a]")) if (!HD[next.dataset.a.split(":")[0]]) bad.push(`${where} ${name} 뒤에 동작 없음 ${next.dataset.a}`);
        const alert = document.querySelector(".f [role=alertdialog]");
        if (alert && !alert.querySelector(".b.p")) bad.push(`${where} ${name} 알럿에 강조 버튼 없음`);
      }
    };
    if (!l) {
      const targets = [...Object.keys(X).map(id => [id, () => { start(); HD.view(id); }]), ...SIT.map((x, n) => [x.t, () => { HD.sxgo(n); S.dev = d; }])];
      for (const [n, [where, go]] of targets.entries()) if (n % shards === shard) { await press(where, go); pressed += 1; }
      if (shard) return { count: 0, pressed, bad: [...new Set(bad)] };
    }
    for (const id of Object.keys(X)) for (const state of X[id].sh ? [""] : ["", "empty", "load", "fail", "off", "lost"]) {
      start(); S.cd = state; HD.view(id); draw(); inspect(`${id}/${state}`);
    }
    SIT.forEach((x, n) => { HD.sxgo(n); S.dev = d; S.light = l; draw(); inspect(x.t); });
    for (const job in J) J[job].mo.forEach((_, n) => { start(); S.job = job; S.mo = n; draw(); inspect(`${job}.${n}`); });
    start(); S.sheet = "model"; draw(); inspect("모델 고르기");
    const choices = root => [...root.querySelectorAll('[role=radio],[role=checkbox]')].filter(e => !e.disabled && e.dataset.a.startsWith("ck:"));
    const pick = where => {
      for (let n = 0; n < choices(document.querySelector(".f")).length; n += 1) {
        const before = choices(document.querySelector(".f"))[n];
        const [role, was] = [before.getAttribute("role"), before.getAttribute("aria-checked")];
        before.click();
        const after = choices(document.querySelector(".f"))[n]?.getAttribute("aria-checked");
        if (after !== (role === "radio" ? "true" : String(was !== "true"))) bad.push(`${where} 고르기가 바뀌지 않음 ${before.textContent}`);
      }
    };
    for (const id of Object.keys(X)) { start(); HD.view(id); draw(); pick(id); }
    SIT.forEach((x, n) => { HD.sxgo(n); S.dev = d; draw(); pick(x.t); });
    if (ph()) for (const id of Object.keys(PL)) for (const rule of PL[id]) if (!LKH.has(`${id} ${rule}`)) bad.push(`휴대폰 잠금 규칙이 걸리는 곳 없음 ${id} ${rule}`);
    for (const row of FMAP) if (typeof row[3] === "string" && (row[3][0] === "=" ? !SIT.some(x => x.t === row[3].slice(1)) : !X[row[3]])) bad.push(`기능 찾기의 없는 화면 ${row[0]} ${row[3]}`);
    start(); HD.view("x_side"); HD.btw(); HD.btw(); S.dev = d; draw();
    if (sdc().L.length !== (on("side") ? 2 : 1)) bad.push("빈 사이드 챗이 거듭 생김");
    HD.sdo(0); draw();
    if (!document.querySelector(".sdc").textContent.includes("저장 실패를 막는 다른 방법")) bad.push("앞의 사이드 챗으로 돌아가지 못함");
    start(); HD.view("x_side"); draw();
    document.querySelector("#msg").value = "쓰던 글"; HD.sdm(); draw();
    if (!/^쓰던 글\n\n\S/.test(document.querySelector("#msg").value)) bad.push("본 대화에 넣으면 쓰던 글이 사라짐");
    if (!ph()) {
      start(); S.cd = "off"; HD.go("acct"); draw();
      for (const q of ['.config-ov [data-a="setnav:look"]', '.config-ov [data-a="setclose"]', '.f > .scrim[data-a="setclose"]']) {
        const el = document.querySelector(q);
        if (!el || el.disabled) bad.push(`오프라인 설정 오버레이 조작 막힘 ${q}`);
      }
      document.querySelector('.config-ov [data-a="setnav:look"]')?.click();
      if (S.setPage !== "look") bad.push("오프라인 설정 메뉴 이동 실패");
      document.querySelector('.config-ov [data-a="setclose"]')?.click();
      if (S.setOpen) bad.push("오프라인 설정 닫기 실패");
      start(); S.cd = "off"; HD.view("c_model"); draw();
      if (document.querySelectorAll(".f .cnl").length !== 1) bad.push("오프라인 n_c_model 연결 안내 누락");
      start(); S.cd = "off"; HD.go("bot1", "pay"); S.sheet = "n_b_more"; Z.al = { t: "확인", b: "본문", ok: "예", done: "완료" }; draw();
      if (document.querySelectorAll(".f .cnl").length !== 1) bad.push("시트 위 알럿 연결 안내 누락");
      start(); const mo0 = S.mo, no0 = JSON.stringify(S.no); HD.go("bots"); HD.go("b_mem"); draw(); HD.yes(); HD.no();
      if (S.mo !== mo0 || JSON.stringify(S.no) !== no0) bad.push("설정 오버레이 yes/no가 배경 대화를 바꿈");
      start(); HD.go("bot1", "pay"); draw();
      const wasDev = S.dev;
      document.querySelector('#tools [data-t="dev:iPhone"]').click();
      if (S.setOpen || S.at !== "bot1") bad.push("설정→휴대폰 전환 실패");
      document.querySelector(`#tools [data-t="dev:${wasDev}"]`).click();
      if (!S.setOpen || S.setPage !== "bot1" || !document.querySelector('.config-ov [data-a^="botPause:"]')) bad.push("휴대폰→데스크톱 설정 오버레이 복귀 실패");
      start(); HD.go("pj"); HD.go("pj1", "J05"); HD.go("acct"); HD.ac1(CL); draw();
      document.querySelector('#tools [data-t="dev:iPhone"]').click();
      if (S.hs.includes("pj")) bad.push(`설정→휴대폰 전환 시 이전 히스토리 잔존 ${S.hs}`);
      S.dev = wasDev;
    }
    start(); S.tab = "gal"; draw();
    const parts = document.querySelectorAll(".pc").length;
    for (let state = 0; state < 9; state += 1) {
      for (let part = 0; part < parts; part += 1) document.querySelectorAll(".pc")[part].querySelectorAll(".chips button")[state]?.click();
      dead(`부품 상태 ${state + 1}`);
    }
    return { count, pressed, bad: [...new Set(bad)] };
  }, [device, light, measure.toString(), shard, shards]);
  if (!light && !shard && (device === "iPhone" || device === "Android" || device === "웹")) {
    await page.setViewportSize({ width: 320, height: 700 });
    const wrapBad = await page.evaluate(d => {
      const bad = [];
      for (const cd of ["off", "lost"]) {
        reset(); S.dev = d; S.tab = "job"; S.job = "J05"; S.mo = 1; S.cd = cd; draw();
        const line = document.querySelector(".f .mid > .cnl");
        if (!line) { bad.push(`${d} 320 ${cd} 끊김 한 줄 없음`); continue; }
        const s = getComputedStyle(line);
        const pad = parseFloat(s.paddingTop) + parseFloat(s.paddingBottom);
        if (line.getBoundingClientRect().height > (document.querySelector(".phone.and") ? 32 : 28) + pad + 1) bad.push(`${d} 320 ${cd} 끊김 줄바꿈 ${Math.round(line.getBoundingClientRect().height)}px`);
        if (line.scrollWidth > line.clientWidth + 1) bad.push(`${d} 320 ${cd} 끊김 가로 넘침 ${line.scrollWidth - line.clientWidth}px`);
        const cy = [...line.children].map(e => e.getBoundingClientRect()).map(r => (r.top + r.bottom) / 2);
        if (cy.length > 1 && Math.max(...cy) - Math.min(...cy) > 2) bad.push(`${d} 320 ${cd} 끊김 줄 높이 어긋남`);
      }
      return bad;
    }, device);
    result.bad.push(...wrapBad);
  }
  await page.close();
  assert.deepEqual(errors, []);
  assert.deepEqual(result.bad, [], `${device} ${light ? "라이트" : "다크"}`);
  return [result.count, result.pressed];
};

const spacing = async ([device, width]) => {
  const errors = [];
  const page = await newPage(width);
  page.on("pageerror", error => errors.push(error.message));
  await page.goto(page0);
  await page.evaluate(spacingSource);
  await page.evaluate(() => document.fonts.ready);
  const found = await page.evaluate(d => MEASURE_ALL(d), device);
  const caught = await page.evaluate(d => {
    reset(); S.dev = d; draw();
    const button = document.querySelector(".f .b, .f .lk");
    button.style.cssText = "padding:0;min-width:0;width:max-content";
    return MEASURE(document.querySelector(".f"), "일부러 깨기", d).length;
  }, device);
  await page.close();
  assert.deepEqual(errors, []);
  assert.deepEqual(found.map(x => x.join(" | ")), [], `${device} ${width}`);
  assert.ok(caught > 0, `${device} ${width} 여백 검사가 깨진 버튼을 못 찾음`);
};

const partsSpec = readFileSync(new URL("PARTS.md", import.meta.url), "utf8");
const partIds = Array.from(partsSpec.matchAll(/^## .+ \(`([a-z][a-z0-9_]*)`\)[ \t]*$/gm), match => match[1]).sort();

const firstLoad = async device => {
  const errors = [];
  const page = await open(errors);
  assert.equal(partIds.length, 21, "PARTS.md 공통 부품 수");
  assert.equal(new Set(partIds).size, partIds.length, "PARTS.md 공통 부품 ID 중복");
  assert.deepEqual(await page.evaluate(() => PARTS.map(([id]) => id).sort()), partIds, "시안과 PARTS.md 부품 ID");
  const lost = await page.evaluate(d => {
    S.dev = d; S.tab = "job"; draw();
    for (const id of Object.keys(X)) { HD.view(id); draw(); }
    const open = switches => switches.filter(e => !e.disabled).map(e => `${S.at} ${e.getAttribute("aria-label")}`);
    HD.view("chan"); draw();
    const unlocked = ph() ? open([...document.querySelectorAll(".f [role=switch]")]) : [];
    HD.go("x_side"); draw(); HD.tab("chat"); draw();
    const deep = ph() ? Object.keys(X).filter(k => !X[k].sh && depth(k) > 3).map(k => `${k} 깊이 ${depth(k)}`) : [];
    return [...unlocked, ...deep, ...(ph() && S.pan ? ["대화로 옮겨도 남은 덮는 화면"] : [])];
  }, device);
  await page.reload();
  await page.evaluate(d => { S.dev = d; S.tab = "job"; draw(); }, device);
  await page.fill("#msg", "/btw 왜 막혔어?");
  await page.keyboard.press("Enter");
  assert.ok((await page.innerText(".sdc")).includes("왜 막혔어?"));
  await page.close();
  assert.deepEqual(errors, []);
  assert.deepEqual(lost, [], device);
};

const widened = async () => {
  const errors = [];
  const page = await open(errors, 1024);
  const shown = () => page.evaluate(() => { S.dev = "웹"; S.tab = "job"; draw(); return ovo(); });
  assert.equal(await shown(), false);
  await page.setViewportSize({ width: 1440, height: 960 });
  assert.equal(await shown(), true);
  await page.close();
  assert.deepEqual(errors, []);
};

const rightStack = async ([width, light]) => {
  const errors = [];
  const page = await open(errors, width);
  const heights = width === 1440 ? [700, 780, 960, 1200] : [700, 960];
  const bad = [];
  let count = 0;
  for (const height of heights) {
    await page.setViewportSize({ width, height });
    const found = await page.evaluate(([w, l]) => {
      const bad = [];
      let count = 0;
      const box = q => document.querySelector(`.f ${q}`)?.getBoundingClientRect();
      const look = (where, squeeze) => {
        count += 1;
        const [list, pip, body, comp, send] = [box(".ov0"), box(".pip"), box(".body"), box(".comp"), box(".send")];
        const scroller = document.querySelector(".ovs");
        const say = x => bad.push(`${w}x${innerHeight} ${where} ${x}`);
        const crosses = (a, b) => Math.min(a.right, b.right) - Math.max(a.left, b.left) > 0 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 0;
        const floating = pip?.height > 0;
        if (list.top < body.top || list.bottom > body.bottom - 8) say("목록이 화면 밖");
        if (floating && pip.bottom > body.bottom - 8) say("작은 화면이 화면 밖");
        if (floating && pip.top - list.bottom < 12) say(`목록과 작은 화면 사이 ${pip.top - list.bottom}`);
        if (!squeeze) for (const e of [list, ...(floating ? [pip] : [])]) if (crosses(e, comp) || crosses(e, send)) say("입력창을 가림");
        const hidden = scroller.scrollHeight - scroller.clientHeight;
        if (hidden < 2) say("넘치지 않는 목록");
        if (scroller.classList.contains("fdn") !== hidden > 1) say("아래에 더 있다는 표시가 없음");
        scroller.scrollTop = hidden; ovf();
        if (scroller.classList.contains("fdn") || !scroller.classList.contains("fup")) say("끝까지 내린 표시가 아님");
        const last = [...scroller.querySelectorAll(".rw")].pop().getBoundingClientRect();
        if (last.bottom > scroller.getBoundingClientRect().bottom) say("마지막 줄이 잘림");
        scroller.scrollTop = 0; ovf();
        return { list: list.height, floating };
      };
      SIT.forEach((x, n) => {
        if (!x.full || x.lite) return;
        S.dev = "Mac"; S.light = l; HD.sxgo(n); draw();
        const before = look(x.full);
        if (before.floating !== (w >= 1180 && !x.set.px && x.set.mo === 4)) bad.push(`${w} ${x.full} 작은 화면이 폭에 맞지 않음`);
        if (before.floating) {
          document.querySelector(".pip [data-a=pm]").click();
          const after = look(`${x.full} 접고 펴기`);
          if (S.pm ? after.list <= before.list : after.list >= before.list) bad.push(`${w} ${x.full} 접고 펴도 목록 높이가 그대로`);
          document.querySelector(".pip [data-a=pm]").click();
          if (Math.abs(look(x.full).list - before.list) > .5) bad.push(`${w} ${x.full} 처음 높이로 돌아오지 않음`);
          for (const tall of [420, 480, 540, 600, 900]) {
            document.querySelector(".f").style.height = `${tall}px`;
            ovf();
            look(`${x.full} 앱 높이 ${tall}`, true);
          }
        }
      });
      return { bad, count };
    }, [width, light]);
    bad.push(...found.bad);
    count += found.count;
  }
  await page.close();
  assert.deepEqual(errors, []);
  assert.deepEqual(bad, []);
  return count;
};

const gray = c => {
  const m = c.match(/rgba?\((\d+), (\d+), (\d+)/)?.slice(1).map(Number);
  return !!m && Math.max(...m) - Math.min(...m) <= 8;
};

const listStates = async light => {
  const errors = [];
  const page = await open(errors);
  const contrast = await page.evaluate(([l, source, tone]) => {
    S.dev = "Mac"; S.light = l; S.mo = 4; draw();
    window.CHECK = eval(`(${source})`);
    window.gray = eval(`(${tone})`);
    return CHECK().con;
  }, [light, measure.toString(), gray.toString()]);
  assert.deepEqual(contrast, []);
  const read = q => page.locator(q).first().evaluate(e => {
    const [s, t] = [getComputedStyle(e), getComputedStyle(e.querySelector("b,span") || e)];
    return { surface: s.backgroundColor, text: t.color, line: s.outlineStyle, color: s.outlineColor, inset: parseFloat(s.outlineOffset) + parseFloat(s.outlineWidth) };
  });
  const clear = "rgba(0, 0, 0, 0)";
  for (const q of ['.sdm .rw[data-a="go:find"]', '.sdm [data-a="job:J06"]', ".sdm button.pj", '.bts [data-a="job:J21"]', '.sdf [data-a="sheet:n_use"]']) {
    await page.mouse.move(0, 0);
    const rest = await read(`.side ${q}`);
    await page.hover(`.side ${q}`);
    const over = await read(`.side ${q}`);
    assert.equal(rest.surface, clear, q);
    assert.notEqual(over.surface, clear, `${q} 마우스를 올려도 면이 그대로`);
    assert.notEqual(over.text, rest.text, `${q} 마우스를 올려도 글자가 그대로`);
    assert.equal(over.line, "none", `${q} 마우스를 올리면 테두리가 생김`);
    assert.deepEqual(await page.evaluate(() => CHECK().con), [], q);
  }
  await page.mouse.move(0, 0);
  const [chosen, other] = [await read('.side [data-a="job:J05"]'), await read('.side [data-a="job:J06"]')];
  assert.ok(chosen.surface !== clear && chosen.text !== other.text && chosen.line === "none");
  await page.focus('.side [data-a="go:new"]');
  for (let n = 0; n < 12; n += 1) {
    await page.keyboard.press("Tab");
    const at = await read(":focus");
    assert.ok(at.line === "solid" && at.inset <= 0, `키보드 초점 선이 밖으로 나감 ${JSON.stringify(at)}`);
    assert.ok(gray(at.color), `키보드 초점 선에 색이 있음 ${at.color}`);
  }
  await page.focus('.side [data-a="job:J06"]');
  await page.keyboard.press("Enter");
  assert.equal(await page.evaluate(() => document.activeElement.closest(".side") && document.activeElement.dataset.a), "job:J06");
  const marking = await page.evaluate(() => {
    const bad = [];
    const start = () => { reset(); S.dev = "Mac"; S.job = "J05"; S.mo = 4; draw(); };
    const press = a => document.querySelector(`#tools [data-a="${a}"],#tools [data-t="${a}"]`).click();
    start();
    for (const part of _u) {
      press(`mark:${part}`);
      const hits = [...document.querySelectorAll(".f .hit")];
      if (!document.querySelector('#tools [data-a="mark:"]')) bad.push(`${part} 강조 끄기 없음`);
      if (!hits.length) bad.push(`${part} 강조되는 곳 없음`);
      for (const e of hits) {
        const s = getComputedStyle(e);
        if (s.outlineStyle !== "none" && parseFloat(s.outlineOffset) + parseFloat(s.outlineWidth) > 0) bad.push(`${part} 강조 선이 밖으로 나감`);
        if (s.backgroundImage === "none") bad.push(`${part} 강조 면 없음`);
        else if (!gray(s.backgroundImage)) bad.push(`${part} 강조 면에 색이 있음 ${s.backgroundImage}`);
        if (s.outlineStyle !== "none" && !gray(s.outlineColor)) bad.push(`${part} 강조 선에 색이 있음 ${s.outlineColor}`);
      }
      for (const e of document.querySelectorAll("#tools [aria-pressed=true]")) if (!gray(getComputedStyle(e).backgroundColor)) bad.push(`${part} 도구줄에 색이 있음 ${e.textContent}`);
      for (const x of CHECK().con) bad.push(`${part} 강조 대비 ${x.join("|")}`);
      press("mark:");
      if (S.mark || document.querySelector(".f .hit")) bad.push(`${part} 강조가 남음`);
    }
    const leave = {
      "대화": () => press("job:J06"), "단계": () => press("mo:1"), "기기": () => press("dev:웹"), "탭": () => press("tab:st"),
      "화면": () => document.querySelector('.side [data-a="go:set"]').click(), "오른쪽 칸": () => document.querySelector('.f [data-a="pan:diff"]').click(),
      "상황": () => { HD.sxgo(0); draw(); }, "시나리오": () => { HD.scgo(0); draw(); }, "처음으로": () => { reset(); draw(); },
      "Escape": () => document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })),
    };
    for (const [name, go] of Object.entries(leave)) {
      start(); press("mark:row");
      if (!S.mark) bad.push(`${name} 강조가 켜지지 않음`);
      go();
      if (S.mark || document.querySelector(".f .hit")) bad.push(`${name} 바꿔도 강조가 남음`);
    }
    return bad;
  });
  await page.close();
  assert.deepEqual(errors, []);
  assert.deepEqual(marking, []);
};

const hostStatus = async ([device, width, light]) => {
  const errors = [];
  const page = await open(errors, width);
  const found = await page.evaluate(([d, l, tone]) => {
    const gray = eval(`(${tone})`);
    const bad = [];
    let count = 0;
    const $$ = q => [...document.querySelectorAll(`.f ${q}`)];
    const box = q => { const b = $$(q)[0]?.getBoundingClientRect(); return b?.height ? b : null; };
    const text = q => $$(q).map(e => e.innerText).join(" ");
    const crosses = (a, b) => a && b && Math.min(a.right, b.right) - Math.max(a.left, b.left) > .5 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > .5;
    const show = (label, x = {}) => { S.dev = d; HD.sxgo(SIT.findIndex(s => s.full === label)); S.dev = d; S.light = l; if (ph()) S.sheet = "pan"; Object.assign(S, x); draw(); };
    const closed = { ov: 0, sheet: "" };
    const click = a => document.querySelector(`.f [data-a="${a}"]`).click();
    const audit = where => {
      const out = [];
      count += 1;
      const say = x => out.push(`${d} ${innerWidth} ${where} ${x}`);
      const parts = Object.fromEntries([".head", ".hbar", ".ov0", ".pip", ".pst", ".mch", ".dks", ".comp"].map(q => [q, box(q)]));
      const names = Object.keys(parts);
      if (!S.sheet) names.forEach((a, n) => names.slice(n + 1).forEach(b => { if (crosses(parts[a], parts[b])) say(`${a}와 ${b}가 겹침`); }));
      if (parts[".ov0"] && parts[".pip"] && Math.abs(parts[".pip"].top - parts[".ov0"].bottom - 12) > .5) say(`목록과 작은 화면 사이 ${parts[".pip"].top - parts[".ov0"].bottom}`);
      if (parts[".ov0"] && parts[".hbar"]) say("같은 알림이 두 곳에 보임");
      const frame = document.querySelector(".f").getBoundingClientRect();
      for (const root of $$(".hsec, .hbar, .dks")) for (const e of [root, ...root.querySelectorAll("*")]) {
        if (e.closest("svg") && e.tagName !== "svg") continue;
        const [s, b] = [getComputedStyle(e), e.getBoundingClientRect()];
        for (const k of ["color", "backgroundColor", "outlineColor"]) if (!gray(s[k])) say(`색이 있음 ${e.className} ${k} ${s[k]}`);
        if (b.width && (b.left < frame.left - .5 || b.right > frame.right + .5)) say(`옆으로 넘침 ${e.className}`);
        if (e.tagName === "BUTTON" && b.width && (ph() ? b.height < 43.5 || b.width < 43.5 : b.height < 28 || b.width < 28)) say(`누르는 곳이 작음 ${e.textContent} ${b.width}x${b.height}`);
      }
      for (const e of $$(".ovs, .sheet .list")) if (e.scrollWidth > e.clientWidth + 1) say("목록이 옆으로 밀림");
      if (/null|undefined|NaN/.test(text(".hsec, .hbar, .dks"))) say("빈 값이 글로 보임");
      if (ph() && /에이전트|호스트|sccache|PostgreSQL|공간 비우기/.test(text(".hsec, .hbar, .dks"))) say("휴대폰에 막은 정보가 보임");
      return out;
    };
    const look = where => bad.push(...audit(where));
    const expect = (ok, where) => { if (!ok) bad.push(`${d} ${innerWidth} ${where}`); };
    const says = (q, ...words) => words.forEach(w => expect(text(q).replace(/\s+/g, " ").includes(w), `${q}에 "${w}" 없음: ${text(q)}`));
    const texts = {
      "CPU 과부하": ["조남두의 MacBook Pro가 바빠요", "작업 2개가 빈 CPU를 기다리고 있어요", "CPU 94% · 대기 2"],
      "메모리 압박": ["메모리가 거의 다 찼어요", "29.4 / 32 GB 사용 중"],
      "디스크 부족": ["저장 공간이 부족해요", "남은 공간 4.2 GB · 빌드가 멈출 수 있어요"],
    };
    for (const [label, words] of Object.entries(texts)) {
      show(label); look(label); says(".hno", ...words);
      expect($$(".hsec .ovg .ovi").length === (ph() ? 1 : 3), `${label} 서버 줄 수 ${$$(".hsec .ovg .ovi").length}`);
      show(label, closed); look(`${label} 닫음`); says(ph() ? ".dks" : ".hbn", words[0]);
      expect(!$$(".hno").length, `${label} 닫아도 남은 알림`);
      click(ph() ? "sheet:pan" : "ov"); look(`${label} 보기`);
      expect($$(".hno").length === 1, `${label} 보기를 눌러도 안 열림`);
      if (!ph()) { show(label, { pan: "diff" }); look(`${label} 옆 칸`); expect($$(".hbn").length === 1, `${label} 옆 칸을 열면 알림이 사라짐`); }
      show(label, { cd: "off" }); expect(!$$(".hno, .hbn").length && !text(".dks").includes(words[0]), `${label} 끊겨도 남은 알림`);
    }
    const seen = () => $$(".hno, .hbn").length + +/바빠요|부족해요|다 찼어요/.test(text(".dks"));
    for (const how of ["clear", "1h"]) {
      show("CPU 과부하"); click("open:hmn"); look("숨기기 메뉴");
      expect($$(".hmn .lk").map(e => e.textContent).join() === "풀릴 때까지,1시간", "숨기기 선택지가 다름");
      click(`hide:${how}`); look(`${how} 숨김`); expect(!seen(), `${how} 숨겨도 알림이 남음`);
      Object.assign(S, closed); draw(); look(`${how} 숨기고 닫음`); expect(!seen(), `${how} 숨기고 닫으면 알림이 남음`);
      S.hx = { diskLow: true, diskFreeBytes: 4.2e9 }; draw(); expect(text(ph() ? ".dks" : ".hbn").includes("저장 공간이 부족해요"), `${how} 디스크 부족까지 숨김`);
      S.hx = null; S.hk = "memory"; draw(); expect(seen() && !S.hq, `${how} 종류가 바뀌어도 숨김`);
    }
    show("디스크 부족"); expect(!$$('[data-a="open:hmn"]').length, "디스크 부족을 숨길 수 있음");
    const after = (q, ...samples) => samples.reduce((x, [k, now]) => hstep(x, k, now), q);
    const [clear, hour] = ["clear", "1h"].map(m => ({ k: "cpu", m, at: 0, ok: null }));
    expect(after(clear, ["", 5e3], ["cpu", 1e4], ["", 15e3], ["cpu", 2e5]), "5초 표본이 흔들리자 숨김이 풀림");
    expect(after(clear, ["", 5e3], ["", 5e3 + CALM - 1]) && !after(clear, ["", 5e3], ["", 5e3 + CALM]), "정상이 이어진 시간과 숨김이 다름");
    expect(after(hour, ["", 5e3], ["cpu", HOUR - 1]) && !after(hour, ["cpu", HOUR]), "1시간 숨김 길이가 다름");
    show("서버 없음"); look("서버 없음"); says(".hsec", "실행 중인 서버", "없음");
    expect(!$$(".hno, .hbn, .hsec .ovg .ovi").length, "평상시 알림이나 줄이 보임");
    show("서버 없음", closed); expect(!$$(".hbar").length, "평상시 한 줄 알림이 보임");
    for (const label of ["서버 많음 + Pixel 10", "서버 많음 + iPhone 17"]) {
      const total = ph() ? 5 : 12;
      const rows = () => $$(".hsec .ovg .ovi").length;
      show(label); look(label);
      expect(rows() === total, `${label} 펼친 줄 ${rows()}`);
      const list = $$(ph() ? ":is(.sheet,.ovr.full-page) .list" : ".ovs")[0];
      list.scrollTop = list.scrollHeight; ovf(); look(`${label} 끝까지 내림`);
      expect([...list.querySelectorAll(".rw")].pop().getBoundingClientRect().bottom <= list.getBoundingClientRect().bottom + .5, `${label} 마지막 줄이 잘림`);
      click("open:srvm"); look(`${label} 접음`); expect(rows() === 3 && text(".hsec").includes(`더 보기 ${total - 3}`), `${label} 접은 줄 ${rows()}`);
      click("open:srv"); look(`${label} 묶음 접음`); expect(!rows(), `${label} 묶음을 접어도 줄이 남음`);
      if (box(".pip")) {
        show(label); click("pm"); look(`${label} 작은 화면 접음`);
        expect(Math.abs(box(".pip").height - 48) < .5, `접은 작은 화면 높이 ${box(".pip").height}`);
        click("pm"); look(`${label} 작은 화면 폄`);
      }
    }
    const long = "Studio-Rendering-Workstation-Building-3-Floor-12.local";
    for (const hx of [{ cpuBusyRatio: null, waitingTasksCount: 0 }, { hostName: long }, { diskLow: true, diskFreeBytes: 4.2e9 }, { hostName: "맥북" }, { hostName: null }]) for (const x of [{}, closed]) { show("CPU 과부하", { hx, ...x }); look(JSON.stringify(hx)); }
    show("CPU 과부하", { hx: { diskLow: true, diskFreeBytes: 4.2e9 } }); says(".hno", "CPU 94% · 대기 2 · 남은 공간 4.2 GB");
    show("CPU 과부하", { hx: { hostName: "맥북" } }); says(".hno", "맥북이 바빠요");
    show("CPU 과부하", { hx: { pressureKind: null } }); says(".hno", "바빠요");
    show("디스크 부족", { hx: { pressureKind: null } }); says(".hno", "저장 공간이 부족해요");
    show("CPU 과부하"); click("srv:5173");
    expect(S.pan === "live" && !S.sheet && $$("[role=dialog]").length === (ph() ? 1 : 0), "프로젝트 서버가 실행 화면으로 안 열림");
    if (!ph()) {
      show("CPU 과부하"); click("srv:4226"); expect(S.toast.includes("localhost:4226") && !S.pan, "다른 서버가 브라우저로 안 열림");
      show("CPU 과부하"); click("srvc:3000"); expect(S.toast.includes("http://localhost:3000"), "주소 복사가 안 됨");
    }
    clearTimeout(tm);
    const caught = (name, css, word, x = {}) => {
      show("CPU 과부하", x);
      const style = document.head.appendChild(document.createElement("style"));
      style.textContent = css;
      const hit = audit(name).some(y => y.includes(word));
      style.remove();
      expect(hit, `일부러 깨기를 못 잡음: ${name}`);
    };
    caught("파란 알림", ".hno,.hbn{background:#3d8bff!important}", "색이 있음");
    caught("옆으로 넘친 서버 줄", ".hsec .ovg{width:900px!important}.sheet .list,.ov0,.ovs{overflow:visible!important}", "옆으로 넘침");
    caught("작은 버튼", ".hsec .ovi{min-height:20px!important;height:20px!important}", "누르는 곳이 작음");
    caught("띠와 입력창 겹침", ".hbar,.dks{position:absolute;inset:auto 0 60px;z-index:9}", "겹침", closed);
    if (!ph() && innerWidth >= 1180) {
      caught("작은 화면 겹침", ".pip{margin-top:-40px!important}", "겹침");
      caught("좁은 간격", ".rstack{gap:4px!important}", "목록과 작은 화면 사이");
    }
    return { bad, count };
  }, [device, light, gray.toString()]);
  const row = page.locator(".hsec .ovg .ovi").first();
  await page.evaluate(d => { S.dev = d; HD.sxgo(SIT.findIndex(s => s.full === "CPU 과부하")); S.dev = d; if (ph()) S.sheet = "pan"; draw(); }, device);
  const tones = () => row.evaluate(e => { const s = getComputedStyle(e); return [s.backgroundColor, s.color, s.outlineColor, parseFloat(s.outlineOffset) + (s.outlineStyle === "none" ? 0 : parseFloat(s.outlineWidth))]; });
  const rest = await tones();
  await row.hover();
  const over = await tones();
  await page.mouse.move(0, 0);
  await page.keyboard.press("Tab");
  await row.focus();
  const focus = await tones();
  assert.notEqual(over[0], rest[0], `${device} ${width} 서버 줄에 마우스를 올려도 그대로`);
  for (const x of [rest, over, focus]) assert.ok(x.slice(0, 3).every(gray) && x[3] <= 0, `${device} ${width} 서버 줄 상태 ${x}`);
  if (device === "Mac" && width === 1440 && !light) {
    const hidden = await page.evaluate(() => {
      reset(); S.dev = "Mac"; S.tab = "job"; S.job = "J05"; S.mo = 1; S.hk = "cpu"; S.ov = 0;
      S.hq = { k: "cpu", m: "1h", at: Date.now() - HOUR + 60, ok: null };
      draw();
      return document.querySelectorAll(".f .hbn").length;
    });
    assert.equal(hidden, 0, "1시간 숨김 중 알림이 보임");
    await page.waitForFunction(() => !S.hq && document.querySelectorAll(".f .hbn").length === 1, null, { timeout: 1500 });
  }
  await page.close();
  assert.deepEqual(errors, []);
  assert.deepEqual(found.bad, []);
  return found.count;
};

const uxViews = [["Mac", 1440, 960], ["Mac", 1100, 960], ["Mac", 900, 960], ["웹", 1440, 960], ["웹", 768, 960], ["웹", 390, 844], ["웹", 320, 700], ["웹", 844, 390], ["웹", 932, 430], ["iPhone", 1440, 960], ["Android", 1440, 960], ["Android", 320, 700], ["모바일 웹", 1440, 960]];
const uxPatterns = async ([device, width, height, light]) => {
  const errors = [];
  const page = await open(errors, width);
  await page.setViewportSize({ width, height });
  await page.evaluate(spacingSource);
  const result = await page.evaluate(([d, l, tone, source]) => {
    const gray = eval(`(${tone})`);
    const check = eval(`(${source})`);
    const bad = [];
    let count = 0;
    const $$ = q => [...document.querySelectorAll(`.f ${q}`)];
    const at = `${d} ${innerWidth}x${innerHeight}`;
    const expect = (ok, x) => { count += 1; if (!ok) bad.push(`${at} ${x}`); };
    const show = (ux, x = {}) => { S.dev = d; S.light = l; HD.sxgo(SIT.findIndex(s => s.ux === ux)); S.dev = d; Object.assign(S, x); uxk(); draw(); };
    const click = q => { const e = document.querySelector(`.f ${q}`); expect(e, `${q} 없음`); e?.click(); };
    const press = (key, more = {}) => document.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, ...more }));
    const blocks = ".head, .hbar, .log, .mch, .dks, .qd, .foot .ask, .foot .comp, .tabs";
    const audit = where => {
      const out = [];
      const frame = document.querySelector(".f").getBoundingClientRect();
      const drawer = $$(".drawer")[0];
      const seen = drawer ? [] : $$(blocks).filter(e => !e.closest(".dock, .sheet, .ovr") && (!e.matches(".activity-dock") || e.getClientRects().length) && !(land() && $$(".foot .ask").length && e.matches(".mch, .dks, .qd"))).map(e => [e.className, e.getBoundingClientRect()]);
      seen.forEach(([a, p], n) => {
        if (p.bottom > frame.bottom + .5 || p.top < frame.top - .5) out.push(`${where} ${a} 화면 밖`);
        for (const [b, q] of seen.slice(n + 1)) if (Math.min(p.right, q.right) - Math.max(p.left, q.left) > .5 && Math.min(p.bottom, q.bottom) - Math.max(p.top, q.top) > .5) out.push(`${where} ${a}와 ${b}가 겹침`);
      });
      for (const root of $$(".flt, .find-options, .wq, .wqr, .ofl, .dks")) {
        if (drawer && !drawer.contains(root)) continue;
        const outer = root.getBoundingClientRect();
        if (root.scrollWidth > root.clientWidth) out.push(`${where} ${root.className} 옆으로 넘침 ${root.scrollWidth - root.clientWidth}`);
        for (const e of [root, ...root.querySelectorAll("*")]) {
          if (e.closest("svg") && e.tagName !== "svg") continue;
          const [s, b] = [getComputedStyle(e), e.getBoundingClientRect()];
          if (b.width && (b.left < outer.left - .5 || b.right > outer.right + .5)) out.push(`${where} ${e.className} 옆으로 넘침`);
          for (const k of ["color", "backgroundColor", "outlineColor", "borderTopColor"]) if (!gray(s[k])) out.push(`${where} 색이 있음 ${e.className} ${k} ${s[k]}`);
          if (e.tagName === "BUTTON" && b.width && (ph() ? b.height < 43.5 || b.width < 43.5 : b.height < 28 || b.width < 28)) out.push(`${where} 누르는 곳이 작음 ${e.textContent} ${b.width}x${b.height}`);
        }
      }
      for (const e of $$(".side, .sdm, .drawer, .log")) if (e.scrollWidth > e.clientWidth) out.push(`${where} ${e.className} 옆으로 밀림`);
      for (const e of $$(".log, .list, .sdm, .ovs, .dkl")) {
        const free = e.scrollHeight - e.clientHeight;
        const wanted = [e.scrollTop > 1, free - e.scrollTop > 1];
        if (e.classList.contains("fup") !== wanted[0] || e.classList.contains("fdn") !== wanted[1]) out.push(`${where} ${e.className} 흐림이 스크롤 여유와 다름 ${e.scrollTop}/${free}`);
        const faded = getComputedStyle(e).maskImage !== "none";
        if (e.matches(".log, .list, .dkl") && faded !== (wanted[0] || wanted[1])) out.push(`${where} ${e.className} 넘치지 않는데 흐림`);
      }
      const found = check();
      if (!drawer) for (const kind of ["con", "hit", "cut"]) for (const x of found[kind]) out.push(`${where} ${kind} ${x.join("|")}`);
      out.push(...MEASURE(document.querySelector(".f"), where, d).map(x => x.join(" | ")));
      return out;
    };
    const look = where => { count += 1; bad.push(...audit(where).map(x => `${at} ${x}`)); };
    const landscapes = ph() && innerHeight >= 480 && innerWidth > 700 ? [0, 1] : [0];
    for (const ls of landscapes) {
      for (const x of SIT.filter(s => s.ux)) { show(x.ux, { ls: ls || x.set.ls || 0 }); look(`${x.ux} ${ls ? "가로" : ""}`); }
      show("목록 거르기", { ls });
      if (nrw() || ph()) { S.sheet = "nav"; draw(); }
      expect($$(".side").length === 1, "사이드바가 보이지 않음");
      expect(!$$(".side .flt").length, "사이드바에 상태 필터가 남아 있음");
      expect(!$$('.side [data-a="sheet:n_stopall"]').length, "사이드바에 모두 멈추기가 남아 있음");
      if (nrw() || ph()) { S.sheet = ""; draw(); }
      HD.go("find"); Z.v.findStatus = ""; draw();
      const findRows = () => ph() ? $$(".find-results .finder-row") : (() => { const d = document.createElement("div"); d.innerHTML = findResults(); return [...d.querySelectorAll(".finder-row")]; })();
      const allCount = findRows().length;
      Z.v.findStatus = "run"; draw();
      const runKeys = findRows().map(e => e.dataset.a.slice(4));
      expect(runKeys.length > 0 && runKeys.length < allCount && runKeys.every(k => cst(k, "run")), `검색 진행 중 필터 결과 오류 ${runKeys}`);

      const waiting = () => $$(".wq").length;
      show("대기 말 3버튼", { ls }); const words = S.wq.J05[0].raw;
      expect($$(".wqa .lk").map(e => e.textContent).join() === "지금 보내기,끝난 뒤,취소", "대기 말 버튼이 다름");
      expect($$(".wq")[0].innerText.includes("지금 보내면 하던 답을 멈춰요") && $$('[data-a="wqn:0"]')[0].getAttribute("aria-describedby") === $$(".wqd")[0].id, "하던 답이 멈춘다는 말이 없음");
      const [bubble, tray] = [$$(".wq .me")[0].getBoundingClientRect(), $$(".wqa")[0].getBoundingClientRect()];
      expect(tray.top >= bubble.bottom && tray.top - bubble.bottom <= 12, `말과 버튼 사이 ${tray.top - bubble.bottom}`);
      click('[data-a="wqh:0"]'); look("끝난 뒤"); expect($$('.wqa [aria-pressed="true"]').length === 1 && waiting() === 1, "끝난 뒤가 안 골라짐");
      click('[data-a="wqn:0"]'); look("지금 보내기");
      expect(!waiting() && $$(".log")[0].innerText.includes("하던 답을 멈추고 보냈어요"), "지금 보내기가 안 됨");
      const [halted, started] = [$$(".log .run.stop"), $$(".log .ld.run").map(e => e.closest(".rl0"))];
      expect(halted.length === 1 && halted[0].innerText.includes("멈춤") && !halted[0].querySelector(".spin"), "하던 답이 안 멈춤");
      expect(started.length === 1 && started[0].innerText.includes("보낸 말에 답하는 중") && started[0].getBoundingClientRect().top > halted[0]?.getBoundingClientRect().bottom, "보낸 말의 답이 다음 턴으로 시작되지 않음");
      const note = document.createRange();
      note.selectNodeContents($$(".log > .wqd")[0]);
      const shift = $$(".log > .me").at(-1).getBoundingClientRect().right - note.getBoundingClientRect().right;
      expect(Math.abs(shift) <= 1, `보낸 말과 설명의 오른쪽 끝이 다름 ${shift}`);
      show("대기 말 3버튼", { ls }); click('[data-a="wqx:0"]'); expect(!waiting() && document.querySelector("#msg").value === words, "취소하면 쓴 글이 사라짐");
      show("대기 말 3버튼", { ls, wq: {}, wqo: null }); document.querySelector("#msg").value = "하나"; HD.send(); draw(); document.querySelector("#msg").value = "둘"; HD.send(); draw(); look("말 둘");
      expect(waiting() === 1 && $$(".wq")[0].innerText.includes("둘") && $$(".qd")[0].innerText.includes("기다리는 말 3"), "앞의 말이 접히지 않음");
      const queued = () => $$(".wqr p").map(e => e.textContent);
      const sheet = () => show("대기 말 3버튼", { ls, wqo: null, sheet: "n_c_queue" });
      sheet(); look("대기열 시트");
      expect($$(".sheet")[0].innerText.split("지금 보내면 하던 답을 멈춰요").length === 2 && queued().length === 2, "멈춘다는 말이 한 번이 아님");
      expect($$(".wqr").every(e => [...e.querySelectorAll(".lk")].map(b => b.textContent).join() === (ph() ? "지금 보내기,취소" : "지금 보내기,취소,고치기")), "대기열 버튼이 다름");
      expect($$(".wqr p").every(e => e.clientHeight <= parseFloat(getComputedStyle(e).lineHeight) * 2 + 1), "대기열 글이 두 줄을 넘음");
      const [first, second] = queued();
      click('[data-a="wqs:0"]'); expect($$(".log")[0].innerText.includes(first) && !S.sheet, "대기열에서 지금 보내기가 안 됨");
      S.sheet = "n_c_queue"; draw(); expect(queued().join() === second, "보낸 말이 대기열에 남음");
      click('[data-a="wqc:0"]'); expect(!WQL().length && document.querySelector("#msg").value === second, "대기열에서 취소하면 글이 사라짐");
      sheet(); S.cd = "off"; draw(); expect($$(".wqr button").every(e => e.disabled), "끊겼는데 대기열을 바꿀 수 있음");
      show("대기 말 3버튼", { ls, cd: "off" }); expect(waiting() === 1 && $$(".wqa button").every(e => e.disabled), "끊겼는데 대기 말을 바꿀 수 있음");

      show("결과 파일과 실행 가드", { ls });
      expect($$(".ofl")[0].innerText.includes("파일 2개 만듦") && $$(".log")[0].innerText.includes("완료 · 도구 5회") && $$(".log")[0].innerText.includes("1분 12초 · 4단계"), "턴 요약이나 파일 묶음이 없음");
      const turnLine = () => $$('[data-a^="open:r완료"]')[0];
      expect(turnLine().getAttribute("aria-expanded") === "false", "턴 요약이 펼쳐져 있음"); turnLine().click(); look("턴 요약 펼침");
      expect($$(".rd .sh").length === 4, "턴 요약 단계 수가 다름");
      expect($$(".ofl .lk").map(e => e.textContent).join() === (ph() ? "" : "Finder에서 보기"), "실행 파일 버튼이 다름");
      click(".ofr:nth-of-type(3) .rw"); expect($$("[role=alertdialog]").length === 1 && !S.pan, "실행 파일이 안내 없이 열림"); look("실행 가드");
      click("[role=alertdialog] .b.p"); expect(ph() ? S.pan === "out" : S.toast.includes("Finder"), "가드 버튼이 다름");
      show("결과 파일과 실행 가드", { ls }); click(".ofr:nth-of-type(2) .rw"); expect(S.pan === "out" && !Z.al, "보통 파일이 안 열림");
      expect(["a.sh", "a.app", "a.command", "A.SH"].every(x => EXE.test(x)) && !["a.csv", "sh", "a.sh.txt"].some(x => EXE.test(x)), "실행 파일 구분이 다름");

      show("결과 파일과 실행 가드", { ls });
      const [log, arrow] = [$$(".log")[0], $$(".toe")[0]];
      const shown = distance => { log.scrollTop = log.scrollHeight - log.clientHeight - distance; ovf(); return !arrow.disabled; };
      const end = log.scrollHeight - log.clientHeight;
      expect(!shown(0), "맨 아래인데 맨 아래로가 보임");
      const dock = arrow.parentElement;
      const height = log.clientHeight + (dock.offsetHeight ? dock.offsetHeight + parseFloat(getComputedStyle(dock).marginBottom) : 0);
      if (end >= 160 && (land() || height >= 160)) {
        expect(!shown(159) && shown(160) && shown(49) && !shown(48), "맨 아래로가 160에서 나타나 48에서 숨지 않음");
        shown(end); look("맨 아래로");
        const [face, area] = [arrow.getBoundingClientRect(), $$(".foot .comp")[0].getBoundingClientRect()];
        expect(face.width === face.height && face.height === (touchUI() ? 44 : 36) && Math.abs(area.top - face.bottom - 8) <= .5 && Math.abs(face.left + face.right - area.left - area.right) <= 1, `맨 아래로의 자리가 다름 ${face.height}, ${area.top - face.bottom}`);
      } else expect(!shown(end), "대화가 낮거나 짧은데 맨 아래로가 보임");

      if (ph()) {
        show("카드 덱 접음", { ls }); expect($$(".dkc").length === 1 && $$(".dks")[0].innerText.includes("외 2"), "접은 덱이 한 장이 아님");
        const before = $$(".log")[0].clientHeight;
        click(".dkc"); look("덱 펼침"); expect($$(".dkc")[1].innerText.includes("5시간 47분 · 하위 작업 4"), "진행 카드의 덧말이 다름"); expect($$(".dkc").length === 3 && $$(".log")[0].clientHeight < before && $$(".log")[0].clientHeight >= 40, `펼친 덱 ${$$(".dkc").length}장, 대화 높이 ${$$(".log")[0].clientHeight}`);
        press("Escape", { isComposing: true }); expect(S.open.dk, "한글 조합 중 Esc가 덱을 접음");
        press("Escape"); expect(!S.open.dk && $$(".dkc").length === 1, "Esc로 덱이 안 접힘");
        for (const [n, done] of [[0, () => S.sheet === "pan"], [1, () => S.sheet === "n_c_sub" && $$(".sheet .rw").length === 4], [2, () => S.pan === "todo"]]) { show("카드 덱 펼침", { ls }); $$(".dkc")[n].click(); expect(done(), `덱 카드 ${n + 1}이 안 열림`); }
        S.sx = null; reset(); S.dev = d; S.ls = ls; S.job = "J05"; S.mo = 1; S.hk = "cpu"; draw(); expect($$(".dkc").length === 1 && $$(".foot .ask").length === 1, "묻는 카드가 있을 때 덱이 여러 장"); expect(($$(".foot .dks")[0].offsetHeight > 0) === !land(), "가로에서만 묻는 동안 덱을 숨기지 않음"); look("묻는 카드와 덱"); HD.no(); draw(); expect($$(".foot .dks")[0]?.offsetHeight > 0, "답한 뒤 덱이 돌아오지 않음"); S.no = {}; draw();
        S.hk = ""; draw(); expect(!$$(".dks").length, "알릴 것이 없는데 덱이 보임");
      } else expect(!$$(".dks").length, "컴퓨터에 덱이 보임");
    }
    if (land() || landscapes.length > 1) {
      const start = () => { reset(); S.dev = d; S.light = l; S.job = "J05"; S.mo = 1; S.ls = innerHeight >= 480 ? 1 : 0; };
      const single = where => { const f = document.querySelector(".f"); expect(f.matches(".phone.ls") && f.clientHeight < 480 && !$$(":scope > .side, :scope > .dock").length, `${where} 가로에서 한 단이 아님`); };
      for (const id of Object.keys(X)) { start(); HD.view(id); draw(); single(id); look(`가로 ${id}`); }
      for (const job in J) J[job].mo.forEach((_, n) => { start(); S.job = job; S.mo = n; draw(); single(`${job}.${n}`); look(`가로 ${job}.${n}`); expect($$(".log")[0].clientHeight >= 40, `가로 ${job}.${n} 대화 높이 ${$$(".log")[0].clientHeight}`); });
    }
    show("대기 말 3버튼", { sheet: "model" });
    press("Escape", { isComposing: true }); press("Escape", { keyCode: 229 }); expect(S.sheet === "model", "한글 조합 중 Esc가 창을 닫음");
    press("Escape"); expect(!S.sheet, "Esc로 창이 안 닫힘");
    if (d === "Mac") {
      show("대기 말 3버튼");
      const middle = q => { const b = document.querySelector(`.f ${q}`).getBoundingClientRect(); return (b.top + b.bottom) / 2 - document.querySelector(".f").getBoundingClientRect().top; };
      expect($$(".brand")[0].getBoundingClientRect().height === 40, "Mac 맨 윗줄이 40이 아님");
      for (const q of [".lights i", ".mark img", ".brand .ib", ".mid .head h1"]) expect(Math.abs(middle(q) - 26) <= 1, `${q} 가운데 ${middle(q)}`);
    }
    const caught = (ux, css, word, x = {}) => {
      show(ux, x);
      const style = document.head.appendChild(document.createElement("style"));
      style.textContent = css;
      expect(audit("일부러 깨기").some(y => y.includes(word)), `일부러 깨기를 못 잡음 ${word}: ${css}`);
      style.remove();
    };
    caught("목록 거르기", ".find-options [aria-pressed=true]{background:#3d8bff!important}", "색이 있음", { at: "find", sheet: "findFilters" });
    caught("목록 거르기", ".find-options{grid-template-columns:repeat(4,200px)!important}", "옆으로 넘침", { at: "find", sheet: "findFilters" });
    caught("대기 말 3버튼", ".wq .me{background:#1766dc!important}", "색이 있음");
    caught("대기 말 3버튼", ".wqa .lk{height:16px!important;min-height:0!important}", "누르는 곳이 작음");
    caught("결과 파일과 실행 가드", ".ofr{width:1200px}", "옆으로 넘침");
    caught("결과 파일과 실행 가드", ".log{mask-image:linear-gradient(#000,transparent)!important;overflow:hidden!important;flex:none!important;height:max-content!important}", "넘치지 않는데 흐림");
    if (ph()) caught("카드 덱 펼침", ".dks{margin-bottom:-24px!important}", "겹침");
    clearTimeout(tm);
    return { bad: [...new Set(bad)], count };
  }, [device, light, gray.toString(), measure.toString()]);
  await page.close();
  assert.deepEqual(errors, []);
  assert.deepEqual(result.bad, [], `${device} ${width}x${height} ${light ? "라이트" : "다크"}`);
  return result.count;
};

const mirrorViews = [["Mac", 1440, 960], ["Mac", 1440, 700], ["Mac", 1180, 960], ["Mac", 1179, 960], ["Mac", 1100, 960], ["Mac", 900, 960], ["웹", 1440, 960], ["웹", 768, 960], ["웹", 390, 844], ["웹", 320, 700], ["웹", 844, 390], ["웹", 667, 375], ["iPhone", 1440, 960], ["iPhone", 320, 700], ["Android", 1440, 960], ["Android", 360, 740], ["모바일 웹", 1440, 960], ["모바일 웹", 430, 932]];
const mirror = async ([device, width, height, light]) => {
  const errors = [];
  const page = await open(errors, width);
  await page.setViewportSize({ width, height });
  await page.evaluate(spacingSource);
  const result = await page.evaluate(([d, l, tone, source]) => {
    const gray = eval(`(${tone})`);
    const check = eval(`(${source})`);
    const bad = [];
    let count = 0;
    const $$ = q => [...document.querySelectorAll(`.f ${q}`)];
    const rect = q => { const b = $$(q)[0]?.getBoundingClientRect(); return b?.height ? b : null; };
    const at = `${d} ${innerWidth}x${innerHeight}`;
    const expect = (ok, x) => { count += 1; if (!ok) bad.push(`${at} ${x}`); };
    const show = (mr, x = {}) => { S.dev = d; HD.sxgo(SIT.findIndex(s => s.mr === mr)); S.dev = d; S.light = l; Object.assign(S, x); uxk(); draw(); };
    const click = q => { const e = document.querySelector(`.f ${q}`); expect(e && !e.disabled, `${q} 못 누름`); e?.click(); };
    const press = (key, more = {}) => document.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, ...more }));
    const labels = q => $$(`${q} button`).map(e => e.getAttribute("aria-label") || e.querySelector("b").textContent);
    const meets = (a, b) => a && b && Math.min(a.right, b.right) - Math.max(a.left, b.left) > .5 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > .5;
    const inside = (a, b) => a.left >= b.left - .5 && a.right <= b.right + .5 && a.top >= b.top - .5 && a.bottom <= b.bottom + .5;
    const audit = where => {
      const out = [];
      count += 1;
      const say = x => out.push(`${where} ${x}`);
      const frame = document.querySelector(".f").getBoundingClientRect();
      if ($$("[role=dialog]").length > 1) say("창 겹침");
      const mir = $$(".mir")[0];
      if (mir) {
        const names = [".mir > .mhd", ".mir > .mrv", ".mir > .mst"];
        const box = names.map(rect);
        const cover = mir.getBoundingClientRect();
        const stat = rect(".stat");
        if (Math.abs(cover.top - (stat?.bottom ?? frame.top)) > .5 || Math.abs(cover.bottom - frame.bottom) > .5 || cover.width < frame.width - .5) say("화면을 다 덮지 않음");
        box.forEach((a, n) => {
          if (!a || !inside(a, cover)) return say(`${names[n]} 화면 밖`);
          box.slice(n + 1).forEach((b, m) => { if (meets(a, b)) say(`${names[n]}와 ${names[n + m + 1]} 겹침`); });
        });
        const canvas = rect(".mcv");
        if (!canvas || !inside(canvas, box[1])) say("실시간 화면이 잘림");
        else {
          if (Math.abs(canvas.width / canvas.height - (S.rotated === mcu() ? 366 / 166 : 166 / 366)) > .005) say(`세로 비율이 다름 ${canvas.width / canvas.height}`);
          if (S.rotated !== mcu() && canvas.height < 220 || canvas.height < box[1].height * .7 && canvas.width < box[1].width * .9) say(`실시간 화면이 작음 ${canvas.width}x${canvas.height}`);
        }
      }
      const pip = rect(".pip");
      if (pip) {
        const list = rect(".ov0");
        if (!inside(pip, rect(".body")) || meets(pip, list) || meets(pip, rect(".comp"))) say("작은 화면이 겹치거나 화면 밖");
        const picture = rect(".ppb");
        if (picture && !inside(picture, pip)) say("작은 화면 그림이 잘림");
      }
      const menu = rect(".mmn");
      if (menu && !inside(menu, frame)) say("메뉴가 화면 밖");
      const bar = rect(".mbar"), pop = rect(".mirror-menu");
      if (bar && (meets(bar, pop) || meets(bar, rect(".stg")) || meets(bar, rect(".mst")))) say("미러링 바 겹침");
      if (pop && land() && (meets(pop, rect(".mst")) || meets(pop, rect(".mrv")) || Math.abs(pop.right - bar.right) > .5)) say("가로 기기 메뉴 위치 또는 겹침");
      for (const row of $$(".mbar, .mirror-menu, .live-activity, .live-activity button")) {
        const r = row.getBoundingClientRect();
        if (!r.width) continue;
        if (!inside(r, frame) || row.scrollWidth > row.clientWidth + 1) say(`${row.className} 넘침`);
        const children = [...row.children].map(e => e.getBoundingClientRect());
        if (children.some((a, n) => children.slice(n + 1).some(b => meets(a, b)))) say(`${row.className} 안에서 겹침`);
      }
      if (!mir && !$$(".sheet, .dock").length) {
        const flow = [".head", ".log", ".mch", ".pst", ".dks", ".foot .ask", ".qd", ".foot .comp", ".tabs"].map(q => [q, rect(q)]).filter(x => x[1]);
        flow.forEach(([a, p], n) => flow.slice(n + 1).forEach(([b, q]) => { if (meets(p, q)) say(`${a}와 ${b} 겹침`); }));
      }
      for (const root of $$(".mir, .pip, .mch, .pst, .mbar, .mst, .mmn, .mtg")) for (const e of [root, ...root.querySelectorAll("*")]) {
        if (e.closest(".phs, .wsv") || e.closest("svg") && e.tagName !== "svg") continue;
        const [s, b] = [getComputedStyle(e), e.getBoundingClientRect()];
        for (const k of ["color", "backgroundColor", "outlineColor", "borderTopColor"]) if (!gray(s[k])) say(`색이 있음 ${e.className} ${k} ${s[k]}`);
        if (e.tagName === "BUTTON" && b.width && (ph() ? b.height < 43.5 || b.width < 43.5 : b.height < 28 || b.width < 28)) say(`누르는 곳이 작음 ${e.textContent} ${b.width}x${b.height}`);
        if (b.width && (b.left < frame.left - .5 || b.right > frame.right + .5)) say(`옆으로 넘침 ${e.className}`);
        if (e.matches(".mnm b, .mnm small, .device-name, .device-pill span") && e.scrollWidth > e.clientWidth + 1) say(`이름이 잘림 ${e.textContent}`);
      }
      for (const e of $$(".tap")) for (const k of ["fill", "stroke"]) if (!gray(getComputedStyle(e)[k])) say(`누른 자리에 색이 있음 ${getComputedStyle(e)[k]}`);
      const found = check();
      for (const kind of ["con", "hit", "cut"]) for (const x of found[kind]) say(`${kind} ${x.join("|")}`);
      out.push(...MEASURE(document.querySelector(".f"), where, d).map(x => x.join(" | ")));
      return out;
    };
    const look = where => bad.push(...audit(where).map(x => `${at} ${x}`));
    S.dev = d;
    const kinds = { and: ["Pixel 10", "Android 에뮬레이터"], ios: ["iPhone 17", "iOS 시뮬레이터"], web: ["Chrome", "브라우저"] };
    const head = ph() ? ".mir > .mhd" : ".dock .mhd";
    const chip = () => $$(".device-pill").find(e => e.getBoundingClientRect().height);
    const options = () => click(`${head} [data-a="mm:more"]`);
    const choose = () => click('.mirror-menu [data-a="mm:sw"]');
    const floats = !ph() && innerWidth >= 1180;
    expect(PARTS.length === 21, `부품 ${PARTS.length}개`);
    const landscapes = ph() && innerHeight >= 480 && innerWidth > 700 ? [0, 1] : [0];
    for (const ls of landscapes) {
      for (const x of SIT.filter(s => s.mr)) {
        show(x.mr, { ls });
        look(`${x.mr} ${ls ? "가로" : ""}`);
        for (const e of $$("[data-part]")) if (!PARTS.some(p => p[0] === e.dataset.part)) bad.push(`${at} ${x.mr} 없는 부품 ${e.dataset.part}`);
        expect($$(".mir").length === (ph() && x.set.mir ? 1 : 0), `${x.mr} 전체 화면 ${$$(".mir").length}개`);
      }
      for (const mdv of [["and"], ["ios"], ["web"], ["and", "ios"], ["and", "ios", "web"]]) {
        show("한 개 열림", { ls, mdv, lv: mdv[0] });
        look(`기기 표시 ${mdv}`);
        const pill = rect(".device-pill"), input = rect(".comp");
        expect($$(".device-pill").length === 1 && chip()?.innerText.trim() === (mdv.length > 1 ? `기기 ${mdv.length}대 열림` : kinds[mdv[0]][0]), `기기 표시 글 ${chip()?.innerText}`);
        expect(pill && input && pill.height >= (touchUI() ? 44 : 36) && Math.abs(pill.left + pill.right - input.left - input.right) < 1 && input.top >= pill.bottom && input.top - pill.bottom <= 8, `입력창 위 가운데 정렬 ${mdv}`);
        if (floats) expect($$(".pip .mnm")[0].innerText.includes(kinds[mdv[0]][0]), `작은 화면 ${mdv}`);
      }
      if (ph()) {
        S.kb = 1; vvs(); expect(!chip(), "키보드 위에 기기 표시");
        S.kb = 0; vvs(); expect(!!chip(), "키보드가 닫혀도 기기 표시가 없음");
      }
      show("한 개 열림", { ls, mdv: [] }); expect(!chip() && !$$(".pip").length, "열린 화면이 없는데 칩이 보임");
      show("한 개 열림", { ls, cd: "off" }); expect(!chip() && !$$(".pip").length, "서버와 끊겼는데 칩이 보임");
      for (const mo of [0, 1]) { show("한 개 열림", { ls, mo, hk: "cpu" }); look(`칩과 단계 ${mo}`); expect($$(".log")[0].clientHeight >= 40, `칩과 단계 ${mo} 대화 높이 ${$$(".log")[0].clientHeight}`); }
      show("두 개 열림", { ls, open: { dk: true } }); look("칩과 펼친 덱"); expect($$(".log")[0].clientHeight >= 40, `펼친 덱과 칩 대화 높이 ${$$(".log")[0].clientHeight}`);

      show("두 개 열림", { ls });
      chip().click(); options(); look("기기 옵션");
      expect(labels(".mirror-menu").join() === "기기 전환,화면 새로고침,앱 전환,화면 회전,기기 종료", "기기 옵션 순서");
      choose(); look("기기 목록");
      expect(labels(".mirror-menu").join() === "기기 목록,Pixel 10 (Android),iPhone 17 (iOS)", "열린 기기와 운영체제");
      click('.mirror-menu [data-a="mm:more"]'); expect(S.mm === "more", "기기 목록에서 돌아가기");
      click('.mirror-menu [data-a="mky:stop"]');
      expect(S.lv === "ios" && opn().length === 1 && rect(".mbar"), "기기 종료 뒤 남은 기기");
      options(); click('.mirror-menu [data-a="mky:stop"]');
      expect(!rect(".mbar") && !chip() && !opn().length, "마지막 기기를 종료해도 표시가 남음");

      show("두 개 열림", { ls, mdv: ["and", "ios", "web"] });
      document.querySelector("#msg").value = "쓰던 글";
      chip().click();
      expect(ph() ? S.mir === 1 && !S.pan : S.pan === "live", "칩을 눌러도 크게 안 열림"); look("칩으로 열기");
      for (const k of ["ios", "web", "and"]) {
        options(); choose(); look(`전환 메뉴 ${k}`);
        expect($$(".mirror-menu [aria-current]").length === 3 && $$('.mirror-menu [aria-current="true"] > svg').length === 1 && $$(`.mirror-menu [data-a="mlv:${S.lv}"][aria-current="true"]`).length === 1, "현재 기기 표시 오류");
        click(`.mmn [data-a="mlv:${k}"]`); look(`${k}로 바꿈`);
        expect(!$$(".mmn").length && $$(".device-name")[0].innerText === kinds[k][0] && $$(".mcv.c-" + k).length === (ph() ? 1 : 0), `${k}로 안 바뀜`);
        expect(labels(head).join() === (ph() ? "기기 홈,기기 옵션" : "닫기,기기 홈,기기 옵션") && $$(".mbar")[0].children[ph() ? 0 : 1].matches(".device-name"), `${k} 머리줄 ${labels(head)}`);
        expect(ph() ? $$('.mir > .head [aria-label="뒤로"]').length === 1 && !$$('.mir [aria-label="닫기"]').length : $$('.dock [aria-label="닫기"]').length === 1 && !$$(".dock > .head").length, `${k} 머리줄 중복`);
        expect(!/브라우저에서|새 창/.test(S.toast) && !$$("a, [target]").length, `${k}가 앱 밖에서 열림`);
      }
      click(".mst .b"); expect(S.me && $$(".mst")[0].innerText.includes("내가 다루는 중"), "넘겨받기가 안 됨"); look("넘겨받음");
      click(".mst .b"); expect(!S.me && $$(".mst")[0].innerText.includes("Claude가 다루는 중"), "돌려주기가 안 됨");
      click(`${head} [data-a="mky:home"]`); expect(S.me && S.toast.startsWith("홈으로 갔어요"), "기기 홈");
      for (const [a, words] of [["refresh", "화면을 새로고쳤어요"], ["apps", "앱 전환"], ["rotate", "화면을 회전했어요"]]) {
        options(); click(`.mirror-menu [data-a="mky:${a}"]`); look(words);
        expect(!S.mm && S.toast.startsWith(words), `${a} 버튼 ${S.toast}`);
      }
      const turned = rect(ph() ? ".mcv" : ".stg .phs");
      expect(turned.width > turned.height, "가로 화면 회전");
      options(); click('.mirror-menu [data-a="mky:rotate"]');
      if (ph()) {
        S.me = 0; draw(); click(".mcv"); expect(!S.me && S.toast.includes("넘겨받기"), "화면을 스치기만 해도 넘겨받음");
        click(".mst .b"); click('.mst [data-a="mtx:1"]'); look("글자 입력");
        const field = $$(".mti input")[0]; field.value = "맨몸 스쿼트"; field.dispatchEvent(new Event("input", { bubbles: true }));
        click('.mti [data-a="mtg"]'); expect(S.toast === "글자를 넣었어요" && $$(".mti input")[0].value === "", "글자 입력이 안 됨");
        options(); choose(); press("Escape", { isComposing: true }); expect(S.mm === "sw", "한글 조합 중 Esc가 메뉴를 닫음");
        press("Escape"); expect(S.mm === "more", "목록에서 Esc로 옵션에 돌아가지 않음");
        for (const [open, name] of [[() => S.mm, "메뉴"], [() => S.mt, "글자 입력"], [() => S.mir, "전체 화면"]]) { expect(open(), `${name}가 먼저 닫힘`); press("Escape"); expect(!open(), `Esc로 ${name}가 안 닫힘`); }
        expect(document.querySelector("#msg").value === "쓰던 글" && S.at === "chat", "닫으면 쓰던 글이 사라짐");
        expect(chip()?.innerText.trim() === "기기 3대 열림", "닫은 뒤 칩이 다름");
        show("한 개 열림", { ls, pan: "live" }); look("개요의 실행 화면"); click('.ovr [data-a="mop:and"]'); expect(S.mir && $$(".mir").length === 1, "개요에서 전체 화면이 안 열림");
        click('.mir [aria-label="뒤로"]'); expect(!S.mir && S.pan === "live", "닫으면 보던 자리로 안 돌아감");
      } else {
        click('.dock [aria-label="닫기"]'); look("옆 칸 닫기"); expect(!S.pan && chip() && (!floats || $$(".pip").length === 1), "대화로 안 돌아감");
        expect(document.querySelector("#msg").value === "쓰던 글", "옆 칸을 닫으면 쓰던 글이 사라짐");
      }
      if (floats) for (const k of ["and", "ios", "web"]) for (const x of [{}, { mp: "ro" }, { mc: "re" }, { mc: "off" }, { mm: "sw" }]) {
        show("두 개 열림", { lv: k, mdv: ["and", "ios", "web"], ...x }); look(`작은 화면 ${k} ${JSON.stringify(x)}`);
        const wanted = [`기기 바꾸기, 지금 ${kinds[k][0]}`, ...(x.mp ? [] : ["홈", ...(k === "ios" ? [] : ["뒤로"])]), "옆 칸에서 크게 보기", "작은 화면 접기", "작은 화면 닫기"];
        expect(labels(".pip .mhd").join() === wanted.join(), `작은 화면 머리줄 ${labels(".pip .mhd")}`);
      }
      const home = () => $$(`${head} [data-a="mky:home"]`);
      show("보기만", { ls }); expect(!home().length && !$$(".mst .b").length && $$(".mst")[0].innerText.includes("보기만 할 수 있어요"), "보기만인데 조작 버튼이 있음");
      options(); look("보기만 기기 옵션"); expect(labels(".mirror-menu").join() === "기기 전환", "보기만인데 조작 옵션이 있음");
      show("보기만", { ls, mdv: ["and"] }); options(); choose(); look("하나만 보기만"); expect($$(".mirror-menu [aria-current]").length === 1, "보기만인데 다른 기기를 켤 수 있음");
      for (const mr of ["다시 연결하는 중", "끊김"]) { show(mr, { ls }); expect(home()[0].disabled && $$(".lost").length === 1 && $$(".mst")[0].innerText.includes("14:52까지 받은 화면이에요"), `${mr} 표시가 다름`); }
      click('.mst [data-a="mrc"]'); expect(!home()[0].disabled && !$$(".lost").length, "다시 연결이 안 됨");
      if (ph()) {
        show("끊김", { ls, mir: 0 }); look("끊긴 칩"); expect(chip().innerText.includes("실행 화면 끊김"), "끊긴 칩 글이 다름");
        show("크게 · Pixel 10", { ls, cd: "off" }); look("서버와 끊김"); expect(home()[0].disabled && $$(".mst")[0].innerText.includes("다시 연결하는 중"), "서버와 끊겨도 조작됨"); S.cd = "lost"; draw(); expect($$(".mst")[0].innerText.includes("연결이 끊겼어요"), "다시 연결하지 못했다는 말이 없음");
        click('.mir [aria-label="뒤로"]'); expect(!$$(".mir").length, "서버와 끊기면 닫을 수 없음");
      }
    }
    const caught = (mr, css, word, x = {}) => {
      show(mr, x);
      const style = document.head.appendChild(document.createElement("style"));
      style.textContent = css;
      expect(audit("일부러 깨기").some(y => y.includes(word)), `일부러 깨기를 못 잡음 ${word}: ${css}`);
      style.remove();
    };
    caught("크게 · Pixel 10", ".mhd .ib{background:#3d8bff!important}", "색이 있음");
    caught("크게 · Pixel 10", ".tap{fill:#3878ff!important}", "누른 자리에 색이 있음");
    caught("크게 · Pixel 10", ".mhd .ib{width:20px!important}", "누르는 곳이 작음");
    if (ph()) {
      caught("크게 · Pixel 10", ".mcv{width:2000px!important}", "실시간 화면이 잘림");
      caught("크게 · Pixel 10", ".mcv{aspect-ratio:1!important;width:100px!important}", "세로 비율이 다름");
      caught("크게 · Pixel 10", ".mir>.mst{margin-top:-60px!important}.ls .mir>.mst{margin:0 -200px 0 0!important}", "겹침");
      caught("크게 · Pixel 10", ".mir{bottom:60px!important}", "화면을 다 덮지 않음");
      caught("한 개 열림", ".mch{margin-top:-30px!important}", "겹침");
    }
    if (floats) caught("두 개 열림", ".pip .mnm small{overflow:hidden;width:20px}", "이름이 잘림");
    clearTimeout(tm);
    return { bad: [...new Set(bad)], count };
  }, [device, light, gray.toString(), measure.toString()]);
  const show = mr => page.evaluate(([d, l, mr]) => { S.dev = d; HD.sxgo(SIT.findIndex(s => s.mr === mr)); S.dev = d; S.light = l; uxk(); draw(); clearTimeout(tm); }, [device, light, mr]);
  const tones = q => page.locator(`.f ${q}`).first().evaluate(e => { const s = getComputedStyle(e); return [s.backgroundColor, s.color, s.outlineColor]; });
  for (const [mr, q] of [["한 개 열림", ".device-pill"], ["크게 · Pixel 10", '.mbar [data-a="mm:more"]'], ["기기 바꾸기", '.mmn .rw[aria-current="false"]'], ["크게 · Pixel 10", '.mhd [data-a="mky:home"]']]) {
    await show(mr);
    if (!await page.locator(`.f ${q}`).first().isVisible().catch(() => false)) continue;
    await page.mouse.move(0, 0);
    const rest = await tones(q);
    await page.locator(`.f ${q}`).first().hover();
    const over = await tones(q);
    await page.mouse.move(0, 0);
    await page.keyboard.press("Shift");
    await page.locator(`.f ${q}`).first().focus();
    const focus = await tones(q);
    assert.notDeepEqual(over, rest, `${device} ${width} ${q} 마우스를 올려도 그대로`);
    for (const x of [rest, over, focus]) assert.ok(x.every(gray), `${device} ${width} ${q} ${x}`);
  }
  await page.setViewportSize({ width: 1440, height: 960 });
  await show("크게 · iPhone 17");
  for (const next of [...devices, device]) {
    await page.click(`#tools [data-t="dev:${next}"]`);
    const seen = await page.evaluate(() => [ph(), document.querySelectorAll(".f .mir").length, S.pan, S.lv]);
    assert.deepEqual(seen, seen[0] ? [true, 1, "", "ios"] : [false, 0, "live", "ios"], `${next}로 바꾸면 보던 화면이 사라짐`);
  }
  await page.close();
  assert.deepEqual(errors, []);
  assert.deepEqual(result.bad, [], `${device} ${width}x${height} ${light ? "라이트" : "다크"}`);
  return result.count;
};

const vaultViews = [["iPhone", 320, 700], ["iPhone", 375, 812], ["Android", 360, 740], ["모바일 웹", 430, 932], ["웹", 320, 700], ["웹", 600, 900], ["Mac", 1280, 860], ["Mac", 1440, 960]];
const vault = async ([device, width, height, light]) => {
  const errors = [];
  const page = await open(errors, width);
  await page.setViewportSize({ width, height });
  const result = await page.evaluate(([d, l, tone]) => {
    const gray = eval(`(${tone})`);
    const bad = [];
    let count = 0;
    const at = `${d} ${innerWidth}`;
    const $$ = q => [...document.querySelectorAll(`.f ${q}`)];
    const box = e => e.getBoundingClientRect();
    const expect = (ok, x) => { count += 1; if (!ok) bad.push(`${at} ${x}`); };
    const show = t => { HD.sxgo(SIT.findIndex(s => s.t === t)); S.dev = d; S.light = l; draw(); };
    const click = q => { const e = $$(q)[0]; expect(e && !e.disabled, `${q} 못 누름`); e?.click(); };
    const type = (e, v) => { e.value = v; e.dispatchEvent(new Event("input", { bubbles: true })); };
    const near = (a, b) => Math.abs(a - b) < 1;
    const token = k => { const e = $$("")[0] || document.querySelector(".f"); const x = e.appendChild(document.createElement("i")); x.style.color = `var(${k})`; const c = getComputedStyle(x).color; x.remove(); return c; };
    const small = (q, text) => { const e = $$(q)[0]; const s = e && getComputedStyle(e); expect(e?.innerText.trim() === text && s.fontSize === "12px" && s.color === token("--fg3"), `${q} 글이나 모양이 다름 ${e?.innerText} ${s?.fontSize} ${s?.color}`); };
    const actions = () => {
      const out = [];
      const [card, no, save] = [$$(".srq")[0], $$(".srq [data-a=srd]")[0], $$(".srq [data-a=srs]")[0]];
      const [c, n, s] = [card, no, save].map(box);
      if (ph()) {
        if (s.bottom > n.top || !near(s.width, c.width - 32) || !near(n.width, s.width) || s.height < 44 || n.height < 44) out.push(`세로 버튼 차례나 크기 ${s.top} ${n.top} ${s.width} ${n.width}`);
        if (!(save.compareDocumentPosition(no) & 4)) out.push("초점 차례가 보이는 차례와 다름");
      } else {
        if (!near(s.top, n.top) || n.right > s.left || !near(s.right, c.right - 16)) out.push("가로 버튼 차례나 자리");
        if (!(no.compareDocumentPosition(save) & 4)) out.push("초점 차례가 보이는 차례와 다름");
      }
      const plain = getComputedStyle(no).backgroundColor, strong = getComputedStyle(save).backgroundColor;
      if (!/, 0(\.0\d+)?\)$/.test(plain) || plain === strong) out.push(`거절이 강조됨 ${plain} ${strong}`);
      if ($$(".b.p").length !== 1) out.push(`강조 버튼 ${$$(".b.p").length}개`);
      for (const e of [card, ...card.querySelectorAll("*")]) {
        const st = getComputedStyle(e);
        for (const k of ["color", "backgroundColor"]) if (!gray(st[k])) out.push(`색이 있음 ${e.className} ${st[k]}`);
        if (e.tagName !== "INPUT" && e.scrollWidth > e.clientWidth + 1 && st.display !== "inline") out.push(`잘림 ${e.className || e.tagName}`);
        if (box(e).left < c.left - .5 || box(e).right > c.right + .5) out.push(`카드 밖 ${e.className}`);
      }
      return out;
    };
    const look = where => { count += 1; bad.push(...actions().map(x => `${at} ${where} ${x}`)); };
    const secret = "demo-key-1234";
    const inputs = () => $$(".srq input");
    const gone = where => {
      expect(!$$(".srq, .srf").length, `${where} 입력칸이 남음`);
      expect(!Object.keys(Z.v).some(k => k.startsWith("sr/")) && !document.documentElement.innerHTML.includes(secret), `${where} 원문이 남음`);
    };

    show("AI가 비밀 값을 요청할 때"); look("빈 카드");
    small(".srq .trm", "24시간 후 자동 만료 · 암호화 저장");
    if (innerHeight >= 700) expect(box($$(".srh h2")[0]).top >= box($$(".log")[0]).top, `제목이 가려짐 ${box($$(".srh h2")[0]).top} ${box($$(".log")[0]).top}`);
    expect(inputs().map(e => e.type).join() === "password,text", `가림 ${inputs().map(e => e.type)}`);
    expect($$(".srq [data-a=srs]")[0].disabled, "빈 채로 저장됨");
    type(inputs()[1], "me@example.com"); expect($$(".srq [data-a=srs]")[0].disabled, "선택 칸만 넣어도 저장됨");
    type(inputs()[0], "   "); expect($$(".srq [data-a=srs]")[0].disabled, "빈칸만 넣어도 저장됨");
    type(inputs()[0], secret); expect(!$$(".srq [data-a=srs]")[0].disabled, "넣어도 저장이 잠김"); look("채운 카드");
    click(".srq [data-a^=sre]"); expect(inputs()[0].type === "text" && inputs()[0].value === secret && $$(".srq [data-a^=sre]")[0].getAttribute("aria-pressed") === "true", "보기가 안 됨");
    click(".srq [data-a^=sre]"); expect(inputs()[0].type === "password" && inputs()[0].value === secret, "다시 가려지지 않음");
    S.cd = "off"; draw(); type(inputs()[0], secret); expect($$(".srq [data-a=srs]")[0].disabled, "끊겼는데 저장됨"); S.cd = ""; draw();
    click(".srq [data-a=srs]"); gone("저장"); expect($$(".sxb")[0].innerText.trim() === "보안 저장됨 · 원문 비공개", `저장 글 ${$$(".sxb")[0].innerText}`);
    show("AI가 비밀 값을 요청할 때"); type(inputs()[0], secret); inputs()[0].dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); gone("Enter 저장");
    show("AI가 비밀 값을 요청할 때"); type(inputs()[0], secret); click(".srq [data-a=srd]"); gone("거절"); expect($$(".sxb")[0].innerText.trim() === "거절됨", "거절 글");
    const odd = 'abc&amp;123<"x';
    show("AI가 비밀 값을 요청할 때"); type(inputs()[0], odd); draw(); expect(inputs()[0].value === odd, `다시 그리면 값이 바뀜 ${inputs()[0].value}`);
    type(inputs()[0], secret); click(".srq [data-a^=sre]"); S.tab = "st"; draw();
    const previews = [...document.querySelectorAll("#stage .srf input")];
    expect(previews.length === 10 && previews.every(e => e.value === "" && !e.dataset.z && e.closest("[inert]")) && !document.querySelector("#stage").innerHTML.includes(secret), `상황 탭에 적던 비밀 값이 보임 ${previews.length}`);
    S.tab = "job"; draw(); expect(inputs()[0].value === secret, "상황 탭을 다녀오면 적던 값이 사라짐");
    show("비밀 값을 여덟 개 요청할 때"); look("여덟 칸"); expect(inputs().length === 8, `칸 ${inputs().length}개`);
    for (const [t, x] of [["비밀 값 요청이 끝난 뒤", "요청 종료됨"], ["비밀 값을 24시간 안에 넣지 않았을 때", "시간 초과"]]) { show(t); expect($$(".sxb")[0].innerText.trim() === x && !$$(".sxb input, .sxb button").length && box($$(".sxb .adn")[0]).height <= 48, `${t} ${$$(".sxb")[0].innerText}`); }
    for (const t of ["비밀 값을 넣을 권한이 없을 때", "보기만 되는 기기에서 비밀 값 요청을 볼 때", "비밀 값 요청을 지난 기록에서 볼 때", "비밀 값 요청 받기를 껐을 때"]) { show(t); expect($$(".srq p").length === 1 && !$$(".srq input, .srq button").length, `${t} 누를 것이 있음`); }

    const shapes = [];
    for (const p of [...APV, "처음 듣는 곳"]) {
      if (!APA[p]) APA[p] = [["내 계정", "이번 주", 50], ["둘째 계정", "이번 주", 60]];
      reset(); S.dev = d; S.light = l; HD.view("acct"); HD.apv(p); draw();
      const pane = () => ph() ? $$(".log .pgx")[0] : $$(".config-ov .setcontent .pgx, .dock .pgx")[0];
      const toggle = () => pane().querySelector("[role=switch]");
      expect(toggle().getAttribute("aria-checked") === "false", `${p} 처음부터 켜짐`);
      expect(toggle().disabled === ph(), `${p} 휴대폰 잠금이 다름`);
      const heads = () => [...pane().querySelectorAll("h3")].map(e => e.innerText.trim());
      expect(heads().includes("계정") && !heads().includes("이어 쓸 계정") && !/제외됨|남은 계정으로 실행/.test(pane().innerText) && (p !== CX || pane().innerText.includes("결제가 멈춰 쓸 수 없어요")), `${p} 꺼져 있는데 전환하는 것처럼 보임 ${heads()}`);
      expect(pane().innerText.includes("휴대폰에서 시작한 일은 자동으로 전환하지 않아요") === ph(), `${p} 휴대폰에서 시작한 일 안내`);
      small(`${ph() ? ".log" : ":is(.config-ov .setcontent,.dock)"} .trm`, "구독 약관 허용 범위 내에서 소유자 본인 계정만 자동 전환합니다");
      if (ph()) { Z.v[`apv/${p}//${ART}`] = true; draw(); } else { toggle().click(); }
      expect(toggle().getAttribute("aria-checked") === "true" && pane().innerText.includes("미리 바꾸기") && heads().includes("이어 쓸 계정"), `${p} 켜지지 않음`);
      shapes.push([...pane().querySelectorAll(".fs0 *, .trm")].map(e => e.tagName + e.className).join());
      if (ph()) expect(!pane().querySelector(".fs0 button:not(:disabled)"), `${p} 휴대폰에서 눌림`);
      else {
        [...pane().querySelectorAll("button.fr2")].find(e => e.innerText.includes("미리 바꾸기")).click();
        expect($$(".sheet .a-c button span").map(e => e.innerText).join() === "0% 도달 시,잔여 10%,잔여 15%,잔여 20%", `${p} 값 ${$$(".sheet .a-c button span").map(e => e.innerText)}`);
        $$(".sheet .a-c button")[2].click(); expect(pane().innerText.includes("잔여 15%"), `${p} 값이 안 바뀜`);
      }
    }
    expect(new Set(shapes).size === 1, "프로바이더마다 모양이 다름");
    show("구독 한도 시 자동 전환을 켰을 때");
    const badge = $$(".bdg")[0];
    expect(badge.innerText === "결제 중단" && gray(getComputedStyle(badge).color) && getComputedStyle(badge).color === token("--fg2") && getComputedStyle(badge).backgroundColor === (() => { const x = document.querySelector(".f").appendChild(document.createElement("i")); x.style.background = "var(--hov)"; const c = getComputedStyle(x).backgroundColor; x.remove(); return c; })(), "결제 중단 배지 색");
    expect(badge.closest(".rw").innerText.includes("자동 전환에서 제외됨 · 남은 계정으로 실행") && !$$(".note0.bad").length, "남은 계정이 있는데 막힘으로 보임");
    show("자동 전환할 계정이 남지 않았을 때");
    expect(getComputedStyle($$(".bdg")[0]).color === token("--red") && $$(".note0.bad").length === 1 && !$$(".bdg")[0].closest(".rw").innerText.includes("남은 계정으로 실행"), "남은 계정이 없는데 막힘으로 안 보임");
    const left = () => $$(`${ph() ? ".log" : ".config-ov .setcontent, .dock"} .pgx`)[0].innerText.match(/[1-9]\d*% 남음/g);
    HD.apv(CX); draw(); expect(!left(), `다시 고르니 남은 계정이 생김 ${left()}`);
    show("쓸 수 있는 계정이 하나도 없을 때"); $$("button").find(e => e.innerText.trim() === "계정 보기").click();
    expect((S.setOpen ? S.setPage : S.at) === "acauto" && !left() && $$(".note0.bad").length === 1, `남은 계정이 없다더니 남아 있음 ${left()}`);
    show("소유자가 아닌 사람이 자동 전환을 볼 때");
    expect(!$$(`${ph() ? ".log" : ":is(.config-ov .setcontent,.dock)"} .fs0 button:not(:disabled)`).length && $$(".pcn").some(e => e.innerText.includes("소유자만")), "소유자가 아닌데 바꿀 수 있음");
    for (const p of [CX, CL, CX]) { HD.apv(p); draw(); expect(!$$(`${ph() ? ".log" : ":is(.config-ov .setcontent,.dock)"} .fs0 button:not(:disabled)`).length && $$(".pcn").some(e => e.innerText.includes("소유자만")), `${p}를 다시 고르니 잠금이 풀림`); }

    const line = () => {
      const e = $$(".flo")[0], s = getComputedStyle(e), out = [];
      if (s.fontSize !== "12px" || s.color !== token("--fg3") || e.innerText.trim() === "") out.push("글자 모양");
      if (box(e).height > 32) out.push(`한 줄이 아님 ${box(e).height}`);
      if (box(e.querySelector("span")).right > box(e).right + .5 || e.querySelector("i:last-child").getBoundingClientRect().right > box(e).right + .5) out.push("줄 밖으로 넘침");
      return out;
    };
    for (const [t, x] of [["한도가 차서 다른 계정으로 이어졌을 때", "내 계정 한도 도달 → 회사 계정으로 이어서 실행"], ["한도가 차기 전에 미리 바꿨을 때", "내 계정 한도 임박 → 둘째 계정으로 이어서 실행"], ["이름이 긴 계정으로 이어졌을 때", ""]]) {
      show(t); expect(!line().length, `${t} ${line()}`);
      if (x) expect($$(".flo")[0].textContent === x && $$(".flo b").every(e => e.scrollWidth <= e.clientWidth + 1), `${t} ${$$(".flo")[0].textContent}`);
      else expect($$(".flo b").every(e => e.title === e.textContent), "긴 이름 전체를 볼 수 없음");
    }
    expect(ro0("서울") === "로" && ro0("가게") === "로" && ro0("회사 계정") === "으로" && ro0("work") === "로", "로와 으로");

    const tiles = () => {
      const out = [], L = $$(".mtl"), f = box(document.querySelector(".f"));
      if (L.map(e => e.querySelector("b").innerText).join() !== "Pixel 10,iPhone 17,Chrome") out.push("세 화면이 아님");
      L.forEach((e, n) => {
        const [r, c, m] = [box(e), box(e.querySelector(".mcv")), box(e.querySelector(".mrc"))];
        if (r.left < f.left - .5 || r.right > f.right + .5 || L[n + 1] && r.right > box(L[n + 1]).left + .5) out.push(`타일 겹침이나 넘침 ${n}`);
        if (c.left < m.left - .5 || c.right > m.right + .5 || c.top < m.top - .5 || c.bottom > m.bottom + .5 || Math.abs(c.width / c.height - 166 / 366) > .005) out.push(`타일 화면 잘림이나 비율 ${n}`);
        for (const x of e.querySelectorAll("b, small, em")) if (x.scrollWidth > x.clientWidth + 1) out.push(`타일 글 잘림 ${x.innerText}`);
      });
      return out;
    };
    if (ph()) {
      show("휴대폰에서 다른 기기를 켤 때"); expect(!tiles().length, tiles().join());
      expect(!$$('[data-a="go:term"]').length, "휴대폰에 터미널이 있음");
      for (const k of ["ios", "web", "and"]) {
        click(`[data-a="mop:${k}"]`); expect(S.lv === k && $$(`.mir .mcv.c-${k}`).length === 1 && $$("[role=dialog]").length === 1, `${k} 타일이 크게 안 열림`);
        click(".mst .b"); expect(S.me && $$(".mst")[0].innerText.includes("내가 다루는 중"), `${k} 넘겨받기`); click(".mst .b");
        click('.mir [aria-label="뒤로"]'); expect($$(".mtl").length === 3 && S.pan === "live", `${k} 닫으면 세 화면으로 안 돌아옴`);
      }
      expect($$(".mtl.on").length === 3, "켠 화면이 남지 않음");
      const mine = () => S.me || $$(".mst")[0].innerText.includes("내가 다루는 중");
      click('[data-a="mop:ios"]'); click(".mst .b"); expect(mine(), "넘겨받지 못함"); click('.mir [aria-label="뒤로"]');
      click('[data-a="mop:and"]'); expect(!mine(), "타일로 바꿨는데 내가 다루는 중");
      click(".mst .b"); HD.mm("sw"); draw(); click('.mmn [data-a="mlv:ios"]'); expect(S.lv === "ios" && !mine(), "목록으로 바꿨는데 내가 다루는 중");
      show("휴대폰에서 세 화면을 보기만 할 때"); expect(!tiles().length, tiles().join());
      expect($$(".mtl").map(e => e.disabled).join() === "false,false,true", "보기만인데 켤 수 있음");
      for (const q of ["", "1"]) {
        S.qm = q; S.qf = +q; draw();
        const writes = $$('.ovr .acts, .ovr input, .ovr textarea, .ovr .qsw, .ovr .qac, .ovr button.rw, .ovr [data-a^="toast:"], .ovr [data-a^="q"]');
        expect(!writes.length, `보기만인데 쓰는 버튼이 있음 ${writes.map(e => e.className)}`);
      }
      S.qm = ""; S.qf = 0; draw();
      click('[data-a="mop:ios"]'); expect(!$$('.mst .b, [data-a^="mky"]').length, "보기만인데 다룰 수 있음");
      click('.mir [aria-label="뒤로"]'); S.pan = ""; draw();
      expect($$(".comp textarea, .comp input").length && $$(".comp textarea, .comp input, .comp button").every(e => e.disabled), "보기만인데 입력창이 열림");
      click('[data-a="sheet:n_c_queue"]'); expect($$(".wqr p").length === 2 && !$$('.wqr button, #wqw').length, "보기만인데 기다리는 말을 보내거나 취소할 수 있음");
    }
    const caught = (t, css, f) => { show(t); const e = document.head.appendChild(document.createElement("style")); e.textContent = css; expect(f().length, `일부러 깨기를 못 잡음 ${css}`); e.remove(); };
    caught("AI가 비밀 값을 요청할 때", ".srq .acts{flex-direction:row-reverse!important;justify-content:flex-start!important}.srq.v .acts{flex-direction:column-reverse!important}", actions);
    caught("AI가 비밀 값을 요청할 때", ".srq .no{background:#3d8bff!important}", actions);
    caught("AI가 비밀 값을 요청할 때", ".srh h2{white-space:nowrap;width:40px;overflow:hidden}", actions);
    caught("이름이 긴 계정으로 이어졌을 때", ".flo>span{display:block!important;white-space:normal!important;width:120px}", line);
    if (ph()) {
      caught("휴대폰에서 세 화면을 한눈에 볼 때", ".mtl .mcv{width:300px!important}", tiles);
      caught("휴대폰에서 세 화면을 한눈에 볼 때", ".mtg{grid-template-columns:repeat(3,200px)!important}", tiles);
    }
    clearTimeout(tm);
    return { bad: [...new Set(bad)], count };
  }, [device, light, gray.toString()]);
  await page.close();
  assert.deepEqual(errors, []);
  assert.deepEqual(result.bad, [], `${device} ${width}x${height} ${light ? "라이트" : "다크"}`);
  return result.count;
};

const remoteViews = [["iPhone", 320, 700], ["iPhone", 375, 812], ["Android", 360, 740], ["Android", 412, 915], ["모바일 웹", 430, 932], ["웹", 320, 700], ["웹", 768, 960], ["웹", 1023, 900], ["웹", 1440, 960], ["Mac", 900, 900], ["Mac", 1024, 900], ["Mac", 1440, 960]];
const remote = async ([device, width, height, light]) => {
  const errors = [];
  const page = await open(errors, width);
  await page.setViewportSize({ width, height });
  await page.evaluate(spacingSource);
  const result = await page.evaluate(([d, l, tone, source]) => {
    const gray = eval(`(${tone})`);
    const check = eval(`(${source})`);
    const bad = [];
    let count = 0;
    let at = "";
    const $$ = q => [...document.querySelectorAll(`.f ${q}`)];
    const box = e => e.getBoundingClientRect();
    const expect = (ok, x) => { count += 1; if (!ok) bad.push(`${d} ${innerWidth} 허용 ${S.am} ${at} ${x}`); };
    const start = am => { reset(); S.dev = d; S.light = l; S.am = am; S.job = "J05"; S.mo = 1; };
    const show = (t, am = 1) => { at = t; S.am = am; HD.sxgo(SIT.findIndex(s => s.t === t)); S.dev = d; S.light = l; draw(); };
    const sheet = () => $$("[role=dialog]:not(.config-ov)")[0];
    const names = () => [...sheet().querySelectorAll(".b")].map(e => e.innerText.trim());
    const button = t => [...(sheet() || document.querySelector(".f")).querySelectorAll("button")].find(e => e.innerText.trim() === t || e.querySelector("b")?.innerText.trim() === t);
    const click = t => { const e = button(t); expect(e && !e.disabled, `${t} 못 누름`); e?.click(); };
    const type = (e, v) => { e.value = v; e.dispatchEvent(new Event("input", { bubbles: true })); };
    const strong = () => [...(sheet() || document.querySelector(".mid")).querySelectorAll(".b.p")].map(e => e.innerText.trim()).join();
    const token = k => { const x = document.querySelector(".f").appendChild(document.createElement("i")); x.style.color = `var(${k})`; const c = getComputedStyle(x).color; x.remove(); return c; };
    const faults = () => {
      const out = [];
      const found = check();
      for (const kind of ["con", "hit", "cut"]) for (const x of found[kind]) out.push(`${kind} ${x.join("|")}`);
      for (const x of MEASURE(document.querySelector(".f"), at, d)) out.push(x.join("|"));
      if ($$("[role=dialog]:not(.config-ov),[role=alertdialog]").length > 1) out.push("창 겹침");
      const top = sheet() || (S.setOpen && document.querySelector(".config-ov .setcontent")) || document.querySelector(".mid");
      if (top.querySelectorAll(".b.p").length > 1) out.push(`강조 버튼 ${top.querySelectorAll(".b.p").length}개`);
      if (sheet() && sheet().querySelectorAll(".b").length > 3) out.push(`버튼 ${sheet().querySelectorAll(".b").length}개`);
      const red = token("--red");
      const alarm = !!top.querySelector(".note0.bad");
      for (const root of [sheet(), ...$$(".hnw, .comp, .pgx > .note0")].filter(Boolean)) for (const e of [root, ...root.querySelectorAll("*")]) {
        if (e.closest(".logo, .face") || !box(e).width) continue;
        const st = getComputedStyle(e);
        for (const k of ["color", "backgroundColor"]) if (!gray(st[k]) && !(alarm && st[k] === red)) out.push(`색이 있음 ${e.className} ${st[k]}`);
        if (/rgb/.test(st.boxShadow)) for (const c of st.boxShadow.match(/rgba?\([^)]+\)/g)) if (!gray(c)) out.push(`그림자 색 ${e.className} ${c}`);
      }
      if (top.querySelectorAll(".flw .mine").length) out.push("단계에 내 차례가 있음");
      const f = box(document.querySelector(".f"));
      for (const e of sheet() ? sheet().querySelectorAll("*") : []) if (box(e).width && (box(e).left < f.left - .5 || box(e).right > f.right + .5)) out.push(`화면 밖 ${e.className}`);
      if (sheet() && box(sheet()).top < f.top - .5) out.push("시트가 화면보다 큼");
      return out;
    };
    const raw = () => { const e = document.createElement("div"); e.innerHTML = S.sheet ? SH0() : S.at === "chat" ? "" : pgb(S.at); return e.querySelectorAll(".b.p").length; };
    const look = () => { expect(raw() <= 1, `그리기 전 강조 버튼 ${raw()}개`); const f = faults(); expect(!f.length, [...new Set(f)].join(" / ")); };

    for (const am of [0, 1]) for (const x of SIT.filter(x => x.rl)) { show(x.t, am); look(); }
    for (const am of [0, 1]) for (const id of ["login", "host", "hadd", "hadd_ex", "hadd_new", "acct", "acctadd", "new", "dev"]) { start(am); at = id; HD.view(id); draw(); if (["acct", "acctadd", "dev"].includes(id)) { count += 1; if (check().con.length) bad.push(`${at} 대비`); expect(raw() <= 1, `그리기 전 강조 버튼 ${raw()}개`); } else look(); }

    const views = {};
    for (const [t, b, p] of [["새 컴퓨터에서 처음 로그인할 때", "확인하고 로그인,약관 보기,취소", "확인하고 로그인"], ["로그인을 준비하는 중", "취소", ""], ["기기 코드로 로그인할 때", "코드 복사하고 열기,코드만 복사,취소", "코드 복사하고 열기"], ["브라우저로 로그인할 때", "브라우저에서 로그인,취소", "브라우저에서 로그인"], ["로그인이 자동으로 이어지지 않을 때", "주소 보내기,브라우저에서 로그인,취소", "주소 보내기"], ["로그인한 계정을 확인하는 중", "취소", ""], ["AI 계정이 연결됐을 때", "닫기", "닫기"], ["AI 계정에 로그인하지 못했을 때", "다시 시도,닫기", "다시 시도"], ["로그인됐는지 확인하지 못했을 때", "다시 확인,닫기", "다시 확인"], ["로그인 시간이 지났을 때", "다시 시도,닫기", "다시 시도"], ["처음 보는 AI에 로그인할 때", "코드 복사하고 열기,코드만 복사,취소", "코드 복사하고 열기"]]) {
      show(t); expect(names().join() === b && strong() === p, `버튼 ${names()} 강조 ${strong()}`);
      expect($$(".sheet .note0.bad").length === +(t === "AI 계정에 로그인하지 못했을 때"), "실패가 아닌데 빨갛거나 실패인데 회색");
      views[t] = [...sheet().querySelectorAll(".list *, :scope>.acts, :scope>.acts *")].map(e => e.tagName + e.className).join();
      show(t, 0); if (ph()) expect(!names().length && !sheet().querySelector(".list input") && sheet().innerText.includes("로그인은 컴퓨터에서 해요."), "휴대폰 로그인을 껐는데 누를 것이 있음");
      else expect(names().join() === b, "컴퓨터인데 휴대폰 설정을 따름");
    }
    expect(views["처음 보는 AI에 로그인할 때"] === views["기기 코드로 로그인할 때"], "처음 보는 AI의 로그인 모양이 다름");
    show("로그인을 준비하는 중"); expect(sheet().innerText.includes("로그인을 준비하는 중"), "준비 중 글");

    const kinds = {};
    LGP["처음 듣는 곳"] = { ...LGP[KM] }; LGL.push("처음 듣는 곳");
    for (const p of LGL.filter(p => LGP[p].officialLogin)) {
      start(1); at = `${p} 로그인`; S.host = "seoul"; HD.view("acct"); draw();
      const row = $$(".rw").find(e => e.querySelector("b")?.innerText.trim() === wn(p) && e.querySelector(".lk"));
      expect(row?.querySelector(".lk").innerText.trim() === "로그인", "로그인 버튼이 없음"); row?.querySelector(".lk").click();
      expect(sheet().querySelector("h2").innerText === `${wn(p)} 로그인` && names()[0] === "확인하고 로그인", "첫 로그인인데 약관이 없음");
      type(sheet().querySelector('input[data-z="lg/name"]'), "업무용");
      click("확인하고 로그인"); expect(S.lg.st === "start", "준비로 안 넘어감");
      svE("lg.wait"); draw(); look();
      const kind = LGP[p].deviceUserCode ? "code" : "browser";
      const shape = [...sheet().querySelectorAll(".list *, :scope>.acts, :scope>.acts *")].map(e => e.tagName + e.className).join();
      kinds[kind] ??= shape; expect(kinds[kind] === shape, "같은 방식인데 모양이 다름");
      svE("lg.check"); draw(); expect(names().join() === "취소", "확인 중 버튼"); svE("lg.ok"); draw(); click("닫기");
      expect(!sheet() && acn("seoul", p) === 1 && (ph() ? $$(".log")[0] : $$(".config-ov .setcontent")[0]).innerText.includes("업무용 · 연결됨"), "연결한 계정이 목록에 없음");
      HD.lgo(p); draw(); expect(S.lg.st === "start", "약관을 두 번 물음"); click("취소"); expect(!sheet() && !S.lg, "취소가 안 됨");
      HD.lgo(p); draw(); expect(S.lg.st === "recheck" && names().join() === "다시 확인,닫기" && !$$(".sheet .note0.bad").length, "취소한 뒤 다시 들어왔는데 재확인하지 않음"); click("다시 확인"); expect(S.lg.st === "check", "재확인이 확인으로 안 감"); svE("lg.fail"); draw(); click("다시 시도"); expect(S.lg.st === "start" && !S.lg.cx, "재확인에 실패한 뒤 새로 시작할 수 없음"); svE("lg.ok"); draw(); click("닫기"); HD.lgo(p); draw(); expect(S.lg.st === "start", "연결한 뒤에도 재확인을 물음"); svE("lg.expired"); draw(); expect(names().join() === "다시 시도,닫기" && sheet().innerText.includes("시간이 지나"), "만료가 먼저 보이지 않음"); S.sheet = ""; draw(); HD.lgo(p); draw(); expect(S.lg.st === "recheck", "만료를 닫은 뒤 재확인하지 않음"); S.lg = null; S.lgc = {}; S.sheet = "";
      HD.view("acctadd"); draw();
      const add = $$(".rw").filter(e => e.querySelector("b")?.innerText.trim() === wn(p)).pop();
      expect(lgM(LGP[p]) ? add.tagName === "BUTTON" && !add.disabled : add.tagName !== "BUTTON" && add.innerText.includes("이 AI는 계정을 하나만 쓸 수 있어요"), "계정 더하기가 능력과 다름");
    }
    LGL.pop(); delete LGP["처음 듣는 곳"];
    start(1); at = "단일 계정 뒤집기"; const saved = [LGP[CL].isolatedMultiProfile, LGP[AG].isolatedMultiProfile]; LGP[CL].isolatedMultiProfile = false; LGP[AG].isolatedMultiProfile = true; HD.view("acctadd"); draw();
    expect($$(".rw").filter(e => e.innerText.includes("이 AI는 계정을 하나만 쓸 수 있어요")).map(e => e.querySelector("b").innerText.trim()).join() === "Claude", "이름으로 판단함");
    [LGP[CL].isolatedMultiProfile, LGP[AG].isolatedMultiProfile] = saved;
    for (const k of ["officialLogin", "identityVerification", "isolatedMultiProfile"]) expect(lgM(LGP[CL]) && !lgM({ ...LGP[CL], [k]: false }), `계정 여러 개 조건에 ${k} 없음`);
    for (const k of ["isolatedMultiProfile", "individualLogout"]) expect(lgO(LGP[CL]) && !lgO({ ...LGP[CL], [k]: false }), `로그아웃 조건에 ${k} 없음`);
    LGP[CL].identityVerification = false; start(1); at = "본인 확인 없음"; HD.view("acctadd"); draw(); expect($$(".rw").some(e => e.innerText.includes("Claude") && e.innerText.includes("이 AI는 계정을 하나만 쓸 수 있어요")), "본인 확인이 없는데 계정을 더함"); LGP[CL].identityVerification = true;
    LGP[CL].isolatedMultiProfile = false; start(1); at = "따로 쓰는 폴더 없음"; S.ac = CL; HD.view("acct1"); draw(); expect(!button("로그아웃"), "폴더를 나누지 못하는데 로그아웃이 있음"); LGP[CL].isolatedMultiProfile = true; draw(); expect(button("로그아웃")?.disabled === ph(), "로그아웃이 없거나 휴대폰에서 눌림");
    start(1); at = "명령 없는 AI"; S.ac = OW; HD.view("acctadd"); draw(); expect(!button("로그인 명령 보기") && !document.querySelector(".f").innerText.includes("undefined"), "명령이 없는데 버튼이 있음"); HD.sheet("n_ac_cmd"); draw(); expect(!sheet().innerText.includes("undefined"), "명령 자리에 undefined");
    start(1); at = "터미널 로그인"; LGP[KM] = { ...LGP[KM], interaction: "host_terminal", deviceUserCode: null, deviceVerificationUrl: null }; HD.lgo(KM); draw(); expect(S.sheet === "n_ac_cmd" && sheet().innerText.includes("kimi login"), "터미널 방식의 로그인 명령이 없음");
    LGP[KM] = { ...LGP[KM], interaction: "device_code", deviceUserCode: "KQ7M-52RD", deviceVerificationUrl: "https://kimi.example.com/device" };

    const secret = "http://127.0.0.1:51121/callback?code=demo-code-1234";
    const url = () => sheet().querySelector("input");
    const clean = () => !Z.v["lg/url"] && !document.documentElement.innerHTML.includes("demo-code-1234") && ![...document.querySelectorAll("input")].some(e => e.value.includes("demo-code"));
    start(1); at = "주소 접기"; S.host = "seoul"; HD.view("acct"); HD.lgo(CL); draw(); type(sheet().querySelector('input[data-z="lg/name"]'), "업무용"); click("확인하고 로그인"); lgs("wait"); draw();
    expect(!url() && strong() === "브라우저에서 로그인", "처음부터 펼쳐짐"); click(LUF); expect(url() && strong() === "주소 보내기", "펼쳐도 강조가 안 옮겨짐");
    click("주소 보내기"); expect(S.lg.st === "wait" && S.toast.includes("먼저"), "빈 주소를 보냄");
    type(url(), "demo-code-1234"); click("주소 보내기"); expect(S.lg.st === "wait" && clean(), "틀린 주소를 보내거나 남김");
    type(url(), secret); draw(); expect(url().value === secret, "다시 그리면 주소가 사라짐"); click("주소 보내기"); expect(S.lg.st === "check" && clean(), "보낸 주소가 남음");
    lgs("wait"); draw(); type(url(), secret); click("취소"); expect(clean() && !S.lg, "취소한 뒤 주소가 남음");
    HD.lgo(CL); lgs("start"); lgs("wait"); draw(); expect(!url() && strong() === "브라우저에서 로그인", "다음 로그인에서 주소 칸이 펼쳐져 있음"); click(LUF);
    svE("lg.fail"); draw(); click("다시 시도"); svE("lg.wait"); draw(); expect(!url(), "다시 시도했는데 주소 칸이 펼쳐져 있음"); click(LUF); type(url(), secret); S.sheet = ""; draw(); expect(clean() && S.lg?.st === "wait", "닫은 뒤 주소가 남거나 로그인이 끊김");
    expect($$(".lk").some(e => e.innerText.trim() === "이어 하기"), "하던 로그인을 이어 할 수 없음"); HD.lgo(CL); draw(); expect(S.lg.st === "wait", "하던 로그인을 새로 시작함");
    at = "로그인 둘"; S.sheet = ""; HD.lgo(CX); draw(); expect(S.lg.p === CL && S.lg.st === "wait" && !sheet() && S.toast.includes("먼저 끝내거나"), "둘째 로그인이 첫 로그인을 지움");
    S.at = "new"; S.setOpen = 0; S.sheet = ""; draw(); HD.lgn(); draw(); expect(S.lg.p === CL && S.lg.fr === "new" && S.sheet === "n_login", "새 대화에서 이어 해도 돌아갈 곳이 없음");
    svE("lg.ok"); draw(); sheet().querySelector('[aria-label="닫기"]').click(); expect(!S.lg && !sheet() && document.activeElement.id === "msg", "✕로 닫으면 초점이 입력창에 없음");
    start(1); at = "뒤에서 끝남"; S.host = "seoul"; S.lg = { p: CL, h: "seoul", st: "check", fr: "new", isNew: true, name: "업무용" }; HD.go("new"); draw(); document.activeElement.blur(); svE("lg.ok"); draw(); expect(!S.lg && document.activeElement.id !== "msg" && S.toast.includes("연결했어요"), "닫아 둔 로그인이 끝나며 초점을 뺏음");

    if (ph()) {
      start(0); at = "휴대폰 잠금"; S.host = "seoul"; HD.view("acct"); draw();
      expect(!$$(".log .lk").some(e => e.innerText.trim() === "로그인") && $$(".pcn").some(e => e.innerText.includes("로그인은 컴퓨터에서 해요.")), "잠갔는데 로그인 버튼이 있음");
      start(1); S.ac = CX; HD.view("acct1"); draw(); expect(!$$('[data-a="sheet:n_ac_key"]').some(e => !e.disabled), "휴대폰에서 API 키를 바꿀 수 있음");
      S.dev = "Mac"; draw(); expect($$('[data-a="sheet:n_ac_key"]').some(e => !e.disabled), "컴퓨터에 API 키 바꾸기가 없음"); S.dev = d;
      start(0); S.host = "seoul"; S.lg = { p: CL, h: "seoul", st: "wait", fr: "" }; HD.view("acct"); draw(); expect(document.querySelector(".log").innerText.includes("로그인하는 중") && !button("이어 하기"), "꺼 둔 휴대폰에 이어 하기가 있음"); S.lg = null;
      const lock = () => { HD.view("login"); draw(); return !names().length; };
      const flip = () => { S.sheet = ""; S.dev = "Mac"; HD.view("acct"); draw(); const e = $$('[role="switch"][aria-label="휴대폰에서 로그인하기"]')[0]; e.click(); const v = $$('[role="switch"][aria-label="휴대폰에서 로그인하기"]')[0].getAttribute("aria-checked"); S.dev = d; return v; };
      const bar = v => { HD.view("acct"); draw(); document.querySelector(`#tools [data-t="am:${v}"]`).click(); };
      start(0); at = "휴대폰 로그인 스위치"; expect(lock(), "처음에 열려 있음"); expect(flip() === "true" && S.am === 1 && !lock(), "스위치를 켰는데 도구 줄이나 휴대폰이 안 따름"); bar(0); expect(S.am === 0 && lock(), "켠 스위치 때문에 도구 줄로 못 끔"); expect(flip() === "true" && flip() === "false" && S.am === 0 && lock(), "스위치로 못 끔"); bar(1); expect(!lock() && flip() === "false" && lock(), "도구 줄로 켠 것을 스위치로 못 끔"); svE("am.1"); expect(!lock(), "시나리오로 못 켬");
      HD.view("acctadd"); draw(); expect(!$$('[data-a="sheet:n_ac_key"]').length && $$('[data-a="sheet:n_acctown"]').every(e => e.disabled) && !$$('[data-a^="lgo:"]')[0].disabled, "허용한 것과 막은 것이 다름");
      HD.view("ac_key"); draw(); expect([...sheet().querySelectorAll("input")].every(e => e.disabled) && !names().length, "허용해도 API 키는 잠겨야 함");
      for (const am of [0, 1]) for (const id of ["hadd", "hadd_ex", "hadd_new"]) { start(am); at = id; HD.view(id); draw(); expect(sheet().innerText.includes(HNO) && ![...sheet().querySelectorAll(".list button:not(.fold), .list input, :scope>.acts button")].some(e => !e.disabled), "휴대폰에서 컴퓨터를 추가할 수 있음"); }
      start(0); HD.view("host"); draw(); expect(!button("실행 컴퓨터 추가") && sheet().innerText.includes(HNO), "휴대폰에 컴퓨터 추가가 있음");
      start(0); Z.v["acct//휴대폰에서 로그인하기"] = true; HD.view("login"); draw(); expect(names().length === 3, "컴퓨터에서 켠 설정을 휴대폰이 안 따름");
      for (const am of [0, 1]) {
        start(am); at = "보기만 하는 휴대폰"; S.host = "seoul"; HD.view("acct"); S.mp = "ro"; draw(); expect(!amo() && !$$(".log .lk").some(e => ["로그인", "이어 하기"].includes(e.innerText.trim())), "보기만 하는데 로그인 버튼이 있음");
        HD.view("login"); draw(); expect(!names().length && sheet().innerText.includes("로그인은 컴퓨터에서 해요."), "보기만 하는데 로그인 시트를 쓸 수 있음"); S.mp = ""; draw(); expect(amo() === !!am, "보기만을 풀었는데 설정을 안 따름");
      }
    } else for (const id of ["acct1", "acctadd", "keys"]) {
      start(0); at = `${id} 설정 오버레이와 로그인 스위치`; HD.view(id); draw(); const flip = () => $$('[role="switch"][aria-label="휴대폰에서 로그인하기"]')[0]; expect($$(".config-ov").length === 1 && !flip(), "설정 오버레이가 없거나 하위 화면에 로그인 스위치가 잘못 노출됨");
      HD.setnav("acct"); draw(); expect(flip().getAttribute("aria-checked") === "false", "계정 목록에 로그인 스위치가 없음");
      for (const v of [1, 0, 1]) { flip().click(); expect(S.am === v && Z.v[LGK] === !!v && flip().getAttribute("aria-checked") === String(!!v), "계정 화면에서 누른 값이 안 맞음"); }
      HD.go("acct"); draw(); expect(flip().getAttribute("aria-checked") === "true", "다시 열면 값이 바뀜");
    }

    start(1); at = "실행 컴퓨터";
    const picker = '[data-a="sheet:n_host"]';
    const outside = () => $$(".comp, .mid > .head").some(e => e.querySelector(picker));
    for (const id of ["chat", "new"]) {
      start(1); HD.go(id); if (!ph()) S.ov = 2; else if (id === "chat") S.sheet = "pan"; draw();
      expect(!outside(), `${id} 입력창이나 머리줄에 컴퓨터 버튼이 있음`);
      if (ph() && id === "new") { expect($$(`.log ${picker}`).length === 1, "휴대폰 새 대화에 실행할 컴퓨터가 없음"); continue; }
      const first = () => $$(ph() ? ":is(.sheet,.ovr.full-page) .list .rw" : ".ov0 .rw")[0];
      expect(first().matches(".hnw") && first().innerText.includes(ph() ? "로컬 · 집 Mac" : "로컬 · 이 Mac"), `${id} 오른쪽 목록 맨 위의 컴퓨터`);
      if (id === "new") { S.host = "seoul"; draw(); expect(first().innerText.includes("원격 · 서울 클라우드"), "원격 표시"); }
      first().click(); expect(S.sheet === "n_host", `${id} 컴퓨터 고르기가 안 열림`);
    }
    if (!ph()) for (const id of Object.keys(X).filter(k => !X[k].sh && !X[k].st && !k.startsWith("x_"))) { start(1); HD.view(id); draw(); const e = $$(S.setOpen ? ".config-ov .setpage > .head" : ".mid > .head")[0]; const n = e.querySelectorAll('button:not([aria-label$="화면으로"])').length; expect(n <= 3 && e.scrollWidth <= e.clientWidth + 1 && !outside(), `${id} 머리줄 버튼 ${n}개`); }
    start(1); HD.view("host"); draw();
    const rows = () => [...sheet().querySelectorAll(".rw")].map(e => e.innerText.replace(/\s+/g, " ").trim());
    expect(rows().slice(0, 3).join() === `${ph() ? "집 Mac" : "이 Mac"} 사용 중,서울 클라우드 연결됨,사무실 Mac Mini 끊김 다시 연결`, `목록 ${rows()}`);
    expect(sheet().innerText.includes("바꾸면 그 컴퓨터의 프로젝트와 대화가 보여요."), "바꾸면 생기는 일이 없음");
    click("다시 연결"); expect(rows()[2] === "사무실 Mac Mini 연결하는 중", `다시 연결 ${rows()[2]}`); svE("hm.mini.normal"); draw(); expect(rows()[2] === "사무실 Mac Mini 연결됨", "연결된 뒤");
    for (const [m, x] of [["boot-hold", "서울 클라우드 멈춰 있어요 다시 시작"], ["quarantine", "서울 클라우드 읽기만 돼요"], ["adopting", "서울 클라우드 옮기는 중이에요"]]) { svE(`hm.seoul.${m}`); draw(); expect(rows()[1] === x, `${m} ${rows()[1]}`); expect((sheet().querySelectorAll(".rw")[1].tagName === "BUTTON") === (m === "quarantine"), `${m} 줄을 누를 수 있는지`); }
    at = "지금 쓰는 컴퓨터"; svE("hm.seoul.normal"); S.at = "chat"; S.toast = ""; draw(); const mine = sheet().querySelector('.rw[aria-current="true"]'); expect(mine.tagName !== "BUTTON" && !mine.querySelector("button") && mine.innerText.includes("사용 중"), "지금 쓰는 컴퓨터를 누를 수 있음"); HD.hsw("mac"); draw(); expect(S.at === "chat" && !sheet() && !S.toast, "같은 컴퓨터를 골랐는데 옮겨 감"); HD.sheet("n_host"); draw();
    at = "연달아 다시 연결"; S.hm = { seoul: "offline", mini: "offline" }; HD.hrc("mini"); const first = rlt["hm/mini"]; HD.hrc("seoul"); expect(rlt["hm/mini"] === first && rlt["hm/seoul"] !== first && hmo("mini") === "connecting", "둘째 연결이 첫 연결의 시계를 지움"); S.hm = {}; at = "실행 컴퓨터";
    svE("hm.seoul.normal"); S.sheet = ""; S.setOpen = 0; S.at = "chat"; S.pan = ""; draw(); HD.sheet("n_host"); draw(); click("서울 클라우드");
    expect(S.host === "seoul" && S.at === "new" && !sheet(), "바꿔도 그 컴퓨터로 안 감");
    const drawer = on => { if (nrw()) { S.sheet = on ? "nav" : ""; draw(); } };
    if (!ph()) { drawer(1); expect(!$$(".side .cvs").length && $$(".side")[0].innerText.includes("아직 대화가 없어요"), "앞 컴퓨터의 대화가 남음"); drawer(0); }

    at = "앞 컴퓨터의 것"; const own = /운동 기록 앱|가게 정산|초대장|은행 연결|PR #482|운동 저장할 때|마을 이야기/;
    const clear = id => { const t = document.querySelector(".f").innerText; expect(!own.test(t), `${id}에 앞 컴퓨터의 ${t.match(own)?.[0]}`); };
    clear("new");
    for (const id of ["pj", "ask", "bell", "find", "old", "bots", "use", "work", "tool"]) { HD.go(id); draw(); clear(id); }
    if (ph()) { HD.tab("chat"); draw(); for (const k of ["pj", "ask", "chat"]) { $$(`.tabs [data-a="tab:${k}"]`)[0].click(); clear(k); expect(!$$(".tabs em").length, "확인 숫자가 남음"); } expect(S.at === "new" && $$(".mid > .head .ib")[0]?.getAttribute("aria-label") === "대화 목록", "대화 탭이 새 대화가 아님"); }
    else { HD.go("new"); draw(); HD.go("acct"); draw(); $$('.config-ov [data-a="setclose"]')[0].click(); expect(S.at === "new" && !S.setOpen, "설정 닫기가 앞 대화를 엶"); drawer(1); expect(!$$(".side .n1").length, "확인 숫자가 남음"); clear("chat"); drawer(0); }
    HD.go("bell"); HD.back(); draw(); expect(S.at === "new", "뒤로 가기가 앞 대화를 엶"); S.at = "chat"; S.job = "J05"; S.mo = 1; draw(); clear("빈 대화"); HD.go("new"); draw();
    const line = "저장할 때 앱이 죽는 원인 찾아 줘";
    const send = () => $$(".comp .sdb")[0];
    at = "새 대화"; type($$("#msg")[0], line);
    expect(send().disabled && strong() === "지금 로그인", `계정이 없는데 보낼 수 있음 ${strong()}`); HD.send(); draw(); expect(S.at === "new" && $$("#msg")[0].value === line, "계정 없이 보냄");
    const note = $$(".pgx > .note0")[0]; expect(box(note).bottom <= box($$(".comp")[0]).top && !note.matches(".bad") && note.innerText.includes("이 컴퓨터에 로그인된 AI 계정이 없어요"), "알림 자리나 글");
    if (ph()) expect(button("실행할 컴퓨터") && box(button("실행할 컴퓨터")).top > box(button("프로젝트")).top, "프로젝트 아래에 실행할 컴퓨터가 없음");
    click("지금 로그인"); expect(sheet().querySelector("h2").innerText === "어떤 AI에 로그인할까요?" && $$("[role=dialog]").length === 1 && !rows().some(x => x.startsWith("우리집 모델")), "모델이 자동인데 AI를 안 물음");
    type(sheet().querySelector('input[data-z="lg/name"]'), "업무용");
    click("Codex"); click("확인하고 로그인"); svE("lg.wait"); draw(); svE("lg.check"); draw(); svE("lg.ok"); draw(); expect(names().join() === "대화로 돌아가기", "돌아가는 버튼");
    click("대화로 돌아가기"); expect(document.activeElement.id === "msg" && $$("#msg")[0].value === line && S.at === "new" && !Object.values(S.said).flat().length, "글, 초점, 보내기");
    expect(!send().disabled && !$$(".pgx > .note0").length, "로그인했는데 잠겨 있음"); send().click(); expect(S.at === "chat" && Object.values(S.said).flat().length === 1, "보내지 못함");
    clear("보낸 대화"); expect($$("#log")[0].innerText.includes(line) && !srvs().length, "보낸 말이 안 보이거나 앞 컴퓨터의 서버가 남음");
    at = "보낸 대화의 결과"; const pans = () => { S.open.all = true; if (ph()) S.sheet = "pan"; else S.ov = 2; draw(); return $$('[data-a^="pan:"]').filter(e => e.dataset.a !== "pan:" && box(e).width); };
    const kinds2 = [...new Set(pans().map(e => e.dataset.a))]; expect(PK.every(k => kinds2.includes(`pan:${k}`)), `모두 보기에 빠진 줄 ${kinds2}`);
    const inside = k => { const e = $$(ph() ? ".ovr" : ".dock"); expect(S.pan === k && S.job === "@seoul" && e.length === 1 && e[0].querySelector(".list").innerText.trim() && !/fix\/save|WorkoutStore|62%|1,900원|고치기/.test(e[0].innerText), `${k}가 안 열리거나 비었거나 앞 컴퓨터의 값이 있음`); clear(k); HD.pan(""); draw(); };
    for (const a of kinds2) { pans().find(e => e.dataset.a === a).click(); inside(a.slice(4)); }
    for (const k of ["info", "flow"]) { HD.view(`x_${k}`); draw(); inside(k); }
    S.open = {}; S.ov = 1; S.sheet = ""; draw(); at = "새 대화"; HD.go("pj"); HD.tab("chat"); draw(); expect(S.at === "chat" && $$("#log")[0].innerText.includes(line), "보낸 대화로 못 돌아감"); HD.hsw("mac"); HD.tab("chat"); draw(); expect(S.job === "J05" && jj() === J.J05 && $$("#log")[0].innerText.trim().length > 50, "이 Mac의 대화가 안 돌아옴"); HD.hsw("seoul"); HD.tab("chat"); draw(); expect(S.at === "chat" && $$("#log")[0].innerText.includes(line), "보낸 대화가 사라짐");
    start(1); at = "우리집 모델"; S.host = "seoul"; HD.go("new"); Z.v["new//누구에게"] = "우리집 모델"; draw(); expect(send().disabled && !!$$(".pgx > .note0").length && !button("지금 로그인") && strong() === (ph() ? "컴퓨터 바꾸기" : "우리집 모델 연결"), `계정이 없는 우리집 모델 ${strong()}`); if (!ph()) { click("우리집 모델 연결"); type(sheet().querySelector('input[data-z="lg/name"]'), "집 서버"); click("연결하기"); expect(!sheet() && !send().disabled && document.activeElement.id === "msg", "우리집 모델을 연결해도 잠겨 있음"); }
    start(1); at = "계정 자세히에서 바꾸기"; S.ac = CX; HD.go("acct"); HD.ac1(CX); draw(); HD.hsw("seoul"); draw(); expect((S.setOpen ? S.setPage : S.at) === "acct" && !button("로그아웃") && !button("계정 삭제"), "계정이 없는 컴퓨터에 로그아웃이나 삭제가 남음");
    start(1); S.ac = CL; HD.go("acct"); HD.ac1(CL); HD.hsw("mini"); draw(); expect((S.setOpen ? S.setPage : S.at) === "acct1", "계정이 있는데 목록으로 나감");
    start(1); at = "이름에 표시 글자"; S.hl = [{ id: "h_x", n: '<i id="bad">', ic: "pc", m: "normal", ac: {} }]; HD.hsw("h_x"); draw(); for (const id of ["acct", "dev", "new"]) { HD.go(id); draw(); HD.sheet("n_host"); draw(); expect(!document.querySelector("#bad"), "컴퓨터 이름이 HTML로 들어감"); S.sheet = ""; }
    show("로그인 시간이 지났을 때"); const pick = document.querySelector("#rlx"); pick.value = ""; pick.dispatchEvent(new Event("change", { bubbles: true })); expect(S.host === "mac" && !S.lg && !S.sheet && S.at === "chat" && S.am === 1, "상황을 비워도 남은 것이 있음");
    start(0); at = "상황 카드"; S.tab = "st"; draw();
    const card = t => [...document.querySelectorAll(".sit")].find(e => e.querySelector("h3").innerText === t);
    expect(card("로그인이 자동으로 이어지지 않을 때").querySelector('input[data-z="lg/url"]') && !card("브라우저로 로그인할 때").querySelector("input"), "주소 붙여넣기 카드가 접혀 있음");
    for (const x of SIT.filter(x => x.k === "login")) expect(card(x.t).querySelector(".smp").innerText.trim() && !card(x.t).innerText.includes("로그인은 컴퓨터에서 해요."), `${x.t} 카드가 비었음`);
    for (const t of ["로그인된 AI 계정이 없는 컴퓨터를 골랐을 때", "읽기만 되는 컴퓨터에서 새 대화를 열 때"]) expect(card(t).querySelectorAll(".smp .b.p").length === 1, `${t} 카드의 강조`);
    S.tab = "job";
    start(1); S.host = "seoul"; HD.go("new"); Z.v["new//누구에게"] = "Claude"; draw(); expect($$(".pgx > .note0")[0].innerText.includes("로그인된 Claude 계정이 없어요"), "고른 AI의 이름"); click("지금 로그인"); expect(S.lg.p === CL && S.lg.st === "terms", "고른 AI로 바로 안 감");
    show("로그인된 AI 계정이 없는 컴퓨터를 골랐을 때", 0); if (ph()) expect(!strong() && send().disabled && $$(".pgx > .note0")[0].innerText.includes("로그인은 컴퓨터에서 해요."), "휴대폰 로그인을 껐는데 버튼이 있음");
    show("읽기만 되는 컴퓨터에서 새 대화를 열 때"); expect(!$$('.mid > .head [data-a="back"]').length, "눌러도 그대로인 뒤로 버튼이 있음"); expect(send().disabled && strong() === "컴퓨터 바꾸기", "읽기만 되는데 보낼 수 있음");

    if (!ph()) {
      start(1); HD.view("hadd_ex"); at = "컴퓨터 추가"; draw(); expect(!$$('[data-z="ha/key"]').length && $$('[data-z="ha/addr"]')[0].placeholder === "afdesk@100.64.0.12", "처음 칸"); click("더 정하기"); expect($$('[data-z="ha/key"]').length === 1 && $$('[data-z="ha/port"]')[0].placeholder === "4327", "더 정하기"); look();
      click("연결하기"); expect(!S.ha && S.toast.includes("먼저"), "빈 주소로 연결함"); type($$('[data-z="ha/addr"]')[0], "afdesk@100.64.0.33"); click("연결하기");
      expect($$(".sheet .flw li").map(e => e.innerText.trim()).join() === "컴퓨터 찾기,일회용 코드 받기,연결 열기,같은 서버인지 확인", "단계"); svE("ha.first"); draw(); expect(names().join() === "맞아요,취소" && !$$(".sheet .note0.bad").length && sheet().innerText.includes("SHA256:"), "처음 보는 컴퓨터"); click("맞아요"); expect(S.ha.st === "run" && S.ha.n === 1, "이어 가지 않음");
      svE("ha.ok"); draw(); expect(names().join() === "저장하고 바꾸기,저장만", "끝난 뒤 버튼"); click("저장만"); expect(S.host === "mac" && hls().length === 4 && !Z.v["ha/addr"], "저장만"); HD.sheet("n_host"); draw(); expect(rows()[3] === "100.64.0.33 연결됨", `추가한 컴퓨터 ${rows()[3]}`); look();
      show("새 컴퓨터와 연결됐을 때"); click("저장하고 바꾸기"); expect(S.host === "h_100_64_0_12", "저장하고 바꾸기");
      for (const [t, b] of [["컴퓨터의 지문이 바뀌었을 때", "닫기"], ["컴퓨터가 이 Mac의 키를 거부했을 때", "공개 키 복사,다시 시도"], ["추가할 컴퓨터가 응답하지 않을 때", "다시 시도,닫기"]]) { show(t); expect(names().join() === b && $$(".sheet .note0.bad").length === 1, `${names()}`); }
      show("컴퓨터의 지문이 바뀌었을 때"); expect(sheet().querySelectorAll("button").length === 2 && [...sheet().querySelectorAll("button")].every(e => ["닫기"].includes(e.innerText.trim() || e.getAttribute("aria-label"))), "지문이 바뀌었는데 이어 갈 버튼이 있음");
      start(1); HD.view("hadd_new"); at = "새 클라우드"; draw(); expect(names().join() === "PM에게 맡기기,안내 보기" && sheet().innerText.includes("만들기 전에 비용을 알려 드리고 한 번 더 물어요."), "GCP"); for (const [t, pay] of [["AWS", true], ["Linux 미니서버", false]]) { click(t); expect(names().join() === "안내 보기" && sheet().innerText.includes("클라우드 계정과 결제") === pay, t); look(); }
      click("GCP"); click("PM에게 맡기기"); expect($$("#msg")[0].value.includes("비용을 먼저 알려 줘") && !Object.values(S.said).flat().length, "맡기기 전에 보내짐");
    }

    const caught = (t, css) => { show(t); const e = document.head.appendChild(document.createElement("style")); e.textContent = css; count += 1; if (!faults().length) bad.push(`일부러 깨기를 못 잡음 ${css}`); e.remove(); };
    caught("기기 코드로 로그인할 때", ".sheet .b.p{background:#3d8bff!important}");
    caught("기기 코드로 로그인할 때", ".sheet .nums b{white-space:nowrap;width:40px;overflow:hidden}");
    caught("브라우저로 로그인할 때", ".sheet .acts .b{min-height:20px!important;height:20px!important}");
    caught("브라우저로 로그인할 때", ".sheet .list{margin-right:-600px!important}.sheet .list>*{width:1600px!important}");
    caught("AI 계정이 연결됐을 때", ".sheet .note0 b{color:#3d8bff!important}");
    show("기기 코드로 로그인할 때"); sheet().querySelector(".acts").insertAdjacentHTML("beforeend", '<button class="b p" data-a="close">하나 더</button>'); count += 1; if (!faults().some(x => x.startsWith("강조 버튼"))) bad.push("강조 버튼 둘을 못 잡음");
    clearTimeout(tm); for (const k in rlt) clearTimeout(rlt[k]);
    return { bad: [...new Set(bad)], count };
  }, [device, light, gray.toString(), measure.toString()]);
  await page.close();
  assert.deepEqual(errors, []);
  assert.deepEqual(result.bad, [], `${device} ${width}x${height} ${light ? "라이트" : "다크"}`);
  return result.count;
};

const remoteLive = async () => {
  const errors = [];
  const page = await open(errors);
  await page.evaluate(() => { reset(); S.dev = "Mac"; S.tab = "job"; S.host = "seoul"; HD.go("new"); draw(); });
  await page.fill("#msg", "쓰던 글");
  await page.locator(".f").getByRole("button", { name: "지금 로그인" }).last().click();
  await page.fill('.f [role=dialog] input[data-z="lg/name"]', "업무용");
  for (const name of ["Claude", "확인하고 로그인", "브라우저에서 로그인", "대화로 돌아가기"]) await page.locator(".f").getByRole("button", { name }).last().click();
  assert.deepEqual(await page.evaluate(() => [document.activeElement.id, document.querySelector("#msg").value, S.at, acn("seoul", CL)]), ["msg", "쓰던 글", "new", 1]);
  await page.evaluate(() => { HD.sheet("n_hadd_ex"); draw(); });
  await page.fill('[data-z="ha/addr"]', "afdesk@100.64.0.33");
  for (const name of ["연결하기", "맞아요", "저장하고 바꾸기"]) await page.locator(".f [role=dialog]").getByRole("button", { name }).click();
  assert.equal(await page.evaluate(() => S.host), "h_100_64_0_33");
  await page.close();
  assert.deepEqual(errors, []);
};

const suggestions = async () => {
  const errors = [];
  const page = await open(errors);
  const show = device => page.evaluate(d => { HD.sxgo(SIT.findIndex(x => x.sg)); S.dev = d; draw(); }, device);
  const value = () => page.inputValue("#msg");
  await show("Mac");
  const first = await page.innerText(".gh");
  assert.equal(await page.locator(".ghn, .ghk").count(), 0);
  await page.focus("#msg");
  await page.keyboard.press("Enter");
  assert.equal(await value(), "");
  await page.keyboard.press("Space");
  assert.equal(await value(), " ");
  await page.keyboard.press("Backspace");
  await page.keyboard.press("Tab");
  assert.equal(await value(), first);
  assert.equal(await page.evaluate(() => S.said[S.job]?.length || 0), 0);
  await page.keyboard.press("Tab");
  assert.notEqual(await page.evaluate(() => document.activeElement.id), "msg");
  await page.evaluate(() => { reset(); S.dev = "Mac"; S.tab = "job"; S.cd = "off"; draw(); });
  await page.fill("#msg", "나중에 보낼 말");
  await page.keyboard.press("Enter");
  assert.equal(await value(), "나중에 보낼 말");
  for (const job of ["J05", "J06", "J16"]) {
    await page.evaluate(j => { reset(); S.dev = "Mac"; S.tab = "job"; S.job = j; S.mo = 0; S.cd = ""; draw(); }, job);
    assert.equal(await page.locator(".gh").count(), 0);
    assert.equal(await page.locator('.comp [aria-label="멈추기"]').count(), 1);
  }
  await page.reload();
  await show("Mac");
  await page.click(".gh");
  assert.equal(await value(), first);
  await page.reload();
  await show("Mac");
  await page.focus("#msg");
  await page.keyboard.press("Escape");
  assert.equal(await page.locator(".gh").count(), 0);
  for (const device of ["iPhone", "Android", "모바일 웹"]) {
    await page.reload();
    await show(device);
    assert.equal(await page.locator(".ghn, .ghk").count(), 0);
    const box = await page.locator(".gh").boundingBox();
    assert.ok(box.width >= 44 && box.height >= 44);
    await page.click(".gh");
    assert.equal(await value(), first);
  }
  await page.close();
  assert.deepEqual(errors, []);
};

const composerViews = [["Mac", 1440], ["Mac", 1180], ["Mac", 900], ["Mac", 680], ["웹", 1920], ["웹", 768], ["웹", 480], ["웹", 390], ["웹", 360], ["웹", 320], ["iPhone", 1440], ["Android", 1440], ["모바일 웹", 1440], ["웹", 844, 390], ["웹", 667, 375], ["웹", 568, 320]];
const composer = async ([device, width, height, light]) => {
  const errors = [];
  const page = await open(errors, width);
  if (height) await page.setViewportSize({ width, height });
  const { out, count } = await page.evaluate(([d, l, w]) => {
    const out = [];
    let count = 0;
    const box = e => e.getBoundingClientRect();
    const $$ = q => [...document.querySelectorAll(q)];
    const start = f => { reset(); S.dev = d; S.light = l; S.tab = "job"; f(); S.dev = d; draw(); count += 1; };
    const say = (where, text) => out.push(`${d} ${w} ${l} ${where}: ${text}`);
    const show = (where, f) => {
      start(f);
      const comp = document.querySelector(".comp"), text = comp.querySelector("textarea"), r = box(comp);
      const skin = () => { const s = getComputedStyle(comp); return [s.borderTopWidth, s.outlineStyle, s.outlineWidth, s.outlineOffset, s.boxShadow, s.backgroundColor].join(" "); };
      const rest = skin(); text.focus();
      if (rest !== skin() || !rest.startsWith("0px solid 1px -1px none") || getComputedStyle(text).outlineStyle !== "none") say(where, `공통 입력창 바깥선 불일치 ${rest} / ${skin()}`);
      if (/읽기 전용|제한 적용|보기만|전체 허용/.test(comp.innerText) || comp.querySelector('[data-a="sheet:n_host"], .shd')) say(where, "권한이나 컴퓨터가 입력창에 있음");
      for (const e of comp.querySelectorAll(".bar > button")) { const q = box(e); if (q.width && (q.left < r.left || q.right > r.right || q.bottom > r.bottom)) say(where, `버튼이 밖으로 나감 ${e.className}`); }
      if (comp.scrollWidth > comp.clientWidth) say(where, "옆으로 넘침");
      const low = text.offsetHeight; text.value = "줄\n".repeat(40); const high = text.offsetHeight; text.value = "";
      if (high <= low || high > (ph() ? 132 : 200)) say(where, `늘어난 높이 ${low} ${high}`);
      const names = $$(".side, .tabs, .mid > .head").flatMap(root => [root, ...root.querySelectorAll("*")]).flatMap(e => [e.innerText, e.getAttribute("aria-label"), e.getAttribute("title")]);
      if (names.some(x => /^홈(으로|\s|$)/.test((x || "").trim()))) say(where, "목록이나 머리줄에 홈이 있음");
      const ground = getComputedStyle(document.querySelector(".mid")).backgroundColor;
      for (const e of $$(".comp, .foot .ask, .log .note0, .log .tl0, .ov0, .pip")) if (box(e).width && getComputedStyle(e).backgroundColor === ground) say(where, `바탕과 면이 같음 ${e.className}`);
    };
    const strip = where => {
      const row = document.querySelector(".foot .ats, .pgx .ats"), text = document.querySelector(".comp textarea"), bar = document.querySelector(".comp .bar");
      const r = row && box(row);
      if (!r || !r.width || row.childElementCount !== 4 || r.height < 28 || r.height > 48) return say(where, `붙인 파일이 한 줄이 아님 ${r?.height}`);
      if (r.bottom > box(text).top || r.bottom > box(bar).top) say(where, "붙인 파일이 글이나 버튼과 겹침");
      if (w < 600 && row.scrollWidth <= row.clientWidth) say(where, "넘친 파일을 옆으로 밀 수 없음");
      if (document.querySelector(".log").clientHeight < 40) say(where, "대화가 보이지 않음");
    };
    const asks = (where, f) => {
      start(() => { S.job = "J05"; S.mo = 1; f(); });
      const card = document.querySelector(".foot .ask"), frame = box(document.querySelector(".f"));
      if (!card) return say(where, "묻는 카드가 없음");
      const lines = [...card.querySelectorAll(".kv dd")].map(box), actsRect = box(card.querySelector(".acts")), r = box(card);
      if (lines.length !== 3) say(where, `근거 줄 ${lines.length}개`);
      else if (lines.at(-1).bottom > actsRect.top) say(where, `버튼이 글을 덮음 ${lines.at(-1).bottom} ${actsRect.top}`);
      if (box(card.querySelector("h2")).top < r.top || r.top < box(document.querySelector(".mid > .head")).bottom || actsRect.bottom > r.bottom + 1 || box(document.querySelector(".comp")).bottom > frame.bottom) say(where, "카드나 입력창이 잘림");
    };
    show("새 대화", () => HD.go("new"));
    show("답하는 중", () => { S.mo = 0; });
    show("파일 붙임", () => HD.sxgo(SIT.findIndex(x => x.att)));
    strip("파일 붙임");
    show("묻는 카드", () => { S.job = "J05"; S.mo = 1; });
    const j17 = () => { S.job = "J17"; S.mo = 1; };
    if (ph()) asks(land() ? "가로 보낼 글이 있는 묻는 카드" : "보낼 글이 있는 묻는 카드", j17);
    asks("묻는 카드", () => {});
    asks("자원 부족과 묻는 카드", () => { S.hk = "cpu"; });
    if (ph() && innerWidth > 700 && innerHeight >= 480) {
      show("가로 파일 붙임", () => { HD.sxgo(SIT.findIndex(x => x.att)); S.ls = 1; });
      strip("가로 파일 붙임");
      asks("가로 묻는 카드", () => { S.ls = 1; });
      asks("가로 보낼 글이 있는 묻는 카드", () => { j17(); S.ls = 1; });
      asks("가로 자원 부족과 묻는 카드", () => { S.ls = 1; S.hk = "cpu"; });
      asks("가로 실행 화면과 묻는 카드", () => { HD.sxgo(SIT.findIndex(x => x.mr)); S.sx = null; S.job = "J05"; S.mo = 1; S.ls = 1; S.hk = "cpu"; });
      const guard = document.head.appendChild(document.createElement("style"));
      guard.textContent = ".phone.ls .foot .ask{max-height:128px!important}";
      const before = out.length;
      asks("일부러 깨기", () => { S.ls = 1; });
      if (out.length === before) say("일부러 깨기", "가려진 근거 줄을 못 찾음");
      out.length = before;
      guard.textContent = ".phone.ls .foot .ask > .pv{order:0!important}";
      asks("일부러 깨기", () => { j17(); S.ls = 1; });
      if (out.length === before) say("일부러 깨기", "가려진 근거 줄을 못 찾음");
      out.length = before;
      guard.remove();
    }
    S.tab = "gal"; draw();
    for (const [part, state] of [["input", 4], ["input", 5], ["msg", 5]]) {
      const sample = "#pc-" + part;
      document.querySelector(sample + ' [data-a="st:' + part + ':' + state + '"]').click();
      const frame = document.querySelector(sample + ' [data-part="input"]');
      const style = getComputedStyle(frame);
      if (style.outlineStyle !== "solid" || style.outlineWidth !== "1px" || style.outlineOffset !== "-1px"
        || frame.dataset.theme !== (l ? "light" : "dark") || frame.querySelector("textarea").value !== "실제 기기에서도 실행해 봐"
        || frame.querySelector(".send").disabled !== (state === 5)) say(part + " " + state, "전송 실패 또는 연결 끊김 표시 오류");
    }
    for (const e of $$(".smp .comp")) if (getComputedStyle(e).boxShadow !== "none") say("부품", "입력창에 그림자가 있음");
    return { out, count };
  }, [device, light, width]);
  await page.close();
  assert.deepEqual(errors, []);
  assert.deepEqual(out, []);
  return count;
};

const modelViews = [["Mac", 1440, 960], ["Mac", 1100, 960], ["Mac", 900, 700], ["웹", 768, 960], ["웹", 600, 700], ["웹", 390, 844], ["웹", 320, 568], ["웹", 844, 390], ["웹", 568, 320], ["iPhone", 1440, 960], ["Android", 1440, 960], ["모바일 웹", 1440, 960]];
const models = async ([device, width, height, light]) => {
  const errors = [];
  const page = await open(errors, width);
  await page.setViewportSize({ width, height });
  const { out, count } = await page.evaluate(([d, l, w, h, source]) => {
    const measured = eval(`(${source})`);
    const out = [];
    let count = 0, at = "";
    const $ = q => document.querySelector(q), $$ = q => [...document.querySelectorAll(q)], box = e => e.getBoundingClientRect();
    const expect = (ok, text) => { count += 1; if (!ok) out.push(`${d} ${w}x${h} ${l} ${at}: ${text}`); };
    const tap = q => { const e = typeof q === "string" ? $(q) : q; if (!e || e.disabled) return expect(false, `누를 수 없음 ${q}`); e.click(); };
    const texts = q => $$(q).map(e => e.innerText.trim());
    const start = (f = () => {}) => { reset(); S.dev = d; S.light = l; S.tab = "job"; S.job = "J05"; S.mo = 1; f(); draw(); };
    const fits = where => {
      at = where;
      const sheet = $(".sheet.mdk"), r = box(sheet), f = box($(".f"));
      expect($$("[role=dialog]").length === 1, "창이 하나가 아님");
      expect(r.left >= f.left - 1 && r.right <= f.right + 1 && r.top >= f.top - 1 && r.bottom <= f.bottom + 1, `화면 밖 ${Math.round(r.left)} ${Math.round(r.top)} ${Math.round(r.right)} ${Math.round(r.bottom)}`);
      expect(sheet.scrollWidth <= sheet.clientWidth, "옆으로 넘침");
      const found = measured();
      for (const kind of ["con", "hit", "cut"]) expect(!found[kind].length, `${kind} ${JSON.stringify(found[kind].slice(0, 3))}`);
    };
    const order = ["읽기 전용", "먼저 묻기", "자동", "전체 허용"];
    const permission = n => { if (ph()) tap('[data-a="mdo:perm"]'); tap(`.mdk [data-a="mdp:${n}"]`); };
    for (const where of ["새 대화", "시작한 대화"]) {
      start(() => { if (where === "새 대화") HD.go("new"); });
      tap(".comp .to"); fits(where);
      const rail = $(".mdn"), list = $(".mdl");
      expect(rail.firstElementChild.getAttribute("aria-label") === "즐겨찾기" && rail.childElementCount >= 5, "AI 줄");
      expect(box(rail).right <= box(list).left + 1, "AI 줄이 목록 왼쪽이 아님");
      expect($$(".mdl [aria-checked=true]").length === 1 && $(".mdr.on .mdd")?.innerText === "기본" && !!$(".mdr.on > .ib"), "고른 줄의 기본과 별");
      const search = $(".mdk [data-z=mdq]");
      if (ph()) {
        expect($(".shh h2")?.innerText === "모델 선택" && !$(".shh [aria-label='뒤로']") && !!$(".shh [aria-label='닫기']") && box($(".mdh")).bottom <= box(list).top + 1, "모델 선택 머리줄과 모델 찾기 자리");
        expect($(".mdo h3").innerText === "옵션" && texts(".mdo .rw b").join() === "생각하는 정도,실행 권한,받는 이", "옵션 카드");
        expect(land() ? box($(".mdo")).left >= box(list).right : box($(".mdo")).top >= box(list).bottom - 1, "옵션 카드 자리");
        expect(box(list).height >= 96, `모델 목록 높이 ${box(list).height}`);
        tap('[data-a="mdo:perm"]'); fits(`${where} 실행 권한`);
        expect($$(".mdk [role=radio] > span").map(e => e.firstChild.data).join() === order.join(), "실행 권한 넷");
        tap('[data-a="mdo:"]'); tap('[data-a="mdo:think"]'); fits(`${where} 생각하는 정도`);
        expect(texts(".mdk [role=radio]").join() === "짧게,보통,깊게", "생각하는 정도 셋");
        tap('[data-a="mdt:2"]');
      } else {
        const [a, b, c, f] = [rail, $(".mdm"), $(".mdt"), $(".mdf")].map(box);
        expect(a.right <= b.left + 1 && b.right <= c.left + 1 && Math.abs(a.top - c.top) < 1 && f.top >= Math.max(a.bottom, b.bottom, c.bottom), "세 칸과 아래 줄");
        expect(texts(".mdt [role=radio]").join() === "짧게,보통,깊게" && texts(".mdf [role=radio]").join() === order.join() && $(".mdf").innerText.includes("받는 이"), "아래 줄과 생각하는 정도");
        tap('[data-a="mdt:2"]');
      }
      expect(S.sheet === "model" && $(".comp .to").getAttribute("aria-label").includes("깊게"), "생각하는 정도가 입력창에 없음");
      const type = text => { const e = $(".mdk [data-z=mdq]"); e.value = text; e.dispatchEvent(new Event("input", { bubbles: true })); };
      expect(!!search, "모델 찾기 칸 없음");
      type("helium"); expect(texts(".mdl .tx b").join() === "Gemini 4 Helium", "찾은 모델");
      type("없는 이름"); expect($(".mdl").innerText.includes("맞는 모델이 없어요"), "찾은 것이 없을 때");
      type("helium"); tap(".mdl [role=radio]");
      expect($(".comp .to").innerText.replace(/\s+/g, " ").includes("Gemini 4 Helium · 깊게") || !box($(".comp .tn")).width, "고른 모델이 입력창에 없음");
      tap('.mdn [data-a="mds:fav"]'); fits(`${where} 즐겨찾기`);
      const stars = $$(".mdl .ib").length; tap(".mdl .ib"); expect($$(".mdl .ib").length === stars - 1, "별을 풀어도 남음");
      expect(!$(".comp .shd"), "전체 허용이 아닌데 방패가 있음");
      for (const [n, name] of order.entries()) { permission(n); expect(!!$(".comp .shd") === (name === "전체 허용") && !$(".comp").innerText.includes(name + "\n"), `${name} 방패`); }
      expect(box($(".comp .shd")).width === 16, "방패가 보이지 않음");
      tap('[data-a="close"]'); expect(!S.sheet && !!$(".comp .shd"), "닫은 뒤 방패");
      if (where === "새 대화") {
        const label = $(".comp .to").getAttribute("aria-label");
        $("#msg").value = "시작"; HD.send(); draw();
        expect($(".foot .to").getAttribute("aria-label") === label, "새 대화에서 고른 값이 이어지지 않음");
      }
      tap(".comp .to"); permission(0); tap('.mdn [data-a="mds:own"]');
      expect($$(".mdl [role=radio]").every(e => e.disabled) && $(".mdl").innerText.includes("읽기 전용인 동안"), "읽기 전용인데 우리집 모델을 고름");
      fits(`${where} 잠긴 모델`);
      permission(1); tap('.mdn [data-a="mds:own"]'); tap('[data-a="mdl:own:1"]'); if (ph()) tap('[data-a="mdo:perm"]');
      expect($('.mdk [data-a="mdp:0"]').disabled && $(".mdk").innerText.includes("우리집 모델은 읽기 전용을 못 해요"), "못 하는 권한의 이유"); fits(`${where} 잠긴 권한`);
      at = where; HD.close(); draw(); HD.sheet("to"); draw(); expect(!!$('.shh [data-a="sheet:model"]'), "받는 이에서 돌아갈 수 없음");
    }
    at = "설정 상한"; start(() => { Z.v["safe//가장 높은 권한"] = "자동"; Z.v["mdp/J05"] = "전체 허용"; });
    expect(!$(".comp .shd") && mdQ("J05") === "자동", "상한보다 높은 권한이 남음");
    tap(".comp .to"); if (ph()) tap('[data-a="mdo:perm"]'); expect($('.mdk [data-a="mdp:3"]').disabled && $(".mdk").innerText.includes("설정에서 자동까지만"), "상한의 이유");
    at = "사이드 챗"; start(() => HD.view("x_side")); const main = $(".foot .to")?.getAttribute("aria-label");
    tap(".sdi .to"); fits("사이드 챗"); permission(3);
    expect(!$(".mdk").innerText.includes("받는 이"), "사이드 챗에 받는 이가 있음"); tap('[data-a="close"]');
    expect(!!$(".sdi .shd") && $(".foot .to")?.getAttribute("aria-label") === main, "사이드 챗과 본 대화가 섞임");
    at = "더 보기"; start(() => { Z.v["mdp/J05"] = "전체 허용"; HD.sheet("n_c_more"); }); expect($('[data-a="sheet:n_c_perm"]').innerText.includes("전체 허용"), "더 보기의 값이 다름");
    tap('[data-a="sheet:n_c_perm"]'); expect($$("[role=radio]").length === 4, "더 보기의 실행 권한"); tap('[data-a="mdp:1"]'); expect(!S.sheet && !$(".comp .shd"), "더 보기에서 바꾼 값");
    at = "새 대화의 권한"; start(() => { Z.v["safe//새 대화의 권한"] = "전체 허용"; });
    expect(mdQ("J05") === "먼저 묻기" && mdQ("side") === "먼저 묻기" && !$(".comp .shd"), "열린 대화의 권한까지 바뀜");
    HD.go("new"); draw(); expect(mdQ("new") === "전체 허용" && !!$(".comp .shd"), "새 대화가 설정을 따르지 않음");
    $("#msg").value = "시작"; HD.send(); draw();
    expect(["mdl/", "mdt/", "mdp/"].every(k => k + S.job in Z.v && !(k + "new" in Z.v)), "보낸 뒤 세 값이 남지 않음");
    Z.v["safe//새 대화의 권한"] = "읽기 전용"; draw(); expect(mdQ(S.job) === "전체 허용", "보낸 대화가 나중에 바꾼 설정을 따라감");
    at = "보낸 뒤의 누구에게"; start(() => { HD.go("new"); HD.sheet("model"); HD.mdl(CX, 1); HD.close(); });
    $("#msg").value = "시작"; HD.send(); draw(); expect(mdC(S.job).p === CX && !("new//누구에게" in Z.v), "보낸 뒤 누구에게가 남음");
    HD.go("new"); draw(); expect(mdC("new").p === CL && !lgp0(), "다음 새 대화가 앞에서 고른 AI로 시작함");
    HD.mdl(CX, 1); HD.go("chat"); S.hm = { mini: "normal" }; HD.hsw("mini"); draw(); expect(S.at === "new" && !lgp0() && mdC("new").p === CL && !$(".comp .sdb").disabled, "떠난 새 대화의 AI가 바꾼 컴퓨터를 잠금");
    HD.mdl(CX, 1); HD.hsw("mac"); draw(); expect(lgp0() === CX, "쓰던 새 대화에서 고른 AI가 사라짐");
    at = "원격에서 보낸 AI"; start(() => { S.host = "mini"; S.hm = { mini: "normal" }; S.lga = { ["mini/" + CX]: 1 }; HD.go("new"); HD.zv("new//누구에게", "Codex"); });
    $("#msg").value = "시작"; HD.send(); draw(); expect(S.job === "@mini" && jj().w === CX && mdC(S.job).p === CX && !lgp0(), "원격 대화의 AI가 바뀜");
    at = "로그인 잠금"; start(() => { S.host = "mini"; S.hm = { mini: "normal" }; HD.go("new"); });
    const locked = () => $(".comp .sdb").disabled;
    expect(!locked() && mdC("new").p === CL, "로그인된 AI인데 잠김");
    HD.sheet("model"); HD.mdl(CX, 1); HD.close(); draw();
    expect(locked() && $(".note0").innerText.includes("Codex") && lgp0() === CX, "고른 모델의 AI로 잠그지 않음");
    HD.zv("new+", 1); draw(); expect($$(".fr2").some(e => e.innerText.includes("누구에게") && e.innerText.includes("Codex")), "누구에게 줄이 고른 모델과 다름");
    HD.sheet("model"); HD.mdl(CL, 1); HD.close(); draw(); expect(!locked(), "로그인된 AI로 바꿔도 잠김");
    tap($$(".fr2").find(e => e.innerText.includes("누구에게"))); tap($$(".sheet [role=radio]").find(e => e.innerText.trim() === "Codex"));
    expect(locked() && mdC("new").p === CX, "누구에게를 바꿔도 모델이 그대로");
    HD.sheet("model"); HD.mdl("auto", 0); HD.close(); draw(); expect(!locked(), "AI도 자동인데 잠김");
    at = "첫 작업"; start(() => { HD.view("st_pj"); HD.sheet("model"); HD.mdl(CX, 1); HD.mdt(2); HD.mdp(2); HD.close(); });
    $("#msg").value = "시작"; HD.send(); draw();
    expect(S.at === "chat" && mdC(S.job).p === CX && mdT(S.job) === "깊게" && mdQ(S.job) === "자동" && !("mdl/new" in Z.v), "첫 작업에서 고른 값이 이어지지 않음");
    at = "그냥 이야기하기"; start(() => { HD.view("st_pj"); HD.sheet("model"); HD.mdl(CX, 1); HD.mdt(2); HD.mdp(3); HD.close(); });
    tap($$('[data-a="go:chat"]').find(e => e.innerText.includes("그냥 이야기하기")));
    expect(S.at === "chat" && mdC(S.job).p === CX && mdC(S.job).n === 1 && mdT(S.job) === "깊게" && mdQ(S.job) === "전체 허용" && !!$(".comp .shd"), "그냥 이야기하기로 연 대화에 고른 값이 없음");
    expect(!["mdl/new", "mdt/new", "mdp/new", "new//누구에게"].some(k => k in Z.v), "옮긴 값이 새 대화에 남음");
    at = "보내지 않고 돌아감"; start(() => { HD.go("new"); HD.mdl(CX, 1); HD.go("chat"); }); expect(mdC("J05").p === CL && mdC("new").p === CX, "보내지 않은 값이 하던 대화로 옮겨짐");
    at = "속도"; start(() => { HD.sheet("model"); });
    const spd = (k = "J05") => mdC(k).speed;
    expect(!$(".mdk").innerText.includes("속도") && spd() === "standard" && !S.speeds.J05 && !$(".comp .to").getAttribute("aria-label").includes("빠름") && !$(".comp .to").getAttribute("aria-label").includes("초고속"), "serviceTiers 없는 모델에 속도 섹션이 보임");
    const openSpeed = () => { if (ph()) tap('[data-a="mdo:speed"]'); };
    const closeSpeed = () => { if (ph()) tap('[data-a="mdo:"]'); };
    const speedLabels = () => $$((ph() ? ".mdk" : ".mdt fieldset:nth-child(2)") + " [role=radio] > span").map(e => e.firstChild.data).join();
    const speedValue = () => ph() ? $$(".mdo .rw").find(e => e.querySelector("b")?.innerText === "속도")?.querySelector("em")?.innerText : undefined;
    tap('.mdn [data-a="mds:codex"]'); tap('[data-a="mdl:codex:1"]');
    fits("Codex fast 전용 모델");
    if (ph()) {
      expect(texts(".mdo .rw b").join() === "생각하는 정도,속도,실행 권한,받는 이", "휴대폰 속도 줄 자리");
      openSpeed(); fits("속도 선택 시트");
      expect($(".shh h2")?.innerText === "속도", "속도 시트 제목");
    } else {
      const sets = $$(".mdt fieldset");
      expect(sets.length === 2 && sets[0].querySelector("legend")?.innerText === "생각하는 정도" && sets[1].querySelector("legend")?.innerText === "속도", "데스크톱 속도 섹션 자리");
    }
    expect(speedLabels() === "보통,빠름", "Codex fast 전용 속도 선택지 둘");
    expect($('.mdk [data-a="mdsp:fast"] small')?.innerText === "2배 속도 · 사용량 증가", "Codex 빠름 보조 문구");
    tap('[data-a="mdsp:fast"]');
    expect(S.sheet === "model" && !S.mdo && spd() === "fast" && $(".comp .to").getAttribute("aria-label").includes("GPT-6.3 Astra · 보통 · 빠름"), "빠름 선택 후 상태와 입력창");
    if (ph()) expect(speedValue() === "빠름", "옵션 카드 속도 표시");
    else expect(!box($(".comp .tn")).width || $(".comp .tn i")?.innerText === "GPT-6.3 Astra · 보통 · 빠름", "데스크톱 빠름 입력창 문구");
    tap('[data-a="close"]'); tap(".comp .to");
    expect(spd() === "fast" && (ph() ? speedValue() === "빠름" : $('.mdt [data-a="mdsp:fast"]')?.getAttribute("aria-checked") === "true"), "다시 열어도 빠름이 유지됨");
    tap('[data-a="mdl:codex:2"]');
    fits("Codex ultrafast 지원 모델");
    expect(spd() === "fast" && $(".comp .to").getAttribute("aria-label").includes("GPT-6.2 Sol · 보통 · 빠름"), "fast 지원 모델 간 전환 시 fast 유지");
    openSpeed();
    expect(speedLabels() === "보통,빠름,초고속", "GPT-6.2 Sol 속도 선택지 셋");
    expect($('.mdk [data-a="mdsp:fast"] small')?.innerText === "2배 속도 · 사용량 증가" && $('.mdk [data-a="mdsp:ultrafast"] small')?.innerText === "가장 빠른 응답", "GPT-6.2 Sol 속도 보조 문구");
    tap('[data-a="mdsp:ultrafast"]');
    expect(spd() === "ultrafast" && $(".comp .to").getAttribute("aria-label").includes("GPT-6.2 Sol · 보통 · 초고속"), "초고속 선택 후 상태와 입력창");
    if (ph()) expect(speedValue() === "초고속", "옵션 카드 초고속 표시");
    else expect(!box($(".comp .tn")).width || $(".comp .tn i")?.innerText === "GPT-6.2 Sol · 보통 · 초고속", "데스크톱 초고속 입력창 문구");
    tap('[data-a="close"]'); tap(".comp .to");
    expect(spd() === "ultrafast" && (ph() ? speedValue() === "초고속" : $('.mdt [data-a="mdsp:ultrafast"]')?.getAttribute("aria-checked") === "true"), "다시 열어도 초고속 유지");
    tap('[data-a="mdl:codex:1"]');
    expect(spd() === "standard" && !S.speeds.J05 && !$(".comp .to").getAttribute("aria-label").includes("초고속") && !$(".comp .to").getAttribute("aria-label").includes("빠름"), "ultrafast에서 fast 전용 모델로 바꾸면 속도 초기화");
    openSpeed(); tap('[data-a="mdsp:fast"]');
    tap('.mdn [data-a="mds:claude"]'); tap('[data-a="mdl:claude:3"]');
    fits("Claude fast 지원 모델");
    expect(spd() === "fast" && $(".comp .to").getAttribute("aria-label").includes("Opus 5.5 · 보통 · 빠름"), "Claude Opus 5.5 fast 지원");
    openSpeed();
    expect(speedLabels() === "보통,빠름" && $('.mdk [data-a="mdsp:fast"] small')?.innerText === "빠른 응답 · 사용량 증가", "Claude 빠름 보조 문구");
    closeSpeed();
    tap('[data-a="mdl:claude:4"]');
    expect(spd() === "fast" && $(".mdk").innerText.includes("속도") && $(".comp .to").getAttribute("aria-label").includes("Fable 5.2 · 보통 · 빠름"), "Claude Fable 5.2 fast 지원");
    tap('[data-a="mdl:claude:1"]');
    expect(spd() === "standard" && !S.speeds.J05 && !$(".mdk").innerText.includes("속도") && !$(".comp .to").getAttribute("aria-label").includes("빠름"), "같은 Claude라도 Opus 5.6은 속도 숨김 및 초기화");
    tap('[data-a="mdl:claude:2"]');
    expect(spd() === "standard" && !$(".mdk").innerText.includes("속도"), "같은 Claude라도 Sonnet 5.6은 속도 숨김");
    tap('[data-a="mdl:claude:3"]'); openSpeed(); tap('[data-a="mdsp:fast"]');
    expect(spd() === "fast", "Claude Opus 5.5 fast 재선택");
    tap('.mdn [data-a="mds:agy"]'); tap('[data-a="mdl:agy:1"]');
    expect(spd() === "standard" && !S.speeds.J05 && !$(".mdk").innerText.includes("속도") && !$(".comp .to").getAttribute("aria-label").includes("빠름"), "Antigravity Neon은 속도 숨김 및 초기화");
    tap('[data-a="mdl:agy:2"]');
    expect(spd() === "standard" && !$(".mdk").innerText.includes("속도"), "Antigravity Helium은 속도 숨김");
    if (ph()) {
      at = "속도 .sub 가드";
      tap('.mdn [data-a="mds:codex"]'); tap('[data-a="mdl:codex:1"]'); openSpeed();
      expect($(".sheet.mdk").classList.contains("sub"), "지원 모델의 속도 하위 시트에 .sub 없음");
      HD.mdl(CL, 1); draw();
      expect(!$(".sheet.mdk").classList.contains("sub") && !!$(".mdo"), "미지원 모델로 바뀐 뒤에도 .sub 클래스가 남음");
    }
    at = "대화별 속도 격리"; start(() => { HD.sheet("model"); });
    tap('.mdn [data-a="mds:codex"]'); tap('[data-a="mdl:codex:2"]'); openSpeed(); tap('[data-a="mdsp:ultrafast"]'); tap('[data-a="close"]');
    expect(S.speeds.J05 === "ultrafast" && spd("J05") === "ultrafast", "본 대화 초고속 설정");
    HD.view("x_side"); draw();
    tap(".sdi .to");
    expect(spd("side") === "standard" && !$(".mdk").innerText.includes("속도"), "사이드 챗이 본 대화 속도를 물려받음");
    tap('.mdn [data-a="mds:codex"]'); tap('[data-a="mdl:codex:1"]');
    expect(S.speeds.J05 === "ultrafast" && spd("J05") === "ultrafast" && spd("side") === "standard", "사이드 챗에서 fast 전용 모델 선택 시 본 대화 초고속이 초기화됨");
    openSpeed(); tap('[data-a="mdsp:fast"]');
    expect(S.speeds.side === "fast" && spd("side") === "fast" && S.speeds.J05 === "ultrafast" && spd("J05") === "ultrafast", "사이드 챗 빠름 선택이 본 대화 초고속을 덮어씀");
    tap('.mdn [data-a="mds:claude"]'); tap('[data-a="mdl:claude:1"]');
    expect(!S.speeds.side && spd("side") === "standard" && S.speeds.J05 === "ultrafast", "사이드 챗 속도 초기화가 본 대화 초고속을 지움");
    tap('[data-a="close"]');
    expect(spd("J05") === "ultrafast" && (!$(".foot .to") || $(".foot .to").getAttribute("aria-label").includes("GPT-6.2 Sol · 보통 · 초고속")), "사이드 챗 닫은 뒤 본 대화 초고속 유지");
    at = "새 대화 속도 이동"; start(() => { HD.go("new"); HD.sheet("model"); });
    tap('.mdn [data-a="mds:codex"]'); tap('[data-a="mdl:codex:2"]'); openSpeed(); tap('[data-a="mdsp:ultrafast"]'); tap('[data-a="close"]');
    expect(S.speeds.new === "ultrafast" && spd("J05") === "standard", "새 대화 초고속과 본 대화 격리");
    $("#msg").value = "시작"; HD.send(); draw();
    expect(S.speeds[S.job] === "ultrafast" && spd(S.job) === "ultrafast" && !("new" in S.speeds), "새 대화 전송 후 속도 이동 실패");
    return { out, count };
  }, [device, light, width, height, measure.toString()]);
  await page.close();
  assert.deepEqual(errors, []);
  assert.deepEqual(out, []);
  return count;
};

const usageViews = [["Mac", 1440, 960], ["Mac", 1100, 960], ["Mac", 900, 700], ["웹", 1920, 1080], ["웹", 1024, 900], ["웹", 768, 960], ["웹", 600, 700], ["웹", 599, 900], ["웹", 430, 932], ["웹", 390, 844], ["웹", 360, 740], ["웹", 320, 568], ["웹", 844, 390], ["웹", 568, 320], ["iPhone", 1440, 960], ["Android", 1440, 960], ["모바일 웹", 1440, 960]];
const iconSource = readFileSync(new URL("../../../app/apps/web/public/favicon.svg", import.meta.url), "utf8");
const usage = async ([device, width, height, light]) => {
  const errors = [];
  const page = await open(errors, width);
  await page.setViewportSize({ width, height });
  const { out, count } = await page.evaluate(async ([d, l, w, h, source, tone, icon]) => {
    const [measured, gray] = [eval(`(${source})`), eval(`(${tone})`)];
    let out = [], count = 0, at = "";
    const $ = q => document.querySelector(q), $$ = q => [...document.querySelectorAll(q)], box = e => e.getBoundingClientRect(), css = (e, p) => getComputedStyle(e, p);
    const expect = (ok, text) => { count += 1; if (!ok) out.push(`${d} ${w}x${h} ${l} ${at}: ${text}`); };
    const tap = q => { const e = typeof q === "string" ? $(q) : q; if (!e || e.disabled) return expect(false, `누를 수 없음 ${q}`); e.click(); };
    const key = k => document.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true }));
    const crosses = (a, b) => Math.min(a.right, b.right) - Math.max(a.left, b.left) > 1 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 1;
    const start = (f = () => {}) => { reset(); S.dev = d; S.light = l; S.tab = "job"; S.job = "J05"; S.mo = 1; f(); draw(); };
    const enter = f => { start(f); if (ph() || nrw()) tap('.head [data-a="sheet:nav"]'); tap('.sdf [data-a="sheet:n_use"]'); };
    const clear = c => /^rgba\(\d+, \d+, \d+, 0\)$/.test(c), channels = c => c.match(/[\d.]+/g).map(Number);
    const cards = () => $$(".usg .uc"), faces = () => $$(".usg :is(.uc, .ugc)"), windows = () => $$(".usg :is(.uc:has(time), .ul)"), text = () => $(ph() ? ".usg .ulb" : ".usg .list").innerText;
    const unfold = () => { if (ph() && !S.uo) tap('[data-a="usx"]'); }, pick = (k, id) => { unfold(); tap(`.uf.${k} .ufb`); tap(`.mmn [data-a="usf:${k}:${id}"]`); };
    const fits = where => {
      at = where;
      const sheet = ph() ? $(".log.usg") : $(".sheet.usg"), r = box(sheet), f = box($(".f")), list = $(".usg .ulb");
      expect((ph() ? S.at === "use" && !$(".sheet.usg") && !$(".tabs") && !$(".usg .grab") && !!$('.mid > .head [data-a="back"]') : $$("[role=dialog]").length === 1) && $$(".usg .uf .ufb").length === (ph() && !S.uo ? 0 : 2) && $$(".uhd .sgm button").map(e => e.innerText).join() === "한도,비용,토큰", "창과 머리줄");
      expect(r.left >= f.left - 1 && r.right <= f.right + 1 && r.top >= f.top - 1 && r.bottom <= f.bottom + 1, "화면 밖");
      if (ph()) expect(Math.abs(r.bottom - f.bottom) <= 1, "아래에 붙지 않음");
      else expect(Math.abs((r.left + r.right) - (f.left + f.right)) <= 2 && Math.abs((r.top + r.bottom) - (f.top + f.bottom)) <= 2, "가운데가 아님");
      if (ph()) {
        const top = $(".uhd"), bar = $(".uhd .sgm"), toggle = $('.uhd [data-a="usx"]'), on = bar.querySelector('[aria-pressed="true"]');
        expect([...top.children].map(e => e.dataset.a || e.dataset.shape || e.tagName).join() === "나눠 보기,usx" && $$('.usg [data-a="usg"]').length === (["load", "fail", "empty"].includes(S.cd) ? 0 : 1), "휴대폰 맨 윗줄이 복잡함");
        expect(toggle.getAttribute("aria-expanded") === String(!!S.uo) && !!$(".uh2") === !!S.uo && toggle.classList.contains("on") === !!(S.uh || S.up), "거르기 버튼의 상태");
        expect([bar, on].every(e => parseFloat(css(e).borderTopLeftRadius) >= box(e).height / 2 - .5) && css(on).backgroundColor !== css(bar).backgroundColor && css(bar).backgroundColor !== css(sheet).backgroundColor, "탭이 알약 모양이 아님");
        expect(bar.parentElement === top && box(bar).right <= box(toggle).left && box(top).height <= 68 && $('.mid > .head h1')?.innerText === "사용량", "사용량 탭과 거르기가 한 줄이 아님");
      }
      expect(sheet.scrollWidth <= sheet.clientWidth && list.scrollWidth <= list.clientWidth, "옆으로 넘침");
      expect(sheet.clientHeight >= 120, `내용 높이 ${sheet.clientHeight}`);
      const lined = [sheet, ...sheet.querySelectorAll("*")].filter(e => !e.closest("svg") && !e.matches(".cnl .spin") && (["Top", "Right", "Bottom", "Left"].some(k => parseFloat(css(e)[`border${k}Width`]) > 0 && !clear(css(e)[`border${k}Color`])) || css(e).outlineStyle !== "none" && e !== document.activeElement));
      expect(!lined.length, `테두리 ${lined[0]?.className}`);
      const ringed = [sheet, ...sheet.querySelectorAll("*")].filter(e => !e.matches(".ubr s") && css(e).boxShadow.split(/,(?![^(]*\))/).some(x => { const [, , blur, spread] = (x.replace(/[a-z]+\([^)]*\)/, "").match(/-?[\d.]+(?=px)/g) || []).map(Number); return blur === 0 && spread > 0 && !clear(x.match(/[a-z]+\([^)]*\)/)?.[0] || ""); }));
      expect(!ringed.length, `그림자로 그린 테두리 ${ringed[0]?.className}`);
      const ground = css(sheet).backgroundColor;
      for (const c of faces()) {
        expect(css(c).backgroundColor !== ground, "카드와 바탕이 같음");
        const badge = c.querySelector(".ucv em"); if (badge) expect(css(badge).backgroundColor !== css(c).backgroundColor, "배지와 카드가 같음");
      }
      const rows = [$$(".uhd > *:not(.uh2)"), $$(".uh2 > *"), $$(".utp > *"), [...$$(".uhd"), list], [...list.children], ...[...faces(), ...$$(".ucs, .ul, .uch, .ucv, .ucm, .unt")].map(e => [...e.children])];
      expect(!rows.some(L => L.some((a, n) => L.slice(n + 1).some(b => crosses(box(a), box(b))))), "겹침");
      for (const e of sheet.querySelectorAll("*")) {
        if (e.closest("svg, img, .logo, .sw, .offl.bad, .unt")) continue;
        const s = css(e), wn = e.matches(".wn, .br.out");
        if (!gray(s.color) && !e.closest(".wn")) expect(false, `색이 있는 글 ${e.className}`);
        if (s.backgroundColor.startsWith("rgb") && !clear(s.backgroundColor) && !gray(s.backgroundColor) && !wn) expect(false, `색이 있는 면 ${e.className}`);
      }
      const found = measured();
      for (const kind of ["con", "hit", "cut"]) expect(!found[kind].length, `${kind} ${JSON.stringify(found[kind].slice(0, 3))}`);
    };
    const notice = name => {
      const e = $(".usg .unt"), n = $$(".usg .unt").length;
      if (!name) return expect(!n, "새로고침한 컴퓨터에 알림이 있음");
      if (!e) return expect(false, "새로고침하지 못한 컴퓨터의 알림이 없음");
      const [r, g, b] = channels(css(e).backgroundColor);
      expect(n === 1 && e.innerText.trim() === `${name} 한도를 새로고침하지 못했어요. 마지막으로 확인한 값을 보여 줘요.` && box(e).top > box($$(".usg .ug").at(-1)).bottom, "새로고침하지 못한 컴퓨터의 알림");
      expect(r > g && g > b && r - b >= 16 && (l ? r > 200 : r < 80), "알림이 옅은 호박색 면이 아님");
    };
    const limits = where => {
      fits(where);
      notice((!S.uh || S.uh === "mini") && (!S.up || S.up === CL) ? hn("mini") : "");
      expect(ph() ? !cards().length && $$(".ul").every(e => e.closest(".ugc") && clear(css(e).backgroundColor)) && $$(".ug").every(e => e.matches(".ugc") && !!e.querySelector("h3:first-child .logo")) : !$(".usg .ugc"), "AI마다 카드 하나가 아님");
      for (const c of $$(".ul")) {
        const name = c.querySelector(".uch b").innerText, left = parseInt(c.querySelector("strong").innerText), bar = c.querySelector(".br"), foot = c.querySelector(".ucm"), pace = foot?.querySelector("span")?.innerText, gap = left - parseFloat(c.querySelector(".ubr s")?.style.left);
        expect(!!foot === (name !== "초기화 모름") && !!pace === !Number.isNaN(gap), "모르는 시간에 속도나 초기화가 있음");
        if (pace) expect(pace === (gap > 5 ? "여유 있음" : gap < -5 ? "빠른 소진" : "적정 속도"), `속도가 다름 ${name} ${pace}`);
        if (bar && left) expect(box(bar).height <= 8 && css(bar).backgroundImage.includes("repeating-linear-gradient"), "얇은 빗금 막대가 아님");
        if (bar && foot) expect(box(c.querySelector(".uch")).bottom <= box(bar).top && box(bar).bottom <= box(foot).top && Math.abs(box(foot.firstElementChild).left - box(bar).left) <= 1 && (!pace || Math.abs(box(foot.lastElementChild).right - box(bar).right) <= 1), "한도 줄의 차례");
      }
      for (const c of $$(":is(.uc, .ul):has(.ubr)")) {
        const left = +c.querySelector("strong").innerText.match(/^(\d+)% 남음$/)[1], bar = c.querySelector(".br"), tick = c.querySelector("s"), share = +c.querySelector(".ubr").getAttribute("aria-label").match(/시간은 (\d+)%/)?.[1], name = c.querySelector(".uch b").innerText, badge = c.querySelector(".ucv em, .ucm em"), taken = c.querySelector("time")?.innerText || c.closest(".ucs").previousElementSibling.innerText.trim().split(" · ").at(-1);
        expect(Math.abs(box(bar.firstChild).width / box(bar).width * 100 - left) < 1, "막대가 남은 양과 다름");
        if (name.endsWith("모름")) expect(!tick && Number.isNaN(share), "모르는 시간에 눈금이 있음");
        else expect(!!tick && Math.abs((box(tick).left + 1 - box(bar).left) / box(bar).width * 100 - share) < 1.5 && box(tick).height > box(bar).height, "눈금이 남은 시간과 다름");
        expect(gray(css(c.querySelector("strong")).color) === left > 0, "빨간색은 0% 남음만");
        expect((name === "초기화 모름" ? !badge : / 뒤 초기화$/.test(badge?.innerText)) && /^(방금 전|(어제 )?\d\d:\d\d에 잼)$/.test(taken),"초기화와 잰 시각");
      }
      const time = USA.flatMap(x => x.w.map(q => [x, q])).map(([, q]) => Math.round(Math.min(1, q[2] / q[3]) * 100));
      expect($$(".ubr:has(s)").every(e => time.some(t => Math.abs(t - e.getAttribute("aria-label").match(/시간은 (\d+)%/)[1]) <= 1)), "눈금 값이 예시와 다름");
    };
    enter(() => { S.pan = ph() ? "" : "diff"; });
    at = "여는 곳"; expect((ph() ? S.at === "use" && !S.sheet : S.sheet === "n_use" && S.at === "chat") && S.job === "J05" && S.pan === (ph() ? "" : "diff"), "보던 대화를 떠남");
    limits("한도");
    expect($$(".ug h3").map(e => e.innerText.trim()).join() === USP.map(x => wn(x.p)).join(), "AI 차례가 서버와 다름");
    expect($$(".usg .wn").length >= 1 && !$$(".ug")[3].querySelector(".uc, .ul, .ubr"), "0% 표시와 한도 없는 AI");
    const folded = $$(".usg .ua[aria-expanded=false]"), near = folded.filter(e => e.innerText.includes("곧 차요"));
    expect(folded.length === 3 && near.length === 1 && near[0].innerText.includes("사무실 계정") && near[0].innerText.includes("9% 남음") && !windows().some(c => c.innerText.includes("곧 차요")), "접은 계정의 거의 찬 한도");
    for (const e of $$(".usg .ua[aria-expanded=false]").map(e => e.dataset.a)) tap(`[data-a="${e}"]`);
    limits("계정을 모두 폄");
    expect(windows().length === USA.reduce((n, x) => n + x.w.length, 0) && text().includes("사무실 Mac Mini · 끊김") && text().includes("어제 18:20에 잼") && text().includes("결제 중단"), "계정과 끊긴 컴퓨터");
    expect(windows().filter(c => c.innerText.includes("곧 차요")).length === 1 && !$$(".usg .ua").some(e => e.innerText.includes("곧 차요")), "거의 찬 한도 표시");
    const pair = () => expect(ph() ? css($(".usg .ucs")).gridTemplateColumns.split(" ").length >= 1 : box($(".sheet.usg")).width === 720 && css($(".usg .ucs")).gridTemplateColumns.split(" ").length === 2, "가로인데 두 칸이 아님");
    if (land() && w === 844) pair();
    if (ph() && w > 844) { enter(); S.ls = 1; draw(); limits("가로"); pair(); for (const t of ["won", "tok"]) { tap(`[data-a="ust:${t}"]`); fits(`가로 ${t}`); pair(); } enter(); }
    if (ph()) {
      at = "접은 거르기"; expect(!S.uo && !$(".usg .uf"), "거르기가 처음부터 펴짐");
      tap('[data-a="usx"]'); limits("편 거르기"); tap('[data-a="usx"]'); expect(!$(".usg .uf"), "거르기가 다시 접히지 않음");
      pick("h", "mini"); tap('[data-a="usx"]'); limits("고르고 접은 거르기"); expect($('[data-a="usx"]').getAttribute("aria-label").includes(hn("mini")), "접은 거르기가 고른 값을 숨김"); pick("h", "");
    }
    for (const k of ["h", "p"]) {
      unfold(); tap(`.uf.${k} .ufb`); const m = $(".uf .mmn"), r = box(m), f = box($(".f")); fits(`메뉴 ${k}`);
      expect(r.left >= f.left && r.right <= f.right && r.bottom <= f.bottom && m.scrollWidth <= m.clientWidth, "메뉴가 화면 밖");
      expect(m.querySelectorAll('[aria-current="true"]').length === 1, "고른 값 표시");
      key("Escape"); expect(!$(".uf .mmn") && (ph() ? S.at === "use" : S.sheet === "n_use"), "Esc가 메뉴보다 창을 먼저 닫음");
    }
    pick("h", "mini"); limits("컴퓨터 거르기"); expect($$(".ug").length === 1 && windows().length === 1 && text().includes("사무실 계정"), "고른 컴퓨터만 보이지 않음");
    pick("h", "seoul"); fits("계정 없는 컴퓨터"); expect(!faces().length && !$(".usg .unt") && text().includes("한도를 볼 계정이 없어요"), "계정이 없을 때");
    tap('[data-a="ust:won"]'); fits("기록 없는 컴퓨터"); expect(!cards().length && text().includes("아직 사용 기록이 없어요"), "기록이 없을 때");
    pick("h", ""); pick("p", CX); tap('[data-a="ust:lim"]'); limits("AI 거르기"); expect($$(".ug").length === 1 && $(".ug h3").innerText.trim() === "Codex", "고른 AI만 보이지 않음"); pick("p", "");
    const amount = e => { const t = e.innerText.replace(/,/g, ""); return parseFloat(t) * (t.includes("만") ? 1e4 : 1); };
    for (const [tab, name] of [["won", "비용"], ["tok", "토큰"]]) {
      tap(`[data-a="ust:${tab}"]`);
      for (const [r, label] of [["day", "오늘"], ["week", "이번 주"], ["month", "이번 달"]]) {
        tap(`[data-a="usr:${r}"]`); fits(`${name} ${label}`);
        const total = amount($(".uts strong")), parts = $$(".uc .ucv strong").reduce((n, e) => n + amount(e), 0), slack = tab === "tok" ? total * .01 + 600 : 0;
        expect(total > 0 && cards().length === 4 && Math.abs(total - parts) <= slack, `합계 ${total} ${parts}`);
        expect($$(".ubx i").length === { day: 0, week: 4, month: 24 }[r], "날마다 막대 수");
        expect((label === "오늘" ? 320 : label === "이번 주" ? 2110 : 8400) === total || tab === "tok", "다른 화면의 돈과 다름");
        for (const c of cards()) { const b = c.querySelector(".br"); if (b) expect(Math.abs(box(b.firstChild).width / box(b).width - amount(c.querySelector(".ucv strong")) / total) < .02, "몫 막대가 다름"); }
      }
      expect(text().includes("어제 18:20까지예요"), "끊긴 컴퓨터의 마지막 시각");
      if (tab === "won") { pick("h", "mini"); fits("비용 컴퓨터 거르기"); expect(cards().length === 1 && $(".uts strong").innerText === $(".ucv strong").innerText, "컴퓨터를 골라도 합계가 그대로"); pick("h", ""); }
    }
    at = "다시 재기"; tap('[data-a="ust:lim"]'); tap('[data-a="usg"]');
    expect(!!$('[data-a="usg"] .spin') && $('[data-a="usg"]').getAttribute("aria-busy") === "true", "도는 표시가 없음");
    await new Promise(done => setTimeout(done, 1300));
    expect(!$('[data-a="usg"] .spin') && $$(".uc time, .uan").some(e => e.innerText.endsWith("방금 전")) && usAt(USA.find(x => x.h === "mini")) === "어제 18:20에 잼", "잰 시각이 바뀌지 않거나 끊긴 컴퓨터까지 바뀜");
    tap('[data-a="usg"]'); expect(!S.ub && /\d(초|분).* 뒤에 다시 잴 수 있어요/.test($(".toast")?.innerText || ""), "바로 다시 잴 수 있음");
    at = "둘째 화면"; tap('.usg [data-a="go:useby"]'); expect(S.at === "useby" && !S.sheet, "어디에 썼나요");
    if (d === "Mac" || !ph()) tap('.mid .head [data-a="go:use"]'); else tap('.head [data-a="back"]');
    expect(ph() ? S.at === "use" && !S.sheet : S.sheet === "n_use" && S.at === "chat" && S.job === "J05", "돌아오면 보던 대화 위의 창이 아님");
    at = "닫기"; if (ph()) tap('.head [data-a="back"]'); else key("Escape"); expect(!S.sheet && S.at === "chat", "Esc로 닫히지 않음");
    start(); $("#msg").value = "쓰던 글"; if (ph() || nrw()) tap('.head [data-a="sheet:nav"]'); tap('.sdf [data-a="sheet:n_use"]'); tap('.usg [data-a="ust:tok"]'); tap(ph() ? '.head [data-a="back"]' : '.usg [data-a="close"]'); expect(!S.sheet && S.at === "chat" && $("#msg").value === "쓰던 글", "쓰던 글이 사라짐");
    enter(); at = "메뉴를 편 채 창이 닫힘"; unfold(); tap(".uf.h .ufb"); expect(S.um === "h", "메뉴가 안 펴짐"); tap(`[data-t="light:${l}"]`); expect(!S.sheet && !S.um && !S.uo, "닫힌 창의 메뉴가 남음");
    for (const [name, close] of [["Esc", () => key("Escape")], ["바깥", () => tap(".scrim")]]) { enter(); unfold(); tap(".uf.h .ufb"); if (ph()) HD.tab("chat"); else S.sheet = ""; draw(); HD.sheet("model"); draw(); close(); expect(!S.sheet, `다음 창이 ${name} 한 번에 안 닫힘`); }
    for (const cd of ["load", "fail", "empty", "off", "lost"]) { enter(); S.cd = cd; draw(); fits(cd); if (cd === "off" || cd === "lost") { expect($('[data-a="usg"]').disabled && (document.querySelector(".f .cnl")?.innerText || "").includes("14:52까지") && document.querySelectorAll(".f .cnl").length === 1, "끊겼는데 다시 잴 수 있음 또는 연결 안내 중복"); notice(""); unfold(); expect($$(".usg .ufb").length === 2, "끊기면 거르기도 안 됨"); tap('[data-a="ust:won"]'); expect(S.ut === "won", "끊기면 탭도 안 됨"); } }
    const fresh = "처음 보는 아주 긴 이름의 프로바이더";
    USP.push({ p: fresh, usage: 1, gap: 60 }); USA.push({ h: "mac", p: fresh, a: "내 계정", at: LIMT, w: [["이번 주", 40, 86400, 604800], ["모델 묶음", null, 86400, 604800], ["초기화 모름", 55, null, 604800], ["길이 모름", 30, 86400, null]] }); USC.push({ h: "mac", p: fresh, m: "Model 1", k: 0, w: null, t: Array(24).fill(12) });
    enter(); limits("처음 보는 프로바이더");
    const shape = e => [...e.querySelector(".uc, .ul").querySelectorAll("*")].filter(x => !x.closest("svg")).map(x => x.tagName + x.className).join(), groups = $$(".ug");
    expect(shape(groups[0]) === shape(groups.at(-1)) && groups.at(-1).innerText.includes("아직 몰라요") && groups.at(-1).querySelectorAll(".ubr").length === 3 && groups.at(-1).querySelectorAll(".ubr s").length === 1 && !/NaN|null|undefined/.test(groups.at(-1).innerHTML), "처음 보는 프로바이더의 모양이 다름");
    tap('[data-a="ust:won"]'); fits("가격을 모르는 모델"); expect(cards().at(-1).innerText.includes("가격을 몰라요") && text().includes("합계에서 뺐어요") && $(".uts strong").innerText === "2,110원", "모르는 가격을 0으로 적음");
    pick("p", fresh);
    for (const r of ["day", "week", "month"]) { tap(`[data-a="usr:${r}"]`); fits(`모두 모르는 가격 ${r}`); expect($(".uts strong").innerText === "가격을 몰라요" && !$(".ubx") && !/(^|[^\d,])0원/.test(text()) && !!$(".uts small") === (r === "month"), "모르는 가격 옆에 0원이나 막대가 있음"); }
    tap('[data-a="ust:tok"]'); expect(!!$(".ubx") && $(".uts strong").innerText.includes("만"), "토큰까지 숨김");
    USP.pop(); USA.pop(); USC.pop();
    enter(); unfold(); const guard = document.head.appendChild(document.createElement("style"));
    const opaque = ["#888", "rgb(0,0,0)", "rgb(255,0,0)"].flatMap(c => [[`.usg :is(.uc,.ugc){border:1px solid ${c}}`, "테두리 u"], [`.usg :is(.uc,.ugc){box-shadow:0 0 0 1px ${c}}`, "그림자로 그린 테두리 u"]]);
    const slim = [[".usg .uhd .sgm{border-radius:10px!important}", "알약"], [".usg .ul .br{background:var(--s3)!important}", "빗금"], [".usg .ul{background:var(--s2)}", "카드 하나"], [".usg .ucm{flex-direction:row-reverse}", "한도 줄의 차례"]];
    for (const [rule, reason] of [...opaque, ...(ph() ? slim : []), [".usg .ufb{box-shadow:inset 0 0 0 1px rgba(128,128,128,.5)}", "그림자로 그린 테두리 ufb"], [".usg .unt{border:1px solid #a70}", "테두리 unt"], [".usg .unt{background:var(--lift)!important}", "호박색"], [".usg :is(.uc,.ul) strong{color:#17f!important}", "색이 있는 글"], [".usg :is(.uc,.ugc){background:rgb(255,120,0)!important}", "색이 있는 면"], [".usg :is(.uc,.ugc){background:var(--bg)!important}", "카드와 바탕이 같음"], [".usg .ucs>*+*{margin-top:-120px}", "겹침"], [".usg .ubr s{left:90%!important}", "눈금이 남은 시간과 다름"], [".usg .ufb{min-height:12px!important;height:12px!important}", "hit"], [".usg :is(.list,.ulb)>*{width:140%}", "옆으로 넘침"]]) {
      guard.textContent = rule; const [before, n] = [out, count]; out = []; limits("일부러 깨기"); const caught = out.some(x => x.includes(reason)); [out, count] = [before, n]; expect(caught, `깨진 모양을 못 찾음 ${rule}`);
    }
    guard.remove();
    const flat = x => x.trim().replace(/>\s+</g, "><"), raw = e => new TextDecoder().decode(Uint8Array.from(atob(e.src.split(",")[1]), c => c.charCodeAt(0)));
    for (const [where, q, size, go] of [["목록의 아이콘", ".mark .nic", 24, () => { if (ph() || nrw()) S.sheet = "nav"; }], ["첫 화면의 아이콘", ".lgo .nic", 88, () => HD.view("st_pair")]]) {
      start(go); at = where; const e = $(q), img = e.firstElementChild, s = css(img), line = css(e, "::after"), hidden = clear(line.backgroundColor);
      expect(flat(raw(img)) === flat(icon), "앱 아이콘과 다른 그림");
      expect([e, img].every(x => Math.abs(box(x).width - size) < .1 && Math.abs(box(x).height - size) < .1), "아이콘 크기");
      expect(s.borderRadius === "0px" && s.clipPath === "none" && s.filter === "none" && s.opacity === "1" && s.backgroundColor === "rgba(0, 0, 0, 0)", "아이콘을 자르거나 덧칠함");
      expect(hidden === !l && line.maskImage.includes("M64%202") && line.maskSize === "100% 100%", "라이트에만 있어야 할 가는 선");
    }
    for (let id = setTimeout(() => {}); id > 0; id -= 1) clearTimeout(id);
    start(() => { if (ph() || nrw()) S.sheet = "nav"; });
    return { out, count };
  }, [device, light, width, height, measure.toString(), gray.toString(), iconSource]);
  const shot = await page.locator(".mark .nic").screenshot();
  const edge = await page.evaluate(async src => {
    const img = new Image(); img.src = `data:image/png;base64,${src}`; await img.decode();
    const c = document.createElement("canvas"); c.width = img.width; c.height = img.height; const g = c.getContext("2d"); g.drawImage(img, 0, 0);
    const lum = x => { const v = [...g.getImageData(x, img.height / 2, 1, 1).data].slice(0, 3).map(n => { n /= 255; return n <= .03928 ? n / 12.92 : ((n + .055) / 1.055) ** 2.4; }); return .2126 * v[0] + .7152 * v[1] + .0722 * v[2]; };
    return [Math.min(lum(0), lum(1)), Math.min(lum(3), lum(4))];
  }, shot.toString("base64"));
  if (light) assert.ok(edge[0] < edge[1], `${device} ${width} 라이트 아이콘 가장자리가 안쪽보다 밝음 ${edge}`);
  await page.close();
  assert.deepEqual(errors, []);
  assert.deepEqual(out, []);
  return count;
};

const inputLine = JSON.parse(readFileSync(new URL("../../../design/tokens/colors.json", import.meta.url))).tokens.find(t => t.id === "line");
const fresh = async (device, width, height, light, touch) => {
  const errors = [];
  const page = await newPage(width, touch ? { hasTouch: true, isMobile: true } : {});
  page.on("pageerror", error => errors.push(error.message));
  await page.setViewportSize({ width, height });
  await page.goto(`${page0}?bare=1`);
  await page.addStyleTag({ content: "*{animation-name:none!important}" });
  await page.evaluate(spacingSource);
  await page.evaluate(([d, l, source, color]) => {
    window.CHECK = eval(`(${source})`);
    const probe = document.body.appendChild(document.createElement("span"));
    probe.style.color = color;
    const edge = getComputedStyle(probe).color;
    probe.remove();
    window.box = e => e.getBoundingClientRect();
    window.$$ = q => [...document.querySelectorAll(`.f ${q}`)];
    window.lines = (roots, nested = true) => (nested ? roots.flatMap(r => [r, ...r.querySelectorAll("*")]) : roots).filter(e => {
      if (e.closest("svg") || e.matches("i")) return false;
      const s = getComputedStyle(e), clear = c => /^rgba\(\d+, \d+, \d+, 0\)$/.test(c), side = k => parseFloat(s[`border${k}Width`]) > 0 && s[`border${k}Style`] !== "none" && !clear(s[`border${k}Color`]);
      const ring = s.boxShadow !== "none" && s.boxShadow.split(/,(?![^(]*\))/).some(x => { const [, , blur, spread] = (x.replace(/[a-z]+\([^)]*\)/, "").match(/-?[\d.]+(?=px)/g) || []).map(Number); return blur === 0 && spread !== 0 && !clear(x.match(/[a-z]+\([^)]*\)/)?.[0] || ""); });
      if (e.matches(".comp:not(.qsi)")) {
        return e.dataset.part !== "input" || e.dataset.theme !== (l ? "light" : "dark")
          || s.borderStyle !== "none" || s.boxShadow !== "none" || s.outlineStyle !== "solid"
          || s.outlineWidth !== "1px" || s.outlineOffset !== "-1px" || s.outlineColor !== edge;
      }
      return ["Top", "Right", "Bottom", "Left"].some(side) || ring || s.outlineStyle !== "none" && !e.matches(":focus-visible");
    }).map(e => String(e.className || e.tagName));
    window.wide = () => {
      const f = document.querySelector(".f"), out = [];
      if (document.documentElement.scrollWidth > innerWidth) out.push(`문서 ${document.documentElement.scrollWidth}`);
      if (document.documentElement.scrollHeight > innerHeight) out.push(`문서 높이 ${document.documentElement.scrollHeight}`);
      for (const e of [f, ...$$(".mid, .side, .head, .log, .foot, .comp, .qsq, .qsb, .dock, .drawer, .ovs, .tabs, .list")]) if (e.scrollWidth > e.clientWidth + 1) out.push(`${e.className} ${e.scrollWidth}>${e.clientWidth}`);
      for (const e of $$(".mid, .side, .dock, .rstack, .drawer, .foot, .comp, .qsq, .tabs")) { const r = box(e), o = box(f); if (r.width && (r.left < o.left - 1 || r.right > o.right + 1 || r.bottom > o.bottom + 1 || r.top < o.top - 1)) out.push(`${e.className} 화면 밖`); }
      return out;
    };
    window.show = (qt, more = {}) => { S.dev = d; S.light = l; HD.sxgo(SIT.findIndex(x => x.qt === qt)); S.dev = d; S.light = l; Object.assign(S, more); draw(); };
    window.plain = (more = {}) => { reset(); S.dev = d; S.light = l; S.tab = "job"; S.job = "J05"; S.mo = 1; Object.assign(S, more); draw(); };
  }, [device, light, measure.toString(), inputLine[light ? "light" : "dark"].web]);
  return [page, errors];
};

const readme = readFileSync(new URL("README.md", import.meta.url), "utf8");
const block = (kind, word) => {
  const found = [...readme.matchAll(new RegExp(`\`\`\`${kind}\\n([\\s\\S]*?)\`\`\``, "g"))].map(m => m[1]).filter(x => x.includes(word));
  assert.equal(found.length, 1, `README의 ${word} 예가 ${found.length}개`);
  return found[0];
};

const questionViews = [
  ...[[1440, 900], [1280, 800], [960, 720], [680, 720], [400, 380]].flatMap(([w, h]) => [["Mac", w, h]]),
  ...[[1440, 900], [1280, 800], [960, 720], [680, 720], [500, 288]].flatMap(([w, h]) => [["웹", w, h]]),
  ["웹", 768, 1024], ["웹", 768, 1024, 1], ["웹", 1024, 768, 1],
  ...[[320, 480], [360, 640], [390, 844], [430, 932], [568, 320], [667, 375], [844, 390]].flatMap(([w, h]) => [["iPhone", w, h, 1], ["Android", w, h, 1], ["웹", w, h, 1]]), ["모바일 웹", 390, 844, 1], ["모바일 웹", 568, 320, 1], ["웹", 390, 844],
];
const question = async ([device, width, height, touch, light]) => {
  const [page, errors] = await fresh(device, width, height, light, touch);
  const at = `${device} ${width}x${height}${touch ? " 터치" : ""} ${light ? "라이트" : "다크"}`;
  const drawn = await page.evaluate(([d, touch]) => {
    const out = [];
    let count = 0;
    const audit = where => {
      const bad = [], say = x => bad.push(`${where}: ${x}`), f = document.querySelector(".f");
      const [card, comp, head] = [$$(".foot .qsq")[0], $$(".foot .comp")[0], $$(".mid > .head")[0]];
      if (!card || !comp) return [`${where}: 질문 카드나 입력창이 없음`];
      const [c, p, open] = [box(card), box(comp), !card.matches(".cl")];
      for (const x of wide()) say(`넘침 ${x}`);
      for (const x of lines([card, comp])) say(`테두리나 고리 ${x}`);
      const [face, ground] = [getComputedStyle(card).backgroundColor, getComputedStyle($$(".mid")[0]).backgroundColor];
      if (face !== getComputedStyle(comp).backgroundColor || face === ground) say(`카드와 입력창의 면 ${face}`);
      if (c.bottom > p.top + 1 || p.top - c.bottom < 3) say(`카드와 입력창 간격 ${p.top - c.bottom}`);
      if (c.top < box(head).bottom - 1) say(`머리줄을 덮음 ${c.top} ${box(head).bottom}`);
      const free = box($$(".mid")[0]).width - (innerWidth >= 1180 && $$(".rstack").length ? 284 : 0);
      const want = land() ? free * .75 : Math.min(680, free - (ph() ? 24 : 48));
      if (p.width < want - 1) say(`입력창 폭 ${p.width} < ${want}`);
      if (c.width < p.width - 48) say(`카드 폭 ${c.width}`);
      const tabs = $$(".tabs")[0], shown = !!tabs && box(tabs).height > 0, kb = !!document.querySelector(".phone.kb");
      if (shown !== (ph() && !kb && !(innerHeight <= 380 && open))) say(`아래 탭 ${shown}`);
      if (shown && (tabs.querySelectorAll("button").length !== 3 || box(tabs).top < p.bottom - 1)) say("아래 탭이 셋이 아니거나 겹침");
      if (!shown && p.bottom > box(f).bottom + 1) say("입력창이 화면 밖");
      if (shown && box(tabs).bottom > box(f).bottom + 1) say("아래 탭이 화면 밖");
      const big = ph() || touch, targets = [...card.querySelectorAll("button"), ...comp.querySelectorAll("button")];
      for (const e of targets) { const r = box(e); if (r.width && (big ? r.width < 43.5 || r.height < 43.5 : r.width < 28 || r.height < 28)) say(`누르는 곳 ${e.className} ${Math.round(r.width)}x${Math.round(r.height)}`); }
      if (open) {
        if (card.querySelectorAll('.qsh [data-a^="qsg"]').length) say("상단 앞뒤 화살표 잔존");
        if (!/하나 선택|여러 개 선택/.test(card.querySelector(".qmode")?.textContent || "")) say("선택 방식 표시 없음");
        const options = [...card.querySelectorAll(".qso")], keys = [...card.querySelectorAll(".qk")].filter(e => box(e).width);
        const fineDesktop = !ph() && matchMedia("(min-width:600px) and (pointer:fine)").matches;
        if (keys.length !== (fineDesktop ? Math.min(9, options.length) : 0)) say(`단축키 표시 ${keys.length}개`);
        if (keys.some((e, n) => e.textContent !== String(n + 1) || Math.abs(box(e).right - box(keys[0]).right) > .5 || box(options[n]).right - box(e).right > 9)) say("단축키가 오른쪽에 맞지 않음");
        const title = card.querySelector(".qsx");
        if (title && !!box(title).height !== !(innerHeight <= 380 || document.querySelector(".phone.kb:not(.ls)"))) say("카드 제목 표시");
        const body = card.querySelector(".qsb");
        const minBody = innerHeight <= 240 ? 40 : document.querySelector(".cnl") ? 56 : innerHeight <= 380 ? 80 : innerHeight > 520 && !land() ? 120 : 88;
        if (body.clientHeight < 40 || (body.scrollHeight > body.clientHeight + 1 && body.clientHeight < minBody)) say(`본문 높이 ${body.clientHeight} < ${minBody}`);
        for (const e of options) if (box(e).right > box(body).right + .5 || e.scrollWidth > e.clientWidth + 1) say("고를 것이 옆으로 넘침");
        const h = card.querySelector("h2");
        if (h && (box(h).top < c.top - 1 || box(h).bottom > p.top + 1)) say("질문이 가려짐");
        const qmsg = card.querySelector("#qmsg");
        if (qmsg) {
          if (body.contains(qmsg)) say("직접 입력칸이 본문과 함께 스크롤됨");
          if (box(qmsg).bottom > box(card).bottom + 1 || box(qmsg).top < c.top - 1) say("직접 입력칸이 카드 밖");
          if (getComputedStyle(qmsg).backgroundColor === getComputedStyle(card).backgroundColor) say("직접 입력칸 배경 구분 없음");
        }
        body.scrollTop = body.scrollHeight; ovf();
        if (options.length && box(options.at(-1)).bottom > box(body).bottom + 1.5) say(`마지막 줄이 본문 밖 ${box(options.at(-1)).bottom} ${box(body).bottom}`);
        if (options.length && box(options.at(-1)).bottom > p.top + 1) say(`마지막 줄이 입력창에 가림 ${box(options.at(-1)).bottom} ${p.top}`);
        body.scrollTop = 0; ovf();
        const footer = card.querySelector(".qsf");
        if (!footer || box(footer).bottom > c.bottom + 1 || box(footer).top < c.top - 1) say("하단 버튼이 카드 밖");
        if (box(card.querySelector(".qsh")).top < c.top - 1 || box(card.querySelector('[data-a="qsc"]')).right > c.right + 1) say("접기 버튼이 카드 밖");
      } else if (c.height > 52 || !/(남음|고름)/.test(card.innerText)) say(`접은 줄 ${c.height}`);
      const found = CHECK();
      for (const kind of ["con", "hit", "cut"]) for (const x of found[kind]) say(`${kind} ${x.join("|")}`);
      for (const x of MEASURE(f, where, d)) say(x.join(" | "));
      return bad;
    };
    const look = where => { count += 1; out.push(...audit(where)); };
    for (const qt of ["질문 하나", "질문 셋", "여러 개 고르기", "접은 질문", "긴 질문"]) { show(qt); look(qt); }
    show("질문 셋"); S.qs.n = 2; draw(); look("마지막 질문");
    for (const cd of ["off", "lost"]) {
      show("질문 셋", { cd }); look(cd);
      if (!$$(".qsn")[0].disabled) out.push(`${cd} 빈 답인데 다음 가능`);
      S.qs.v = { 0: ["web"] }; draw();
      if ($$(".qsn")[0].disabled) out.push(`${cd} 끊겼는데 다음 이동 차단`);
      HD.qsn(); draw();
      if (S.qs.n !== 1) out.push(`${cd} 끊겼는데 다음으로 안 넘어감`);
      S.qs.n = 2; S.qs.v = { 0: ["web"], 1: ["chat"], 2: ["all"] }; draw();
      if (!$$(".qsn")[0].disabled) out.push(`${cd} 끊겼는데 보낼 수 있음`);
      HD.qsn();
      if (S.qs.out) out.push(`${cd} 끊겼는데 전송됨`);
    }
    for (const [qt, q, n] of [["답한 뒤", ".log .qsm", 1], ["닫힌 질문", '.log [data-shape="닫힌 질문"]', 1]]) {
      show(qt); count += 1;
      if ($$(q).length !== n || $$(".qdk").length || !document.querySelector("#msg")) out.push(`${qt} 모양이 다름`);
      for (const x of [...wide(), ...lines($$(q))]) out.push(`${qt} ${x}`);
      for (const x of MEASURE(document.querySelector(".f"), qt, d)) out.push(`${qt} ${x.join(" | ")}`);
      const found = CHECK(); for (const kind of ["con", "hit", "cut"]) for (const x of found[kind]) out.push(`${qt} ${kind} ${x.join("|")}`);
    }
    show("답한 뒤");
    const rows = $$(".qsm > div").map(e => [e.querySelector("dt").textContent, e.querySelector("dd").textContent].join("="));
    const gap = box($$(".qsm")[0]).top - box($$(".qsm")[0].previousElementSibling).bottom;
    if (gap < 16) out.push(`답한 요약과 앞 글 사이 ${gap}`);
    if (rows.join() !== "어느 앱부터 맞출까요?=웹,어느 화면을 넣을까요?=대화, 확인,결과는 언제 알려 드릴까요?=모두 끝난 뒤 한 번에") out.push(`답한 요약 ${rows}`);
    const caught = (css, word, qt = "질문 셋") => {
      show(qt);
      const style = document.head.appendChild(document.createElement("style"));
      style.textContent = css;
      count += 1;
      if (!audit("일부러 깨기").some(x => x.includes(word))) out.push(`일부러 깨기를 못 잡음 ${word}: ${css}`);
      style.remove();
    };
    caught(".qsq{border:1px solid #fff!important}", "테두리나 고리");
    caught(".comp{box-shadow:0 0 0 1px #888!important}", "테두리나 고리");
    for (const color of ["#000", "rgb(255, 0, 0)"]) {
      caught(`.qsq{border:1px solid ${color}!important}`, "테두리나 고리");
      caught(`.comp{box-shadow:0 0 0 1px ${color}!important}`, "테두리나 고리");
    }
    caught(".qsq{margin-bottom:0!important}", "간격");
    caught(".qso{width:140%!important}", "넘침");
    caught(".qsq{background:transparent!important}", "면");
    caught(".qsb{height:0!important;min-height:0!important;flex:none!important}", "본문 높이");
    caught(".comp{width:60%!important}", "입력창 폭");
    if (ph() || touch) { caught(".qso{min-height:0!important;padding-block:0!important}", "누르는 곳"); }
    if (innerHeight <= 380 && ph()) caught(".tabs{display:flex!important}", "아래 탭");
    show("질문 하나");
    return { out, count };
  }, [device, touch]);
  let count = drawn.count;
  const bad = [...drawn.out];
  const expect = (ok, text) => { count += 1; if (!ok) bad.push(text); };
  const phone = await page.evaluate(() => ph());
  const keys = await page.evaluate(() => !ph() && matchMedia("(min-width:600px) and (pointer:fine)").matches);
  const press = q => touch ? page.locator(`.f ${q}`).tap({ timeout: 4000 }) : page.locator(`.f ${q}`).click({ timeout: 4000 });
  const see = () => page.evaluate(() => ({ title: $$(".qsh [role=status]")[0]?.textContent, mode: $$(".qmode")[0]?.textContent, picked: $$(".qso").map((e, n) => e.getAttribute("aria-checked") === "true" ? n + 1 : 0).filter(Boolean).join(), roles: [...new Set($$(".qso").map(e => e.getAttribute("role")))].join(), send: $$(".qsn")[0]?.textContent, off: $$(".qsn")[0]?.disabled, prev: $$(".qsprev").length, hint: $$(".qsf .qst")[0]?.textContent, bar: $$(".qsr b")[0]?.textContent, text: document.querySelector("#qmsg")?.value, out: S.qs?.out, end: S.qs?.end, toast: S.toast, best: $$(".rcm").length, stop: $$(".comp .stb").length, attach: $$('.qsq [data-a="sheet:n_c_add"]').length, place: document.querySelector("#qmsg")?.placeholder }));
  const type = async text => { await page.locator("#qmsg").fill(text); };

  await page.evaluate(() => { plain(); document.querySelector("#msg").value = "쓰던 글"; show("질문 하나"); });
  let now = await see();
  expect(now.title === "질문" && now.mode === "하나 선택" && now.send === "답변 보내기" && now.off && !now.prev && now.roles === "radio" && now.best === 1 && now.stop === 1 && !now.attach, `질문 하나 첫 모습 ${JSON.stringify(now)}`);
  expect(now.place === "기타 답변", `안내 글 ${now.place}`);
  await press('[data-a="qsp:q0_o1"]'); await press('[data-a="qsp:q0_o0"]');
  now = await see(); expect(now.picked === "1" && !now.off, `하나만 골라지지 않음 ${now.picked}`);
  await type("다른 방법으로 해 줘");
  now = await see(); expect(now.picked === "" && !now.off && now.hint === "입력한 답만 사용", "적은 글이 고른 것보다 앞서지 않음");
  expect(await page.evaluate(() => $$(".qso").every(e => e.getAttribute("aria-disabled") === "true")), "글을 적었는데 고를 수 있음");
  await type(""); now = await see(); expect(now.picked === "1" && now.hint === "", "글을 지웠는데 고른 것이 돌아오지 않음");
  await press('[data-a="qsc"]'); now = await see(); expect(now.bar === "답 1개 고름" && !now.title, `접은 줄 ${now.bar}`);
  await press('[data-a="qsc"]'); now = await see(); expect(now.title === "질문" && now.picked === "1", "펴면 고른 것이 사라짐");
  await press(".qsn"); now = await see();
  assert.deepEqual(now.out, { path: "/api/sessions/:id/respond", body: { requestId: "toolu_01", response: { kind: "answer", answers: { q0: ["q0_o0"] } } } }, at);
  expect(now.end === "sent" && await page.evaluate(() => $$(".qsm").length === 1 && !$$(".qdk").length && !$$(".qsm")[0].innerText.includes("추천")), "보낸 답이 한 묶음으로 남지 않음");
  expect(await page.evaluate(() => document.querySelector("#msg")?.value) === "쓰던 글", "질문 전에 쓰던 글이 돌아오지 않음");
  await page.evaluate(() => { plain(); show("질문 하나"); }); await type("직접 적은 답"); await press(".qsn"); now = await see();
  assert.deepEqual(now.out.body.response.answers, { q0: ["직접 적은 답"] }, at);

  await page.evaluate(() => { plain(); show("질문 셋"); }); now = await see();
  expect(now.title === "질문 1 / 3" && now.mode === "하나 선택" && now.send === "다음" && now.off && !now.prev && !now.stop, `질문 셋 첫 모습 ${JSON.stringify(now)}`);
  await page.locator("#msg").fill("추가 질문");
  await press('[data-a="qsp:web"]'); await press('[data-a="qsc"]');
  now = await see(); expect(now.bar === "질문 2개 남음", `남은 질문 수 ${now.bar}`);
  expect(await page.evaluate(() => document.querySelector("#msg")?.value) === "추가 질문", "접어도 일반 초안 보존");
  await press('[data-a="qsc"]'); await press(".qsn");
  now = await see(); expect(now.title === "질문 2 / 3" && now.mode === "여러 개 선택" && now.roles === "checkbox" && now.send === "다음" && now.prev === 1, `둘째 질문 ${JSON.stringify(now)}`);
  await press('[data-a="qsp:chat"]'); await press('[data-a="qsp:usage"]'); await press('[data-a="qsp:ask"]'); await press('[data-a="qsp:usage"]');
  now = await see(); expect(now.picked === "1,2", `여러 개 고르기 ${now.picked}`);
  await press('.qsprev'); now = await see(); expect(now.title === "질문 1 / 3" && now.picked === "1" && !now.prev, "앞 질문의 답이 사라짐");
  await press(".qsn"); now = await see(); expect(now.picked === "1,2", "뒤 질문의 답이 사라짐");
  await type("알림"); now = await see(); expect(now.hint === "선택에 추가" && await page.evaluate(() => getComputedStyle(document.querySelector(".qsf .qst")).display !== "none"), "복수 직접 입력 안내");
  await press('.comp .sdb');
  now = await see();
  const sentOk = await page.evaluate(() => ({ msg: document.querySelector("#msg")?.value, said: (S.said[S.job] || []).map(x => typeof x === "string" ? x : x.t), wq: (S.wq[S.job] || []).map(x => typeof x === "string" ? x : x.t) }));
  expect(!now.out && now.picked === "1,2" && now.text === "알림" && sentOk.msg === "" && (sentOk.said.includes("추가 질문") || sentOk.wq.includes("추가 질문")), `추가 질문 전송 시 카드 상태가 깨짐 ${JSON.stringify({ now, sentOk })}`);
  await page.locator("#msg").fill("남길 초안");
  await press(".qsn"); now = await see();
  expect(now.title === "질문 3 / 3" && now.send === "답변 보내기" && now.off && now.text === "", `마지막 질문 ${JSON.stringify(now)}`);
  await press('[data-a="qsp:all"]'); await press(".qsn"); now = await see();
  assert.deepEqual(now.out, { path: "/api/sessions/:id/messages", body: { input: { text: "앱 화면 맞추기\n어느 앱부터 맞출까요?: 웹\n어느 화면을 넣을까요?: 대화, 확인, 알림\n결과는 언제 알려 드릴까요?: 모두 끝난 뒤 한 번에" } } }, at);
  expect(await page.evaluate(() => document.querySelector("#msg")?.value) === "남길 초안", "답변 전송 후 일반 초안 사라짐");

  await page.evaluate(() => { plain(); show("질문 셋"); S.qs.n = 2; draw(); }); await press('[data-a="qsp:each"]'); await press(".qsn");
  now = await see(); expect(!now.end && now.title === "질문 1 / 3" && now.toast === "1번 질문에 아직 답하지 않았어요", `빈 질문으로 가지 않음 ${JSON.stringify(now)}`);

  await page.evaluate(() => { plain(); document.querySelector("#msg").value = ""; show("질문 하나"); }); await press(".comp .stb"); now = await see();
  expect(now.end === "exp" && !now.out && await page.evaluate(() => !$$(".qdk").length && $$('.log [data-shape="닫힌 질문"]').length === 1 && !!document.querySelector("#msg")), "멈춰도 질문이 닫히지 않음");
  const longText = "줄1\n" + "가".repeat(360);
  await page.evaluate(() => show("질문 하나")); await type(longText);
  const taWrap = await page.evaluate(() => { const t = document.querySelector("#qmsg"); const f = document.querySelector(".qsf"); return { scroll: t.scrollHeight > t.clientHeight, noWide: t.scrollWidth <= t.clientWidth + 1, footVis: f.getBoundingClientRect().bottom <= document.querySelector(".qsq").getBoundingClientRect().bottom + 1 }; });
  expect(taWrap.scroll && taWrap.noWide && taWrap.footVis, `긴 답변 입력칸 배치 ${JSON.stringify(taWrap)}`);
  await press(".qsn"); now = await see();
  assert.deepEqual(now.out?.body.response.answers, { q0: [longText] }, at);
  expect(await page.evaluate(() => { const s = document.querySelector(".qsm"); return s && s.scrollWidth <= s.clientWidth + 1 && s.innerText.includes("줄1\n"); }), "전송 후 긴 답변 줄바꿈/폭");
  for (const text of ["10개", "2번으로"]) {
    await page.evaluate(() => show("질문 하나")); await page.locator("#qmsg").focus();
    await page.keyboard.type(text); now = await see();
    expect(now.text === text && !now.picked && !now.off, `숫자로 시작하는 답 ${JSON.stringify(now)}`);
    await page.keyboard.press("Enter"); now = await see();
    if (phone) {
      expect(!now.end && !now.out && now.text === text + "\n", `휴대폰 Enter 줄바꿈 ${JSON.stringify(now)}`);
    } else {
      assert.deepEqual(now.out?.body.response.answers, { q0: [text] }, at);
    }
  }
  await page.evaluate(() => show("질문 하나"));
  const noFree = await page.evaluate(() => { QSD.one.questions[0].allowFreeText = false; draw(); const absent = !document.querySelector("#qmsg"); QSD.one.questions[0].allowFreeText = true; draw(); return absent; });
  expect(noFree, "allowFreeText false인데 입력칸 표시");
  await page.evaluate(() => show("질문 셋")); await page.locator(".f .qso").first().focus();
  await page.keyboard.press("2"); now = await see();
  if (!keys) {
    if (touch) expect(await page.evaluate(() => matchMedia("(pointer: coarse)").matches), "터치 기기 설정이 다름");
    expect(!now.picked && !now.text && now.off, "휴대폰이나 터치 기기에서 숫자로 골라짐");
  } else {
    expect(now.picked === "2" && !now.text, `숫자로 고르기 ${JSON.stringify(now)}`);
    await page.keyboard.press("Enter"); now = await see();
    expect(now.title === "질문 2 / 3" && await page.evaluate(() => document.activeElement === $$(".qso")[0]), "고른 줄에서 Enter를 눌러도 다음 질문 첫 항목에 초점이 안 감");
    await page.keyboard.press("1"); await page.keyboard.press("3"); now = await see(); expect(now.picked === "1,3", `숫자로 여러 개 고르기 ${now.picked}`);
    await page.locator("#qmsg").focus(); await page.keyboard.type("앱 2"); now = await see(); expect(now.text === "앱 2" && now.picked === "1,3", `글 속 숫자가 고르기로 쓰임 ${JSON.stringify(now)}`);
    await page.keyboard.press("Shift+Enter"); now = await see(); expect(now.text === "앱 2\n" && now.title === "질문 2 / 3", "Shift+Enter로 줄이 안 바뀜");
    await type(""); await page.locator(".f .qso").nth(1).focus(); await page.keyboard.press("ArrowDown"); await page.keyboard.press("ArrowDown"); await page.keyboard.press("Space");
    now = await see(); expect(now.picked === "1,3,4", `화살표와 Space ${now.picked}`);
    await page.locator("#qmsg").focus(); await page.keyboard.press("Enter");
    expect(await page.evaluate(() => S.qs.n === 2 && document.activeElement === $$(".qso")[0]), "입력창에서 Enter를 눌러도 다음 질문 첫 항목에 초점이 안 감");
    await press('[data-a="qsc"]'); await page.locator("#msg").fill(""); await page.locator("#msg").focus(); await page.keyboard.press("2");
    expect(await page.evaluate(() => document.querySelector("#msg")?.value === "2"), "접었는데 숫자가 고르기로 쓰임");
  }
  expect(keys === await page.evaluate(() => { show("질문 셋"); return $$(".qk").some(e => box(e).width > 0); }), "단축키 표시가 기기와 다름");
  await page.close();
  assert.deepEqual(errors, [], at);
  assert.deepEqual([...new Set(bad)], [], at);
  return count;
};

const contract = async () => {
  const [page, errors] = await fresh("Mac", 1440, 900, 0, 0);
  const data = await page.evaluate(() => {
    const send = (k, v) => { const q = qsOf(k); return qsP(q, { v }); };
    const bad = structuredClone(QSD.many); bad.components.splice(-1, 0, { id: "memo", component: "TextField", label: "메모" }); bad.components.find(c => c.id === "c1").children.splice(-1, 0, "memo");
    return { one: QSD.one, many: QSD.many, respond: send("one", { 0: ["q0_o0"] }), messages: send("many", { 0: ["web"], 1: ["chat", "ask"], 2: ["all"] }), other: qsCard(bad) };
  });
  await page.close();
  assert.deepEqual(errors, []);
  assert.equal(data.many.version, "1.0");
  assert.deepEqual(Object.keys(data.many).sort(), ["catalogId", "components", "dataModel", "root", "surfaceId", "version"]);
  assert.deepEqual(JSON.parse(block("json", '"surfaceId"')), data.many);
  assert.deepEqual(JSON.parse(block("json", "requestId")), data.respond.body);
  assert.deepEqual(JSON.parse(block("json", '"input"')), data.messages.body);
  assert.equal(data.other, null, "글 칸이 섞인 카드가 질문 카드로 바뀜");
  const express = block("text", "<a2ui>");
  for (const c of data.many.components.filter(x => x.component === "ChoicePicker")) {
    const line = express.split(`\n${c.id} = `)[1]?.split(/\n\w+ = /)[0] || "";
    assert.ok(line.includes(`$/${c.id}, "${c.label}"`) && line.includes('"multipleSelection"') === (c.variant === "multipleSelection"), `Express 예와 다른 질문 ${c.id}`);
    const options = [...line.matchAll(/\{[^{}]+\}/g)].map(([option]) => JSON.parse(option.replace(/([{,]\s*)(\w+):/g, '$1"$2":')));
    assert.deepEqual(options, c.options, `Express 예와 다른 선택지 ${c.id}`);
  }
};

const tierViews = [["Mac", 0], ["Mac", 1], ["웹", 0], ["웹", 1]];
const tiers = async ([device, light]) => {
  const [page, errors] = await fresh(device, 1440, 900, light, 0);
  const bad = [];
  let count = 0;
  for (const [width, height, tier] of [[1440, 900, 3], [1280, 800, 3], [1180, 800, 3], [1179, 800, 2], [960, 720, 2], [860, 720, 2], [859, 720, 1], [768, 1024, 1], [680, 720, 1], [600, 800, 1]]) {
    await page.setViewportSize({ width, height });
    const found = await page.evaluate(([d, tier]) => {
      const out = [];
      let count = 0;
      const expect = (ok, x) => { count += 1; if (!ok) out.push(`${innerWidth}x${innerHeight} ${x}`); };
      const click = q => { const e = $$(q)[0]; expect(!!e && !e.disabled, `${q} 없음`); e?.click(); };
      const seen = q => { const e = $$(q)[0]; return !!e && box(e).width > 0 && box(e).height > 0; };
      const sound = where => {
        const x = wide();
        expect(!x.length, `${where} 넘침 ${x}`);
        const framed = lines($$(".mid, .side, .dock, .drawer, .rstack, .ov0, .comp, .mid > .head"), false);
        expect(!framed.length, `${where} 테두리나 고리 ${framed}`);
        for (const y of MEASURE(document.querySelector(".f"), where, d)) out.push(y.join(" | "));
        const found = CHECK();
        for (const kind of ["con", "hit", "cut"]) for (const y of found[kind]) out.push(`${innerWidth} ${where} ${kind} ${y.join("|")}`);
      };
      const columns = () => getComputedStyle(document.querySelector(".f")).gridTemplateColumns.split(" ").length;
      const layout = where => {
        const bad = [];
        const [mid, rail, dock] = [box($$(".mid")[0]), $$(":scope > .side")[0] || document.querySelector(".f > .side"), $$(".dock")[0]];
        if (!!rail !== tier > 1) bad.push(`${where} 왼쪽 목록 ${!!rail}`);
        if (rail && Math.abs(box(rail).right - mid.left) > 1) bad.push(`${where} 왼쪽 목록이 대화와 겹침`);
        if (columns() !== (tier === 1 ? 1 : tier === 3 && dock ? 3 : 2)) bad.push(`${where} 단 ${columns()}`);
        if (dock && (tier === 3 ? Math.abs(mid.right - box(dock).left) > 1 : box(dock).left >= mid.right || box(dock).right > mid.right || mid.right - box(dock).right > 12)) bad.push(`${where} 옆 칸 자리 ${box(dock).left} ${mid.right}`);
        if (tier < 3 && Math.abs(mid.right - innerWidth) > 1) bad.push(`${where} 대화가 끝까지 차지 않음 ${mid.right}`);
        const comp = box($$(".foot .comp")[0]), free = mid.width - (tier === 3 && $$(".rstack").length ? 284 : 0);
        if (!dock && comp.width < Math.min(680, free - 48) - 1) bad.push(`${where} 입력창 폭 ${comp.width}`);
        return bad;
      };
      const check = where => { const x = layout(where); expect(!x.length, x.join(", ")); sound(where); };
      plain(); check("처음");
      expect(seen(".rstack") === (tier === 3), "오른쪽 목록이 처음에 보이는지");
      const menu = $$('.mid > .head [data-a="sheet:nav"]')[0], panel = $$('.mid > .head [data-a="ov"]')[0];
      expect(!!menu === (tier === 1), "왼쪽 위 목록 버튼");
      expect(!!panel && panel.getAttribute("aria-expanded") === String(tier === 3) && box(panel).right > innerWidth - 100, "오른쪽 위 목록 버튼");
      if (menu) expect(box(menu).left < (d === "Mac" ? 120 : 40) && menu.getAttribute("aria-expanded") === "false", `왼쪽 위 버튼 자리 ${box(menu).left}`);
      const was = box($$(".foot .comp")[0]).width;
      if (tier < 3) {
        click('.mid > .head [data-a="ov"]'); expect(seen(".rstack") && $$('.mid > .head [data-a="ov"]')[0].getAttribute("aria-expanded") === "true", "버튼으로 오른쪽 목록이 안 열림"); check("오른쪽 목록 폄");
        expect(Math.abs(box($$(".foot .comp")[0]).width - was) < 1, "오른쪽 목록을 펴면 입력창이 좁아짐");
        expect(box($$(".ov0")[0]).top >= box($$(".mid > .head")[0]).bottom - 1 && innerWidth - box($$(".ov0")[0]).right < 24, "오른쪽 위 버튼에서 내려오지 않음");
        document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })); expect(!seen(".rstack"), "Esc로 오른쪽 목록이 안 닫힘");
      } else { click('.mid > .head [data-a="ov"]'); expect(!seen(".rstack"), "버튼으로 오른쪽 목록이 안 접힘"); check("오른쪽 목록 접음"); }
      if (tier === 1) {
        plain(); click('.mid > .head [data-a="sheet:nav"]');
        const nav = $$(".drawer")[0];
        expect(!!nav && nav.getAttribute("role") === "dialog" && box(nav).left === 0 && box(nav).width <= innerWidth - 56 && nav.querySelectorAll(".cvs").length > 0, "왼쪽 목록이 서랍으로 안 열림"); sound("서랍");
        click(".scrim"); expect(!$$(".drawer").length, "밖을 눌러도 서랍이 안 닫힘");
        click('.mid > .head [data-a="sheet:nav"]'); document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })); expect(!$$(".drawer").length, "Esc로 서랍이 안 닫힘");
        click('.mid > .head [data-a="sheet:nav"]'); click('.drawer [data-a="job:J06"]'); expect(S.job === "J06" && S.at === "chat", "서랍에서 대화가 안 열림"); expect(!$$(".drawer").length, "대화를 골라도 서랍이 남음");
        HD.view("look"); draw(); expect(!!$$('.config-ov [data-a="setnav:acct"]').length, "설정이 중앙 오버레이로 안 열림"); click('.config-ov [data-a="setnav:acct"]'); expect(S.setOpen && S.setPage === "acct", "오버레이에서 계정으로 이동 실패"); click('.config-ov [data-a="setclose"]'); expect(!S.setOpen, "오버레이 닫기 실패");
      }
      plain({ pan: "diff" }); check("옆 칸");
      const dock = $$(".dock")[0]; expect(!!dock && box(dock).width >= Math.min(320, innerWidth - 56) - 1 && box(dock).width <= innerWidth - 55, `옆 칸 폭 ${dock && box(dock).width}`);
      click('.dock [data-a="pan:"]'); expect(!$$(".dock").length, "옆 칸이 안 닫힘");
      for (const qt of ["질문 셋", "접은 질문", "여러 개 고르기"]) { show(qt); check(qt); }
      if (tier < 3) for (const qt of ["질문 셋", "여러 개 고르기", "긴 질문", "접은 질문"]) {
        show(qt, { ov: 2 });
        const gap = box($$(".qsq")[0]).top - box($$(".rstack")[0]).bottom;
        expect(gap >= 7.5, `${qt}와 오른쪽 목록 사이 ${gap}`);
      }
      const caught = (css, set) => { set(); const style = document.head.appendChild(document.createElement("style")); style.textContent = css; expect(layout("일부러 깨기").length > 0, `일부러 깨기를 못 잡음 ${css}`); style.remove(); };
      caught(".f.desk{grid-template-columns:100px 100px 1fr 1fr!important}", () => plain());
      caught(tier === 3 ? ".desk>.dock{position:absolute!important;right:0;width:400px}.desk.dk{grid-template-columns:248px 1fr!important}" : ".desk>.dock{position:static!important}", () => plain({ pan: "diff" }));
      caught(".foot .comp{width:50%!important}", () => plain());
      return { out, count };
    }, [device, tier]);
    bad.push(...found.out);
    count += found.count;
  }
  const at = (width, height = 900) => page.setViewportSize({ width, height }).then(() => page.evaluate(() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => done({ pan: S.pan, kept: S.pw, sheet: S.sheet, rail: !!document.querySelector(".f > .side"), list: $$(".rstack").length, ph: ph(), text: document.querySelector("#msg")?.value, qtext: document.querySelector("#qmsg")?.value, title: $$(".qsh [role=status]")[0]?.textContent, picked: $$('.qso[aria-checked="true"]').length }))))));
  const expect = (ok, text) => { count += 1; if (!ok) bad.push(text); };
  let now;
  await at(1440); await page.evaluate(() => { plain({ pan: "diff" }); document.querySelector("#msg").value = "쓰던 글"; });
  for (const h of [400, 900]) {
    now = await at(1440, h);
    expect(now.pan === "diff" && !now.kept && now.ph === (device === "웹" && h < 480) && now.text === "쓰던 글", `높이 ${h}에서 옆 칸이 바뀜 ${JSON.stringify(now)}`);
  }
  now = await at(960, 720); expect(!now.pan && now.kept === "diff" && now.rail && now.text === "쓰던 글", `좁히면 옆 칸이 안 접힘 ${JSON.stringify(now)}`);
  now = await at(680, 720); expect(!now.pan && !now.rail && !now.ph && now.text === "쓰던 글", `더 좁혀도 왼쪽 목록이 남음 ${JSON.stringify(now)}`);
  await page.evaluate(() => { HD.sheet("nav"); draw(); });
  now = await at(960, 720); expect(!now.sheet && now.rail, "넓히면 서랍이 남음");
  now = await at(1440); expect(now.pan === "diff" && !now.kept && now.text === "쓰던 글", `다시 넓혀도 옆 칸이 안 돌아옴 ${JSON.stringify(now)}`);
  for (const action of ["job", "pan", "ov"]) {
    await page.evaluate(() => plain({ pan: "diff" })); await at(960);
    await page.evaluate(action => {
      if (action === "job") HD.job("J06");
      if (action === "pan") { HD.pan("files"); HD.pan(""); }
      if (action === "ov") HD.ov();
      draw();
    }, action);
    now = await at(1440); expect(!now.pan && !now.kept, `${action} 뒤 이전 옆 칸이 돌아옴`);
  }
  if (device === "웹") {
    await at(844, 390); await page.evaluate(() => plain({ pan: "diff" }));
    for (const [w, h] of [[390, 844], [844, 390]]) {
      now = await at(w, h);
      expect(now.ph && now.pan === "diff" && !now.kept, `휴대폰 회전 뒤 옆 칸이 바뀜 ${JSON.stringify(now)}`);
    }
  }
  await page.evaluate(() => plain()); now = await at(1440); expect(now.list === 1, "넓은 화면에 오른쪽 목록이 없음");
  now = await at(960, 720); expect(!now.list, "좁히면 오른쪽 목록이 안 접힘");
  now = await at(1180); expect(now.list === 1, "넓히면 오른쪽 목록이 안 돌아옴");
  await page.evaluate(() => { show("여러 개 고르기"); }); await page.locator("#msg").fill("일반 초안"); await page.locator("#qmsg").fill("알림");
  for (const [w, h] of [[960, 720], [680, 720], [1440, 900]]) { now = await at(w, h); expect(now.title === "질문 2 / 3" && now.picked === 2 && now.text === "일반 초안" && now.qtext === "알림", `${w}에서 답하던 질문이 바뀜 ${JSON.stringify(now)}`); }
  now = await at(599, 800); expect(now.ph === (device === "웹"), "599에서 휴대폰 화면인지");
  if (device === "웹") expect(now.title === "질문 2 / 3" && now.picked === 2 && now.text === "일반 초안" && now.qtext === "알림", `휴대폰 폭에서 답하던 질문이 바뀜 ${JSON.stringify(now)}`);
  await page.close();
  assert.deepEqual(errors, []);
  assert.deepEqual([...new Set(bad)], [], `${device} ${light ? "라이트" : "다크"}`);
  return count;
};

const geometryViews = [["Mac", 1440, 900], ["웹", 1440, 900], ["Mac", 1100, 800], ["웹", 960, 720], ["웹", 768, 1024], ["Mac", 680, 720], ["iPhone", 390, 844], ["Android", 360, 640], ["iPhone", 667, 375], ["Android", 568, 320]];
const geometry = async ([device, width, height, light]) => {
  const [page, errors] = await fresh(device, width, height, light, width < 600 || height < 480);
  const at = `${device} ${width}x${height} ${light ? "라이트" : "다크"}`;
  const result = await page.evaluate(([d, l, vw, vh]) => {
    const out = [];
    let count = 0;
    const vis = e => {
      if (!e || !(e instanceof Element)) return false;
      const s = getComputedStyle(e);
      if (s.display === "none" || s.visibility === "hidden" || parseFloat(s.opacity) === 0) return false;
      const r = e.getBoundingClientRect();
      return r.width > 0.5 && r.height > 0.5;
    };
    const inter = (a, b) => [Math.min(a.right, b.right) - Math.max(a.left, b.left), Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top)];
    const cls = e => e.tagName.toLowerCase() + (typeof e.className === "string" && e.className.trim() ? "." + e.className.trim().split(/\s+/).slice(0, 2).join(".") : "");
    const audit = where => {
      const bad = [];
      const f = document.querySelector(".f");
      if (!f) return bad;
      const fr = f.getBoundingClientRect();
      const drawer = f.querySelector(".drawer");
      if (document.documentElement.scrollWidth > vw + 1) bad.push(`${where} 문서 가로 넘침 ${document.documentElement.scrollWidth}>${vw}`);
      if (where === "부품 갤러리") return bad;
      const mainBlocks = [".head", ".cnl", ".hbar", ".log", ".foot", ".tabs"].map(q => [q, f.querySelector(`.mid > ${q}, .mid > .body > ${q}, .f > ${q}`)]).filter(([, e]) => vis(e));
      for (let i = 0; i < mainBlocks.length; i++) {
        const [aq, a] = mainBlocks[i], ar = a.getBoundingClientRect();
        if (!drawer && (ar.bottom > fr.bottom + 1.5 || ar.right > fr.right + 1.5)) bad.push(`${where} ${aq} 화면 밖`);
        for (let j = i + 1; j < mainBlocks.length; j++) {
          const [bq, b] = mainBlocks[j], [ox, oy] = inter(ar, b.getBoundingClientRect());
          if (ox > 0.5 && oy > 0.5) bad.push(`${where} ${aq}↔${bq} 겹침 ${ox.toFixed(1)}x${oy.toFixed(1)}`);
        }
      }
      for (const e of f.querySelectorAll("section.ss, .pgx, .frm, .dock, .sheet, .ov0, .pip, .comp, .qsq, .uhd, .uh2, .shh, .mhd, .pph")) {
        if (!vis(e)) continue;
        const s = getComputedStyle(e);
        if (e.scrollWidth > e.clientWidth + 1 && !/auto|scroll/.test(s.overflowX)) bad.push(`${where} ${cls(e)} 가로 넘침 ${e.scrollWidth}>${e.clientWidth}`);
      }
      for (const parent of f.querySelectorAll(".shh, .mhd.h-pip, .pph, .uhd, .uh2, .head, .cnl, .bar, .acts, .comp, .qsq, .uc, .ugc")) {
        if (!vis(parent)) continue;
        const pr = parent.getBoundingClientRect(), ps = getComputedStyle(parent);
        if (/auto|scroll/.test(ps.overflowX)) continue;
        for (const kid of parent.children) {
          if (!vis(kid)) continue;
          const ks = getComputedStyle(kid);
          if (ks.position === "absolute" && kid.matches(".mmn, .toast, .dotn, s")) continue;
          const kr = kid.getBoundingClientRect();
          if (pr.left - kr.left > 1.5 || kr.right - pr.right > 1.5) bad.push(`${where} ${cls(kid)}>${cls(parent)} 좌우 벗어남`);
        }
      }
      for (const sh of f.querySelectorAll(".sheet:not(.usg):not(.mdk):not(.ovr)")) {
        const shh = sh.querySelector(".shh"), h2 = shh?.querySelector("h2"), xb = shh?.querySelector(".ib:last-child svg");
        if (vis(sh) && vis(h2) && vis(xb) && !shh.querySelector(".ib:first-child")) {
          const shr = sh.getBoundingClientRect();
          const dl = h2.getBoundingClientRect().left - shr.left;
          const dr = shr.right - xb.getBoundingClientRect().right;
          if (Math.abs(dl - dr) > 4.5) bad.push(`${where} 시트 머리 좌우 비대칭 ${dl.toFixed(1)}/${dr.toFixed(1)}`);
        }
      }
      const pip = f.querySelector(".pip");
      if (vis(pip)) {
        const pr = pip.getBoundingClientRect();
        const lead = pip.querySelector(".mnm, .pmb");
        const tail = pip.querySelector(".mhd .ib:last-child, .pph .ib:last-child");
        if (vis(lead) && vis(tail)) {
          const gl = lead.getBoundingClientRect().left - pr.left;
          const gr = pr.right - tail.getBoundingClientRect().right;
          if (Math.abs(gl - gr) > 1.5) bad.push(`${where} 작은 화면 머리 좌우 비대칭 ${gl.toFixed(1)}/${gr.toFixed(1)}`);
        }
      }
      if (ph()) {
        for (const lk of f.querySelectorAll(".cnl .lk, .sh3 .lk")) {
          if (!vis(lk)) continue;
          const lr = lk.getBoundingClientRect();
          for (const sib of f.querySelectorAll(".head .ti, .list > .rw, .ss > .rw, .ss > .pin-row, .log .me, .log .tl0")) {
            if (!vis(sib) || lk.contains(sib) || sib.contains(lk)) continue;
            const sr = sib.getBoundingClientRect();
            const sc = sib.closest(".log, .list");
            const cr = sc && !sc.contains(lk) ? sc.getBoundingClientRect() : null;
            const vb = cr ? { left: Math.max(sr.left, cr.left), right: Math.min(sr.right, cr.right), top: Math.max(sr.top, cr.top), bottom: Math.min(sr.bottom, cr.bottom) } : sr;
            if (vb.right <= vb.left + 0.5 || vb.bottom <= vb.top + 0.5) continue;
            const [ox, oy] = inter(lr, vb);
            if (ox > 1 && oy > 1) bad.push(`${where} 휴대폰 링크 겹침 ${cls(sib)} ${ox.toFixed(1)}x${oy.toFixed(1)}`);
          }
        }
      }
      for (const e of f.querySelectorAll(".note0:not(:has(>.b)), .frm > div, .std > div, .uc, .ugc, .unt, .ask, .alt, .sft > div, .me, .toast")) {
        if (!vis(e) || e.closest(".dock, .sheet") && e.parentElement.matches(".frm")) continue;
        const s = getComputedStyle(e);
        const pl = parseFloat(s.paddingLeft), pr = parseFloat(s.paddingRight);
        const pt = parseFloat(s.paddingTop), pb = parseFloat(s.paddingBottom);
        if (Math.abs(pl - pr) > 1.5) bad.push(`${where} ${cls(e)} 좌우 패딩 비대칭 ${pl}/${pr}`);
        if (Math.min(pt, pb) < 4) bad.push(`${where} ${cls(e)} 상하 패딩 부족 ${pt}/${pb}`);
        if (Math.min(pl, pr) < 8) bad.push(`${where} ${cls(e)} 좌우 패딩 부족 ${pl}/${pr}`);
      }
      const dkl = f.querySelector(".dks.op .dkl");
      if (dkl && getComputedStyle(dkl).display !== "none" && getComputedStyle(dkl).visibility !== "hidden") {
        const first = dkl.querySelector(".dkc"), dklr = dkl.getBoundingClientRect();
        if (first) {
          const fr0 = first.getBoundingClientRect();
          const visH = Math.min(fr0.bottom, dklr.bottom) - Math.max(fr0.top, dklr.top);
          if (visH < 43.5) bad.push(`${where} 펼친 덱 첫 카드 높이 부족 ${visH.toFixed(1)}`);
        }
        const dksEl = dkl.closest(".dks");
        for (let sib = dksEl?.nextElementSibling; sib; sib = sib.nextElementSibling) {
          if (!vis(sib)) continue;
          const [ox, oy] = inter(dklr, sib.getBoundingClientRect());
          if (ox > 0.5 && oy > 0.5) bad.push(`${where} 펼친 덱↔${cls(sib)} 겹침 ${ox.toFixed(1)}x${oy.toFixed(1)}`);
        }
      }
      for (const e of f.querySelectorAll("h1, h2, h3, b, span, p, small, em, button, .ulb > .fct .kv dt, .ulb > .fct .kv dd")) {
        if (!vis(e) || e.closest("svg")) continue;
        const hasText = [...e.childNodes].some(n => n.nodeType === 3 && n.data.trim());
        if (!hasText) continue;
        const r = e.getBoundingClientRect();
        if (r.width < 28 && r.height > 44) bad.push(`${where} 세로 찌그러짐 ${cls(e)} ${r.width.toFixed(1)}x${r.height.toFixed(1)}`);
      }
      return bad;
    };
    const start = f => { reset(); S.dev = d; S.light = l; S.tab = "job"; S.job = "J05"; S.mo = 1; S.x0 = 1; f(); S.dev = d; S.light = l; draw(); };
    const run = (where, f) => { count += 1; start(f); out.push(...audit(where)); };
    run("J05.0", () => { S.job = "J05"; S.mo = 0; });
    run("J05.3", () => { S.job = "J05"; S.mo = 3; });
    run("J06.1", () => { S.job = "J06"; S.mo = 1; });
    run("J16.1", () => { S.job = "J16"; S.mo = 1; });
    run("연결 끊김", () => { S.cd = "lost"; });
    run("카드 덱 펼침", () => { HD.sxgo(SIT.findIndex(x => x.ux === "카드 덱 펼침")); });
    run("작은 화면 접음", () => { HD.sxgo(SIT.findIndex(x => x.full === "가득 참 + Pixel 10")); S.pm = 1; });
    for (const id of ["pj1", "w_more", "x_info", "live1", "acct", "bots", "set", "ask"]) run(id, () => HD.view(id));
    run("모델 창", () => HD.sheet("model"));
    for (const tab of ["lim", "won", "tok"]) run(`사용량 ${tab}`, () => { HD.sheet("n_use"); S.ut = tab; S.ur = "week"; if (ph()) S.uo = 1; });
    for (const qt of ["질문 하나", "질문 셋", "접은 질문"]) run(qt, () => HD.sxgo(SIT.findIndex(x => x.qt === qt)));
    run("부품 갤러리", () => { S.tab = "gal"; });
    const caught = (where, f, css, word) => {
      start(f);
      const st = document.head.appendChild(document.createElement("style"));
      st.textContent = css;
      count += 1;
      if (!audit(where).some(x => x.includes(word))) out.push(`부정 검사 실패 ${where} ${word}`);
      st.remove();
    };
    caught("w_more", () => HD.view("w_more"), ".shh .ib:last-child{margin-right:-16px!important}", "좌우 벗어남");
    caught("부품 갤러리", () => { S.tab = "gal"; }, ".bare .pgw{width:calc(100% + 48px)!important}", "문서 가로 넘침");
    if (!ph()) caught("J05.1", () => { S.job = "J05"; S.mo = 1; }, ".desk .foot{margin-top:-24px!important}", "겹침");
    if (ph()) {
      caught("pj1", () => HD.view("pj1"), ".phone .sh3{margin-bottom:4px!important}.phone .sh3 .lk{margin-block:-8px!important}", "휴대폰 링크 겹침");
      caught("카드 덱 펼침", () => { HD.sxgo(SIT.findIndex(x => x.ux === "카드 덱 펼침")); }, ".dks.op .dkl{height:16px!important;max-height:16px!important}", "첫 카드 높이 부족");
      caught("카드 덱 펼침", () => { HD.sxgo(SIT.findIndex(x => x.ux === "카드 덱 펼침")); }, ".dks{margin-bottom:-24px!important}", "겹침");
    }
    return { out: [...new Set(out)], count };
  }, [device, light, width, height]);
  await page.close();
  assert.deepEqual(errors, [], at);
  assert.deepEqual(result.out, [], at);
  return result.count;
};

const kbViews = [["iPhone", 390, 480, 390, 844], ["Android", 360, 360, 360, 640], ["웹", 390, 480, 390, 844], ["웹", 360, 360, 360, 640], ["iPhone", 667, 200, 667, 375], ["웹", 667, 200, 667, 375]];
const kbCheck = async ([device, width, height, fullW, fullH, light]) => {
  const [page, errors] = await fresh(device, width, height, light, true);
  const at = `${device} ${width}x${height} ${light ? "라이트" : "다크"}`;
  const runAudit = () => page.evaluate(([d, l, vw, vh]) => {
    const out = [];
    let count = 0;
    const isLs = vw > vh && vw >= 500;
    const vis = e => {
      if (!e || !(e instanceof Element)) return false;
      const s = getComputedStyle(e);
      if (s.display === "none" || s.visibility === "hidden" || parseFloat(s.opacity) === 0) return false;
      const r = e.getBoundingClientRect();
      return r.width > 0.5 && r.height > 0.5;
    };
    const inter = (a, b) => [Math.min(a.right, b.right) - Math.max(a.left, b.left), Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top)];
    const audit = where => {
      const bad = [];
      const f = document.querySelector(".f");
      if (!f) return [`${where} 프레임 없음`];
      const fr = f.getBoundingClientRect();
      if (!f.matches(".phone.kb")) bad.push(`${where} .phone.kb 없음`);
      if (f.matches(".phone.ls") !== isLs) bad.push(`${where} 방향 오판 ls=${f.matches(".phone.ls")} expected=${isLs}`);
      if (vis(f.querySelector(".tabs"))) bad.push(`${where} 키보드 중 .tabs 노출`);
      if (document.documentElement.scrollWidth > vw + 1) bad.push(`${where} 문서 가로 넘침 ${document.documentElement.scrollWidth}>${vw}`);
      const mainBlocks = [".head", ".cnl", ".hbar", ".log", ".foot", ".tabs"].map(q => [q, f.querySelector(`.mid > ${q}, .f > ${q}`)]).filter(([, e]) => vis(e));
      for (let i = 0; i < mainBlocks.length; i++) {
        const [aq, a] = mainBlocks[i], ar = a.getBoundingClientRect();
        if (ar.bottom > fr.bottom + 1.5 || ar.right > fr.right + 1.5 || ar.top < fr.top - 1.5) bad.push(`${where} ${aq} 화면 밖`);
        for (let j = i + 1; j < mainBlocks.length; j++) {
          const [bq, b] = mainBlocks[j], [ox, oy] = inter(ar, b.getBoundingClientRect());
          if (ox > 0.5 && oy > 0.5) bad.push(`${where} ${aq}↔${bq} 겹침 ${ox.toFixed(1)}x${oy.toFixed(1)}`);
        }
      }
      if (where === "휴대폰 검색") {
        const head = $(".mid > .head"), input = $("#findQuery"), list = $("#log"), rows = $$(".finder-row");
        const h = box(head), results = box(list);
        if (document.activeElement !== input || !vis(input) || !head.contains(input)) bad.push("검색칸 초점 없음");
        if (h.height !== 48 || head.querySelector("h1") || f.querySelector(".flt") || head.children.length !== 3) bad.push("검색 머리줄 구성");
        if (Math.abs(results.top - h.bottom) > 0.5 || !rows.length || Math.abs(box(rows[0]).top - results.top) > 0.5 || box(rows[0]).bottom > results.bottom) bad.push("검색 결과 앞에 빈 줄 또는 첫 줄 잘림");
        for (const row of [head, ...rows]) {
          const r = box(row), children = [...row.children].map(box);
          const inset = row === head ? 0 : 12;
          if (children.some((c, i) => c.left < r.left + inset || c.right > r.right - inset || c.top < r.top + inset || c.bottom > r.bottom - inset || i && children[i - 1].right > c.left)) bad.push("검색 줄 여백 부족 또는 겹침");
        }
        list.scrollTop = list.scrollHeight;
        if (box(rows.at(-1)).bottom > results.bottom + 0.5) bad.push("검색 마지막 줄 잘림");
        return bad.concat(wide());
      }
      const comp = f.querySelector(".foot .comp");
      if (!vis(comp)) bad.push(`${where} 입력창 안 보임`);
      else {
        const cr = comp.getBoundingClientRect();
        if (cr.top < fr.top - 0.5 || cr.bottom > fr.bottom + 0.5 || cr.left < fr.left - 0.5 || cr.right > fr.right + 0.5) bad.push(`${where} 입력창 잘림`);
        const msg = comp.querySelector("textarea");
        if (!vis(msg) || msg.getBoundingClientRect().width < 72) bad.push(`${where} 입력칸 폭 부족 ${msg?.getBoundingClientRect().width?.toFixed(1)}`);
        const attach = comp.querySelector('[aria-label="붙이기"]'), mic = comp.querySelector('[aria-label="말하기"]'), model = comp.querySelector(".to");
        if (!vis(attach)) bad.push(`${where} 붙이기 버튼 안 보임`);
        if (!vis(mic)) bad.push(`${where} 말하기 버튼 안 보임`);
        if (!vis(model)) bad.push(`${where} 모델/방패 버튼 안 보임`);
        if (!isLs && where === "기본" && !vis(model?.querySelector(".tn"))) bad.push(`${where} 일반 대화 모델 이름 숨겨짐`);
        if (vis(model) && !vis(model.querySelector(".tn"))) {
          const icon = model.querySelector(".logo,.face");
          if (!vis(icon) || Math.abs(box(icon).left + box(icon).right - box(model).left - box(model).right) > 2) bad.push(`${where} 모델 아이콘 중심 1px 초과`);
        }
        if (where.startsWith("질문과 파일")) {
          const files = comp.querySelector(".ats");
          if (!vis(files) || !vis(msg) || box(files).bottom > box(msg).top + 1 || !vis(f.querySelector(".foot .qsq:not(.cl)"))) bad.push(`${where} 질문 또는 첨부 줄 가림`);
        }
        const send = comp.querySelector(".send");
        if (!vis(send)) bad.push(`${where} 보내기 버튼 안 보임`);
        else {
          const sr = send.getBoundingClientRect();
          if (sr.top < fr.top - 0.5 || sr.bottom > fr.bottom + 0.5 || sr.left < fr.left - 0.5 || sr.right > fr.right + 0.5) bad.push(`${where} 보내기 버튼 잘림`);
        }
      }
      const qsq = f.querySelector(".foot .qsq");
      if (qsq && !qsq.classList.contains("cl")) {
        const qr = qsq.getBoundingClientRect(), qb = qsq.querySelector(".qsb"), qm = qsq.querySelector("#qmsg"), qf = qsq.querySelector(".qsf"), qn = qsq.querySelector(".qsn"), qp = qsq.querySelector(".qsprev");
        if (!vis(qsq) || qr.bottom > fr.bottom + 0.5 || qr.top < fr.top - 0.5) bad.push(`${where} 질문 카드 잘림`);
        if (!qb || qb.getBoundingClientRect().height < 40) bad.push(`${where} 질문 본문 높이 부족 ${qb?.getBoundingClientRect().height?.toFixed(1)}`);
        if (where.startsWith("질문과 파일") && qb) {
          if (inter(box(qb), qr)[1] < 40) bad.push(`${where} 펼칠 때 질문 가림`);
          if (qsq.scrollHeight > qsq.clientHeight + 1) {
            if (!["scroll", "auto"].includes(getComputedStyle(qsq).overflowY)) bad.push(`${where} 질문 스크롤 불가`);
            qsq.scrollTop = qsq.scrollHeight;
          }
          if (qn && box(qn).top < qr.top - 1) bad.push(`${where} 아래로 내린 뒤 버튼 가림`);
        }
        if (qm && (!vis(qm) || qm.getBoundingClientRect().bottom > qr.bottom + 1 || qm.getBoundingClientRect().top < qr.top - 1)) bad.push(`${where} 기타 답변 칸 잘림`);
        if (!qf || !vis(qn) || qn.getBoundingClientRect().bottom > qr.bottom + 1 || qn.getBoundingClientRect().right > qr.right + 1) bad.push(`${where} 질문 하단 버튼 잘림`);
        if (qp && (!vis(qp) || qp.getBoundingClientRect().bottom > qr.bottom + 1)) bad.push(`${where} 질문 이전 버튼 잘림`);
      }
      const dkl = f.querySelector(".dks.op .dkl");
      if (dkl && getComputedStyle(dkl).display !== "none" && getComputedStyle(dkl).visibility !== "hidden") {
        const dklr = dkl.getBoundingClientRect(), dksEl = dkl.closest(".dks");
        for (let sib = dksEl?.nextElementSibling; sib; sib = sib.nextElementSibling) {
          if (!vis(sib)) continue;
          const [ox, oy] = inter(dklr, sib.getBoundingClientRect());
          if (ox > 0.5 && oy > 0.5) bad.push(`${where} 펼친 덱↔다음 요소 겹침 ${ox.toFixed(1)}x${oy.toFixed(1)}`);
        }
        const first = dkl.querySelector(".dkc");
        if (first) {
          const fr0 = first.getBoundingClientRect();
          const visH = Math.min(fr0.bottom, dklr.bottom) - Math.max(fr0.top, dklr.top);
          if (visH < 43.5) bad.push(`${where} 펼친 덱 첫 카드 높이 부족 ${visH.toFixed(1)}`);
        }
      }
      return bad;
    };
    const start = f => { reset(); S.dev = d; S.light = l; S.tab = "job"; S.job = "J05"; S.mo = 1; S.x0 = 1; f(); S.dev = d; S.light = l; draw(); };
    const run = (where, f) => { count += 1; start(f); out.push(...audit(where)); };
    run("기본", () => { S.mo = 3; });
    run("추천 문구", () => { S.mo = 1; HD.no(); if (!document.querySelector(".comp.sg")) S.sgx = ""; });
    start(() => { S.mo = 1; HD.no(); });
    if (!document.querySelector(".f .comp.sg")) out.push("추천 문구 상태(.comp.sg) 미생성");
    run("연결 끊김", () => { S.cd = "lost"; });
    run("카드 덱 펼침", () => { HD.sxgo(SIT.findIndex(x => x.ux === "카드 덱 펼침")); });
    run("파일 붙임", () => { HD.sxgo(SIT.findIndex(x => x.t === "파일을 여러 개 붙였을 때")); });
    run("질문 셋", () => { HD.sxgo(SIT.findIndex(x => x.qt === "질문 셋")); });
    run("질문 마지막", () => { HD.sxgo(SIT.findIndex(x => x.qt === "질문 셋")); S.qs.n = 2; });
    if (!isLs) {
      const question = SIT.find(x => x.qt === "질문 셋");
      const { att } = SIT.find(x => x.t === "파일을 여러 개 붙였을 때");
      SIT.push({ ...question, att });
      try {
        run("질문과 파일", () => HD.sxgo(SIT.length - 1));
        run("질문과 파일 끊김", () => { HD.sxgo(SIT.length - 1); S.cd = "lost"; S.qs.n = 2; });
      } finally {
        SIT.pop();
      }
    }
    run("질문 끊김", () => { HD.sxgo(SIT.findIndex(x => x.qt === "질문 셋")); S.cd = "lost"; });
    run("휴대폰 검색", () => HD.go("find"));
    const input = $("#findQuery");
    input.value = "저장";
    input.dispatchEvent(new InputEvent("input", { bubbles: true, isComposing: true }));
    if (document.activeElement !== input || $$(".finder-row").length !== 1 || !$(".finder-row .logo") || !$(".finder-row").innerText.includes("PR #482")) out.push("한글 조합 중 검색 결과 또는 초점 오류");
    $('.finder [data-a="sheet:findFilters"]').click();
    const project = $(".find-project select");
    if ($$(".find-options button").length !== 4 || box(project).bottom > box($(".sheet .list")).bottom + 0.5) out.push("검색 필터 잘림");
    project.value = "결제 서버";
    project.dispatchEvent(new Event("change", { bubbles: true }));
    const dot = $(".finder .dot");
    if (!dot || getComputedStyle(dot).backgroundColor !== getComputedStyle($(".f")).color || !$(".find-results .none")) out.push("프로젝트 변경 직후 결과 또는 무채색 표시 오류");
    $(".sheet .shh [data-a=close]").click();
    if (!$(".finder .dot") || !$(".find-results .none") || $("#findQuery").value !== "저장") out.push("프로젝트 필터 또는 검색어 유지 실패");
    $('.finder [data-a="sheet:findFilters"]').click();
    $(".find-project select").selectedIndex = 0;
    $(".find-project select").dispatchEvent(new Event("input", { bubbles: true }));
    if ($(".finder .dot") || !$(".finder-row")) out.push("프로젝트 초기화 직후 결과 또는 표시 오류");
    $('[data-a="zk:findStatus:wait"]').click();
    $(".sheet .shh [data-a=close]").click();
    if (!$(".finder .dot") || !$('.finder-row[data-a="job:J05"]')) out.push("답 기다림 필터 오류");
    $('.finder [data-a="back"]').click();
    if (S.at !== "chat") out.push("검색에서 뒤로 가기 실패");
    start(() => { S.cd = "lost"; HD.go("find"); });
    $('.finder [data-a="sheet:findFilters"]').click();
    if (!$(".find-project select")) out.push("연결이 끊긴 상태에서 검색 필터 열기 실패");
    start(() => { S.mo = 0; });
    const st = document.head.appendChild(document.createElement("style"));
    st.textContent = ".phone.kb .tabs{display:flex!important}";
    count += 1;
    if (!audit("부정 검사 탭").some(x => x.includes(".tabs 노출"))) out.push("부정 검사 실패 .tabs 노출");
    st.remove();
    return { out: [...new Set(out)], count };
  }, [device, light, width, height]);
  const res = await runAudit();
  await page.setViewportSize({ width: fullW, height: fullH });
  const restored = await page.evaluate(() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => {
    const f = document.querySelector(".f");
    const t = f?.querySelector(".tabs");
    const s = t ? getComputedStyle(t) : null;
    done({ kb: !!f?.matches(".phone.kb"), tabs: !!t && s.display !== "none" && t.getBoundingClientRect().height > 0.5 });
  }))));
  assert.deepEqual(errors, [], at);
  assert.deepEqual(res.out, [], at);
  assert.equal(restored.kb, false, `${at} 키보드 해제 후 .phone.kb 잔존`);
  assert.equal(restored.tabs, true, `${at} 키보드 해제 후 .tabs 미복원`);
  let extra = 2;
  if (device === "iPhone" && fullW === 390 && fullH === 844) {
    const vv = await page.evaluate(() => {
      const desc = Object.getOwnPropertyDescriptor(window, "visualViewport");
      const listeners = [];
      const mock = { height: 480, width: 390, addEventListener: (k, fn) => listeners.push([k, fn]), removeEventListener: () => {} };
      Object.defineProperty(window, "visualViewport", { configurable: true, get: () => mock });
      draw();
      const f = document.querySelector(".f");
      const openState = { kb: f.matches(".phone.kb"), ls: f.matches(".phone.ls"), vvh: f.style.getPropertyValue("--vvh"), tabsHidden: getComputedStyle(f.querySelector(".tabs")).display === "none" };
      mock.height = 844;
      draw();
      const f2 = document.querySelector(".f");
      const closeState = { kb: f2.matches(".phone.kb"), vvh: f2.style.getPropertyValue("--vvh"), tabsShown: getComputedStyle(f2.querySelector(".tabs")).display !== "none" };
      if (desc) Object.defineProperty(window, "visualViewport", desc);
      return { openState, closeState };
    });
    assert.deepEqual(vv.openState, { kb: true, ls: false, vvh: "480px", tabsHidden: true }, `${at} visualViewport 열림`);
    assert.deepEqual(vv.closeState, { kb: false, vvh: "", tabsShown: true }, `${at} visualViewport 닫힘`);
    extra += 2;
  }
  await page.close();
  return res.count + extra;
};

const scrollDockViews = [["iPhone", 390, 844, true], ["Android", 320, 640, true], ["모바일 웹", 568, 320, true], ["웹", 768, 1024, true], ["Mac", 1440, 900, false]];
const scrollDock = async ([device, width, height, touch, light]) => {
  const [page, errors] = await fresh(device, width, height, light, touch);
  const result = await page.evaluate(async ([dev, light, tone]) => {
    const gray = eval(`(${tone})`);
    const monochrome = e => {
      const s = getComputedStyle(e);
      const shadows = s.boxShadow.match(/rgba?\([^)]+\)/g) || [];
      return [s.color, s.backgroundColor, s.borderTopColor, s.outlineColor, s.stroke, s.fill, ...shadows].every(c => c === "none" || gray(c));
    };
    const failures = [];
    let count = 0;
    for (const mr of ["기기와 에이전트", "한 개 열림", "두 개 열림", "에이전트만", "없음"]) {
      HD.sxgo(SIT.findIndex(x => x.mr === (mr === "없음" ? "기기와 에이전트" : mr)));
      Object.assign(S, { dev, light });
      if (mr === "없음") Object.assign(S, { mdv: [], workers: [] });
      draw();
      const check = (state, scrolled, hidden = false, issues = failures) => {
        count++;
        const expect = (ok, reason) => { if (!ok) issues.push([mr, state, reason]); };
        const dock = $(".activity-dock"), log = $("#log"), comp = box($(".foot .comp"));
        const pill = $(".live-activity"), arrow = $(".toe"), active = mr !== "없음";
        const size = $(".phone.and") ? 48 : touchUI() ? 44 : 36;
        const visible = e => !!e && box(e).width > 0 && getComputedStyle(e).visibility === "visible";
        expect($$(".foot .activity-dock").length === 1 && dock?.contains(arrow), "하단 도구 모음 개수");
        expect(visible(pill) === (active && !hidden), "캡슐 표시");
        expect(visible(arrow) === (scrolled && !hidden), "맨 아래로 표시");
        for (const e of [document.documentElement, ...$$(".mid,.foot,.comp,.drawer,.activity-dock,.live-activity,.toe")]) {
          expect(e.scrollWidth <= e.clientWidth, `${e.className} 가로 넘침`);
        }
        if (hidden || !active && !scrolled) {
          expect(dock && !box(dock).height && !box(dock).width, "숨긴 자리가 남음");
          return;
        }
        if (!dock || !arrow) return;
        for (const e of [dock, ...dock.querySelectorAll("*")].filter(visible)) expect(monochrome(e), `색이 있음 ${e.className}`);
        if (active) expect(getComputedStyle(arrow).transitionDuration === "0s", "움직임 줄이기에서 전환이 남음");
        const r = box(dock), first = box(pill || arrow), last = scrolled ? box(arrow) : first;
        expect(r.height === size && r.left === first.left && r.right === last.right, "도구 모음 크기");
        expect(Math.abs(first.left + last.right - comp.left - comp.right) <= 1, "가운데 정렬");
        expect(r.top >= box(log).bottom && comp.top - r.bottom === 8 && r.left >= comp.left && r.right <= comp.right, "대화 또는 입력창 겹침");
        if (scrolled) {
          expect(last.width === size && last.height === size && last.top === first.top, "원형 버튼 크기 또는 정렬");
          expect(!arrow.disabled && arrow.getAttribute("aria-label") === "맨 아래로", "버튼 이름 또는 동작");
          const style = getComputedStyle(arrow);
          expect(style.borderRadius === "50%" && !arrow.textContent.trim(), "아이콘 전용 원형 버튼");
          if (active) {
            const surface = getComputedStyle(pill);
            expect(["backgroundColor", "border", "boxShadow"].every(k => style[k] === surface[k]), "캡슐과 버튼의 면 또는 그림자");
            expect(last.left - first.right === 8 && first.height === size, "캡슐과 버튼 간격 또는 높이");
          }
        }
      };
      const log = $("#log");
      log.scrollTop = log.scrollHeight;
      ovf();
      check("맨 아래", false);
      log.scrollTop = 0;
      ovf();
      check("위로 스크롤", true);
      if (mr === "한 개 열림" && ph()) {
        const label = $(".device-pill span"), name = label.textContent;
        label.textContent = name.repeat(12);
        check("긴 기기 이름", true);
        const style = getComputedStyle(label);
        if (label.scrollWidth <= label.clientWidth || style.overflow !== "hidden" || style.textOverflow !== "ellipsis" || style.whiteSpace !== "nowrap") failures.push([mr, "긴 기기 이름 말줄임"]);
        label.textContent = name;
      }
      if (mr === "없음") {
        const arrow = $(".toe"), issues = [];
        arrow.style.backgroundColor = "#3d8bff";
        check("일부러 깨기", true, false, issues);
        arrow.style.removeProperty("background-color");
        if (!issues.some(([, , reason]) => reason.includes("색이 있음 toe"))) failures.push([mr, "버튼 색을 일부러 바꿔도 통과"]);
      }
      if (ph()) {
        S.kb = 1;
        vvs();
        ovf();
        check("키보드 열림", true, true);
        S.kb = 0;
        vvs();
        ovf();
        check("키보드 닫힘", true);
      }
      if (ph() || nrw()) {
        HD.sheet("nav");
        draw();
        if (!$(".drawer")) failures.push([mr, "서랍 없음"]);
        check("서랍 열림", true, true);
        HD.close();
        draw();
        check("서랍 닫힘", true);
      }
      await new Promise(requestAnimationFrame);
      if (mr === "기기와 에이전트") S.mm = "more";
      if (mr === "두 개 열림") S.um = "h";
      $(".toe").click();
      const end = $("#log");
      if (S.mm || S.um) failures.push([mr, "메뉴가 남음"]);
      if (end.scrollHeight - end.clientHeight - end.scrollTop > 1) failures.push([mr, "움직임 줄이기에서 즉시 이동 실패"]);
      let hiddenOnScroll = false;
      end.addEventListener("scroll", () => { hiddenOnScroll = $(".toe").disabled; }, { once: true });
      await new Promise(requestAnimationFrame);
      if (!hiddenOnScroll) failures.push([mr, "스크롤 이벤트에서 버튼이 꺼지지 않음"]);
      check("맨 아래 복귀", false);
    }
    return { count, failures };
  }, [device, light, gray.toString()]);
  if (device === "Mac") {
    await page.emulateMedia({ reducedMotion: "no-preference" });
    const motion = await page.evaluate(async () => {
      HD.sxgo(SIT.findIndex(x => x.mr === "기기와 에이전트"));
      draw();
      const log = $("#log"), arrow = $(".toe");
      const remaining = () => log.scrollHeight - log.clientHeight - log.scrollTop;
      log.scrollTop = 0;
      await new Promise(requestAnimationFrame);
      const transitions = arrow.getAnimations();
      const durations = Object.fromEntries(transitions.map(t => [t.transitionProperty, t.effect.getTiming().duration]));
      await Promise.all(transitions.map(t => t.finished));
      arrow.click();
      const smooth = remaining() > 1;
      for (let frame = 0; frame < 120 && (remaining() > 1 || !arrow.disabled); frame++) await new Promise(requestAnimationFrame);
      await Promise.all(arrow.getAnimations().map(t => t.finished));
      return { durations, smooth, hidden: remaining() <= 1 && arrow.disabled && getComputedStyle(arrow).visibility === "hidden" };
    });
    for (const k of ["margin-left", "margin-right", "transform", "opacity", "visibility"]) assert.equal(motion.durations[k], 180, k);
    assert.ok(motion.smooth && motion.hidden, "부드럽게 이동한 뒤 맨 아래로 버튼 숨기기");
  }
  await page.close();
  assert.deepEqual(errors, []);
  assert.deepEqual(result.failures, [], `${device} ${width}×${height} ${light}`);
  return result.count;
};

const deviceViews = [
  ...["Mac", "웹"].flatMap(d => [[1440, 900], [1100, 800], [960, 720], [680, 720]].map(([w, h]) => [d, w, h, false])),
  ["웹", 768, 1024, true],
  ...["iPhone", "Android", "모바일 웹"].flatMap(d => [[390, 844], [360, 640], [667, 375], [568, 320], [390, 480], [360, 360], [667, 200]].map(([w, h]) => [d, w, h, true]))
];
const ergonomics = async ([device, width, height, touch, light]) => {
  const [page, errors] = await fresh(device, width, height, light, touch);
  const at = `${device} ${width}×${height} ${light}`;
  const result = await page.evaluate(([dev, light, touch]) => {
    let count = 0;
    const failures = new Map();
    const visible = e => e && box(e).width && getComputedStyle(e).visibility !== "hidden";
    const name = e => e.className || e.tagName;
    const start = (where, prepare) => {
      reset();
      Object.assign(S, { dev, light, job: "J05", mo: 1, x0: 1 });
      prepare();
      Object.assign(S, { dev, light });
      draw();
      audit(where);
    };
    const audit = where => {
      count++;
      const frame = $(".f"), bounds = box(frame), dialog = frame.querySelector('[aria-modal=true]'), root = dialog || frame;
      const fail = reason => { if (!failures.has(reason)) failures.set(reason, where); };
      const all = q => [...root.querySelectorAll(q)].filter(visible);
      if (frame.scrollWidth > frame.clientWidth + 1 || document.documentElement.scrollWidth > innerWidth) fail("화면 가로 넘침");
      if (dialog) {
        const r = box(dialog);
        if (r.left < -1 || r.top < -1 || r.right > bounds.right + 1 || r.bottom > bounds.bottom + 1) fail("창 잘림");
        if (ph() && dialog.matches(".sheet:not(.mir)")) {
          if (Math.abs(bounds.bottom - r.bottom) > 1) fail("시트가 바닥에서 떨어짐");
          if (!land() && (!visible(dialog.querySelector(".grab")) || r.top < box($(".stat")).bottom - 1)) fail("손잡이 또는 상태 줄");
          if (parseFloat(getComputedStyle(dialog).paddingBottom) < (kb() && land() ? 4 : 12)) fail("시트 하단 여백");
        }
        if (!ph() && dialog.matches(".win:not(.mdk)") && Math.abs(r.top + r.bottom - bounds.bottom) > 1) fail("창 중앙 정렬");
      }
      for (const e of all("button,input,textarea,select,summary")) {
        const r = box(e), size = touch ? 44 : 28;
        if (Math.min(r.width, r.height) < size - .5) fail(`누르는 곳 ${name(e)} < ${name(e.parentElement)} ${r.width}×${r.height}`);
        if (touch && e.matches(".mm") && +getComputedStyle(e).opacity === 0) fail("숨은 메시지 메뉴");
      }
      if (touch && all(".qk,[data-a='go:keysc']").length) fail("터치에 단축키 표시");
      for (const e of all(".log,.list,.mid,.comp,.dock,.drawer,.sdm,.qsb,.pgx,.mdo,.mdb,.sdi,.foot,.sheet,.head,.shh,.acts,.rw,.mmn,.sgm,.uhd,.srf,.ask,.live-activity,.live-activity button,.agent-meta")) {
        if (e.scrollWidth > e.clientWidth + 1) fail(`${name(e)} 가로 넘침 ${e.scrollWidth - e.clientWidth}`);
        if (e.matches(".list,.sdm,.qsb") && e.children.length && e.scrollHeight > e.clientHeight && e.clientHeight < 44) fail(`${name(e)} 스크롤 높이 ${e.clientHeight}`);
      }
      for (const parent of [root, ...all(".mid,.head,.shh,.bar,.acts,.qsh,.sgm,.srf>div,.mdh,.mdb,.mdr,.uhd,.find-options,.rw,.tabs,.pgx,.ss,.sheet,.side,.sdi,.foot>div,.live-activity,.live-activity button,.agents-sheet .list,.agent-row .tx,.agent-meta")]) {
        const rects = [...parent.children].filter(e => visible(e) && !/absolute|fixed/.test(getComputedStyle(e).position)).map(e => [e, box(e)]);
        for (const [n, [e, a]] of rects.entries()) {
          for (const [other, b] of rects.slice(n + 1)) {
            if (Math.min(a.right, b.right) - Math.max(a.left, b.left) > .5 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > .5) fail(`${name(parent)} 겹침 ${name(e)} ↔ ${name(other)}`);
          }
        }
      }
      for (const e of all(".ask,.me,.alt,.uc,.ugc,.ofl,.hno,.sft>div,.std>div,.frm>div:not(.sheet *,.dock *)")) {
        const style = getComputedStyle(e);
        if (["Top", "Bottom", "Left", "Right"].some(k => parseFloat(style["padding" + k]) < 12)) fail(`${name(e)} 카드 여백 ${style.padding}`);
      }
      for (const e of all(".sgm button,.finder-row,.pgx button.rw,.sheet button.rw")) {
        const style = getComputedStyle(e);
        if (Math.min(parseFloat(style.paddingLeft), parseFloat(style.paddingRight)) < 8) fail(`${name(e)} 줄 여백 ${style.padding}`);
      }
      if (ph() && kb() && (visible($(".tabs")) || visible($(".live-activity")))) fail("키보드 위에 탭 또는 실행 상태");
      if (visible($(".head.finder")) && box($(".head.finder")).height !== 48) fail("검색 머리줄 높이");
    };
    for (const [mr, deviceText, agentText] of [["두 개 열림", "기기 2대 열림", ""], ["에이전트만", "", "4/4 실행 중"], ["기기와 에이전트", "2", "4/4"]]) {
      const open = () => start(mr, () => HD.sxgo(SIT.findIndex(x => x.mr === mr)));
      open();
      const pill = $(".live-activity"), buttons = $$(".live-activity button");
      const expect = (ok, reason) => { if (!ok) failures.set(reason, mr); };
      expect($$(".foot .live-activity").length === 1 && buttons.length === (deviceText && agentText ? 2 : 1), "실행 상태 개수");
      expect(buttons.map(b => b.textContent).join("|") === [deviceText, agentText].filter(Boolean).join("|"), "실행 상태 문구 또는 순서");
      expect(!agentText || !$(".foot .dks"), "하위 작업 카드 중복");
      if (!kb()) {
        const r = box(pill), input = box($(".foot .comp"));
        expect(r.height >= (touch ? 44 : 36) && buttons.every(b => box(b).height === r.height), "실행 상태 높이");
        expect(Math.abs(r.left + r.right - input.left - input.right) < 1 && input.top - r.bottom === 8, "입력창 위 가운데 정렬");
        if (deviceText) {
          $(".device-pill").click();
          expect(visible($(ph() ? ".mir" : ".dock .mbar")), "실행 화면 열기");
          open();
        }
      }
      if (!agentText) continue;
      if (kb()) { HD.sheet("n_c_sub"); draw(); }
      else $(".agents-pill").click();
      audit(mr + " 목록");
      expect($$('[role="dialog"]').length === 1 && $(".agents-sheet .shh small")?.textContent === "4개 실행 중", "에이전트 머리줄");
      expect($$(".agent-row .agent-dot.run").length === 4 && $$(".agent-meta .logo").length === 4 && $$(".agent-stop").length === 0, "에이전트 상태와 개별 멈춤 제거");
      const list = $(".agents-sheet .list");
      list.scrollTop = list.scrollHeight;
      expect(box($$(".agent-row").at(-1)).bottom <= box(list).bottom + 1, "마지막 작업 가림");
      $(".agent-row .ib:last-child").click();
      audit(mr + " 상세");
      expect($$('[role="dialog"]').length === 1 && $(".agent-info")?.textContent.includes("fix/steps"), "작업 상세");
      $('.sheet [aria-label="뒤로"]').click();
      $('.agents-sheet [aria-label="닫기"]').click();
      expect(!$(".sheet"), "에이전트 시트 닫기");
    }
    start("끝난 작업 포함", () => Object.assign(S, { mo: 4, sheet: "n_c_sub" }));
    if (!$(".agent-dot.ok") || $$(".agent-stop").length || $(".agents-pill")?.textContent !== "3/4") failures.set("완료 표시 또는 개수", "끝난 작업 포함");
    start("긴 작업 목록", () => {
      S.mo = 4;
      S.sheet = "n_c_sub";
      S.workers = Array.from({ length: 24 }, (_, n) => [SUBT[0][0], "기록이 중복되는 날짜와 운영체제별 차이를 찾아 걸음 수를 다시 계산하기 ".repeat(3), 329, "run", "fix/steps-" + n]);
    });
    const longList = $(".agents-sheet .list"), title = $(".agent-row b");
    longList.scrollTop = longList.scrollHeight;
    if (box(title).height > parseFloat(getComputedStyle(title).lineHeight) * 3 + 1 || !longList.scrollTop || box($$(".agent-row").at(-1)).bottom > box(longList).bottom + 1) failures.set("제목 줄 수 또는 마지막 작업 가림", "긴 작업 목록");
    for (const id of Object.keys(X)) start(id, () => HD.view(id));
    SIT.forEach((x, n) => start(x.t, () => HD.sxgo(n)));
    for (const job in J) J[job].mo.forEach((_, mo) => start(`${job}.${mo}`, () => Object.assign(S, { job, mo })));
    for (const sheet of ["model", "pan", "nav", "to", "ppl", "add"]) start(sheet, () => HD.sheet(sheet));
    for (const um of ["h", "p"]) start("사용량 " + um, () => Object.assign(S, { sheet: "n_use", uo: 1, um }));
    if (ph()) {
      for (const id of Object.keys(listModes)) {
        start(id, () => HD.view(id));
        if ($(".pgx>.sgm") || box($(".head")).height > 48) failures.set(id, "고정 필터 줄");
        $(".head .filter-trigger").click();
        audit(id + " 필터");
        $(".sheet [data-a='listMode:1']").click();
        if ($(".sheet") || !$(".filter-trigger .dot")) failures.set(id, "필터 적용");
      }
      for (const id of ["pj", "set", "work"]) {
        start(id, () => HD.view(id));
        const field = $(".head #listQuery"), first = $(".pgx .rw");
        field.value = first.querySelector("b").textContent;
        field.dispatchEvent(new Event("input", { bubbles: true }));
        if (!visible(first) || !$(".pgx .rw[hidden]")) failures.set(id, "목록 검색");
      }
    }
    return { count, failures: [...failures] };
  }, [device, light, touch]);
  await page.close();
  assert.deepEqual(errors, [], at);
  assert.deepEqual(result.failures, [], at);
  return result.count;
};

const pinViews = [["웹", 1440, 900], ["Mac", 1440, 900], ["웹", 768, 1024], ["웹", 390, 844], ["iPhone", 390, 844], ["Android", 390, 844], ["모바일 웹", 844, 390], ["웹", 844, 390]];
const conversationPins = async ([dev, width, height], light) => {
  const errors = [];
  const page = await newPage(width, { viewport: { width, height }, hasTouch: width < 1000 });
  page.on("pageerror", e => errors.push(e.message));
  await page.goto(page0);
  const result = await page.evaluate(([dev, light]) => {
    reset();
    Object.assign(S, { dev, light, bare: 1, job: "J05", mo: 1 });
    const nav = () => { if (ph() || nrw()) HD.sheet("nav"); draw(); };
    const all = q => [...document.querySelectorAll(".f " + q)];
    const one = q => all(q)[0];
    const expect = (ok, text) => { if (!ok) throw Error([dev, innerWidth, light, text].join(" ")); };
    const click = q => { expect(one(q) && !one(q).disabled, q); one(q).click(); };
    const pin = (k, scope = ".side") => click(scope + ' [data-a="pin:' + k + '"]');
    const box = e => e.getBoundingClientRect();
    const audit = () => {
      for (const e of all(":is(.side,.sdm,.pin-group,.pin-row,.pin-row .rw,.pin-row .tx>*,.sheet,.pgx,.pin-heading)")) {
        expect(e.scrollWidth <= e.clientWidth, "넘침 " + e.className + e.textContent);
      }
      for (const e of all(":is(.pin-row,.pin-group,.sdm)")) {
        const children = [...e.children].map(box);
        for (let n = 1; n < children.length; n++) {
          const a = children[n - 1], b = children[n];
          expect(a.right <= b.left || a.bottom <= b.top, "겹침 " + e.className);
        }
      }
      for (const e of all(':is(.pin-row button,.pin-heading,[data-a^="pin:"])')) {
        const { width, height } = box(e);
        expect(Math.min(width, height) >= (touchUI() ? 44 : 28), "누를 크기 " + e.outerHTML);
      }
    };
    const check = ids => {
      const rows = all('.side .pin-group [data-a^="job:"]').map(e => e.dataset.a.slice(4));
      expect(rows.join() === ids.join(), "고정 순서 " + rows);
      expect(!!one(".side .pin-group") === !!ids.length, "빈 고정 영역");
      for (const k of ids) expect(all('.side [data-a="job:' + k + '"]').length === 1, "중복 " + k);
      audit();
    };
    nav();
    check([]);
    pin("J05");
    check(["J05"]);
    expect(one(".pin-group small").textContent === J.J05.p && S.job === "J05", "프로젝트 이름 또는 현재 대화");
    pin("J07");
    check(["J07", "J05"]);
    S.dev = dev === "Mac" ? "iPhone" : "Mac";
    S.sheet = ""; nav(); check(["J07", "J05"]);
    S.dev = dev; S.sheet = ""; nav();
    expect(!one(".pin-group .pin-row").querySelector("small"), "일반 대화의 프로젝트");
    expect(!one(".side .flt"), "사이드바 상태 필터 제거");
    for (const k of ["J06", "J08", "J17"]) pin(k);
    check(["J17", "J08", "J06", "J07", "J05"]);
    click(".pin-heading");
    expect(!one(".pin-group .pin-row") && one(".pin-heading").textContent.includes("5"), "접기");
    click(".pin-heading");
    pin("J06");
    pin("J17");
    check(["J08", "J07", "J05"]);
    HD.go("pj1"); draw(); audit();
    expect(one('.pgx .pin-row [data-a^="job:"]').dataset.a === "job:J08", "프로젝트 고정 순서");
    pin("J08", ".pgx");
    expect(one('.pgx .pin-row [data-a^="job:"]').dataset.a === "job:J05", "프로젝트 정렬 복구");
    if (ph()) {
      HD.go("pj"); draw(); audit();
      expect(all('.pgx [data-a="job:J05"]').length === 1, "프로젝트 목록 중복");
      const input = one("#listQuery");
      input.value = J.J06.p;
      input.dispatchEvent(new Event("input", { bubbles: true }));
      expect(one(".pgx .pin-group").hidden && one('.pgx [data-a="pin:J06"]').getClientRects().length, "프로젝트 검색");
      HD.go("find"); Z.v.findQuery = J.J05.t; draw();
      expect(all(".finder-row").length === 1 && one(".finder-row .pin-mark"), "검색 결과 표시");
    }
    HD.job("J05"); HD.sheet("n_c_more"); draw(); audit();
    expect(one('.sheet [data-a="pin:J05"]').textContent === "고정 해제", "해제 메뉴");
    pin("J05", ".sheet");
    nav(); check(["J07"]); pin("J07"); check([]);
    HD.sheet("n_c_more"); draw();
    expect(one('.sheet [data-a="pin:J05"]').textContent === "고정하기", "고정 메뉴");
    pin("J05", ".sheet");
    nav(); check(["J05"]);
    HD.sheet("n_c_more"); draw(); click('[data-a="sheet:n_c_keep"]'); click(".sheet .acts .p");
    nav(); check([]);
    expect(!one('.side [data-a="job:J05"]'), "보관한 대화");
    HD.sxgo(SIT.findIndex(x => x.ux === "대화 고정")); draw();
    check(["J05", "J07"]);
    return 1;
  }, [dev, light]);
  const key = '.side [data-a="pin:J07"]';
  if (width === 1440) {
    await page.focus(key);
    await page.keyboard.press("Space");
    assert.equal(await page.locator(key).getAttribute("aria-pressed"), "false");
    assert.equal(await page.locator(key).evaluate(e => e === document.activeElement), true);
    await page.keyboard.press("Enter");
  } else {
    await page.tap(key);
    assert.equal(await page.locator(key).getAttribute("aria-pressed"), "false");
    await page.tap(key);
  }
  assert.equal(await page.locator(key).getAttribute("aria-pressed"), "true");
  await page.close();
  assert.deepEqual(errors, []);
  return result;
};

const themes = devices.flatMap(d => [[d, 0], [d, 1]]);
const sum = async list => (await Promise.all(list)).reduce((a, b) => a + b, 0);
const commonParts = async light => {
  const errors = [];
  const page = await open(errors);
  await page.evaluate(l => { reset(); S.light = l; S.tab = "gal"; draw(); }, light);
  const box = page.getByRole("checkbox", { name: "알림 받기" });
  await box.focus();
  assert.notEqual(await box.evaluate(e => getComputedStyle(e.parentElement).outlineStyle), "none", "체크박스 초점 표시");
  await page.keyboard.press("Space");
  assert.equal(await box.isChecked(), true, "Space로 고르기");
  await page.evaluate(() => draw());
  assert.equal(await box.isChecked(), true, "다시 그린 뒤 고른 값");
  assert.equal(await page.getByRole("checkbox", { name: "고를 수 없음" }).isDisabled(), true, "끈 체크박스");
  assert.deepEqual(await page.locator("i.nck").evaluateAll(marks => marks.filter(e => e.tabIndex >= 0 || e.closest("button,label") || e.querySelector("input") || e.getAttribute("aria-hidden") !== "true").length), 0, "읽기 전용 상태 표시");
  await page.locator(".npg").getByRole("button", { name: "다음" }).click();
  await page.locator(".flr").getByRole("button", { name: "도구 연결" }).press("Enter");
  assert.deepEqual(await page.locator(".flr button").evaluateAll(steps => steps.map(e => [e.getAttribute("aria-current"), e.disabled])), [["step", false], [null, true], [null, true]], "단계 되돌아가기");
  assert.deepEqual(await page.evaluate(() => { const e = document.createElement("div"); e.innerHTML = C.flow(J.J05.flow, 3); return [e.firstChild.className.trim(), e.querySelectorAll("li>.wh").length, e.querySelectorAll("button").length]; }), ["flw", 5, 0], "맡은 이가 있는 흐름");
  assert.deepEqual(errors, []);
  await page.close();
};

const shell = async () => {
  const errors = [];
  const page = await newPage(1440, { viewport: { width: 1440, height: 900 } });
  page.setDefaultTimeout(5000);
  page.on("pageerror", error => errors.push(error.message));
  const frame = page.frameLocator("iframe").first();
  const panel = frame.locator('[data-part="thread-panel"]');
  const input = frame.locator('[data-part="input"]');
  const excluded = async () => {
    const labels = await frame.locator("body").evaluate(body => [
      body.innerText,
      ...Array.from(body.querySelectorAll("[aria-label],[title]"), el => [el.ariaLabel, el.title].join(" ")),
    ].join("\n"));
    assert.doesNotMatch(labels, /전체 봇 (?:멈춤|중지)|모든 봇 (?:멈춤|중지)|\bE-?Stop\b|자동\s*린트/i);
  };
  const thread = async () => {
    await panel.waitFor();
    for (const name of ["스레드 자동화", "작업 중인 에이전트"]) {
      assert.ok(await panel.getByRole("button", { name: new RegExp("^" + name) }).isVisible(), name);
    }
    assert.doesNotMatch(await panel.textContent(), /대화 고정/);
    assert.equal(await panel.locator('[aria-label*="대화 고정"],[title*="대화 고정"]').count(), 0);
    await excluded();
  };
  const composer = async () => {
    await input.waitFor();
    assert.ok(await input.locator("textarea").isVisible());
    assert.ok(await input.evaluate(el => {
      const container = el.closest(".compose") || el;
      const next = container.nextElementSibling;
      const bottom = next ? next.getBoundingClientRect().top - parseFloat(getComputedStyle(next).marginTop)
        : container.parentElement.getBoundingClientRect().bottom;
      return (!next || next.matches(".phonetabs")) && (!el.closest(".compose") || !el.nextElementSibling)
        && Math.abs(bottom - container.getBoundingClientRect().bottom) <= 1;
    }), "입력창 밑에 고정 안내나 여백이 있음");
  };
  try {
    await page.goto(new URL("template-slot.html", import.meta.url).href);
    await thread();
    await composer();
    const sidebar = frame.locator('[data-part="sidebar"]');
    const labels = selector => sidebar.locator(selector).evaluateAll(nodes => nodes.map(node =>
      [...node.childNodes].filter(child => child.nodeType === Node.TEXT_NODE).map(child => child.textContent).join("").trim()));
    const logo = sidebar.locator('header img[src="gallery/images/nara-logo.svg"]');
    assert.ok(await logo.isVisible() && await logo.evaluate(img => img.complete && img.naturalWidth > 0), "Nara 로고");
    assert.deepEqual(await labels("nav > button:visible"), ["새 대화", "검색", "확인"]);
    assert.deepEqual(await labels(".botGroup .caption:visible, nav > .caption:visible"), ["봇", "프로젝트", "대화"]);
    assert.deepEqual(await labels("footer button:visible"), ["사용량", "설정"]);
    assert.equal(await sidebar.locator("footer button").count(), 2);
    assert.doesNotMatch(await sidebar.textContent(), /작업 도구/);
    const pins = sidebar.locator('nav > [data-part="pinned-threads"]');
    const pinned = pins.locator('button:has([aria-label="고정된 대화"]) .threadName .cut');
    assert.ok(await pinned.isVisible() && await pins.locator("~ .botGroup").isVisible(), "상단 고정 대화");
    assert.equal(await sidebar.getByText(await pinned.innerText(), { exact: true }).count(), 1, "고정 대화 중복");
    for (const [name, preset] of Object.entries({ 한결: 8, 보리: 15, 하루: 12 })) {
      const face = sidebar.getByRole("button", { name, exact: true }).locator("[data-avatar-seed]");
      assert.equal(await face.evaluate((node, key) => NaraBots.presetFor(key), name), preset, name);
      assert.equal(await face.getAttribute("data-avatar-seed"), "preset:" + preset, name);
      assert.ok(await face.locator("img:visible").evaluate(img => img.complete && img.naturalWidth > 0), name);
    }
    assert.ok(await input.locator('button[aria-label="첨부"] svg.lucide-plus').isVisible(), "입력 도구 +");
    const reply = input.locator('button[data-part="reply-target"]');
    assert.ok(await reply.isVisible() && /^답장:/.test(await reply.innerText()), "답장 대상");
    for (const width of [320, 390]) {
      for (const screen of ["paired", "thread"]) {
        const url = new URL("Nara-설정-비교.html", import.meta.url);
        url.search = new URLSearchParams({ screen, platform: "phone", layout: "b", size: width + "x844" });
        await page.goto(url.href);
        if (screen === "thread") await thread();
        else {
          await composer();
          await excluded();
          assert.equal(await input.evaluate(el => el.ownerDocument.defaultView.innerWidth), width);
          assert.equal(await frame.locator('.waypoints,.jumpIndex,[data-testid^="turn-rail-"]:visible').count(), 0, "모바일 대화 바로가기");
        }
      }
    }
    assert.deepEqual(errors, []);
    return "정본 대화 틀과 모바일 스레드 통과";
  } finally {
    await page.close();
  }
};

const shellCheck = run => async () => {
  const page = await newPage(1440, { viewport: { width: 1440, height: 900 } });
  const errors = [];
  page.setDefaultTimeout(7000);
  page.on("pageerror", error => errors.push(error.message));
  const frame = page.frameLocator("iframe").first();
  const load = async (params = "") => {
    const file = params.startsWith("screen=") ? "Nara-설정-비교.html?platform=mac&layout=b&size=1440x900&" : "template-slot.html?";
    await page.goto(new URL(file + params, import.meta.url).href);
    await frame.locator('[data-part="sidebar"] footer').waitFor();
  };
  const detail = async () => {
    await frame.getByText("작업 중인 에이전트", { exact:true }).click();
    const list = frame.locator(".agentList");
    await list.getByText("작업 중인 에이전트").waitFor();
    assert.deepEqual(await list.locator(".segment button").allTextContents(), ["활성","이전","관측 불가"]);
    await list.getByText("검색 시간 측정",{exact:true}).click();
    const view = frame.locator('[data-part="agent-detail"]');
    await view.waitFor();
    return view;
  };
  try {
    const result = await run({ frame, load, detail });
    assert.deepEqual(errors, []);
    return result;
  } finally {
    await page.close();
  }
};

const shellGeometry = shellCheck(async ({frame,load,detail}) => {
  for (const theme of ["light","dark"]) {
    await load("theme="+theme);
    const pin = frame.locator(".pinrow.saved .conversation");
    assert.ok(await pin.evaluate(el => parseFloat(getComputedStyle(el).paddingInlineEnd) >= 8), "고정됨 오른쪽 여백 8px");
    const pinRowBox = await pin.boundingBox();
    const pinTimeBox = await pin.locator("time").boundingBox();
    assert.ok(pinRowBox && pinTimeBox && pinRowBox.x + pinRowBox.width - (pinTimeBox.x + pinTimeBox.width) >= 8, "고정됨 지금 실제 끝 여백 8px");
    const rows = frame.locator(".railGroup .row + .row:visible");
    await rows.first().waitFor();
    assert.deepEqual(await rows.evaluateAll(nodes => nodes.filter(node => {
      const s = getComputedStyle(node);
      return !parseFloat(s.borderTopWidth) || parseFloat(s.borderTopLeftRadius) || parseFloat(s.borderTopRightRadius);
    }).map(node => node.innerText)), [], "스레드 구분선 양끝");
    const labels = frame.locator(".pinrow.saved .threadName .cut, .railGroup .row .grow > :first-child, [data-part=sidebar] footer button");
    const ratios = await labels.evaluateAll(nodes => {
      const pixel = document.createElement("canvas").getContext("2d");
      const luminance = () => {
        const [r,g,b] = Array.from(pixel.getImageData(0,0,1,1).data, c=>c/255)
          .map(v=>v<=0.04045?v/12.92:((v+0.055)/1.055)**2.4);
        return 0.2126*r + 0.7152*g + 0.0722*b;
      };
      const paint = color => { pixel.fillStyle = color; pixel.fillRect(0,0,1,1); };
      return nodes.map(el => {
        paint("white");
        const parents = [];
        for (let node=el; node; node=node.parentElement) parents.unshift(getComputedStyle(node));
        for (const style of parents) paint(style.backgroundColor);
        const bg = luminance();
        paint(getComputedStyle(el).color);
        const fg = luminance();
        return [el.innerText,(Math.max(bg,fg)+0.05)/(Math.min(bg,fg)+0.05)];
      });
    });
    assert.ok(ratios.length >= 3);
    assert.deepEqual(ratios.filter(([,ratio]) => ratio < 4.5), [], "본문 대비 4.5:1");
  }
  const view = await detail();
  await view.locator("textarea").fill("긴 대화도 확인해 줘.");
  const send = view.getByRole("button",{name:"보내기"});
  await send.click();
  const toast = await view.getByRole("status").boundingBox();
  const button = await send.boundingBox();
  assert.ok(toast && button && toast.y + toast.height <= button.y, "지시 알림과 보내기 겹침");
  await load("screen=threadApprovals&approvals=1");
  assert.ok(await frame.locator(".naraApprovalCard").evaluate(card =>
    ["Top","Right","Bottom","Left"].every(side => parseFloat(getComputedStyle(card)["padding"+side]) >= 12)), "승인 카드 안쪽 12px");
  await load("screen=pinned&botRoom=1");
  await frame.locator(".diffLink").first().click();
  await frame.locator(".work").waitFor();
  const reviewModelBox = await frame.locator(".compose .model").boundingBox();
  const reviewMicBox = await frame.locator('.compose button[aria-label="말하기"]').boundingBox();
  const reviewSendBox = await frame.locator(".compose .send").boundingBox();
  assert.ok(reviewModelBox && reviewModelBox.width >= 100, "3단 검토 입력창 모델 라벨 최소 폭 100px");
  assert.ok(reviewMicBox && reviewSendBox && Math.abs(reviewSendBox.y - reviewMicBox.y) <= 6 && reviewSendBox.x > reviewMicBox.x, "3단 검토 입력창 전송 버튼 줄바꿈 금지");
  return "셸 여백·구분선·대비·알림 통과";
});

const shellStates = shellCheck(async ({frame,load,detail}) => {
  const footer = frame.locator('[data-part="sidebar"] footer');
  await load();
  assert.equal(await footer.locator('.usageIndicator[data-state="exhausted"]:visible').innerText({timeout:2000}), "1개 소진");
  assert.ok(await footer.locator('.releaseDot[data-update="cli"][aria-label="CLI 업데이트 있음"]').isVisible());
  for (const pair of ["usageState=normal&updateState=current","usageState=off&updateState=off"]) {
    await load(pair);
    assert.equal(await footer.locator(".usageIndicator,.releaseDot").count(),0);
  }
  await load("historyCase=failure");
  const state = (phase,requests) => frame.locator(`.earlierTurns[data-state="${phase}"][data-requests="${requests}"]`).waitFor();
  const more = frame.locator(".earlierTurns button");
  await state("idle",0);
  for (const [index,phase] of ["failed","success","end"].entries()) {
    await more.evaluate(button => { button.click(); button.click(); });
    await state("loading",index+1);
    assert.equal(await more.innerText(),"이전 턴을 불러오는 중...");
    assert.ok(await more.isDisabled());
    await more.dispatchEvent("click");
    await state(phase,index+1);
    assert.equal(await frame.locator('[data-part="earlier-turn"]').count(),index);
  }
  assert.ok(await more.isDisabled());
  const view = await detail();
  const back = view.getByRole("button",{name:"에이전트 목록으로 돌아가기"});
  assert.match(await view.innerText(), /실행 중 ·/);
  assert.ok(await view.locator("img:visible").isVisible());
  await view.getByRole("log").locator("p").nth(2).waitFor();
  await view.getByRole("button",{name:"전체 열기"}).click();
  await frame.getByRole("dialog",{name:"검색 시간 측정"}).getByRole("button",{name:"닫기"}).click();
  await back.click();
  const list = frame.locator(".agentList");
  await list.getByText("이전",{exact:true}).click();
  await list.getByText("검색 기록 비교").click();
  assert.equal(await view.locator("textarea").count(),0);
  await back.click();
  await list.getByText("관측 불가",{exact:true}).click();
  await list.getByRole("status").waitFor();
  await load("readOnly=1");
  await detail();
  assert.equal(await view.locator('textarea,[aria-label="중지"]').count(),0);
  assert.match(await view.innerText(), /관찰 전용/);
  await load();
  await detail();
  await view.getByRole("button",{name:"중지"}).click();
  await back.click();
  assert.equal(await list.getByText("검색 시간 측정",{exact:true}).count(),0);
  return "푸터·이전 턴·에이전트 상세와 권한 통과";
});

const density = shellCheck(async ({frame,load}) => {
  await load("screen=pmWorkTasks");
  const tasks = frame.locator(".naraPmTaskRow:visible");
  await tasks.first().waitFor();
  assert.ok(await tasks.evaluateAll(rows => rows.length && rows.every(row => row.querySelectorAll(".naraPmStatus").length===1)));
  await load("screen=threadApprovals&approvals=1");
  const card = frame.locator(".naraApprovalCard:visible");
  await card.waitFor();
  assert.equal(await card.locator(".naraApprovalReason:visible").count(),1);
  const actions = await card.locator("button:visible").count();
  assert.ok(actions > 0 && actions <= 3);
  assert.ok(await card.locator('button:is(.primary,[data-priority="primary"]):visible').count() <= 1);
  return "PM 상태와 승인 동작 수 통과";
});

const partsTable = async () => {
  const read = path => readFileSync(new URL(path,import.meta.url),"utf8");
  const {parts} = JSON.parse(read("../../../design/tokens/shared-parts.json"));
  const table = read("PARTS.md").split("## 기기별")[0];
  const rows = table.split("\n").filter(line => line.startsWith("| `")).map(line=>line.split("|").map(cell=>cell.trim()));
  assert.ok(table.includes("구현 부품 "+parts.length+"개"));
  assert.deepEqual(rows.map(row => row[1]),parts.map(part=>"`"+part.id+"`"));
  parts.forEach(({id,platforms},i) => ["web","gpui","android","ios"].forEach((platform,j) => {
    const spec = platforms[platform];
    const cell = rows[i][j+3];
    if (!spec) assert.equal(cell,"미등록");
    else {
      assert.equal(cell.split("`")[1],spec.symbol,id+" "+platform);
      assert.ok(spec.canonical_path.endsWith("/"+cell.split("`")[3]),id+" "+platform);
    }
  }));
  return "공통 부품 대조표 "+parts.length+"종 통과";
};

const groups = {
  shellGeometry, shellStates, density, partsTable,
  shell,
  v2Rubric: async () => {
    const errors = [];
    const results = [];
    const check = async (name, fn) => {
      await fn();
      results.push(name);
    };
    await check("phone root & depth-2 & overlays", async () => {
      const page = await open(errors, 390);
      await page.setViewportSize({ width: 390, height: 844 });
      const bad = await page.evaluate(() => {
        const out = [], eq = (ok, msg) => { if (!ok) out.push(msg); };
        const hasTabs = () => { const t = document.querySelector(".tabs"); return !!t && t.getBoundingClientRect().height > 0; };
        const hasSub = () => !!document.querySelector(".head .ti small");
        reset(); S.dev = "iPhone"; S.job = "J05"; S.mo = 1; draw();
        eq(hasTabs(), "chat missing tabs");
        eq(!hasSub(), "chat has subtitle");
        const ch = document.querySelector(".mid > .head");
        eq(ch.querySelector('[data-a="sheet:nav"]') && ch.querySelector('[data-a="sheet:pan"]'), "chat header missing = or panel");
        const tabEl = document.querySelector(".tabs"), compEl = document.querySelector(".foot .comp"), activeTab = document.querySelector('.tabs [aria-current="true"]');
        const ts = getComputedStyle(tabEl), tr = tabEl.getBoundingClientRect(), cr = compEl.getBoundingClientRect(), ar = activeTab.getBoundingClientRect();
        eq(parseFloat(ts.borderTopLeftRadius) >= tr.height / 2 - 1, "tabs outer not pill");
        eq(parseFloat(ts.paddingLeft) === 6 && parseFloat(ts.paddingTop) === 6, "tabs padding not 6px");
        eq(parseFloat(getComputedStyle(activeTab).borderTopLeftRadius) >= ar.height / 2 - 1, "active tab not pill");
        eq(tr.top - cr.bottom >= 8, `tabs clearance < 8: ${tr.top - cr.bottom}`);
        eq(ar.height >= 43.5, `iOS tab height < 44: ${ar.height}`);
        eq(getComputedStyle(activeTab).textDecorationLine === "none", "tab has underline");
        const lr = ch.querySelector('[data-a="sheet:nav"]').getBoundingClientRect(), rr = ch.querySelector('[data-a="sheet:pan"]').getBoundingClientRect();
        const titleEl = ch.querySelector("h1").getBoundingClientRect(), hr = ch.getBoundingClientRect();
        eq(Math.abs(((titleEl.left + titleEl.right) / 2) - ((hr.left + hr.right) / 2)) <= 2, "iPhone title not centered");
        eq(Math.abs(lr.width - rr.width) <= 1, "iPhone header actions unbalanced");
        for (const k of ["ask", "pj"]) {
          HD.tab(k); draw();
          eq(hasTabs(), `${k} missing tabs`);
          eq(!hasSub(), `${k} has subtitle`);
          eq(!!document.querySelector('.mid > .head [data-a="sheet:nav"]'), `${k} missing =`);
        }
        for (const id of ["pj1", "work", "work1", "find", "set", "look", "bell", "tool", "bots", "bot1", "room1", "pr1", "issue1", "ask1", "fac", "facjob", "qa1", "acct1", "clean", "scadd"]) {
          HD.tab("chat"); HD.go(id); draw();
          eq(!hasTabs(), `${id} shows tabs`);
          eq(!hasSub(), `${id} has subtitle`);
          eq(!document.querySelector(".mid > .head .grab"), `${id} has grab`);
          eq(!!document.querySelector('.mid > .head [data-a="back"]'), `${id} missing back`);
        }
        for (const p of ["diff", "files", "out", "side", "flow", "live"]) {
          reset(); S.dev = "iPhone"; S.job = "J05"; S.mo = 1; S.pan = p; draw();
          const ov = document.querySelector(".ovr.full-page");
          eq(!!ov, `${p} not full-page`);
          eq(!ov.querySelector(".grab"), `${p} has grab`);
          eq(!ov.innerText.includes("다른 결과 보기"), `${p} has subtitle`);
          eq(!!ov.querySelector('.head [data-a="pan:"]'), `${p} missing back`);
          const fMid = document.querySelector(".f > .mid");
          eq(fMid.inert && getComputedStyle(fMid).visibility === "hidden", `${p} background not inert/hidden`);
        }
        reset(); S.dev = "iPhone"; S.job = "J05"; S.mo = 1; draw(); HD.sheet("n_use"); draw();
        eq(S.at === "use" && !S.sheet && !hasTabs() && !document.querySelector(".grab") && !!document.querySelector('.mid > .head [data-a="back"]'), "use not full-screen depth-2");
        reset(); S.dev = "iPhone"; S.job = "J05"; S.mo = 1; draw();
        HD.tab("pj"); draw(); HD.go("pj1", "J05"); draw(); HD.go("work"); draw(); HD.go("work1"); draw();
        eq(S.hs.join() === "pj,pj1,work", `back stack wrong: ${S.hs.join()}`);
        HD.back(); draw(); eq(S.at === "work", "back 1");
        HD.back(); draw(); eq(S.at === "pj1", "back 2");
        HD.back(); draw(); eq(S.at === "pj", "back 3");
        HD.go("pj1", "J05"); draw(); HD.sheet("nav"); draw(); HD.go("ask"); draw();
        eq(S.at === "ask" && S.hs.length === 0 && !S.sheet && hasTabs(), "drawer go:ask not root");
        reset(); S.dev = "iPhone"; S.job = "J05"; S.mo = 1; draw();
        HD.go("bell"); draw(); HD.go("ask1", "pay"); draw();
        eq(document.querySelector(".mid > .head h1").innerText === "입금 봇" && document.querySelector(".f").innerText.includes("재촉 메일 1통"), "입금 봇 alert target wrong");
        HD.go("pj"); draw(); HD.go("pj1", "village"); draw();
        eq(document.querySelector(".mid > .head h1").innerText === "마을 이야기 영상", "마을 이야기 영상 target wrong");
        HD.go("bots"); draw(); HD.go("bot1", "law"); draw();
        eq(document.querySelector(".mid > .head h1").innerText === "동의 확인 봇", "동의 확인 봇 target wrong");
        const lawState = () => document.querySelector('[data-a="botPause:law"]');
        eq(lawState().innerText.includes("다시 켜기"), "동의 확인 봇 초기 상태");
        lawState().click();
        HD.back(); draw();
        eq(!document.querySelector(".f").innerText.includes("동의 확인 봇이 멈췄어요"), "재개 후 이전 안내 노출");
        HD.go("bot1", "law"); draw();
        eq(lawState().innerText.includes("새 요청 받는 중"), "재진입 시 봇 상태 변경");
        HD.go("review"); draw(); HD.go("pr1", "479"); draw();
        eq(document.querySelector(".mid > .head h1").innerText === "PR #479" && document.querySelector(".f").innerText.includes("날짜 표시"), "PR #479 target wrong");
        HD.go("dev"); draw(); HD.go("st_pair", "dev"); draw();
        eq(!!document.querySelector('.mid > .head [data-a="back"]'), "st_pair from dev missing back");
        HD.back(); draw(); eq(S.at === "dev", "st_pair back did not return to dev");
        reset(); S.dev = "iPhone"; S.host = "seoul"; S.at = "new"; draw();
        eq(hasTabs() && !!document.querySelector('.mid > .head [data-a="sheet:nav"]'), "remote empty new not root");
        HD.tab("pj"); draw(); HD.go("new"); draw();
        eq(!hasTabs() && !!document.querySelector('.mid > .head [data-a="back"]'), "user new not depth-2");
        reset(); S.dev = "iPhone"; S.job = "J05"; S.mo = 1; draw();
        const m1 = document.querySelector("#msg"); m1.value = "draft J05"; m1.dispatchEvent(new Event("input", { bubbles: true }));
        HD.job("J06"); draw();
        eq(document.querySelector("#msg").value === "", "J06 inherited J05 draft");
        HD.job("J05"); draw();
        eq(document.querySelector("#msg").value === "draft J05", "J05 draft lost");
        reset(); S.dev = "iPhone"; S.job = "J05"; S.mo = 1; draw();
        HD.sheet("pan"); draw(); HD.sheet("n_c_more"); draw(); HD.sheet("n_c_name"); draw();
        eq(S.shs.join() === "pan,n_c_more", "sheet history stack wrong");
        HD.shback(); draw(); eq(S.sheet === "n_c_more", "shback 1");
        HD.shback(); draw(); eq(S.sheet === "pan", "shback 2");
        HD.close(); draw(); eq(!S.sheet && S.shs.length === 0, "close did not clear shs");
        reset(); S.dev = "iPhone"; S.job = "J05"; S.mo = 1; draw();
        HD.sheet("model"); draw(); HD.mdo("think"); draw();
        document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
        eq(S.sheet === "model" && !S.mdo, "Escape did not step back from model options");
        document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
        eq(!S.sheet, "Escape did not close model sheet");
        reset(); S.dev = "iPhone"; S.job = "J05"; S.mo = 1; S.cd = "empty"; draw();
        eq(document.querySelector(".mid > .head h1").innerText === "새 대화" && !document.querySelector(".foot .ask") && !document.querySelector(".live-activity"), "empty chat stale state");
        reset(); S.dev = "iPhone"; S.job = "J05"; S.mo = 1; draw();
        archiveChat(); draw();
        eq(S.job !== "J05" && !archived(S.job), "archive stayed on archived chat");
        return out;
      });
      await page.close();
      assert.deepEqual(bad, []);
    });
    await check("android 48dp touch targets & landscape 568x320", async () => {
      const page = await open(errors, 390);
      await page.setViewportSize({ width: 390, height: 844 });
      const bad = await page.evaluate(() => {
        const out = [], eq = (ok, msg) => { if (!ok) out.push(msg); };
        reset(); S.dev = "Android"; S.job = "J05"; S.mo = 1; draw();
        for (const q of [".tabs button", ".mid > .head .ib", ".foot .comp button.ib", ".foot .comp button.send", ".foot .comp button.to"]) {
          for (const e of document.querySelectorAll(q)) {
            const r = e.getBoundingClientRect();
            if (r.width && (r.width < 47.5 || r.height < 47.5)) out.push(`Android <48dp ${q}: ${r.width.toFixed(1)}x${r.height.toFixed(1)}`);
          }
        }
        eq(document.querySelectorAll(".tabs button").length === 3, "Android tabs count");
        return out;
      });
      await page.setViewportSize({ width: 568, height: 320 });
      const lsBad = await page.evaluate(() => {
        const out = [];
        reset(); S.dev = "웹"; S.job = "J05"; S.mo = 1; draw();
        const t = document.querySelector(".tabs"), log = document.querySelector("#log"), ask = document.querySelector(".foot .ask");
        if (!t || t.getBoundingClientRect().height < 40) out.push("568x320 tabs hidden with ask card");
        if (!ask) out.push("568x320 ask card missing");
        if (!log || log.getBoundingClientRect().height < 40) out.push(`568x320 log height ${log?.getBoundingClientRect().height}`);
        return out;
      });
      await page.close();
      assert.deepEqual([...bad, ...lsBad], []);
    });
    await check("desktop 768 single left button, ask->pr1->close, no subtitle", async () => {
      const page = await open(errors, 1440);
      const bad = await page.evaluate(() => {
        const out = [], eq = (ok, msg) => { if (!ok) out.push(msg); };
        reset(); S.dev = "Mac"; S.job = "J05"; S.mo = 1; draw();
        eq(!document.querySelector(".mid > .head .ti small"), "desktop chat has subtitle");
        HD.go("ask"); draw(); HD.go("pr1", "482"); draw();
        const closeBtn = document.querySelector('.dock .head [aria-label="닫기"]');
        eq(!!closeBtn, "desktop pr1 dock close missing");
        closeBtn.click(); draw();
        eq(S.at === "ask", `desktop ask->pr1->close returned to ${S.at}`);
        return out;
      });
      await page.setViewportSize({ width: 768, height: 960 });
      const nBad = await page.evaluate(() => {
        const out = [];
        reset(); S.dev = "웹"; S.at = "pj1"; S.hs = ["pj"]; draw();
        const leftBtns = document.querySelectorAll('.mid > .head [data-a="sheet:nav"], .mid > .head [data-a^="go:"]');
        const visibleLeft = [...leftBtns].filter(e => e.getBoundingClientRect().left < 100);
        if (visibleLeft.length !== 1) out.push(`768px pj1 left button count ${visibleLeft.length}`);
        HD.go("work"); draw();
        const wLeft = [...document.querySelectorAll('.mid > .head .ib')].filter(e => e.getBoundingClientRect().left < 100);
        if (wLeft.length !== 1) out.push(`768px work left button count ${wLeft.length}`);
        return out;
      });
      await page.close();
      assert.deepEqual([...bad, ...nBad], []);
    });
    await check("r2 review fixes: filters, archive J07/J08, drafts, stacks, mirror, android 48dp, focus, contrast", async () => {
      const page = await open(errors, 390);
      await page.setViewportSize({ width: 390, height: 844 });
      const bad = await page.evaluate(() => {
        const out = [], eq = (ok, msg) => { if (!ok) out.push(msg); };
        reset(); S.dev = "iPhone"; S.at = "ask"; draw();
        HD.sheet("listFilters"); draw(); HD.listMode(1); draw();
        eq([...document.querySelectorAll(".pgx .ss .rw")].some(r => !r.hidden && r.dataset.a?.startsWith("go:ask1:")), "확인 승인 필터 비어 있음");
        HD.sheet("listFilters"); draw(); HD.listMode(4); draw();
        eq([...document.querySelectorAll(".pgx .ss .rw")].some(r => !r.hidden && r.dataset.a?.startsWith("go:pr1:")), "확인 머지 필터 비어 있음");
        for (const target of ["J07", "J08"]) {
          for (const id of ["J05", "J21", "J30", "J16", "J08", "J06", "J17", "J07"]) {
            reset(); S.dev = "iPhone"; S.job = id; S.mo = Math.min(1, J[id].add.length - 1); draw();
            for (const k of CVS) if (k !== target && k !== id) Z.v["archived/" + S.host + "/" + k] = true;
            archiveChat(); draw();
            eq(S.job === target || S.job === id, `보관 후 다음 대화(${target}) ${id}->${S.job}`);
            eq(S.mo <= J[S.job].add.length - 1, `보관 후 S.mo 초과 ${S.job}:${S.mo}`);
            eq(!!document.querySelector("#log"), `보관 후 로그 없음 ${S.job}`);
          }
        }
        reset(); S.dev = "iPhone"; S.at = "new"; S.host = "mac"; draw();
        const nm = document.querySelector("#msg"); nm.value = "mac draft"; nm.dispatchEvent(new Event("input", { bubbles: true }));
        HD.hsw("seoul"); draw();
        eq(document.querySelector("#msg").value === "", "호스트 전환 시 초안이 섞임");
        const sm = document.querySelector("#msg"); sm.value = "seoul draft"; sm.dispatchEvent(new Event("input", { bubbles: true }));
        HD.hsw("mac"); draw();
        eq(document.querySelector("#msg").value === "mac draft", "원래 호스트 초안 유실");
        reset(); S.dev = "iPhone"; S.job = "J05"; S.mo = 1; S.cd = "empty"; draw();
        const em = document.querySelector("#msg"); em.value = "empty chat draft"; em.dispatchEvent(new Event("input", { bubbles: true }));
        HD.sheet("nav"); draw(); HD.close(); draw();
        eq(document.querySelector("#msg").value === "empty chat draft", "빈 대화에서 시트 열면 초안 유실");
        reset(); S.dev = "iPhone"; S.job = "J05"; S.mo = 4; S.mdv = ["and"]; S.lv = "and"; draw();
        const dp = document.querySelector('[data-a="mir:1"]');
        eq(!!dp, "실행 상태 기기 알약 없음");
        dp.click(); draw();
        eq(!!document.querySelector('.ovr.full-page.mir > .head [data-a="mir:0"]'), "mir:1 뒤로 헤더 없음");
        eq(!document.querySelector('.mir [aria-label="닫기"]'), "mir:1에 닫기 X가 남음");
        eq(document.querySelector(".ovr.full-page.mir > .head h1")?.innerText === "실행 화면", "mir:1 헤더 제목 불일치");
        const backBtnCs = getComputedStyle(document.querySelector(".ovr.full-page > .head .ib:first-child"));
        eq(parseFloat(backBtnCs.borderTopWidth) === 0, "전체 화면 뒤로 버튼에 기본 테두리 있음");
        HD.mir(0); draw();
        eq(document.activeElement?.dataset?.a === "mir:1", `mir:1 닫은 후 포커스 복귀 실패: ${document.activeElement?.dataset?.a}`);
        reset(); S.dev = "iPhone"; HD.go("scadd"); draw(); HD.go("sc_do"); draw();
        eq(!document.querySelector(".tabs") && !document.querySelector(".grab") && !!document.querySelector('.mid > .head [data-a="back"]'), "sc_do가 2단계 전체 화면이 아님");
        reset(); S.dev = "iPhone"; HD.go("dev"); draw(); HD.go("st_pair", "dev"); draw();
        HD.go("st_code"); draw(); HD.go("st_pair"); draw();
        eq(S.pairFrom === "dev" && !!document.querySelector('.mid > .head [data-a="back"]'), "달라요 후 pairFrom 유실");
        HD.back(); draw(); eq(S.at === "dev", "pairFrom 뒤로 복귀 실패");
        reset(); S.dev = "iPhone"; S.job = "J05"; S.mo = 1; draw();
        HD.sheet("pan"); draw(); HD.sheet("n_c_more"); draw();
        const delBtn = [...document.querySelectorAll(".sheet button[data-a^='al:']")].pop();
        delBtn.click(); draw();
        eq(document.querySelectorAll("[role=dialog],[role=alertdialog]").length === 1, "알럿 열림 중 모달 2개 동시 렌더링");
        eq(!!Z.al && S.shs.includes("pan") && S.sheet === "n_c_more", "알럿이 S.shs 또는 시트 상태를 지움");
        document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
        eq(!Z.al && S.sheet === "n_c_more" && S.shs.includes("pan"), "알럿 Escape 후 아래 시트로 복귀 실패");
        [...document.querySelectorAll(".sheet button[data-a^='al:']")].pop().click(); draw();
        document.querySelector('[data-a="aly"]').click(); draw();
        eq(!Z.al && !S.sheet && S.shs.length === 0, "알럿 확인(aly) 후 아래 시트 닫힘 실패");
        reset(); S.dev = "iPhone"; S.host = "mac"; S.at = "chat"; S.job = "J05"; S.mo = 1; draw();
        HD.hsw("seoul"); draw();
        eq(S.at === "new" && !S.newUser && !!document.querySelector(".tabs"), "원격 호스트 전환 new에 하단 탭 누락");
        reset(); S.dev = "iPhone"; S.job = "J05"; S.mo = 1; draw();
        S.drafts["mac/J06"] = "keep J06";
        document.querySelector("#msg").value = "pre-q J05";
        const qIdx = SIT.findIndex(x => x.qt);
        S.sx = qIdx; S.qs = structuredClone(SIT[qIdx].set.qs); draw();
        eq(S.drafts["mac/J05"] === "pre-q J05" && document.querySelector("#msg")?.value === "pre-q J05", `질문을 열면 J05 초안이 바뀜: ${JSON.stringify(S.drafts)}`);
        HD.job("J06"); draw();
        eq(S.drafts["mac/J06"] === "keep J06" && document.querySelector("#msg").value === "keep J06", `질문 중 세션 전환 시 J06 초안 오염: ${document.querySelector("#msg").value}`);
        HD.job("J05"); draw();
        eq(document.querySelector("#msg").value === "pre-q J05", `J05 질문 전 초안 복원 실패: ${document.querySelector("#msg").value}`);
        reset(); S.dev = "iPhone"; HD.go("pr1", "471"); draw();
        eq(!document.querySelector(".f").innerText.includes("머지하기") && !document.querySelector(".f").innerText.includes("머지 방식") && document.querySelector(".f").innerText.includes("머지됐어요"), "PR #471 머지 완료 상태에서 머지 버튼/방식 노출");
        reset(); S.dev = "iPhone"; S.job = "J05"; S.mo = 4; draw();
        HD.sheet("n_c_sub"); draw(); HD.agentDetail(0); draw();
        eq(S.shs.at(-1) === "n_c_sub", "agentDetail이 S.shs에 n_c_sub를 안 쌓음");
        HD.shback(); draw(); eq(S.sheet === "n_c_sub" && S.shs.length === 0, "agentDetail shback 루프");
        reset(); S.dev = "iPhone"; S.job = "J05"; S.mo = 1; draw();
        HD.sheet("model"); draw(); HD.sheet("to"); draw();
        eq(S.shs.at(-1) === "model", "to가 S.shs에 model을 안 쌓음");
        HD.shback(); draw(); eq(S.sheet === "model" && S.shs.length === 0, "to shback 루프");
        reset(); S.dev = "iPhone"; draw(); HD.go("bell"); draw(); HD.sheet("n_use"); draw();
        eq(S.at === "use" && S.hs.join() === "chat,bell", `알림->사용량 hs 불일치: ${S.hs.join()}`);
        HD.back(); draw(); eq(S.at === "bell" && S.hs.join() === "chat" && !S.uat, `알림->사용량->뒤로 실패: ${S.at} / ${S.hs.join()}`);
        HD.back(); draw(); eq(S.at === "chat" && S.hs.length === 0, `알림->뒤로 실패: ${S.at} / ${S.hs.join()}`);
        reset(); S.dev = "iPhone"; draw(); HD.tab("pj"); draw(); HD.go("pj1", "J05"); draw(); HD.sheet("n_use"); draw();
        HD.back(); draw(); eq(S.at === "pj1", `pj->pj1->use 뒤로1 실패: ${S.at}`);
        HD.back(); draw(); eq(S.at === "pj", `pj->pj1->use 뒤로2 실패: ${S.at}`);
        reset(); S.dev = "iPhone"; S.job = "J05"; S.mo = 1; draw();
        HD.sheet("n_c_more"); draw();
        document.activeElement?.blur();
        const ev = new KeyboardEvent("keydown", { key: "Tab", bubbles: true, cancelable: true });
        document.dispatchEvent(ev);
        const modal = document.querySelector(".f > [role=dialog]");
        eq(ev.defaultPrevented && modal.contains(document.activeElement), "모달 밖 Tab forward trap 실패");
        const fs = [...modal.querySelectorAll('button:not([disabled]),input:not([disabled]),textarea:not([disabled]),select:not([disabled]),[tabindex]:not([tabindex="-1"])')].filter(el => el.getClientRects().length);
        fs[0].focus();
        const evBack = new KeyboardEvent("keydown", { key: "Tab", shiftKey: true, bubbles: true, cancelable: true });
        document.dispatchEvent(evBack);
        eq(evBack.defaultPrevented && document.activeElement === fs.at(-1), "모달 Shift+Tab backward trap 실패");
        reset(); S.dev = "iPhone"; S.at = "find"; draw();
        const fq = document.querySelector("#findQuery"); fq.value = "산책"; fq.dispatchEvent(new Event("input", { bubbles: true }));
        HD.go("set"); draw(); HD.back(); draw();
        eq(document.querySelector("#findQuery")?.value === "산책", "검색어 유지 실패");
        reset(); S.dev = "iPhone"; S.light = 1; S.job = "J05"; S.mo = 1; draw();
        const activeTab = document.querySelector('.tabs [aria-current="true"]');
        const parse = s => { const m = s.match(/[\d.]+/g).map(Number); return [m[0], m[1], m[2]]; };
        const lum = c => { const v = c.map(x => { x /= 255; return x <= .03928 ? x / 12.92 : ((x + .055) / 1.055) ** 2.4; }); return .2126 * v[0] + .7152 * v[1] + .0722 * v[2]; };
        const ac = lum(parse(getComputedStyle(activeTab).color)), ab = lum(parse(getComputedStyle(activeTab).backgroundColor));
        const cr = (Math.max(ac, ab) + .05) / (Math.min(ac, ab) + .05);
        eq(cr >= 4.5, `라이트 활성 탭 대비 부족: ${cr.toFixed(2)}`);
        reset(); S.dev = "Android"; S.job = "J05"; S.mo = 1; S.open = { dk: true }; draw();
        HD.go("noti"); draw();
        const sw = document.querySelector(".phone.and .sw");
        const swr = sw.getBoundingClientRect(), sws = getComputedStyle(sw, "::before");
        eq(swr.width >= 47.5 && swr.height >= 47.5, `Android .sw 터치 박스 작음: ${swr.width}x${swr.height}`);
        eq(parseFloat(sws.width) === 36 && parseFloat(sws.height) === 20, `Android .sw 보이는 알약 왜곡: ${sws.width}x${sws.height}`);
        HD.tab("chat"); draw(); HD.sheet("model"); draw();
        for (const q of [".mdn .ib", ".mdr > .ib"]) {
          for (const e of document.querySelectorAll(q)) {
            const r = e.getBoundingClientRect();
            if (r.width && (r.width < 47.5 || r.height < 47.5)) out.push(`Android <48dp ${q}: ${r.width.toFixed(1)}x${r.height.toFixed(1)}`);
          }
        }
        HD.close(); draw(); S.mo = 4; S.mdv = ["and"]; S.lv = "and"; S.mir = 1; draw();
        for (const e of document.querySelectorAll(".mbar .ib")) {
          const r = e.getBoundingClientRect();
          if (r.width && (r.width < 47.5 || r.height < 47.5)) out.push(`Android <48dp .mbar .ib: ${r.width.toFixed(1)}x${r.height.toFixed(1)}`);
        }
        const mName = document.querySelector(".phone.and .mbar.h-full .device-name");
        if (!mName) out.push("Android mir:1 .device-name missing");
        else if (parseFloat(getComputedStyle(mName).marginLeft) !== 0) out.push(`Android mir:1 .device-name marginLeft=${getComputedStyle(mName).marginLeft}`);
        let srqChecked = 0;
        for (let n = 0; n < SIT.length; n++) {
          if (SIT[n].nu && SIT[n].set?.sr === "pending") {
            reset(); S.dev = "Android"; HD.sxgo(n); draw();
            for (const b of document.querySelectorAll(".phone.and .srq.v .acts .b")) {
              const r = b.getBoundingClientRect();
              if (r.width) { srqChecked++; if (r.height < 47.5) out.push(`Android <48dp .srq.v .acts .b: ${r.width.toFixed(1)}x${r.height.toFixed(1)}`); }
            }
            if (srqChecked) break;
          }
        }
        if (!srqChecked) out.push("Android .srq.v .acts .b not checked");
        reset(); S.dev = "Android"; S.job = "J05"; S.mo = 4; S.mdv = ["and"]; S.lv = "and"; S.mir = 1; S.mc = "off"; draw();
        const mstBtns = [...document.querySelectorAll(".phone.and .mst .b")].filter(b => b.getBoundingClientRect().width > 0);
        if (!mstBtns.length) out.push("Android .mst .b missing");
        for (const b of mstBtns) {
          const r = b.getBoundingClientRect();
          if (r.height < 47.5) out.push(`Android <48dp .mst .b: ${r.width.toFixed(1)}x${r.height.toFixed(1)}`);
        }
        reset(); S.dev = "Android"; S.job = "J05"; S.mo = 1; S.hk = "cpu"; S.open = { dk: true }; draw();
        for (const q of [".flt button", ".dkh", ".hno > .ib"]) {
          for (const e of document.querySelectorAll(q)) {
            const r = e.getBoundingClientRect();
            if (r.width && (r.width < 47.5 || r.height < 47.5)) out.push(`Android <48dp ${q}: ${r.width.toFixed(1)}x${r.height.toFixed(1)}`);
          }
        }
        return out;
      });
      await page.setViewportSize({ width: 844, height: 390 });
      const lsBad = await page.evaluate(() => {
        const out = [];
        reset(); S.dev = "Android"; S.job = "J05"; S.mo = 1; draw();
        const hd = document.querySelector(".phone.ls.and .head");
        if (hd.getBoundingClientRect().height < 47.5) out.push(`Android landscape head <48: ${hd.getBoundingClientRect().height}`);
        const tabs = document.querySelector(".phone.ls .tabs");
        const ts = getComputedStyle(tabs);
        if (parseFloat(ts.paddingTop) < 6 || parseFloat(ts.paddingLeft) < 6 || parseFloat(ts.marginTop) < 6) out.push(`landscape tabs padding/margin too small: p=${ts.padding} m=${ts.margin}`);
        return out;
      });
      await page.setViewportSize({ width: 1440, height: 960 });
      const dkBad = await page.evaluate(() => {
        const out = [], eq = (ok, msg) => { if (!ok) out.push(msg); };
        reset(); S.dev = "Mac"; draw();
        HD.go("bots"); draw(); HD.go("bot1", "law"); draw(); HD.go("b_dash"); draw();
        document.querySelector('.config-ov .setpage > .head [data-a="setback"]').click(); draw();
        eq(document.querySelector(".config-ov .setpage > .head h2")?.innerText === "동의 확인 봇", `desktop bot1:law->b_dash->back returned to ${document.querySelector(".config-ov .setpage > .head h2")?.innerText}`);
        HD.go("pj"); draw(); HD.go("pj1", "village"); draw(); HD.go("work"); draw();
        document.querySelector('.mid > .head [aria-label="마을 이야기 영상 화면으로"]').click(); draw();
        eq(document.querySelector(".mid > .head h1")?.innerText === "마을 이야기 영상", `desktop pj1:village->work->back returned to ${document.querySelector(".mid > .head h1")?.innerText}`);
        return out;
      });
      await page.close();
      assert.deepEqual([...bad, ...lsBad, ...dkBad], []);
    });
    assert.deepEqual(errors, []);
    return `v2 규칙 검사 ${results.length}묶음 통과 (${results.join(", ")})`;
  },
  pins: async () => `대화 고정 ${await sum(pinViews.flatMap(v => [0, 1].map(l => conversationPins(v, l))))}개 환경, 두 테마, 넘침 0px, 겹침 0px, 터치 44px 이상, 고정·해제·접기·거르기·검색·보관 통과`,
  scrollDock: async () => `하단 도구 모음 4가지 상태와 긴 기기 이름·키보드·서랍·맨 아래 복귀 ${await sum(scrollDockViews.flatMap(v => [0, 1].map(l => scrollDock([...v, l]))))}번 확인, 180ms 전환과 움직임 줄이기, 두 테마, 무채색, 가운데 정렬, 넘침 0px, 겹침 0px`,
  ergonomics: async () => `기기별 공통 부품, 실행 상태 3종과 에이전트 시트 ${await sum(deviceViews.flatMap(v => [0, 1].map(l => ergonomics([...v, l]))))}개 상태 확인, ${deviceViews.length}가지 기기와 두 테마, 넘침 0px, 겹침 0px`,
  scenarios: async () => (await Promise.all([...devices.map(d => [d, 1440]), ...narrow].map(([d, w]) => scenarios(d, w)))).join("\n"),
  screens: async () => {
    const jobs = themes.flatMap(([d, l]) => l ? [[d, l, 0]] : Array.from({ length: shards }, (_, n) => [d, l, n]));
    const counts = await Promise.all(jobs.map(screens));
    return `화면 상태 ${counts.reduce((a, b) => a + b[0], 0)}개, 버튼을 모두 누른 화면 ${counts.reduce((a, b) => a + b[1], 0)}개 통과`;
  },
  spacing: async () => { await Promise.all(widths.map(spacing)); return `여백 실측 기기와 폭 ${widths.length}가지 통과`; },
  geometry: async () => `레이아웃 기하 불변식 ${await sum(geometryViews.flatMap(v => [0, 1].map(l => geometry([...v, l]))))}번 확인, 휴대폰 검색 포함 가상 키보드 ${await sum(kbViews.flatMap(v => [0, 1].map(l => kbCheck([...v, l]))))}번 확인, 넘침 0px, 겹침 0px, 대칭 패딩 통과`,
  stack: async () => `오른쪽 목록과 작은 화면 ${await sum([1440, 1180, 1179, 1024, 1023, 768].map(w => rightStack([w, w % 2])))}번 실측, 겹침 0px 통과`,
  host: async () => `자원 부족 알림과 실행 중인 서버 ${await sum(hostViews.flatMap(([d, w]) => [0, 1].map(l => hostStatus([d, w, l]))))}번 실측, 겹침 0px, 무채색 통과`,
  ux: async () => `대기 말, 목록 거르기, 카드 덱, 실행 가드, 흐림, 가로폰, 한글 조합 ${await sum(uxViews.flatMap(v => [0, 1].map(l => uxPatterns([...v, l]))))}번 확인, 겹침 0px, 넘침 0px, 무채색 통과`,
  mirror: async () => `열린 기기 표시, 미러링 바와 메뉴, 전체 화면, 작은 화면, 옆 칸 3종 ${await sum(mirrorViews.flatMap(v => [0, 1].map(l => mirror([...v, l]))))}번 확인, 겹침 0px, 잘림 0px, 무채색 통과`,
  vault: async () => `비밀 값 카드, 계정 자동 전환, 휴대폰 세 화면 ${await sum(vaultViews.flatMap(v => [0, 1].map(l => vault([...v, l]))))}번 확인, 겹침 0px, 잘림 0px, 버튼 차례 통과`,
  remote: async () => { const [n] = await Promise.all([sum(remoteViews.flatMap(v => [0, 1].map(l => remote([...v, l])))), remoteLive()]); return `실행 컴퓨터와 원격 로그인 ${n}번 확인, 휴대폰 로그인 끔과 켬, 겹침 0px, 잘림 0px, 무채색 통과`; },
  composer: async () => `입력창 ${await sum(composerViews.flatMap(([d, w, h = 0]) => [0, 1].map(l => composer([d, w, h, l]))))}번 확인, 안쪽 선 1px, 넘침 0px, 근거 세 줄 가림 0px`,
  model: async () => `모델과 옵션 창 ${await sum(modelViews.flatMap(v => [0, 1].map(l => models([...v, l]))))}번 확인, 새 대화와 시작한 대화 같음, 넘침 0px, 방패는 전체 허용만`,
  usage: async () => `사용량 창과 앱 아이콘 ${await sum(usageViews.flatMap(v => [0, 1].map(l => usage([...v, l]))))}번 확인, 한도·비용·토큰, 휴대폰은 AI마다 카드 하나와 알약 탭과 접는 거르기, 속도, 마지막 값 알림, 테두리 없음, 겹침 0px, 넘침 0px, 빨간색은 0% 남음만, 두 테마 같은 아이콘`,
  question: async () => { const [n] = await Promise.all([sum(questionViews.flatMap(([d, w, h, t = 0]) => [0, 1].map(l => question([d, w, h, t, l])))), contract()]); return `질문 카드 ${n}번 확인, 화면 ${questionViews.length}가지와 두 테마, 하나·여러 개 고르기, 접고 펴기, 키보드, 보내는 값, README의 예와 같음, 넘침 0px, 테두리 없음`; },
  tiers: async () => `폭에 따른 틀 ${await sum(tierViews.map(tiers))}번 확인, 세 단·두 단·한 단, 서랍, 옆 칸 접고 되돌리기, 넘침 0px, 공통 입력창에만 안쪽 선 1px`,
  lists: async () => { await Promise.all([listStates(0), listStates(1)]); return "왼쪽 목록 상태와 부품 강조 통과"; },
  suggestions: async () => { await suggestions(); return "추천 문구 통과"; },
  common: async () => { await Promise.all([commonParts(0), commonParts(1)]); return "함께 쓰는 기본 조각 통과"; },
  load: async () => { await Promise.all([...devices.map(firstLoad), widened()]); return "막 연 화면 통과"; },
};

try {
  const chosen = process.argv.slice(2);
  const unknown = chosen.filter(k => !groups[k]);
  assert.deepEqual(unknown, [], `검사 묶음: ${Object.keys(groups).join(", ")}`);
  const run = chosen.length ? chosen : Object.keys(groups);
  console.log((await Promise.all(run.map(k => groups[k]()))).join("\n"));
} finally {
  await browser.close();
}
