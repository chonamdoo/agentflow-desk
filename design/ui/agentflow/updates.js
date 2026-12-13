function updatePreview(platform, flow, includeNotice, online) {
  const web = platform === '웹'
  const mac = platform === 'Mac'
  const channel = web ? '웹 브라우저' : mac ? 'Mac 앱' : platform === 'Android' ? 'Google Play' : 'App Store'
  const product = web ? 'AgentFlow 웹' : 'AgentFlow · ' + platform
  const steps = web
    ? ['작성 중인 내용을 보관하고 진행 중인 작업을 확인하세요.', '새 버전이 배포된 뒤 이 탭을 새로고침하세요.']
    : mac
      ? ['공식 배포 페이지에서 이 Mac에 맞는 설치 파일을 받으세요.', '작업이 끝나면 앱을 종료하고 새 버전을 설치하세요.', '앱을 다시 열고 설정에서 버전을 확인하세요.']
      : [channel + '에서 AgentFlow를 여세요.', '업데이트를 누르고 설치가 끝나면 앱을 다시 여세요.', '버튼이 없다면 이 기기에 아직 배포되지 않았을 수 있어요.']
  const icon = d => '<svg width="20" height="20" viewBox="0 0 24 24" stroke="currentColor" fill="none" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="'+d+'"/></svg>'
  const arrow = icon('M9 6l6 6-6 6')
  const download = icon('M12 3v12m-5-5 5 5 5-5M4 15v4a1 1 0 0 0 1 1h14a1 1 0 0 0 1-1v-4')
  const button = (id, text, style='') => '<button type="button" data-release="'+id+'" class="release-btn '+style+'">'+text+'</button>'
  let phase = flow === 'current' ? 'current' : flow === 'updateerror' ? 'error' : 'available'
  let deferred = false
  let notes = flow === 'release'
  const initial = ['updates','release','current','updateerror','install'].includes(flow)
  const notice = () => includeNotice() && !deferred && phase === 'available' && flow === 'notice'
    ? button('open',download+'새 버전 0.7.15'+arrow,'release-notice') : ''
  function card() {
    const good = phase === 'current', failed = phase === 'error', busy = phase === 'checking'
    const title = busy ? '새 버전을 확인하고 있어요' : failed ? '버전을 확인하지 못했어요' : good ? '최신 버전입니다' : '새 버전이 있습니다'
    const mark = good ? icon('M5 12l5 5L20 7') : failed ? icon('M12 3 2 20h20ZM12 9v4m0 3v.1') : download
    const note = busy ? '잠시만 기다려 주세요.' : failed ? '현재 버전을 계속 사용할 수 있어요. 연결을 확인하고 다시 시도하세요.' : good ? '방금 확인했어요.' : '답장 칸의 테두리와 프로젝트 대화 목록이 달라졌어요.'
    const version = good ? '0.7.15' : '0.7.14'
    const show = !good && !failed && !busy
    return `<section class="release-card" aria-label="업데이트 정보">
      <div class="release-top"><span>${product}</span><span>배포 예시</span></div>
      <div class="release-body" role="status" aria-live="polite" tabindex="-1">
        <span class="release-mark ${failed?'problem':''}">${mark}</span>
        <div><strong>${title}</strong><div class="release-version">현재 ${version}${show?'<span>→</span><b>0.7.15</b>':''}</div></div>
      </div>
      <div class="release-copy">${note}</div>
      ${show ? `<details ${notes?'open':''}><summary>변경 내용 ${arrow}</summary><ul><li>답장 칸에 커서를 놓으면 바깥 테두리만 강조됩니다.</li><li>프로젝트를 펼쳐 대화를 바로 찾을 수 있습니다.</li></ul></details>` : ''}
      <div class="release-controls">
        ${show ? button('guide', web?'새로고침 안내':mac?'설치 방법 보기':channel+' 업데이트 안내','primary-release')+button('later',deferred?'알림 숨기기 취소':'나중에') :
          busy ? '<span class="release-wait">확인 중…</span>' : button('check',failed?'다시 시도':'업데이트 확인','primary-release')}
      </div>
      ${deferred && show?'<div class="release-copy">이번에 앱을 사용하는 동안 알림을 숨겼어요.</div>':''}
    </section>`
  }
  const guide = () => '<div class="release-guide"><b>'+channel+' · 0.7.15</b><ol>'+steps.map(s=>'<li>'+s+'</li>').join('')+'</ol><div class="release-copy">디자인 시안에서는 실제 다운로드나 설치를 진행하지 않습니다.</div></div>'
  function bind(root, open, explain, leave) {
    root.addEventListener('toggle', e => {
      if(e.target.matches('.release-card details'))notes=e.target.open
    }, true)
    function replace(focus) {
      const old = root.querySelector('.release-card')
      if(!old)return
      focus=focus||old.contains(document.activeElement)
      old.outerHTML=card()
      if(focus)root.querySelector('.release-body').focus({preventScroll:true})
    }
    const showGuide=()=>explain(web?'웹 업데이트':mac?'Mac 앱 설치':channel+'에서 업데이트',guide())
    root.addEventListener('click', e => {
      const id = e.target.closest('[data-release]')?.dataset.release
      if(!id)return
      if(id==='open')return open()
      if(id==='guide')return showGuide()
      if(id==='later'){
        deferred=!deferred
        if(deferred)return leave()
        return replace(true)
      }
      if(id==='check' && phase!=='checking'){
        const prev=phase
        phase='checking'
        replace(true)
        setTimeout(()=>{
          phase=online() ? (prev==='current'||flow==='current'?'current':'available') : 'error'
          replace(false)
        },650)
      }
    })
    return showGuide
  }
  return {card,bind,notice,initial}
}
