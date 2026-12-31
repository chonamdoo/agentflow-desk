const NaraParts=(()=>{
const {icon}=NaraIcons
const text=value=>String(value??'').replace(/[&<>"]/g,mark=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;'}[mark]))
const attrs=values=>Object.entries(values||{}).filter(([,value])=>value!==undefined&&value!==null&&value!==false).map(([name,value])=>value===true?` ${name}`:` ${name}="${text(value)}"`).join('')
const button=({label,kind='',size='',trailing='',expanded,disabled,name,data})=>`<button type="button" class="b${{primary:' p',text:' q'}[kind]||''}"${attrs({'data-kind':kind,'data-size':size,'aria-expanded':expanded===undefined?undefined:String(expanded),'aria-label':name,disabled,...data})}>${text(label)}${trailing?icon(trailing,16):''}</button>`
const mark=state=>`<i class="nck"${attrs({'data-state':state,'aria-hidden':'true'})}>${{checked:icon('ok',16),warning:icon('warn',20),failed:icon('x',16)}[state]||''}</i>`
const check=({label,name,checked,disabled,data})=>`<label class="nckl"><span class="nck"><input type="checkbox"${attrs({'aria-label':label?undefined:name,checked,disabled,...data})}>${icon('ok',16)}</span>${label?`<span>${text(label)}</span>`:''}</label>`
const steps=(items,current,{label,pick}={})=>`<ol class="nst"${attrs({'aria-label':label})}>${items.map((item,index)=>{
const inner=`<i>${index<current?icon('ok',12):index+1}</i><span>${text(item.name)}</span>`
const here=index===current?'step':undefined
return`<li>${pick?`<button type="button"${attrs({'aria-current':here,disabled:index>current||item.disabled,...pick(item,index)})}>${inner}</button>`:`<span${attrs({'aria-current':here})}>${inner}</span>`}</li>`
}).join('')}</ol>`
const item=({lead,title,sub,tone,action='',more='',data})=>`<li class="nit"${attrs({'data-tone':tone,...data})}><div class="nitl">${lead}<div class="nitx"><b>${text(title)}</b><small>${text(sub)}</small></div>${action}</div>${more?`<div class="nitm">${more}</div>`:''}</li>`
const list=items=>`<ul class="nls">${items.join('')}</ul>`
const empty=({ic,title,sub})=>`<div class="nls nem">${icon(ic,36)}<b>${text(title)}</b><p>${text(sub)}</p></div>`
const command=(value,actions)=>`<div class="ncm"><code>${text(value)}</code>${row(actions)}</div>`
const row=(actions,end)=>`<div class="nac"${attrs({'data-end':end})}>${actions.join('')}</div>`
const noteBody=(title,why,kind,action='')=>`<i class="ld ${kind==='bad'||kind==='urg'?'bad':''}">${icon({urg:'bell',ok:'ok',off:'cloud',bad:'warn'}[kind]||'info',20)}</i><div><b>${title}</b><p>${why}</p></div>${action}`
const note=({title,sub,kind='',action})=>`<div class="note0 ${kind}" role="${kind==='bad'?'alert':'status'}">${noteBody(text(title),text(sub),kind,action)}</div>`
const page=({bar='',logo,title,sub,progress='',body,notice='',start='',end})=>`${bar?`<div class="npgb">${bar}</div>`:''}<div class="npgs"><div class="npgc"><div class="nhd">${logo?`<img alt="" src="${text(logo)}">`:''}<h1 tabindex="-1">${text(title)}</h1><p>${text(sub)}</p></div>${progress}${body}</div></div><div class="npgf">${notice}<div class="npgn">${start}<span class="grow"></span>${end}</div></div>`
const overlayAbove=owner=>[...document.querySelectorAll('dialog[open],[aria-modal=true],.jumpIndex')].some(node=>!node.matches(owner)&&node.getClientRects().length)
const consumeLongPress=()=>{
  const controller=new AbortController()
  const finish=()=>controller.abort()
  const options={capture:true,signal:controller.signal}
  for(const type of ['pointerdown','pointercancel','blur'])window.addEventListener(type,finish,type==='blur'?{signal:controller.signal}:options)
  window.addEventListener('click',event=>{
    finish()
    if(!event.detail)return
    event.preventDefault()
    event.stopImmediatePropagation()
  },options)
}
return{button,mark,check,steps,item,list,empty,command,row,note,noteBody,page,overlayAbove,consumeLongPress}
})()
