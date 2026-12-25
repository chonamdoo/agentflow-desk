import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const page0 = new URL("index.html", import.meta.url).href;
const spacingSource = readFileSync(new URL("measure.js", import.meta.url), "utf8");
const widths = [["Mac", 1440], ["Mac", 1100], ["Mac", 900], ...[1440, 1024, 900, 768, 701, 700, 430, 390, 360, 320].map(w => ["웹", w]), ["모바일 웹", 1440], ["iPhone", 1440], ["iPhone", 360], ["Android", 1440], ["Android", 320]];
const narrow = [["Mac", 1100], ["Mac", 900], ["웹", 1100], ["웹", 900], ["웹", 768], ["웹", 390]];
const devices = ["Mac", "웹", "iPhone", "Android", "모바일 웹"];
const measure = ()=>{const L=c=>{const v=c.map(x=>{x/=255;return x<=.03928?x/12.92:((x+.055)/1.055)**2.4});return .2126*v[0]+.7152*v[1]+.0722*v[2]};
const P=s=>{let m=s.match(/color\(srgb ([\d.]+) ([\d.]+) ([\d.]+)(?: \/ ([\d.]+))?/);if(m)return[m[1]*255,m[2]*255,m[3]*255,m[4]==null?1:+m[4]];m=s.match(/[\d.]+/g).map(Number);return[m[0],m[1],m[2],m[3]==null?1:m[3]]};
const bg=e=>{const st=[];for(let x=e;x;x=x.parentElement){const c=P(getComputedStyle(x).backgroundColor);if(c[3]>0){st.push(c);if(c[3]>=1)break}}let r=[0,0,0];for(const c of st.reverse())r=r.map((v,i)=>v*(1-c[3])+c[i]*c[3]);return r};
const o={con:[],hit:[],cut:[],left:[]},f=document.querySelector('.f'),ph=(f||(()=>{throw Error('빈 화면 '+location.search+' '+document.body.innerText.slice(0,80))})()).classList.contains('phone'),fr=f.getBoundingClientRect();
for(const e of f.querySelectorAll('*')){const s=getComputedStyle(e),q=e.getBoundingClientRect();if(!q.width||!q.height||s.visibility=='hidden')continue;const txt=[...e.childNodes].filter(x=>x.nodeType==3).map(x=>x.data.trim()).join('');
if(txt&&!e.closest('svg')){let op=1;for(let x=e;x&&x!=f;x=x.parentElement)op*=+getComputedStyle(x).opacity;const c=P(s.color),g=bg(e),a=c[3]*op,m=[0,1,2].map(i=>c[i]*a+g[i]*(1-a)),A=L(m),B=L(g),r=(Math.max(A,B)+.05)/(Math.min(A,B)+.05);if(r<4.5&&!e.closest('[disabled]'))o.con.push([(e.className&&e.className.baseVal==null?e.className:e.tagName)+'<'+(e.parentElement.className||e.parentElement.tagName),r.toFixed(2),txt.slice(0,14)]);
if(e.scrollWidth>e.clientWidth+1&&s.display!='inline'&&!(e.matches('.ovi .tx>b')&&s.textOverflow=='ellipsis'&&e.title==txt))o.cut.push([e.className||e.tagName,e.scrollWidth-e.clientWidth,txt.slice(0,20)])}
if(e.tagName=='BUTTON'){const w=q.width,h=q.height;if(ph?(h<43.5||w<43.5):(h<28||w<28))o.hit.push([e.className+'<'+e.parentElement.className,Math.round(w)+'x'+Math.round(h),(e.textContent||e.getAttribute('aria-label')||'').slice(0,12)]);if(!e.textContent.trim()&&!e.getAttribute('aria-label')&&!e.querySelector('[aria-label],img[alt]'))o.hit.push(['이름없음 '+e.className,'',''])}
if(e.closest('.log')&&(e.matches('.rt,.say0 .nm,.adn>span,.tl0,.log>.rws .tx,.nums>*:first-child')))o.left.push([e.className||e.tagName,Math.round(q.left-fr.left)])}
return o};

const browser = await chromium.launch({ headless: true });
const open = async (errors, width = 1440) => {
  const page = await browser.newPage({ viewport: { width, height: 960 }, offline: true, reducedMotion: 'reduce' });
  page.on("pageerror", error => errors.push(error.message));
  await page.goto(page0);
  await page.addStyleTag({ content: "*{transition:none!important;animation:none!important}" });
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
  assert.ok(depth <= 3, `${device} 깊이 ${depth}`);
  return `${device} ${width} 시나리오 ${result.length}개, 단계 ${result.reduce((n, c) => n + c.L.length, 0)}개, 깊이 ${depth}`;
};

const screens = async ([device, light]) => {
  const errors = [];
  const page = await open(errors);
  const result = await page.evaluate(([d, l, source]) => {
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
      if (frame.querySelectorAll("[role=dialog],[role=alertdialog]").length > 1) bad.push(`${where} 창 겹침`);
      dead(where);
    };
    S.x0 = 1;
    const start = () => { reset(); S.dev = d; S.light = l; S.tab = "job"; S.job = "J05"; S.mo = 1; };
    for (const id of Object.keys(X)) for (const state of X[id].sh ? [""] : ["", "empty", "load", "fail", "off"]) {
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
    const settled = e => ["aria-pressed", "aria-selected", "aria-current", "aria-checked"].some(k => ["true", "page"].includes(e.getAttribute(k)));
    const press = (where, open) => {
      open(); draw();
      const buttons = () => [...(document.querySelector(".f [role=dialog]") || document.querySelector(".f")).querySelectorAll("button[data-a]")];
      const total = buttons().length;
      for (let n = 0; n < total; n += 1) {
        open(); draw();
        const e = buttons()[n];
        if (!e || e.disabled || settled(e) || ["send", "sds", `go:${S.at}`, `pan:${S.pan}`].includes(e.dataset.a) || (S.at === "set" && e.dataset.a === "go:look")) continue;
        const look = () => document.querySelector("#stage").innerHTML + document.querySelector("#msg")?.value;
        const [before, name] = [look(), e.textContent.trim() || e.getAttribute("aria-label")];
        e.click();
        if (look() === before) bad.push(`${where} 눌러도 그대로 ${name} ${e.dataset.a}`);
        for (const next of document.querySelectorAll(".f [data-a]")) if (!HD[next.dataset.a.split(":")[0]]) bad.push(`${where} ${name} 뒤에 동작 없음 ${next.dataset.a}`);
        const alert = document.querySelector(".f [role=alertdialog]");
        if (alert && !alert.querySelector(".b.p")) bad.push(`${where} ${name} 알럿에 강조 버튼 없음`);
      }
    };
    if (!l) {
      for (const id of Object.keys(X)) press(id, () => { start(); HD.view(id); });
      SIT.forEach((x, n) => press(x.t, () => { HD.sxgo(n); S.dev = d; }));
    }
    if (ph()) for (const id of Object.keys(PL)) for (const rule of PL[id]) if (!LKH.has(`${id} ${rule}`)) bad.push(`휴대폰 잠금 규칙이 걸리는 곳 없음 ${id} ${rule}`);
    for (const row of FMAP) if (typeof row[3] === "string" && (row[3][0] === "=" ? !SIT.some(x => x.t === row[3].slice(1)) : !X[row[3]])) bad.push(`기능 찾기의 없는 화면 ${row[0]} ${row[3]}`);
    start(); HD.view("x_side"); HD.btw(); HD.btw(); S.dev = d; draw();
    if (sdc().L.length !== (on("side") ? 2 : 1)) bad.push("빈 사이드 챗이 거듭 생김");
    HD.sdo(0); draw();
    if (!document.querySelector(".sdc").textContent.includes("저장 실패를 막는 다른 방법")) bad.push("앞의 사이드 챗으로 돌아가지 못함");
    start(); HD.view("x_side"); draw();
    document.querySelector("#msg").value = "쓰던 글"; HD.sdm(); draw();
    if (!/^쓰던 글\n\n\S/.test(document.querySelector("#msg").value)) bad.push("본 대화에 넣으면 쓰던 글이 사라짐");
    start(); HD.halt(1); HD.halt(1);
    if (!S.halt) bad.push("모두 멈추기를 두 번 누르면 다시 켜짐");
    start(); S.tab = "gal"; draw();
    const parts = document.querySelectorAll(".pc").length;
    for (let state = 0; state < 9; state += 1) {
      for (let part = 0; part < parts; part += 1) document.querySelectorAll(".pc")[part].querySelectorAll(".chips button")[state]?.click();
      dead(`부품 상태 ${state + 1}`);
    }
    return { count, bad: [...new Set(bad)] };
  }, [device, light, measure.toString()]);
  await page.close();
  assert.deepEqual(errors, []);
  assert.deepEqual(result.bad, [], `${device} ${light ? "라이트" : "다크"}`);
  return result.count;
};

const spacing = async ([device, width]) => {
  const errors = [];
  const page = await browser.newPage({ viewport: { width, height: 960 }, offline: true, reducedMotion: "reduce" });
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

const firstLoad = async device => {
  const errors = [];
  const page = await open(errors);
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
        if (!x.full) return;
        S.dev = "Mac"; S.light = l; HD.sxgo(n); draw();
        const before = look(x.full);
        if (before.floating !== (w > 1180 && !x.set.px && x.set.mo === 4)) bad.push(`${w} ${x.full} 작은 화면이 폭에 맞지 않음`);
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
  for (const q of ['.sdm .rw[data-a="go:find"]', '.sdm [data-a="job:J06"]', ".sdm button.pj", '.bts [data-a="job:J21"]', '.sdf [data-a="go:use"]']) {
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

const suggestions = async () => {
  const errors = [];
  const page = await open(errors);
  const show = device => page.evaluate(d => { HD.sxgo(SIT.findIndex(x => x.sg)); S.dev = d; draw(); }, device);
  const value = () => page.inputValue("#msg");
  await show("Mac");
  const first = await page.innerText(".gh p");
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
  await page.focus("#msg");
  await page.keyboard.press("Escape");
  assert.equal(await page.locator(".gh").count(), 0);
  for (const device of ["iPhone", "Android", "모바일 웹"]) {
    await page.reload();
    await show(device);
    const box = await page.locator(".ghk").boundingBox();
    assert.ok(box.width >= 44 && box.height >= 44);
    await page.click(".ghk");
    assert.equal(await value(), first);
  }
  await page.close();
  assert.deepEqual(errors, []);
};

try {
  const themes = devices.flatMap(d => [[d, 0], [d, 1]]);
  const [lines, counts, stacks] = await Promise.all([
    Promise.all([...devices.map(d => [d, 1440]), ...narrow].map(([d, w]) => scenarios(d, w))),
    Promise.all(themes.map(screens)),
    Promise.all([1440, 1181, 1180, 1024, 1023, 768].map(w => rightStack([w, w % 2]))),
    listStates(0),
    listStates(1),
    suggestions(),
    ...widths.map(spacing),
    ...devices.map(firstLoad),
    widened(),
  ]);
  console.log(lines.join("\n"));
  console.log(`화면 상태 ${counts.reduce((a, b) => a + b, 0)}개 통과`);
  console.log(`여백 실측 기기와 폭 ${widths.length}가지 통과`);
  console.log(`오른쪽 목록과 작은 화면 ${stacks.reduce((a, b) => a + b, 0)}번 실측, 겹침 0px 통과`);
  console.log("왼쪽 목록 상태와 부품 강조 통과");
  console.log("추천 문구 통과");
  console.log("막 연 화면 통과");
} finally {
  await browser.close();
}
