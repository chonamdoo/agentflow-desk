# 코드 정원사 리포트 템플릿 (`references/report-template.md`)

아래 두 템플릿(대화창 인라인 Markdown/Mermaid 요약, 자체 완결 오프라인 HTML+인라인 SVG)을 채워 1회 최대 **3건**의 후보를 보고합니다.

## 1. 대화창 인라인 Markdown + Mermaid 요약

````markdown
## 코드 정원사 점검 요약 (`<YYYY-MM-DD>`)

- **분석 범위**: `git log -n 100 --stat` (`<base_sha>..<head_sha>`), `ReadOnly` (저장소 변경 0건)
- **후보 수**: `<N>/3`건

```mermaid
flowchart LR
  M["1. 채굴: git log -n 100"] --> L1["사다리 1: 심화 / 삭제 시험"]
  L1 --> L2["사다리 2: 타입 / af-arch-lint (쌍 픽스처)"]
  L2 --> L3["사다리 3: 테스트 / abort_model"]
  L3 --> L4["사다리 4: 산문 삭제 · 바이트 절감"]
  L4 --> P["소유자 1건 선택 -> design/grill -> delegate-af"]
```

| 순위 | 후보 제목 | 강도 | 승격 사다리 | 핵심 근거(커밋·파일) |
|---|---|---|---|---|
| 1 | `<title>` | `Strong` | `2. af-arch-lint` | `<commits, paths>` |
| 2 | `<title>` | `Worth exploring` | `1. 아키텍처 심화` | `<commits, paths>` |
| 3 | `<title>` | `Speculative` | `4. 산문 정리` | `<commits, paths>` |

### 산문 절감량 표 (4단계 후보 있을 때)

| 대상 파일 | 대체하는 기계 강제 규칙 | `beforeBytes` | `afterBytes` | `savedBytes` |
|---|---|---|---|---|
| `<path>` | `<rule_id / test>` | `0` | `0` | `0` |

### 검증 경계 (`verifiedScope` / `unverifiedScope`)

- **`verifiedScope`**: `<실행한 읽기 전용 명령, 커밋 SHA, 종료 코드>`
- **`unverifiedScope`**: `<미실행 항목, 어댑터 런타임, 후속 설계 필요 범위>`

### 다음 행동 (1건 선택)

위 후보 중 **1건(번호)**을 선택해 주시면 `codebase-design` · `grilling` · `domain-modeling`으로 설계를 확정한 뒤 `delegate-af`로 위임하겠습니다.
````

## 2. 자체 완결 오프라인 HTML + 인라인 SVG 템플릿

- **보안 규칙**: `<script>` 태그 `0`건, 외부 CDN·폰트·이미지·CSS URL(`http://`, `https://`, `//`) `0`건, 인라인 `<style>` + 인라인 `<svg>`만 사용합니다(`default-src 'none'; sandbox` CSP 호환).
- **데이터 규칙**: 후보 카드 최대 3개, 강도 배지(`Strong`, `Worth exploring`, `Speculative`), `verifiedScope` / `unverifiedScope` 분리 블록을 반드시 채웁니다.

```html
<!DOCTYPE html>
<html lang="ko">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>코드 정원사 심화 리포트</title>
  <style>
    :root {
      color-scheme: light dark;
      --bg: #f6f7f9;
      --card: #ffffff;
      --ink: #171a1f;
      --muted: #596373;
      --line: #d8dee6;
      --strong-bg: #e6f4ea;
      --strong-ink: #137333;
      --worth-bg: #fef7e0;
      --worth-ink: #8a5300;
      --spec-bg: #eef2ff;
      --spec-ink: #3949ab;
    }
    @media (prefers-color-scheme: dark) {
      :root {
        --bg: #111418;
        --card: #181c22;
        --ink: #e8ecf2;
        --muted: #9aa5b5;
        --line: #2b323d;
        --strong-bg: #153524;
        --strong-ink: #7ce3a0;
        --worth-bg: #3b2e13;
        --worth-ink: #ffd479;
        --spec-bg: #1e2645;
        --spec-ink: #a8b8ff;
      }
    }
    * { box-sizing: border-box; }
    body {
      margin: 0;
      padding: 24px;
      font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
      background: var(--bg);
      color: var(--ink);
      line-height: 1.5;
    }
    .wrap { max-width: 980px; margin: 0 auto; display: grid; gap: 16px; }
    .panel {
      background: var(--card);
      border: 1px solid var(--line);
      border-radius: 12px;
      padding: 18px 20px;
    }
    h1, h2, h3 { margin: 0 0 8px; }
    .meta { color: var(--muted); font-size: 13px; }
    .cards { display: grid; gap: 12px; }
    .card-head {
      display: flex;
      justify-content: space-between;
      align-items: center;
      gap: 12px;
      flex-wrap: wrap;
    }
    .badge {
      display: inline-block;
      padding: 2px 10px;
      border-radius: 999px;
      font-size: 12px;
      font-weight: 600;
    }
    .badge-strong { background: var(--strong-bg); color: var(--strong-ink); }
    .badge-worth { background: var(--worth-bg); color: var(--worth-ink); }
    .badge-spec { background: var(--spec-bg); color: var(--spec-ink); }
    .grid-2 { display: grid; grid-template-columns: repeat(auto-fit, minmax(280px, 1fr)); gap: 12px; }
    table { width: 100%; border-collapse: collapse; font-size: 13px; }
    th, td { border-bottom: 1px solid var(--line); padding: 8px 6px; text-align: left; }
    code { font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 12px; }
    svg { width: 100%; height: auto; display: block; }
  </style>
</head>
<body>
  <main class="wrap">
    <section class="panel">
      <h1>코드 정원사 심화 리포트</h1>
      <p class="meta">대상: <code>&lt;repo&gt;</code> · 범위: <code>git log -n 100 --stat</code> (<code>&lt;head_sha&gt;</code>) · 모드: <code>ReadOnly</code> (자동 수정 0건) · 후보: &lt;N&gt;/3건</p>
    </section>

    <section class="panel">
      <h2>핫스팟 · 승격 흐름 (Before / After)</h2>
      <svg viewBox="0 0 880 180" role="img" aria-label="4단계 승격 사다리 및 위임 흐름">
        <rect x="12" y="24" width="180" height="120" rx="10" fill="none" stroke="currentColor" stroke-opacity="0.35" />
        <text x="26" y="52" font-size="13" font-weight="700" fill="currentColor">1. 채굴 (git log -n 100)</text>
        <text x="26" y="78" font-size="12" fill="currentColor" fill-opacity="0.75">핫스팟 모듈 추출</text>
        <text x="26" y="98" font-size="12" fill="currentColor" fill-opacity="0.75">2회+ 리버트/수정 군집</text>
        <text x="26" y="118" font-size="12" fill="currentColor" fill-opacity="0.75">docs/adr 충돌 대조</text>

        <line x1="196" y1="84" x2="226" y2="84" stroke="currentColor" stroke-width="2" />

        <rect x="230" y="24" width="210" height="120" rx="10" fill="none" stroke="currentColor" stroke-opacity="0.35" />
        <text x="244" y="52" font-size="13" font-weight="700" fill="currentColor">2. 4단계 승격 사다리</text>
        <text x="244" y="76" font-size="12" fill="currentColor" fill-opacity="0.75">① 모듈 심화 (삭제 시험)</text>
        <text x="244" y="95" font-size="12" fill="currentColor" fill-opacity="0.75">② 타입 / af-arch-lint 쌍 픽스처</text>
        <text x="244" y="114" font-size="12" fill="currentColor" fill-opacity="0.75">③ 테스트 / abort_model</text>
        <text x="244" y="133" font-size="12" fill="currentColor" fill-opacity="0.75">④ 산문 삭제 + 바이트 절감</text>

        <line x1="444" y1="84" x2="474" y2="84" stroke="currentColor" stroke-width="2" />

        <rect x="478" y="24" width="180" height="120" rx="10" fill="none" stroke="currentColor" stroke-opacity="0.35" />
        <text x="492" y="52" font-size="13" font-weight="700" fill="currentColor">3. 보고 (최대 3건)</text>
        <text x="492" y="78" font-size="12" fill="currentColor" fill-opacity="0.75">강도 배지 3종 표기</text>
        <text x="492" y="98" font-size="12" fill="currentColor" fill-opacity="0.75">verifiedScope 분리</text>
        <text x="492" y="118" font-size="12" fill="currentColor" fill-opacity="0.75">외부 CDN/script 0건</text>

        <line x1="662" y1="84" x2="692" y2="84" stroke="currentColor" stroke-width="2" />

        <rect x="696" y="24" width="172" height="120" rx="10" fill="none" stroke="currentColor" stroke-opacity="0.35" />
        <text x="710" y="52" font-size="13" font-weight="700" fill="currentColor">4. 1건 선택 · 위임</text>
        <text x="710" y="78" font-size="12" fill="currentColor" fill-opacity="0.75">소유자 1건 선택</text>
        <text x="710" y="98" font-size="12" fill="currentColor" fill-opacity="0.75">design / grill 확정</text>
        <text x="710" y="118" font-size="12" fill="currentColor" fill-opacity="0.75">delegate-af -&gt; run.done</text>
      </svg>
    </section>

    <section class="panel cards">
      <h2>후보 목록 (최대 3건)</h2>
      <article class="panel">
        <div class="card-head">
          <h3>#1 &lt;후보 제목&gt;</h3>
          <span class="badge badge-strong">Strong</span>
        </div>
        <p class="meta">단계: &lt;1~4단계&gt; · 대상: <code>&lt;파일 경로&gt;</code> · 반복 커밋: <code>&lt;sha1, sha2&gt;</code></p>
        <p>&lt;문제 요약, 삭제 시험 또는 쌍 픽스처 규칙 초안, 기대 효과&gt;</p>
      </article>
      <article class="panel">
        <div class="card-head">
          <h3>#2 &lt;후보 제목&gt;</h3>
          <span class="badge badge-worth">Worth exploring</span>
        </div>
        <p class="meta">단계: &lt;1~4단계&gt; · 대상: <code>&lt;파일 경로&gt;</code></p>
        <p>&lt;Before/After 설계 비교 요약&gt;</p>
      </article>
      <article class="panel">
        <div class="card-head">
          <h3>#3 &lt;후보 제목&gt;</h3>
          <span class="badge badge-spec">Speculative</span>
        </div>
        <p class="meta">단계: &lt;1~4단계&gt; · 대상: <code>&lt;파일 경로&gt;</code></p>
        <p>&lt;탐색 가설 및 확인이 필요한 전제&gt;</p>
      </article>
    </section>

    <section class="panel">
      <h2>산문 절감량 표</h2>
      <table>
        <thead>
          <tr><th>대상 파일</th><th>대체한 기계 강제 Check</th><th>beforeBytes</th><th>afterBytes</th><th>savedBytes</th></tr>
        </thead>
        <tbody>
          <tr><td><code>&lt;path&gt;</code></td><td><code>&lt;rule_id&gt;</code></td><td>0</td><td>0</td><td>0</td></tr>
        </tbody>
      </table>
    </section>

    <section class="panel grid-2">
      <div>
        <h3>verifiedScope</h3>
        <ul>
          <li><code>&lt;실행한 명령, 커밋 범위, 종료 코드&gt;</code></li>
        </ul>
      </div>
      <div>
        <h3>unverifiedScope</h3>
        <ul>
          <li><code>&lt;미실행 검증 또는 소유자 선택 후 확인 범위&gt;</code></li>
        </ul>
      </div>
    </section>
  </main>
</body>
</html>
```
