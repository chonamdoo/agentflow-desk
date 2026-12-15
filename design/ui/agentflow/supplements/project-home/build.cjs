const {read,write,old,req}=require('./base.cjs'),mod=process.env.R+'/app/apps/web/node_modules/',React=require(mod+'react'),lucide=require(mod+'lucide-react'),{renderToStaticMarkup}=require(mod+'react-dom/server')
let icons={}
for(const name of "House ShieldCheck Folder FolderOpen ChevronRight ChevronDown ArrowUp ArrowLeft ArrowRight Check X Plus Paperclip MessagesSquare Laptop LockKeyhole PanelLeft PanelRight Search GitPullRequest GitBranch ListChecks Layers History AlarmClock Wrench Settings Unlink Link Sparkles FileText CircleCheck CircleAlert RefreshCw WifiOff Users ListFilter Clock3 PencilLine Ellipsis AtSign BetweenHorizontalStart Menu MessageCircle CalendarDays ClipboardList Bell Settings2 SquarePen FilePenLine ListTodo CircleHelp Shield ArrowUpRight Inbox MoreHorizontal RotateCcw Sun Bookmark CheckCheck FileSearch FolderGit2 NotebookPen SendHorizontal ClipboardCheck PanelRightClose CornerDownLeft".split(' ')){
icons[name]=renderToStaticMarkup(React.createElement(lucide[name],{size:20,strokeWidth:1.8,'aria-hidden':true}))}
const m=read(process.env.F+'/Mobile.html')
icons.face=JSON.parse(m.match(/^const art=(.*)$/m)[1])
icons.logo='<i class="af-mark" aria-hidden="true"></i>'
const projects=m.match(/const projectNames=(\[.*?\])/)[1]
let css=read(process.env.F+'/supplements/approval-review/review.css').split('.light {')[0]+'.light {'+read(process.env.F+'/supplements/approval-review/review.css').split('.light {')[1].split('}')[0]+'}'
const ui='<!doctype html><html lang="ko"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1,interactive-widget=resizes-content"><title>AgentFlow · 새 홈</title>\n<script src="../../../../../docs/design/agentflow-1215/tokens.js"></script><script src="../../../../../docs/design/agentflow-1215/theme.js" data-preview="night"></script><style>'+css+read('home.css')+'</style><body><div id="root"></div><dialog></dialog><script>const icons='+JSON.stringify(icons)+',projects='+projects+',sample='+JSON.stringify(req)+';'+read('home.js')+'</script><script src="../../../../../docs/design/agentflow-1215/composer-candidates.js"></script><script>mountComposerCandidates()</script></body></html>'
write('home.html',ui)
const encode=t=>Buffer.from(t).toString('base64')
const ref={}
for (const d of ['Android','iOS','Web','Mac'])ref[d]=encode(old(d).replaceAll('theme=dark','theme=THEMEVALUE'))
write('index.html',read('deck.html').replace('__AGENTFLOW_DATA__',()=> 'const prev="'+encode(read('previous.html'))+'",refs='+JSON.stringify(ref)+';'))
