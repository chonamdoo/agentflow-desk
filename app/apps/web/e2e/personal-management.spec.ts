import {spawn} from "node:child_process";
import {once} from "node:events";
import {resolve} from "node:path";
import {createInterface} from "node:readline";
import {expect,test} from "@playwright/test";

test.use({trace:"off",screenshot:"off"});
test("personal management uses a local owner and rechecks authorizations",async({page})=>{
 test.setTimeout(240000);
 const repo=resolve(import.meta.dirname,"../../../..");
 const child=spawn("cargo",["run","--locked","--quiet","--manifest-path","server-rs/Cargo.toml","-p","af-desk-server","--example","personal_journey"],{cwd:repo,stdio:["pipe","pipe","inherit"]});
 const exit=once(child,"exit");
 try {
   const lines=createInterface({input:child.stdout});
   let server:{url:string;token:string}|undefined;
   for await(const line of lines){
    if(line.startsWith("PERSONAL_READY ")){server=JSON.parse(line.slice(15));break;}
   }
   if(!server)throw new Error("Unable to start personal client fixture");
   const {url,token}=server;
   const headers={authorization:"Bearer "+token};
   const post=(path:string,data:unknown)=>page.request.post(url+"/api/"+path,{headers,data});
   expect((await post("setup/complete",{})).ok()).toBe(true);
   const bot=await post("bots",{slug:"personal-reader",displayName:"Personal reader",role:"editor"});
   expect(bot.status()).toBe(201);
   const botId=(await bot.json()).bot.botId;
   page.setDefaultTimeout(15000);
   await page.goto(url+"/channels?token="+token,{waitUntil:"domcontentloaded"});
   const panel=page.getByTestId("personal-manager");
   const button=(name:string)=>panel.getByRole("button",{name,exact:true});
   const consent=async()=>{
      const client=panel.getByLabel("OAuth 클라이언트 ID");
      if(await client.isVisible())await client.fill("test-client");
      await expect(panel.getByRole("checkbox")).not.toBeChecked();
      await button("로그인 준비").click();
      const href=await panel.getByRole("link",{name:"Google에서 계정 선택 및 인증"}).getAttribute("href");
      if(!href)throw new Error("Missing authorization link");
      const login=new URL(href);
      const callback=new URL(login.searchParams.get("redirect_uri")??"");
      expect(callback.hostname).toBe("127.0.0.1");
      callback.searchParams.set("state",login.searchParams.get("state")??"");
      callback.searchParams.set("code","private-alpha");
      expect((await page.request.get(callback.href)).status()).toBe(200);
      await expect(button("봇 목록 불러오기")).toBeVisible();
   };
   await expect(panel).toBeVisible();
   await button("Gmail 연결").click();
   await consent();
   await panel.getByLabel("이 기기의 별칭").fill("업무");
   await button("별칭 저장").click();
   await expect(panel.getByText("업무",{exact:true})).toBeVisible();
   await button("봇 목록 불러오기").click();
   await panel.getByRole("combobox").selectOption(botId);
   await button("메일 목록 허용").focus();
   await page.keyboard.press("Enter");
   const search=panel.getByLabel("받은편지함 검색어");
   await panel.getByLabel("조회 날짜 · 서울").fill("2025-01-01");
   const ask=async(term:string,status:number)=>{
      await search.fill(term);
      const request=page.waitForResponse(r=>r.url().endsWith("/messages")&&r.request().method()==="POST");
      await button("메일 목록 조회").click();
      expect((await request).status()).toBe(status);
   };
   await ask("empty",200);
   await expect(panel.getByText(/조건에 맞는 메일 0건/)).toBeVisible();
   await ask("workflow",200);
   await expect(panel.getByText("Selected",{exact:true})).toBeVisible();
   await page.setViewportSize({width:360,height:740});
   expect(await panel.evaluate(el=>el.scrollWidth<=el.clientWidth+1)).toBe(true);
   await ask("expired",409);
   await expect(panel.getByText(/제공자 재인증 필요/)).toBeVisible();
   await button("연결 해제 및 재인증").click();
   await button("해제 후 재인증").click();
   await consent();
   await expect(panel.getByText("업무",{exact:true})).toHaveCount(0);
   await expect(panel.getByText("이 계정에 허용한 작업이 없습니다.")).toBeVisible();
   await button("연결 해제 및 재인증").click();
   await button("로컬 연결 해제").click();
   await expect(panel.getByText(/로컬 연결을 해제했습니다/)).toBeVisible();
   const pageData=await page.request.get(url+"/api/personal-connections/management",{headers});
   expect(pageData.headers()["cache-control"]).toBe("no-store");
   expect((await pageData.json()).connections).toEqual([]);
 }finally{
   child.stdin.end();
   await exit;
 }
});
