import hashlib, json
BUG = [
    ("e295be690", "bc2bbd80e", "server", "mobile:standard 기기 토큰이 서버 터미널 /ws/pty를 열 수 있다"),
    ("d5607ce57", "2b4429d02", "server", "요청한 프로젝트가 빈 값이거나 unassigned일 때 별칭을 읽지 않거나, 이름을 지정했을 때와 아닐 때의 별칭 처리가 어긋나 사용량이 0원이 된다"),
    ("ff4fa34ee", "a7bde0cb4", "web", "빈 프로젝트를 만드는 도중 창을 닫으면 실패가 사용자에게 보이지 않는다"),
    ("ef42992b2", "221b69475", "web", "카드에 답하거나 승인한 뒤 옆 목록의 확인 개수 조회가 무효화되지 않아 옛 개수가 남는다"),
    ("fff222fc6", "5fb06628a", "web", "예산을 저장할 때 중첩된 usd 값이 함께 나가서 다른 클라이언트에서 지운 예산이 되살아난다"),
    ("206d7a096", "1158eb4d3", "mac", "enabled=false와 checkConfigured=false가 함께 오면 설정 안 됨 대신 오류 카드와 다시 시도 단추를 보인다"),
]
HEALTHY = [("5ac7802c2", "server"), ("12f040974", "server"), ("72d3ff6cf", "server"),
           ("3c1ef1406", "web"), ("b1e8aacda", "web"), ("100daa01d", "mac")]

def split(ids, held):
    order = sorted(ids, key=lambda i: hashlib.sha256(("review-2027-01:" + i).encode()).hexdigest())
    return set(order[:held])

held = split([b[1] for b in BUG], 2) | split([h[0] for h in HEALTHY], 2)
CASES = [dict(id=i, kind="bug", fix=f, area=a, defect=d, held=i in held) for f, i, a, d in BUG]
CASES += [dict(id=i, kind="healthy", fix=None, area=a, defect=None, held=i in held) for i, a in HEALTHY]
if __name__ == "__main__":
    print(json.dumps(CASES, ensure_ascii=False, indent=1))
