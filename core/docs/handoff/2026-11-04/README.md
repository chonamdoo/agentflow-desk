# 인계 — 2026-11-04 (브랜치 `claude/friendly-maxwell-jg5b1z`, PR #104)

이 문서만 읽고 다른 환경(Codex 클라우드, 다른 Claude 계정, 사용자 Mac)에서 작업을 이어받을 수 있게 쓴다.

- **남은 작업과 우선순위의 정본은 에픽 #105다.** 이슈를 읽을 수 없는 환경을 위해 작업별 실행 명세(파일 위치·RED guard·완료 확인)를 [`TASKS.md`](TASKS.md)에 둔다. 작업을 끝내면 둘 다 갱신한다.
- 설계의 단일 정본은 여전히 `docs/design/agent-flow-v2-design.md`다.

## 0. Codex 클라우드에서 바로 시작하기

1. 환경 설정의 **setup script**에 아래 한 줄을 넣는다. Rust 1.97 + 타깃 3개, uv와 Python 3.11–3.13, cargo-deny 0.20.2, git·node가 설치된다. Android까지 필요하면 `--android`를 붙인다.

```bash
sh tools/dev-setup.sh
```

2. 브랜치 `claude/friendly-maxwell-jg5b1z`에서 첫 지시로 이렇게 준다: "`docs/handoff/2026-11-04/README.md`, `TASKS.md`, `AGENTS.md`를 읽고 🤖 표시된 가장 위 작업(T4)부터 진행해. 각 작업은 RED guard → 설계 → 코드 → `sh tools/local-ci.sh` 순서."
3. 기준선을 확인한다. 이 브랜치 head에서 Linux 전 job이 fail 0이어야 한다.

```bash
sh tools/local-ci.sh
```

- 컨테이너에 Landlock(ABI ≥ 2)과 `unshare -r`가 없으면 sandbox 관련 guard가 실패하거나 skip된다. `dev-setup.sh` 마지막 줄과 local-ci `landlock` job이 이를 알린다. 그 경우 실패는 환경 탓이니 코드 회귀와 구분한다.

## 1. 지금 상태 한 줄

스킬 전달(#102), Android verify 분류(#103), macOS 포트(Seatbelt)를 이 브랜치에서 구현했다.

- **Linux**: 로컬 CI 전 항목 통과(pytest 3.11·3.12·3.13 각 1,926 통과).
- **macOS**: 컴파일 검사만 통과했다. **실행은 아직 검증하지 않았다.**
- **GitHub Actions**: 결제 한도로 2026-12-01까지 돌지 않는다. 그때까지는 `tools/local-ci.sh`가 CI다.

## 2. 먼저 지킬 것

- `AGENTS.md`를 먼저 읽는다. 불변식 INV-1–9, 회귀 원장 대조 절차, "하지 않을 것" 목록이 있다.
  - 모든 PR 본문에 `원장 #N — 유지|변경(사유)`를 적는다.
  - 유지하는 계약은 guard(pytest)를 먼저 RED로 쓴다.
- 사용자 결정(2026-11-04):
  - **Fable 5.1은 쓰지 않는다. Opus로만 작업한다.**
  - 최종 운영 환경은 macOS다.
  - **Stage C v2(동결 바이너리 `4cb0eb9`)에 이 브랜치 변경을 넣지 않는다.** 모델 입력을 바꾸는 새 treatment다.
  - `evals/skills/stage_c_v2_pins.json`이 가리키는 파일은 수정하지 않는다.
- `references/`는 읽기 전용이다. import·실행·수정하지 않는다. v1 코드는 복사하지 않는다.
- 커밋 메시지·PR에 모델 식별자를 넣지 않는다. PR은 사용자가 요청할 때만 연다.

## 3. 빌드와 검증

```bash
git checkout claude/friendly-maxwell-jg5b1z
```

```bash
sh tools/local-ci.sh
```

- 결과는 `target/local-ci/<sha>/report.md`에 남는다. job마다 `pass`·`fail`·`partial`(일부 단계 미실행)·`not run`(도구 없음, 이유 표시) 중 하나다. 없는 도구는 절대 통과로 세지 않는다.
- **Linux**: rust·cargo-deny·build-linux-x64·build-linux-arm64·darwin-check·landlock·pytest·install-smoke·v1-roundtrip·install-smoke-npm
- **macOS**: rust·cargo-deny·build-darwin-arm64(네이티브 빌드, `cargo test --workspace`(실제 Seatbelt 격리 시험 포함), `af sandbox probe`에서 `"backend": "seatbelt"` 확인)
- 필요 도구:
  - Rust 1.97.0(`rust-toolchain.toml`)과 target `x86_64-unknown-linux-musl`. arm64를 돌리려면 `aarch64-unknown-linux-musl`, darwin-check를 돌리려면 `aarch64-apple-darwin` target도 필요하다.
  - `uv`(pytest; Python 3.11–3.13 중 있는 것을 쓴다), `cargo-deny 0.20.2`, node/npm(install-smoke-npm), git ≥ 2.43.
- 부분만 돌리기:

```bash
sh tools/local-ci.sh rust pytest
```

## 4. 재현 자료 (이 디렉터리)

- `evidence/`: 기준선 측정(A·B), #102 최종안 본문, 조사 보고서(`research/`), 적대적 리뷰 원문(`reviews/`). 컨테이너 scratchpad에만 있던 자료를 옮겼고, 로컬 경로는 `<src>/`로 바꿨다.

- `v1_skills_to_project.py`: v1 스킬(`requires:` 폐쇄 포함)을 시험 저장소의 project tier(`.agent-flow/project-skills/`)로 복사하고 v2 `manifest.yaml`을 쓴다.

```bash
python3 docs/handoff/2026-11-04/v1_skills_to_project.py <agent-flow v1 checkout @ b421c97> <test repo> <seed skill>...
```

- `drive_verify.sh`: 모델 호출 없이 run 하나를 첫 verify까지 몬다(start → plan → work → bind → commit → handoff → verify).

```bash
AF=<af binary> sh docs/handoff/2026-11-04/drive_verify.sh <installed repo> <spec.md> lumi-app
```

### 4.1 기준선 측정 (#102 3번, 모델 호출 0)

- 앱: `chonamdoo/agent-flow-evals-private` `feat/lumi-ui-v1`의 `lumi-app-chain/b0.bundle`(B0 = `f133c98`). **비공개 저장소라 접근 권한이 필요하다.** 평가용 봉인 세트가 아니라 S5 파일럿이다.
- 스킬: v1 `chonamdoo/agent-flow@b421c97`. Android 8개 시드(`android-appshell-error-handling`, `android-clean-architecture`, `android-clean-presentation-architecture`, `android-code-review`, `android-debugging`, `android-guides`, `android-module-creator`, `android-sdui-architecture`)를 plan·work에, `code-review`·`architecture-reviewer`·`solid-architecture-review`·`android-code-review`를 review에 붙인다. `requires:` 폐쇄로 15개가 된다.
- 결과:

| | 구현 전(A) | 구현 후(B) |
|---|---|---|
| `start`(기본 예산) | V27 거부 | 통과 |
| plan render의 실 Claude hook 출력 | 105 KB → 파일 포인터(`scope: suffix`) | 6,935 B `scope: full`, 스킬 index 12개 |
| 읽기 기록 | 없음 | 실 `claude -p` 1회에서 `skill.read{coverage: full}` |

### 4.2 Android verify (#103)

- 필요 환경: JDK 21, Android SDK(build-tools 35, platform), Gradle 9.0.0 wrapper 배포본.
- toolchain pin:

```bash
af install --toolchain java=<JAVA_HOME> --toolchain android-sdk=<SDK root>
```

- profile에 추가하는 내용:

```yaml
provision:
  gradle: {ro_dep_cache: ~/.gradle/caches, wrapper_dists: ~/.gradle/wrapper/dists, init_scripts: [~/.gradle/init.d/central-mirror.gradle], prefetch: true}
```

- **RO 캐시는 gate task를 밖에서 한 번 돌려 채운다.** `assembleDebug`까지 돌려야 한다. test만 돌리면 `lint-gradle`이 빠진다.
- **Robolectric**: 런타임 jar(`android-all-instrumented-*.jar`)를 RO 캐시 아래 디렉터리(예: `~/.gradle/caches/robolectric-offline/`)에 둔다. pin되는 init script에서 Test task에 `robolectric.offline=true`와 `robolectric.dependency.dir=<그 디렉터리>`를 준다.
- 이 컨테이너에서 쓴 init script(Maven Central이 429를 내서 Google 미러를 썼다. 컨테이너용이고 Mac에서는 보통 불필요하다):

```groovy
def MIRROR = 'https://maven-central.storage-download.googleapis.com/maven2/'
def swap = { RepositoryHandler repos ->
    repos.withType(MavenArtifactRepository).configureEach { r ->
        if (r.url.toString().startsWith('https://repo.maven.apache.org/maven2')) { r.url = MIRROR }
    }
}
settingsEvaluated { s -> swap(s.pluginManagement.repositories); swap(s.dependencyResolutionManagement.repositories) }
allprojects { swap(buildscript.repositories); swap(repositories) }
allprojects { tasks.withType(Test).configureEach { systemProperty 'robolectric.dependency.repo.url', MIRROR } }
allprojects { tasks.withType(Test).configureEach { systemProperty 'robolectric.offline', 'true'; systemProperty 'robolectric.dependency.dir', '<HOME>/.gradle/caches/robolectric-offline' } }
```

- 결과: build 1m58s(prefetch on)·test 2m45s 모두 sandbox 안 오프라인 `green`이다. presentation 모듈 841개 테스트 포함.

## 5. 이번 세션에서 실제로 겪은 함정

| 증상 | 원인 | 조치 |
|---|---|---|
| pytest가 대량 ERROR(setup) | 디스크 가득 참(`/tmp/pytest-of-root`가 16 GB까지 커짐) | 실행 뒤 `rm -rf /tmp/pytest-of-root`. `local-ci.sh`는 `--basetemp`를 job 임시 디렉터리에 두고 끝나면 지운다 |
| 시험 저장소의 hook·`start`가 옛 동작 | 저장소의 설치본 `.git/agent-flow/kit/bin/af`가 이전 빌드(stale installation) | 다시 빌드한 뒤 그 저장소에서 `af install`을 다시 실행한다(진행 중 run은 먼저 abort) |
| verify가 돌지 않고 `handoff_pending` 반복 | handoff를 bind된 세션에서만 받는데 bind가 없었다. `.agent-flow-scratch/`가 없어 파일 쓰기도 실패했다 | `drive_verify.sh`처럼 bind hook을 한 번 거치고, 디렉터리를 만든 뒤 handoff를 쓴다 |
| `prefetch` 키가 `unknown keys` | 위와 같은 stale installation | `af install` 다시 |
| Android gate `fail` → rework | 환경 사유(오프라인 RO 캐시 누락, Robolectric fetch)다. 분류 한계는 #103 | 4.2의 조치 |
| arm64 링크 실패 | 시스템 `cc`로 링크 | `CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld`(`local-ci.sh`에 반영됨) |
| prefetch가 내려받지 못함(컨테이너) | proxy 전용 네트워크인데 verify env allowlist가 proxy 설정을 넘기지 않는다 | 직접 인터넷(Mac)에서 확인한다(#105 P1) |
| GitHub CI 미실행·수 초 만에 실패 | Actions 결제 한도 | 2026-12-01까지 `tools/local-ci.sh` |

## 6. 바로 다음 할 일

에픽 #105의 **P0** 순서로 한다.

1. **사용자 Mac에서 macOS 실기기 검증**: `sh tools/local-ci.sh`. 실패하면 `crates/af-sandbox/src/seatbelt.rs`의 `MACH_SERVICES`와 `crates/af-sandbox/src/profile.rs`의 `MACOS_SYSTEM_READ`(둘 다 `[추정]`)를 실측으로 보정한다.
2. **macOS에서 실제 run 1회**: reviewer CLI 2개(claude·codex)를 pin한다.
3. **PR #104 처리**를 사용자가 결정한다.
