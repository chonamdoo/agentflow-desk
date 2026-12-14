const {devices,read,page,snap,chromium,write}=require('./base.cjs')
const fixture=(d,q)=>read('home.html').replace('window.options||location.search',JSON.stringify('d='+d+q)).replace('<script>','<script>(()=>{').replace('</script>','})()</script>')
;(async()=>{const b=await chromium.launch(),all=[],errors=[]
try{await Promise.all(Object.entries(devices).map(async([d,size])=>{
const m=size[0]<500,p=await page(b,size,'<html></html>')
p.on('pageerror',e=>errors.push(e.message))
for(let [w,h,z] of [size,...(m?[[320,568],[360,435],[390,844,1],[430,932]]:[[800,540],[1080,640],[1024,768,1],[1440,600]])]){
await p.setViewportSize({width:w,height:h})
for(let t of ['dark','light'])for(let s of 'start first return writing event mixed empty scoped draft project route wrong offline long done proof text todo team'.split(' ')){
await p.setContent(fixture(d,'&s='+s+'&t='+t+(z?'&zoom':'')))
let metrics=await p.evaluate(()=>{
const fails=[],hit=parseInt(getComputedStyle(document.body).getPropertyValue('--hit')),rect=e=>e.getBoundingClientRect(),vis=e=>e.clientWidth>0
for(let e of document.querySelectorAll('html,body,#root,section,main,header,nav,aside,.rail,.card,button,dialog,.dock,.type,.center,.grow,.list,.bubble,.example,small,.target')){
if(!vis(e))continue
let n=e.dataset.k||e.className||e.tagName,r=rect(e)
if(e.scrollWidth>e.clientWidth+1||r.left< -1||r.right>innerWidth+1)fails.push([n,'x',e.scrollWidth,e.clientWidth])
if(e.tagName==='BUTTON'&&(r.width<hit-.1||r.height<hit-.1))fails.push([n,'hit',r.width,r.height])
if(e.matches('header button,.type button,nav button')&&(r.top<0||r.bottom>innerHeight+.1))fails.push([n,'y',r.bottom])
if(e.matches('header button,.type button,.actions button,nav button')&&!document.querySelector('dialog[open]')&&!e.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2)))fails.push([n,'covered'])
}
for(let el of document.querySelectorAll('.type,.actions,header,nav,.line,.target')){
let children=[...el.children].filter(vis).map(rect)
for(let [i,a] of children.entries())for(let c of children.slice(i+1))if(Math.min(a.right,c.right)-Math.max(a.left,c.left)>1&&Math.min(a.bottom,c.bottom)-Math.max(a.top,c.top)>1)fails.push([el.className||el.tagName,'overlap'])
}
const main=document.querySelector('main')
return {fails,scroll:main.scrollHeight-main.clientHeight,main:main.clientHeight}
})
all.push({d,w,h,z,t,s,...metrics})
}}
await p.close()
}))}finally{if(errors.length||all.length!==760||all.some(x=>x.fails.length))process.exitCode=1;write('layout.json',JSON.stringify({errors,all}));console.log(all.length,errors.slice(0,2),all.filter(x=>x.fails.length).length,JSON.stringify(all.filter(x=>x.fails.length).slice(0,3)));await b.close()}})()
