const query = new URLSearchParams(location.search)
const theme = query.get('theme') === 'dark' ? 'dark' : 'light'
const sheet = document.createElement('style')
sheet.textContent = afScreenStyle('Mac', theme)
document.head.append(sheet)
document.documentElement.style.colorScheme = theme

const byId = id => document.getElementById(id)
const note = byId('note'), actions = byId('actions'), secondary = byId('secondary'), verdict = byId('verdict')
const message = byId('message'), errorMessage = byId('error'), dismiss = byId('dismiss')
const draft = '배포 보고서를 다시 열면 변경 목록이 비어 있습니다.'
const initial = query.get('state')
const editing = ['flagged', 'input', 'failed'].includes(initial)
const finished = ['good', 'recorded'].includes(initial)

function showMessage(text, error = false) {
  message.textContent = error ? '' : text
  errorMessage.textContent = error ? text : ''
  dismiss.hidden = !text
  note.removeAttribute('aria-invalid')
}
function edit(open) {
  note.hidden = !open
  secondary.textContent = open ? '취소' : '문제 없음'
  verdict.textContent = open ? '문제 기록' : '문제 표시'
  verdict.className = open ? 'primary' : 'secondary'
  if (open) note.focus()
  else note.value = ''
}
function finish(problem) {
  edit(false)
  actions.hidden = true
  showMessage(problem ? '문제 표시를 기록했습니다.' : '문제 없음으로 기록했습니다.')
  dismiss.focus()
}
secondary.onclick = () => {
  if (note.hidden) finish(false)
  else {
    edit(false)
    showMessage('')
    verdict.focus()
  }
}
function validNote() {
  const text = note.value.replace(/^[\p{White_Space}\u180e\u200b\u2060\ufeff]+|[\p{White_Space}\u180e\u200b\u2060\ufeff]+$/gu, '')
  const error = !text ? '발견한 문제를 입력해 주세요.' : text.length > 4000 ? '문제 설명은 4000자 이하로 입력해 주세요.' : ''
  if (error) {
    if (errorMessage.textContent !== error) showMessage(error, true)
    note.setAttribute('aria-invalid', 'true')
  } else if (note.hasAttribute('aria-invalid')) showMessage('')
  return !error
}
verdict.onclick = () => {
  if (note.hidden) edit(true)
  else if (validNote()) finish(true)
  else note.focus()
}
note.oninput = () => {
  if (note.hasAttribute('aria-invalid')) validNote()
}
note.onkeydown = event => {
  if (event.key !== 'Enter' || event.isComposing || event.keyCode === 229 || event.repeat) return
  event.preventDefault()
  verdict.click()
}
dismiss.onclick = () => {
  showMessage('')
  if (!note.hidden) note.focus()
  else byId('item-title').focus()
}
byId('item-title').tabIndex = -1
if (finished) finish(initial === 'recorded')
else {
  if (initial === 'input' || initial === 'failed') note.value = draft
  edit(editing)
  if (initial === 'failed') showMessage('기록을 저장하지 못했습니다. 연결을 확인한 뒤 다시 시도해 주세요.', true)
  if (initial === 'cancelled') verdict.focus()
}
