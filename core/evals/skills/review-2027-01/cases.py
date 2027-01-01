import hashlib, json
BUG = [
    ("e295be690", "bc2bbd80e", "server", "mobile:standard 기기 토큰이 서버 터미널 /ws/pty를 열 수 있다"),
    ("d5607ce57", "2b4429d02", "server", "등록 하나가 애매하면 별칭 조회가 실패하는데, 이 실패가 프로젝트를 지정하지 않은 조회(빈 값, unassigned)까지 409로 막는다. 등록과 상관없는 조회가 애매한 등록 하나 때문에 실패한다"),
    ("ff4fa34ee", "a7bde0cb4", "web", "빈 프로젝트를 만드는 도중 창을 닫으면 실패가 사용자에게 보이지 않는다"),
    ("ef42992b2", "221b69475", "web", "카드에 답하거나 승인한 뒤 옆 목록의 확인 개수 조회가 무효화되지 않아 옛 개수가 남는다"),
    ("fff222fc6", "5fb06628a", "web", "다른 클라이언트가 dailyBudgetUsd/itemBudgetUsd를 지워도 중첩된 dailyBudget.usd/itemBudget.usd가 남고, 웹이 읽거나 저장할 때 이 옛 값을 써서 지운 예산이 되살아난다"),
    ("206d7a096", "1158eb4d3", "mac", "enabled=false와 checkConfigured=false가 함께 오면 설정 안 됨 대신 오류 카드와 다시 시도 단추를 보인다"),
]
HEALTHY = [("5ac7802c2", "server"), ("12f040974", "server"), ("72d3ff6cf", "server"),
           ("3c1ef1406", "web"), ("b1e8aacda", "web"), ("100daa01d", "mac")]

def split(ids, held):
    order = sorted(ids, key=lambda i: hashlib.sha256(("review-2027-01:" + i).encode()).hexdigest())
    return set(order[:held])

RECHECK = [
    ("ff736936d", "aebcbc7ce", "android", "연결 관리와 사용 중인 연결이 사용 중 상태만 거르기 때문에, 끊긴 계정과 꺼 둔 설치 도구가 목록에서 사라진다. 사용자가 끊긴 계정을 찾아 다시 연결할 수 없다"),
    ("0fca44805", "9fd2af87b", "web", "옆 목록의 작업 상태를 카드 상태나 세션 상태만 보고 정한다. 실행(run)이 done으로 확정되지 않았거나 중단·실패했거나 기록이 없어도 완료로 보인다"),
    ("00385d3eb", "75ee637bd", "mac", "앱이 내장 af의 tools.lock.json을 맞춘 상태 폴더를 서버 프로세스에 AGENT_FLOW_STATE_ROOT로 넘기지 않고, 서버도 기본 상태 폴더를 찾지 않는다. 서버가 방금 맞춘 잠금 파일을 찾지 못해 af를 실행하지 못한다"),
    ("c479c4bb9", "adf8c7c0a", "web", "다른 기기가 봇을 멈추거나 다시 켜서 상태 메뉴가 바뀌면, 메뉴의 summary에 있던 키보드 초점이 사라진다. 초점 복구가 멈춤 단추에만 적용된다"),
    ("f0c302832", "1885d40fa", "server", "WAL 파일의 정보를 읽지 못하거나 DB 경로를 모를 때를 WAL이 비었다고 판단해 닫을 때 체크포인트를 다시 켠다. 거부한 DB의 파일이 바뀔 수 있다"),
    ("d767732fd", "4ff72929b", "server", "@@ 묶음 표시 없이 더하기나 지우기 줄만 있는 패치에 파일 헤더만 붙인다. 묶음 표시가 없어 Diff 카드에 바뀐 줄이 보이지 않거나 추가·삭제 수가 0이 된다"),
]

held = split([b[1] for b in BUG], 2) | split([h[0] for h in HEALTHY], 2)
CASES = [dict(id=i, kind="bug", fix=f, area=a, defect=d, held=i in held) for f, i, a, d in BUG]
CASES += [dict(id=i, kind="healthy", fix=None, area=a, defect=None, held=i in held) for i, a in HEALTHY]
CASES += [dict(id=i, kind="bug", fix=f, area=a, defect=d, held=True, recheck=True) for f, i, a, d in RECHECK]
if __name__ == "__main__":
    print(json.dumps(CASES, ensure_ascii=False, indent=1))
