# 프로젝트 개선 리포트 템플릿 (`references/report-template.md`)

한 번의 점검에서는 **최대 3건**의 후보만 보고합니다. 반증 점검을 통과한 후보가 **0건**이면 억지로 채우지 않고 선택·승인 요청 문구를 생략한 뒤 `"이번 점검에서 바꿀 만한 항목이 없어요."`라고 차분하게 보고합니다.

- HTML 산출물은 **외부 CDN 0건, `<script>` 0건, 외부 URL(`http://`, `https://`, `//`) 0건**, 인라인 `<style>` + 인라인 `<svg>`만 사용합니다(`default-src 'none'; sandbox` CSP 호환).
- 외부 제품명, 토큰, 쿠키, 자격 증명 원문을 남기지 않습니다.

---

## (A) 일반 프로젝트 보고서 형식

일반 프로젝트용 요약과 HTML에는 **개발 전문 용어와 내부 식별자를 넣지 않습니다**. 모든 문장은 짧은 일상어로 쓰고, 한 문장에 사실 하나만 담습니다.

### A-1. 대화창 인라인 요약 템플릿 (후보 1~3건)

````markdown
## 프로젝트 점검 요약 (`<YYYY-MM-DD>`)

- **점검 대상**: `<프로젝트 이름>` (읽기 전용, 원본 변경 0건)
- **채택 후보 수**: `<N>/3`건 (제외: `<M>`건)

| 순위 | 제안 제목 | 제안 종류 | 근거 강도 | 기대 효과 | 노력·주의점 |
|---|---|---|---|---|---|
| 1 | `<title>` | `<교훈 추가 / 문서 수정 초안 / 봇 지침 갱신안>` | `강함` | `<줄일 혼선·반복>` | `<낮음/중간/높음>` |
| 2 | `<title>` | `<교훈 추가 / 문서 수정 초안 / 봇 지침 갱신안>` | `검토 가치 있음` | `<효과>` | `<낮음/중간/높음>` |

### 제안 상세 (최대 3건)

#### #1 `<제안 제목>` (`<강함 / 검토 가치 있음 / 탐색 필요>`)
- **효과**: `<줄어드는 혼선이나 반복 작업>`
- **확인한 근거**: `<문서 이름·절·줄 또는 대화·기록 번호, 날짜>`
- **반증 확인**: 통과 — `<잘못될 수 있는 이유를 확인했고 문제가 없었던 근거>`
- **확인 방법**: `<수정 초안을 원본 문서와 대조할 기준>`
- **노력·주의점**: `<바뀌는 문서 범위, 되돌리는 방법>`
- **승인 안내**: 선택해 주시기 전에는 원본 문서를 바꾸지 않습니다. 승인 후에는 별도 초안 결과물로 남깁니다.

### 확인한 범위와 확인하지 못한 범위

- **확인한 범위**: `<실제로 읽은 문서·기록과 기간>`
- **확인하지 못한 범위**: `<비어 있는 기간·접근할 수 없었던 자료>`

### 다음 행동 (1건 선택)

위 제안 중 **1건(번호)**을 골라 주시면 초안 결과물로 정리하겠습니다. 고르시기 전에는 아무것도 바꾸지 않습니다.
````

### A-2. 후보 0건일 때 출력 템플릿

````markdown
## 프로젝트 점검 요약 (`<YYYY-MM-DD>`)

- **점검 대상**: `<프로젝트 이름>` (읽기 전용, 원본 변경 0건)
- **채택 후보 수**: `0/3`건 (제외: `<M>`건)

이번 점검에서 바꿀 만한 항목이 없어요.

### 확인한 범위와 확인하지 못한 범위

- **확인한 범위**: `<실제로 읽은 문서·기록과 기간>`
- **확인하지 못한 범위**: `<비어 있는 기간·접근할 수 없었던 자료>`
````

(후보가 0건이면 선택·승인 요청 문구를 넣지 않습니다.)

### A-3. 자체 완결 오프라인 HTML 템플릿 (일반 프로젝트)

```html
<!DOCTYPE html>
<html lang="ko">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>프로젝트 점검 리포트</title>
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
    .wrap { max-width: 960px; margin: 0 auto; display: grid; gap: 16px; }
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
      gap: 8px;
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
    .grid-2 { display: grid; grid-template-columns: repeat(auto-fit, minmax(260px, 1fr)); gap: 12px; }
    svg { width: 100%; height: auto; display: block; }
  </style>
</head>
<body>
  <main class="wrap">
    <section class="panel">
      <h1>프로젝트 점검 리포트</h1>
      <p class="meta">대상: &lt;프로젝트 이름&gt; · 읽기 전용 (원본 변경 0건) · 후보: &lt;N&gt;/3건</p>
    </section>

    <section class="panel">
      <h2>점검과 정리 흐름</h2>
      <svg viewBox="0 0 820 130" role="img" aria-label="일반 프로젝트 점검 흐름">
        <rect x="12" y="18" width="180" height="94" rx="10" fill="none" stroke="currentColor" stroke-opacity="0.35" />
        <text x="26" y="46" font-size="13" font-weight="700" fill="currentColor">1. 자료 확인</text>
        <text x="26" y="70" font-size="12" fill="currentColor" fill-opacity="0.75">허용된 문서와 기록</text>
        <text x="26" y="90" font-size="12" fill="currentColor" fill-opacity="0.75">원본 변경 0건</text>

        <line x1="192" y1="65" x2="218" y2="65" stroke="currentColor" stroke-width="2" />

        <rect x="218" y="18" width="180" height="94" rx="10" fill="none" stroke="currentColor" stroke-opacity="0.35" />
        <text x="232" y="46" font-size="13" font-weight="700" fill="currentColor">2. 불편 찾기</text>
        <text x="232" y="70" font-size="12" fill="currentColor" fill-opacity="0.75">어긋난 메모와 연결</text>
        <text x="232" y="90" font-size="12" fill="currentColor" fill-opacity="0.75">반복되는 작업 마찰</text>

        <line x1="398" y1="65" x2="424" y2="65" stroke="currentColor" stroke-width="2" />

        <rect x="424" y="18" width="180" height="94" rx="10" fill="none" stroke="currentColor" stroke-opacity="0.35" />
        <text x="438" y="46" font-size="13" font-weight="700" fill="currentColor">3. 다시 확인</text>
        <text x="438" y="70" font-size="12" fill="currentColor" fill-opacity="0.75">근거 없는 제안 제외</text>
        <text x="438" y="90" font-size="12" fill="currentColor" fill-opacity="0.75">최대 3건만 남김</text>

        <line x1="604" y1="65" x2="630" y2="65" stroke="currentColor" stroke-width="2" />

        <rect x="630" y="18" width="178" height="94" rx="10" fill="none" stroke="currentColor" stroke-opacity="0.35" />
        <text x="644" y="46" font-size="13" font-weight="700" fill="currentColor">4. 소유자 선택</text>
        <text x="644" y="70" font-size="12" fill="currentColor" fill-opacity="0.75">1건 승인 시 초안 정리</text>
        <text x="644" y="90" font-size="12" fill="currentColor" fill-opacity="0.75">0건이면 선택 생략</text>
      </svg>
    </section>

    <section class="panel cards">
      <h2>제안 목록 (최대 3건)</h2>
      <p class="meta">후보가 0건이면 이 목록 대신 "이번 점검에서 바꿀 만한 항목이 없어요."를 표시합니다.</p>
      <article class="panel">
        <div class="card-head">
          <h3>#1 &lt;제안 제목&gt;</h3>
          <span class="badge badge-strong">강함</span>
        </div>
        <p class="meta">종류: &lt;교훈 추가 / 문서 수정 초안 / 봇 지침 갱신안&gt; · 근거: &lt;문서 위치 또는 기록 번호&gt;</p>
        <p>&lt;효과, 다시 확인한 내용, 되돌리는 방법, 승인 안내&gt;</p>
      </article>
    </section>

    <section class="panel grid-2">
      <div>
        <h3>확인한 범위</h3>
        <ul>
          <li>&lt;실제로 읽은 문서·기록과 기간&gt;</li>
        </ul>
      </div>
      <div>
        <h3>확인하지 못한 범위</h3>
        <ul>
          <li>&lt;비어 있는 기간·접근할 수 없었던 자료&gt;</li>
        </ul>
      </div>
    </section>
  </main>
</body>
</html>
```

---

## (B) 코딩·혼합 프로젝트 보고서 형식

`ImprovementScope`가 `coding` 또는 `mixed`일 때 사용합니다. `mixed`는 `general` 문서 후보와 `codeScopeGlobs` 안의 `coding` 후보를 합산 최대 **3건**으로 보고합니다.

### B-1. 대화창 인라인 요약 템플릿 (후보 1~3건)

````markdown
## 프로젝트 개선 점검 요약 (`<YYYY-MM-DD>`)

- **점검 범위(`ImprovementScope`)**: `<mixed | coding>` (읽기 전용, 원본 변경 0건)
- **코드 허용 범위(`codeScopeGlobs`)**: `<해당 없음 | glob 목록>`
- **채택 후보 수**: `<N>/3`건 (반증 제외: `<M>`건)

```mermaid
flowchart LR
  S["1. 범위 확인: ImprovementScope"] --> P["2. 분리 점검: general / coding"]
  P --> R["3. 반증 필터: proceed / keep / needs_check"]
  R --> T["4. 상위 최대 3건 보고"]
  T --> A["5. 소유자 1건 선택 및 승인"]
```

| 순위 | 후보 제목 | 범위(`scope`) | 근거 강도 | 효과(Impact) | 노력/위험 |
|---|---|---|---|---|---|
| 1 | `<title>` | `general` 또는 `coding` | `Strong` | `<측정된 효과 또는 기대 효과>` | `<낮음/중간/높음>` |
| 2 | `<title>` | `general` 또는 `coding` | `Worth exploring` | `<효과>` | `<낮음/중간/높음>` |
| 3 | `<title>` | `general` 또는 `coding` | `Speculative` | `<효과>` | `<낮음/중간/높음>` |

### 후보 상세 (최대 3건)

#### #1 `<후보 제목>` (`scope: <general|coding>`, `<Strong|Worth exploring|Speculative>`)
- **영향(`impact`)**: `<줄일 낭비/위험, 실측과 추정 구분>`
- **관측 근거(`evidence`)**: `<file:line, commit SHA, 문서/대화 ID, 명령·종료 코드, 표본 수>`
- **반증 결과(`refutation`)**: `proceed` — `<확인한 반례 후보와 통과 사유>`
- **검증 방법(`verification`)**: `<coding: 실행할 명령/쌍 픽스처 / general: 확인할 문서 대조 기준>`
- **노력·위험(`effort/risk`)**: `<변경 범위, 되돌리기(rollback) 방법>`
- **승인 게이트**: 소유자 승인 전 실행 금지 (`coding`: `delegate-af` → `run.done` / `general`: `deliverable.sealed`)

### 산문 절감량 표 (4단계 산문 정리 후보가 있을 때)

| 대상 파일 | 대체하는 기계 강제 규칙 | `beforeBytes` | `afterBytes` | `savedBytes` |
|---|---|---|---|---|
| `<path>` | `<rule_id / test>` | `0` | `0` | `0` |

### 검증 경계 (`verifiedScope` / `unverifiedScope`)

- **`verifiedScope`**: `<실제 실행한 명령·읽은 경로·확인한 기간·종료 코드>`
- **`unverifiedScope`**: `<미실행 검증·접근 불가 자료·독립 검토 미확인 범위>`

### 다음 행동 (소유자 1건 선택)

위 후보 중 **1건(번호)**을 선택해 주시면 승인 절차를 거쳐 진행하겠습니다. 선택 전에는 원본을 바꾸지 않습니다.
````

### B-2. 후보 0건일 때 출력 템플릿

````markdown
## 프로젝트 개선 점검 요약 (`<YYYY-MM-DD>`)

- **점검 범위(`ImprovementScope`)**: `<mixed | coding>` (읽기 전용, 원본 변경 0건)
- **코드 허용 범위(`codeScopeGlobs`)**: `<해당 없음 | glob 목록>`
- **채택 후보 수**: `0/3`건 (반증 제외: `<M>`건)

이번 점검에서 바꿀 만한 항목이 없어요.

### 검증 경계 (`verifiedScope` / `unverifiedScope`)

- **`verifiedScope`**: `<실제 실행한 명령·읽은 경로·확인한 기간·종료 코드>`
- **`unverifiedScope`**: `<미실행 검증·접근 불가 자료·독립 검토 미확인 범위>`
````

(후보가 0건이면 선택·승인 요청 문구를 생략합니다.)

### B-3. 자체 완결 오프라인 HTML + 인라인 SVG 템플릿 (코딩·혼합)

```html
<!DOCTYPE html>
<html lang="ko">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>프로젝트 개선 리포트</title>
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
      --scope-bg: #f0f4f8;
      --scope-ink: #334e68;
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
        --scope-bg: #232b36;
        --scope-ink: #c6d4e5;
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
      gap: 8px;
      flex-wrap: wrap;
    }
    .badges { display: flex; gap: 6px; flex-wrap: wrap; }
    .badge {
      display: inline-block;
      padding: 2px 10px;
      border-radius: 999px;
      font-size: 12px;
      font-weight: 600;
    }
    .badge-scope { background: var(--scope-bg); color: var(--scope-ink); }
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
      <h1>프로젝트 개선 리포트</h1>
      <p class="meta">대상: <code>&lt;project&gt;</code> · 범위: <code>&lt;mixed|coding&gt;</code> · 모드: <code>ReadOnly</code> (원본 변경 0건) · 후보: &lt;N&gt;/3건</p>
    </section>

    <section class="panel">
      <h2>점검·반증·승인 흐름</h2>
      <svg viewBox="0 0 880 150" role="img" aria-label="ImprovementScope 라우팅과 승인 흐름">
        <rect x="12" y="20" width="180" height="108" rx="10" fill="none" stroke="currentColor" stroke-opacity="0.35" />
        <text x="26" y="48" font-size="13" font-weight="700" fill="currentColor">1. 범위 라우팅</text>
        <text x="26" y="72" font-size="12" fill="currentColor" fill-opacity="0.75">mixed / coding</text>
        <text x="26" y="92" font-size="12" fill="currentColor" fill-opacity="0.75">projectless 보류</text>
        <text x="26" y="112" font-size="12" fill="currentColor" fill-opacity="0.75">허용 자료만 읽기 전용</text>

        <line x1="196" y1="74" x2="226" y2="74" stroke="currentColor" stroke-width="2" />

        <rect x="230" y="20" width="200" height="108" rx="10" fill="none" stroke="currentColor" stroke-opacity="0.35" />
        <text x="244" y="48" font-size="13" font-weight="700" fill="currentColor">2. 분리 점검</text>
        <text x="244" y="72" font-size="12" fill="currentColor" fill-opacity="0.75">문서·기록·반복 마찰</text>
        <text x="244" y="92" font-size="12" fill="currentColor" fill-opacity="0.75">Theo-10 · 측정 지표</text>
        <text x="244" y="112" font-size="12" fill="currentColor" fill-opacity="0.75">codeScopeGlobs 격리</text>

        <line x1="434" y1="74" x2="464" y2="74" stroke="currentColor" stroke-width="2" />

        <rect x="468" y="20" width="190" height="108" rx="10" fill="none" stroke="currentColor" stroke-opacity="0.35" />
        <text x="482" y="48" font-size="13" font-weight="700" fill="currentColor">3. 반증 · 최대 3건</text>
        <text x="482" y="72" font-size="12" fill="currentColor" fill-opacity="0.75">proceed / keep / needs_check</text>
        <text x="482" y="92" font-size="12" fill="currentColor" fill-opacity="0.75">verifiedScope 분리</text>
        <text x="482" y="112" font-size="12" fill="currentColor" fill-opacity="0.75">외부 CDN·script 0건</text>

        <line x1="662" y1="74" x2="692" y2="74" stroke="currentColor" stroke-width="2" />

        <rect x="696" y="20" width="172" height="108" rx="10" fill="none" stroke="currentColor" stroke-opacity="0.35" />
        <text x="710" y="48" font-size="13" font-weight="700" fill="currentColor">4. 소유자 1건 승인</text>
        <text x="710" y="72" font-size="12" fill="currentColor" fill-opacity="0.75">coding: delegate-af</text>
        <text x="710" y="92" font-size="12" fill="currentColor" fill-opacity="0.75">general: deliverable.sealed</text>
        <text x="710" y="112" font-size="12" fill="currentColor" fill-opacity="0.75">0건이면 선택 생략</text>
      </svg>
    </section>

    <section class="panel cards">
      <h2>후보 목록 (합산 최대 3건)</h2>
      <p class="meta">후보가 0건이면 카드 대신 "이번 점검에서 바꿀 만한 항목이 없어요."를 표시합니다.</p>
      <article class="panel">
        <div class="card-head">
          <h3>#1 &lt;후보 제목&gt;</h3>
          <div class="badges">
            <span class="badge badge-scope">general|coding</span>
            <span class="badge badge-strong">Strong</span>
          </div>
        </div>
        <p class="meta">영향: &lt;효과&gt; · 근거: <code>&lt;file:line 또는 문서/대화 ID&gt;</code> · 노력/위험: &lt;낮음/중간/높음&gt;</p>
        <p>&lt;반증 점검 결과, 검증 방법, 되돌리기 방법, 소유자 승인 게이트&gt;</p>
      </article>
      <article class="panel">
        <div class="card-head">
          <h3>#2 &lt;후보 제목&gt;</h3>
          <div class="badges">
            <span class="badge badge-scope">general|coding</span>
            <span class="badge badge-worth">Worth exploring</span>
          </div>
        </div>
        <p class="meta">영향: &lt;효과&gt; · 근거: <code>&lt;file:line 또는 문서/대화 ID&gt;</code> · 노력/위험: &lt;낮음/중간/높음&gt;</p>
        <p>&lt;반증 점검 결과, 검증 방법, 되돌리기 방법, 소유자 승인 게이트&gt;</p>
      </article>
      <article class="panel">
        <div class="card-head">
          <h3>#3 &lt;후보 제목&gt;</h3>
          <div class="badges">
            <span class="badge badge-scope">general|coding</span>
            <span class="badge badge-spec">Speculative</span>
          </div>
        </div>
        <p class="meta">영향: &lt;효과&gt; · 근거: <code>&lt;file:line 또는 문서/대화 ID&gt;</code> · 노력/위험: &lt;낮음/중간/높음&gt;</p>
        <p>&lt;탐색 가설 및 확인이 필요한 전제&gt;</p>
      </article>
    </section>

    <section class="panel">
      <h2>산문 절감량 표</h2>
      <table>
        <thead>
          <tr><th>대상 파일</th><th>대체한 기계 강제 검사</th><th>beforeBytes</th><th>afterBytes</th><th>savedBytes</th></tr>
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
          <li><code>&lt;실행한 명령, 확인한 범위, 종료 코드&gt;</code></li>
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
