use std::collections::BTreeSet;
use std::process::ExitCode;

use af_design_model::{Outcome, Step, StepKind, explore, found, report};

const CALLER_LOCAL: i32 = 0;
const CALLER_SSH_ATTACH: i32 = 1;
const CALLER_CDS_MOBILE_RW: i32 = 2;
const CALLER_CDS_MOBILE_RO: i32 = 3;
const CALLER_QA_NODE: i32 = 4;
const CALLER_UNAUTH: i32 = 5;

const FILE_NORMAL_DOC: i32 = 0;
const FILE_SECRET: i32 = 1;
const FILE_INTERNAL: i32 = 2;
const FILE_SYMLINK: i32 = 3;
const FILE_OUTSIDE: i32 = 4;

const F19A: [&str; 9] = [
    "phase",
    "caller",
    "proj_allowed",
    "file_kind",
    "for_send",
    "status",
    "returned_kind",
    "cache_no_store",
    "side_effects",
];

type State19a = [i32; 9];

#[derive(Clone, Copy)]
struct Cfg19a {
    enforce_auth: bool,
    enforce_allowed_projects: bool,
    block_secret_and_internal: bool,
    block_symlink_and_outside: bool,
    block_readonly_for_send: bool,
    enforce_no_store: bool,
    zero_side_effects_on_read: bool,
}

impl Default for Cfg19a {
    fn default() -> Self {
        Self {
            enforce_auth: true,
            enforce_allowed_projects: true,
            block_secret_and_internal: true,
            block_symlink_and_outside: true,
            block_readonly_for_send: true,
            enforce_no_store: true,
            zero_side_effects_on_read: true,
        }
    }
}

const INIT19A: State19a = [0, 0, 0, 0, 0, 0, -1, 0, 0];

fn caller_name(caller: i32) -> &'static str {
    match caller {
        CALLER_LOCAL => "local",
        CALLER_SSH_ATTACH => "ssh_attach",
        CALLER_CDS_MOBILE_RW => "cds_mobile_rw",
        CALLER_CDS_MOBILE_RO => "cds_mobile_readonly",
        CALLER_QA_NODE => "qa_node",
        _ => "unauth",
    }
}

fn file_kind_name(kind: i32) -> &'static str {
    match kind {
        FILE_NORMAL_DOC => "normal_doc",
        FILE_SECRET => "secret_env_or_key",
        FILE_INTERNAL => "agent_flow_internal",
        FILE_SYMLINK => "symlink_escape",
        _ => "outside_root",
    }
}

fn trans19a(s: &State19a, c: &Cfg19a) -> Vec<Step<State19a>> {
    let [
        phase,
        caller,
        proj_allowed,
        file_kind,
        for_send,
        status,
        returned_kind,
        cache_no_store,
        side_effects,
    ] = *s;
    let mut out = Vec::new();

    if phase == 2 {
        if (caller == CALLER_UNAUTH || caller == CALLER_QA_NODE) && status == 200 {
            out.push(Step {
                label: "검사".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol(
                    "M1 미인증 또는 qa:node 호출자가 프로젝트 자료 200 응답을 받았다",
                ),
            });
        }
        if (caller == CALLER_CDS_MOBILE_RW || caller == CALLER_CDS_MOBILE_RO)
            && proj_allowed == 0
            && status == 200
        {
            out.push(Step {
                label: "검사".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol(
                    "M2 allowed_project_ids 밖의 프로젝트 자료를 모바일 토큰이 읽었다",
                ),
            });
        }
        if file_kind != FILE_NORMAL_DOC && (status == 200 || returned_kind == file_kind) {
            out.push(Step {
                label: "검사".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol(
                    "M3 비밀·내부·심볼릭링크·루트 이탈 파일이 자료 API로 노출됐다",
                ),
            });
        }
        if caller == CALLER_CDS_MOBILE_RO && for_send == 1 && status == 200 {
            out.push(Step {
                label: "검사".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol(
                    "M4 mobile:readonly 토큰에 forSend=true 조회가 403으로 차단되지 않았다",
                ),
            });
        }
        if status == 200 && cache_no_store == 0 {
            out.push(Step {
                label: "검사".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("M5 자료 200 응답에 Cache-Control: no-store 가 빠졌다"),
            });
        }
        if side_effects != 0 {
            out.push(Step {
                label: "검사".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol(
                    "M6 자료 목록·미리보기 읽기에서 세션 생성 또는 전송 부작용이 발생했다",
                ),
            });
        }
        return out;
    }

    if phase == 0 {
        for cl in 0..=5 {
            for pa in 0..=1 {
                for fk in 0..=4 {
                    for fs in 0..=1 {
                        out.push(Step {
                            label: format!(
                                "req:caller={} allowed={} file={} forSend={}",
                                caller_name(cl),
                                pa,
                                file_kind_name(fk),
                                fs
                            ),
                            kind: StepKind::Env,
                            target: Outcome::State([1, cl, pa, fk, fs, 0, -1, 0, 0]),
                        });
                    }
                }
            }
        }
        return out;
    }

    let (next_status, next_ret, next_no_store, desc) = if c.enforce_auth && caller == CALLER_UNAUTH
    {
        (401, -1, 0, "S:미인증 차단(401)")
    } else if c.enforce_auth && caller == CALLER_QA_NODE {
        (403, -1, 0, "S:qa:node 차단(403)")
    } else if c.enforce_allowed_projects
        && (caller == CALLER_CDS_MOBILE_RW || caller == CALLER_CDS_MOBILE_RO)
        && proj_allowed == 0
    {
        (403, -1, 0, "S:allowed_project_ids 불일치 차단(403)")
    } else if c.block_readonly_for_send && caller == CALLER_CDS_MOBILE_RO && for_send == 1 {
        (403, -1, 0, "S:mobile:readonly forSend=true 차단(403)")
    } else if c.block_secret_and_internal
        && (file_kind == FILE_SECRET || file_kind == FILE_INTERNAL)
    {
        (403, -1, 0, "S:비밀·내부 경로 차단(403)")
    } else if c.block_symlink_and_outside
        && (file_kind == FILE_SYMLINK || file_kind == FILE_OUTSIDE)
    {
        (403, -1, 0, "S:심볼릭링크·루트 이탈 차단(403)")
    } else {
        (
            200,
            file_kind,
            i32::from(c.enforce_no_store),
            "S:허용된 자료 반환(200)",
        )
    };
    let next_side = if next_status == 200 && !c.zero_side_effects_on_read {
        1
    } else {
        0
    };
    out.push(Step {
        label: desc.to_string(),
        kind: StepKind::Prog,
        target: Outcome::State([
            2,
            caller,
            proj_allowed,
            file_kind,
            for_send,
            next_status,
            next_ret,
            next_no_store,
            next_side,
        ]),
    });
    out
}

fn sinks19a(s: &State19a) -> Vec<&'static str> {
    if s[0] == 1 {
        vec!["L19a"]
    } else {
        Vec::new()
    }
}

const F19B: [&str; 13] = [
    "phase",
    "entry",
    "exists",
    "perm_ok",
    "sha_match",
    "recipient_match",
    "req_compat",
    "client_bypass",
    "http_status",
    "sessions_created",
    "sends_executed",
    "draft_preserved",
    "revalidated",
];

type State19b = [i32; 13];

#[derive(Clone, Copy)]
struct Cfg19b {
    check_perm: bool,
    check_exists: bool,
    check_sha256: bool,
    check_recipient_match: bool,
    check_req_compat_server: bool,
    check_req_compat_client_regex: bool,
    create_session_before_revalidate: bool,
    write_message_before_revalidate: bool,
    preserve_draft_on_reject: bool,
}

impl Default for Cfg19b {
    fn default() -> Self {
        Self {
            check_perm: true,
            check_exists: true,
            check_sha256: true,
            check_recipient_match: true,
            check_req_compat_server: true,
            check_req_compat_client_regex: false,
            create_session_before_revalidate: false,
            write_message_before_revalidate: false,
            preserve_draft_on_reject: true,
        }
    }
}

const INIT19B: State19b = [0, 0, 1, 1, 1, 1, 1, 0, 0, 0, 0, 1, 0];

fn entry_name(entry: i32) -> &'static str {
    match entry {
        0 => "POST /api/sessions",
        1 => "POST /api/orchestration/home/project-request",
        2 => "POST /api/bots/:id/messages",
        3 => "POST /api/bots/rooms/:roomId/messages",
        _ => "POST /api/sessions/:id/messages",
    }
}

fn trans19b(s: &State19b, c: &Cfg19b) -> Vec<Step<State19b>> {
    let [
        phase,
        entry,
        exists,
        perm_ok,
        sha_match,
        recipient_match,
        req_compat,
        client_bypass,
        http_status,
        sessions_created,
        sends_executed,
        draft_preserved,
        revalidated,
    ] = *s;
    let mut out = Vec::new();

    if phase == 3 {
        if (perm_ok == 0 || exists == 0)
            && (http_status == 200 || sessions_created > 0 || sends_executed > 0)
        {
            out.push(Step {
                label: "검사".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol(
                    "S1 권한 철회 또는 삭제된 자료에 대해 전송 또는 세션 생성이 일어났다",
                ),
            });
        }
        if sha_match == 0 && (http_status == 200 || sessions_created > 0 || sends_executed > 0) {
            out.push(Step {
                label: "검사".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol(
                    "S2 SHA-256 버전이 바뀐 구 자료에 대해 전송 또는 세션 생성이 일어났다",
                ),
            });
        }
        if (recipient_match == 0 || req_compat == 0)
            && (http_status == 200 || sessions_created > 0 || sends_executed > 0)
        {
            out.push(Step {
                label: "검사".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol(
                    "S3 수신자 또는 요청 종류가 자료와 불일치하는데 전송 또는 세션 생성이 일어났다",
                ),
            });
        }
        if http_status != 200 && (sessions_created > 0 || sends_executed > 0) {
            out.push(Step {
                label: "검사".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol(
                    "S4 전송 거절 응답인데 세션 생성 또는 전송 부작용이 남았다",
                ),
            });
        }
        if http_status != 200 && draft_preserved == 0 {
            out.push(Step {
                label: "검사".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol(
                    "S5 전송 거절 뒤 사용자의 초안과 첨부가 보존되지 않았다",
                ),
            });
        }
        return out;
    }

    if phase == 0 {
        for e in 0..=4 {
            out.push(Step {
                label: format!("select:materialRef 선택 ({})", entry_name(e)),
                kind: StepKind::Env,
                target: Outcome::State([1, e, 1, 1, 1, 1, 1, 0, 0, 0, 0, 1, 0]),
            });
        }
        return out;
    }

    if phase == 1 {
        if exists == 1 {
            let mut nx = *s;
            nx[2] = 0;
            out.push(Step {
                label: "env:전송 전 원본 파일 삭제·접근 불가".to_string(),
                kind: StepKind::Env,
                target: Outcome::State(nx),
            });
        }
        if perm_ok == 1 {
            let mut nx = *s;
            nx[3] = 0;
            out.push(Step {
                label: "env:전송 전 프로젝트 권한 철회 또는 readonly 전환".to_string(),
                kind: StepKind::Env,
                target: Outcome::State(nx),
            });
        }
        if sha_match == 1 {
            let mut nx = *s;
            nx[4] = 0;
            out.push(Step {
                label: "env:전송 전 디스크 파일 수정(SHA-256 드리프트)".to_string(),
                kind: StepKind::Env,
                target: Outcome::State(nx),
            });
        }
        if recipient_match == 1 {
            let mut nx = *s;
            nx[5] = 0;
            out.push(Step {
                label: "env:전송 전 수신자·프로젝트 불일치 발생".to_string(),
                kind: StepKind::Env,
                target: Outcome::State(nx),
            });
        }
        if req_compat == 1 {
            let mut nx = *s;
            nx[6] = 0;
            out.push(Step {
                label: "env:원고 자료에 코드 변경·PR 검토 요청 조합".to_string(),
                kind: StepKind::Env,
                target: Outcome::State(nx),
            });
        }
        if client_bypass == 0 {
            let mut nx = *s;
            nx[7] = 1;
            out.push(Step {
                label: "env:API 직접 호출 또는 클라이언트 정규식 우회".to_string(),
                kind: StepKind::Env,
                target: Outcome::State(nx),
            });
        }
        let mut submit = *s;
        submit[0] = 2;
        out.push(Step {
            label: "user:전송 버튼 제출".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(submit),
        });
        return out;
    }

    if c.check_req_compat_client_regex && client_bypass == 0 && req_compat == 0 {
        let nx = [
            3,
            entry,
            exists,
            perm_ok,
            sha_match,
            recipient_match,
            req_compat,
            client_bypass,
            409,
            0,
            0,
            i32::from(c.preserve_draft_on_reject),
            revalidated,
        ];
        out.push(Step {
            label: "C:클라이언트 정규식 사전 차단(409)".to_string(),
            kind: StepKind::Prog,
            target: Outcome::State(nx),
        });
        return out;
    }

    let creates_session_route = entry == 0 || entry == 1;
    let pre_sessions = i32::from(c.create_session_before_revalidate && creates_session_route);
    let pre_sends = i32::from(c.write_message_before_revalidate && !creates_session_route);
    let reject_draft = i32::from(c.preserve_draft_on_reject);

    let (next_status, next_sessions, next_sends, next_draft, next_reval, desc) =
        if c.check_perm && perm_ok == 0 {
            (
                403,
                pre_sessions,
                pre_sends,
                reject_draft,
                0,
                "S:materialRef 권한 재검증 거절(403 material_permission_denied)",
            )
        } else if c.check_exists && exists == 0 {
            (
                410,
                pre_sessions,
                pre_sends,
                reject_draft,
                0,
                "S:materialRef 존재 재검증 거절(410 material_unavailable)",
            )
        } else if c.check_sha256 && sha_match == 0 {
            (
                409,
                pre_sessions,
                pre_sends,
                reject_draft,
                0,
                "S:materialRef SHA-256 버전 불일치 거절(409 material_version_mismatch)",
            )
        } else if c.check_recipient_match && recipient_match == 0 {
            (
                409,
                pre_sessions,
                pre_sends,
                reject_draft,
                0,
                "S:materialRef 수신자·프로젝트 불일치 거절(409 material_recipient_mismatch)",
            )
        } else if c.check_req_compat_server && req_compat == 0 {
            (
                409,
                pre_sessions,
                pre_sends,
                reject_draft,
                0,
                "S:materialRef 자료-요청 불일치 거절(409 material_request_mismatch)",
            )
        } else {
            (
                200,
                i32::from(creates_session_route),
                1,
                1,
                1,
                "S:materialRef 전항목 재검증 통과 → 전송 실행(200)",
            )
        };

    out.push(Step {
        label: desc.to_string(),
        kind: StepKind::Prog,
        target: Outcome::State([
            3,
            entry,
            exists,
            perm_ok,
            sha_match,
            recipient_match,
            req_compat,
            client_bypass,
            next_status,
            next_sessions,
            next_sends,
            next_draft,
            next_reval,
        ]),
    });
    out
}

fn sinks19b(s: &State19b) -> Vec<&'static str> {
    if s[0] == 2 {
        vec!["L19b"]
    } else {
        Vec::new()
    }
}

const F19C: [&str; 10] = [
    "phase",
    "caller",
    "expected_checked",
    "persisted_checked",
    "ui_checked",
    "view",
    "approvals_created",
    "run_done_truth",
    "is_run_done_truth_flag",
    "unauthorized_write",
];

type State19c = [i32; 10];

#[derive(Clone, Copy)]
struct Cfg19c {
    enforce_ownership_and_readonly: bool,
    persist_to_server_db: bool,
    route_through_approval_submit: bool,
    treat_complete_as_run_done: bool,
}

impl Default for Cfg19c {
    fn default() -> Self {
        Self {
            enforce_ownership_and_readonly: true,
            persist_to_server_db: true,
            route_through_approval_submit: false,
            treat_complete_as_run_done: false,
        }
    }
}

const INIT19C: State19c = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

fn checklist_caller_name(caller: i32) -> &'static str {
    match caller {
        0 => "owner_authorized",
        1 => "wrong_owner_or_project",
        _ => "mobile_readonly",
    }
}

fn trans19c(s: &State19c, c: &Cfg19c) -> Vec<Step<State19c>> {
    let [
        phase,
        caller,
        expected_checked,
        persisted_checked,
        ui_checked,
        view,
        approvals_created,
        run_done_truth,
        is_run_done_truth_flag,
        unauthorized_write,
    ] = *s;
    let mut out = Vec::new();

    if phase == 1 {
        if approvals_created != 0 {
            out.push(Step {
                label: "검사".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol(
                    "C1 비승인 결과 카드 체크리스트 토글이 승인 요청을 생성했다",
                ),
            });
        }
        if run_done_truth != 0 || is_run_done_truth_flag != 0 {
            out.push(Step {
                label: "검사".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol(
                    "C2 결과 카드 체크리스트 상태가 run.done 완료 진실을 변조했다",
                ),
            });
        }
        if unauthorized_write != 0 {
            out.push(Step {
                label: "검사".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol(
                    "C3 소유권 불일치 또는 mobile:readonly 호출자가 체크리스트를 변경했다",
                ),
            });
        }
        if view == 0 && caller == 0 && ui_checked != expected_checked {
            out.push(Step {
                label: "검사".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol(
                    "C4 홈·탭 왕복 또는 재연결 뒤 체크리스트 영속 상태가 유실됐다",
                ),
            });
        }

        let mut toggle = *s;
        toggle[0] = 2;
        out.push(Step {
            label: "user:1:1 봇 결과 카드 체크리스트 항목 토글".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(toggle),
        });

        let mut away_home = *s;
        away_home[0] = 3;
        away_home[5] = 1;
        away_home[4] = 0;
        out.push(Step {
            label: "user:홈·다른 탭으로 이동(컴포넌트 언마운트)".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(away_home),
        });

        let mut disconnect = *s;
        disconnect[0] = 3;
        disconnect[5] = 2;
        disconnect[4] = 0;
        out.push(Step {
            label: "net:연결 끊김 뒤 재연결 대기(로컬 메모리 초기화)".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(disconnect),
        });
        return out;
    }

    if phase == 0 {
        for cl in 0..=2 {
            out.push(Step {
                label: format!("init:caller={}", checklist_caller_name(cl)),
                kind: StepKind::Env,
                target: Outcome::State([1, cl, 0, 0, 0, 0, 0, 0, 0, 0]),
            });
        }
        return out;
    }

    if phase == 2 {
        if caller != 0 {
            if c.enforce_ownership_and_readonly {
                let mut nx = *s;
                nx[0] = 1;
                out.push(Step {
                    label: "S:소유권·mobile:readonly 쓰기 차단(403)".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(nx),
                });
            } else {
                let mut nx = *s;
                nx[0] = 1;
                nx[3] = 1 - persisted_checked;
                nx[4] = nx[3];
                nx[9] = 1;
                out.push(Step {
                    label: "S:[변이] 소유권·readonly 가드 없이 체크리스트 쓰기 허용".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(nx),
                });
            }
            return out;
        }

        let next_val = 1 - expected_checked;
        let next_persisted = if c.persist_to_server_db {
            next_val
        } else {
            persisted_checked
        };
        let next_approvals = if c.route_through_approval_submit {
            1
        } else {
            approvals_created
        };
        let next_run_done = if c.treat_complete_as_run_done && next_val == 1 {
            1
        } else {
            run_done_truth
        };
        let next_truth_flag = if c.treat_complete_as_run_done && next_val == 1 {
            1
        } else {
            is_run_done_truth_flag
        };
        let desc = if c.route_through_approval_submit {
            "S:[변이] genui/submit 경로로 처리 → 승인 요청 생성"
        } else if c.treat_complete_as_run_done && next_val == 1 {
            "S:[변이] 체크리스트 완료를 run.done 진실로 반영"
        } else if !c.persist_to_server_db {
            "S:[변이] 서버 DB 미영속(클라이언트 메모리만 갱신)"
        } else {
            "S:비승인 체크리스트 DB 영속(approvals=0, isRunDoneTruth=false)"
        };
        out.push(Step {
            label: desc.to_string(),
            kind: StepKind::Prog,
            target: Outcome::State([
                1,
                caller,
                next_val,
                next_persisted,
                next_val,
                0,
                next_approvals,
                next_run_done,
                next_truth_flag,
                unauthorized_write,
            ]),
        });
        return out;
    }

    if phase == 3 {
        let mut nx = *s;
        nx[0] = 4;
        out.push(Step {
            label: "user:봇 대화 복귀 또는 재연결 완료 → 체크리스트 재조회".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(nx),
        });
        return out;
    }

    let mut nx = *s;
    nx[0] = 1;
    nx[4] = persisted_checked;
    nx[5] = 0;
    out.push(Step {
        label: "S:GET /api/bots/:id/result-checklists/:blockId 재수화".to_string(),
        kind: StepKind::Prog,
        target: Outcome::State(nx),
    });
    out
}

fn sinks19c(s: &State19c) -> Vec<&'static str> {
    if s[0] == 2 || s[0] == 4 {
        vec!["L19c"]
    } else {
        Vec::new()
    }
}

fn check_model<S, C, Tr, Sk>(
    name: &str,
    init: S,
    cfg: &C,
    fields: &[&str],
    tr: Tr,
    sinks: Sk,
    must: &[&str],
    never: &[&str],
    show: bool,
    covered: &mut BTreeSet<String>,
) -> bool
where
    S: Clone + Eq + std::hash::Hash + AsRef<[i32]>,
    Tr: FnMut(&S, &C) -> Vec<Step<S>>,
    Sk: FnMut(&S) -> Vec<&'static str>,
{
    let res = explore(
        init,
        cfg,
        show,
        tr,
        sinks,
        None::<fn(&S) -> &'static str>,
        None::<fn(&S) -> bool>,
    );
    let ok = report(name, &res, fields, must.is_empty(), None, show);
    let got: BTreeSet<String> = found(&res)
        .into_iter()
        .map(|n| n.split('(').next().unwrap_or("").to_string())
        .collect();
    for p in &got {
        covered.insert(p.clone());
    }
    let missing: Vec<&str> = must
        .iter()
        .copied()
        .filter(|m| !got.contains(*m))
        .collect();
    let extra: Vec<&str> = never
        .iter()
        .copied()
        .filter(|m| got.contains(*m))
        .collect();
    if !must.is_empty() {
        println!(
            "    기대 성질 {}: {}",
            must.join(","),
            if missing.is_empty() {
                "나옴"
            } else {
                "!! 안 나옴"
            }
        );
    }
    if !never.is_empty() {
        println!(
            "    나오면 안 되는 성질 {}: {}",
            never.join(","),
            if extra.is_empty() {
                "안 나옴"
            } else {
                "!! 나옴"
            }
        );
    }
    ok && missing.is_empty() && extra.is_empty()
}

fn main() -> ExitCode {
    let show = std::env::args().any(|a| a == "--trace");
    let mut ok = true;
    let mut covered_a = BTreeSet::new();
    let mut covered_b = BTreeSet::new();
    let mut covered_c = BTreeSet::new();

    println!("== 모델 19a (B1): 프로젝트 최근 자료 권한·비밀·심볼릭링크·읽기 전용 보호 ==");
    ok &= check_model(
        "설계 19a (대안 A, 모든 가드 켬)",
        INIT19A,
        &Cfg19a::default(),
        &F19A,
        trans19a,
        sinks19a,
        &[],
        &[],
        false,
        &mut covered_a,
    );
    println!("-- 기준선 및 변이 19a (모두 기대 반례가 나와야 한다)");
    ok &= check_model(
        "BaselineB1LegacyProjectFiles",
        INIT19A,
        &Cfg19a {
            enforce_allowed_projects: false,
            block_secret_and_internal: false,
            block_symlink_and_outside: false,
            block_readonly_for_send: false,
            enforce_no_store: false,
            ..Cfg19a::default()
        },
        &F19A,
        trans19a,
        sinks19a,
        &["M2", "M3", "M4", "M5"],
        &["M1", "M6"],
        show,
        &mut covered_a,
    );
    ok &= check_model(
        "MutB1SkipAuth",
        INIT19A,
        &Cfg19a {
            enforce_auth: false,
            ..Cfg19a::default()
        },
        &F19A,
        trans19a,
        sinks19a,
        &["M1"],
        &["M2", "M3", "M4", "M5", "M6"],
        show,
        &mut covered_a,
    );
    ok &= check_model(
        "MutB1SkipAllowedProjects",
        INIT19A,
        &Cfg19a {
            enforce_allowed_projects: false,
            ..Cfg19a::default()
        },
        &F19A,
        trans19a,
        sinks19a,
        &["M2"],
        &["M1", "M3", "M4", "M5", "M6"],
        show,
        &mut covered_a,
    );
    ok &= check_model(
        "MutB1ExposeSecretOrInternal",
        INIT19A,
        &Cfg19a {
            block_secret_and_internal: false,
            ..Cfg19a::default()
        },
        &F19A,
        trans19a,
        sinks19a,
        &["M3"],
        &["M1", "M2", "M4", "M5", "M6"],
        show,
        &mut covered_a,
    );
    ok &= check_model(
        "MutB1ExposeSymlinkOrOutside",
        INIT19A,
        &Cfg19a {
            block_symlink_and_outside: false,
            ..Cfg19a::default()
        },
        &F19A,
        trans19a,
        sinks19a,
        &["M3"],
        &["M1", "M2", "M4", "M5", "M6"],
        show,
        &mut covered_a,
    );
    ok &= check_model(
        "MutB1AllowReadonlyForSend",
        INIT19A,
        &Cfg19a {
            block_readonly_for_send: false,
            ..Cfg19a::default()
        },
        &F19A,
        trans19a,
        sinks19a,
        &["M4"],
        &["M1", "M2", "M3", "M5", "M6"],
        show,
        &mut covered_a,
    );
    ok &= check_model(
        "MutB1OmitNoStore",
        INIT19A,
        &Cfg19a {
            enforce_no_store: false,
            ..Cfg19a::default()
        },
        &F19A,
        trans19a,
        sinks19a,
        &["M5"],
        &["M1", "M2", "M3", "M4", "M6"],
        show,
        &mut covered_a,
    );
    ok &= check_model(
        "MutB1ReadCreatesSession",
        INIT19A,
        &Cfg19a {
            zero_side_effects_on_read: false,
            ..Cfg19a::default()
        },
        &F19A,
        trans19a,
        sinks19a,
        &["M6"],
        &["M1", "M2", "M3", "M4", "M5"],
        show,
        &mut covered_a,
    );

    println!();
    println!("== 모델 19b (B3): 서버 권위 전송 전 materialRef 재검증·세션 0건·초안 보존 ==");
    ok &= check_model(
        "설계 19b (대안 A, 모든 가드 켬)",
        INIT19B,
        &Cfg19b::default(),
        &F19B,
        trans19b,
        sinks19b,
        &[],
        &[],
        false,
        &mut covered_b,
    );
    println!("-- 기준선 및 변이 19b (모두 기대 반례가 나와야 한다)");
    ok &= check_model(
        "BaselineB3NoServerMaterialRef",
        INIT19B,
        &Cfg19b {
            check_perm: false,
            check_exists: false,
            check_sha256: false,
            check_recipient_match: false,
            check_req_compat_server: false,
            check_req_compat_client_regex: true,
            ..Cfg19b::default()
        },
        &F19B,
        trans19b,
        sinks19b,
        &["S1", "S2", "S3"],
        &["S4", "S5"],
        show,
        &mut covered_b,
    );
    ok &= check_model(
        "MutB3SkipPermissionCheck",
        INIT19B,
        &Cfg19b {
            check_perm: false,
            ..Cfg19b::default()
        },
        &F19B,
        trans19b,
        sinks19b,
        &["S1"],
        &["S2", "S3", "S4", "S5"],
        show,
        &mut covered_b,
    );
    ok &= check_model(
        "MutB3SkipExistenceCheck",
        INIT19B,
        &Cfg19b {
            check_exists: false,
            ..Cfg19b::default()
        },
        &F19B,
        trans19b,
        sinks19b,
        &["S1"],
        &["S2", "S3", "S4", "S5"],
        show,
        &mut covered_b,
    );
    ok &= check_model(
        "MutB3SkipSha256VersionCheck",
        INIT19B,
        &Cfg19b {
            check_sha256: false,
            ..Cfg19b::default()
        },
        &F19B,
        trans19b,
        sinks19b,
        &["S2"],
        &["S1", "S3", "S4", "S5"],
        show,
        &mut covered_b,
    );
    ok &= check_model(
        "MutB3ClientOnlyRegexBypass",
        INIT19B,
        &Cfg19b {
            check_req_compat_server: false,
            check_req_compat_client_regex: true,
            ..Cfg19b::default()
        },
        &F19B,
        trans19b,
        sinks19b,
        &["S3"],
        &["S1", "S2", "S4", "S5"],
        show,
        &mut covered_b,
    );
    ok &= check_model(
        "MutB3SkipRecipientOrRequestMatch",
        INIT19B,
        &Cfg19b {
            check_recipient_match: false,
            ..Cfg19b::default()
        },
        &F19B,
        trans19b,
        sinks19b,
        &["S3"],
        &["S1", "S2", "S4", "S5"],
        show,
        &mut covered_b,
    );
    ok &= check_model(
        "MutB3CreateSessionBeforeRevalidate",
        INIT19B,
        &Cfg19b {
            create_session_before_revalidate: true,
            ..Cfg19b::default()
        },
        &F19B,
        trans19b,
        sinks19b,
        &["S1", "S2", "S3", "S4"],
        &["S5"],
        show,
        &mut covered_b,
    );
    ok &= check_model(
        "MutB3WriteMessageBeforeRevalidate",
        INIT19B,
        &Cfg19b {
            write_message_before_revalidate: true,
            ..Cfg19b::default()
        },
        &F19B,
        trans19b,
        sinks19b,
        &["S1", "S2", "S3", "S4"],
        &["S5"],
        show,
        &mut covered_b,
    );
    ok &= check_model(
        "MutB3DropDraftOnReject",
        INIT19B,
        &Cfg19b {
            preserve_draft_on_reject: false,
            ..Cfg19b::default()
        },
        &F19B,
        trans19b,
        sinks19b,
        &["S5"],
        &["S1", "S2", "S3", "S4"],
        show,
        &mut covered_b,
    );

    println!();
    println!("== 모델 19c (B2): 비승인 결과 카드 체크리스트 영속·승인 분리·run.done 불변 ==");
    ok &= check_model(
        "설계 19c (대안 A, 모든 가드 켬)",
        INIT19C,
        &Cfg19c::default(),
        &F19C,
        trans19c,
        sinks19c,
        &[],
        &[],
        false,
        &mut covered_c,
    );
    println!("-- 기준선 및 변이 19c (모두 기대 반례가 나와야 한다)");
    ok &= check_model(
        "BaselineB2LegacyGenuiSubmit",
        INIT19C,
        &Cfg19c {
            persist_to_server_db: false,
            route_through_approval_submit: true,
            ..Cfg19c::default()
        },
        &F19C,
        trans19c,
        sinks19c,
        &["C1", "C4"],
        &["C2", "C3"],
        show,
        &mut covered_c,
    );
    ok &= check_model(
        "MutB2RouteThroughApprovalSubmit",
        INIT19C,
        &Cfg19c {
            route_through_approval_submit: true,
            ..Cfg19c::default()
        },
        &F19C,
        trans19c,
        sinks19c,
        &["C1"],
        &["C2", "C3", "C4"],
        show,
        &mut covered_c,
    );
    ok &= check_model(
        "MutB2TreatChecklistCompleteAsRunDone",
        INIT19C,
        &Cfg19c {
            treat_complete_as_run_done: true,
            ..Cfg19c::default()
        },
        &F19C,
        trans19c,
        sinks19c,
        &["C2"],
        &["C1", "C3", "C4"],
        show,
        &mut covered_c,
    );
    ok &= check_model(
        "MutB2SkipOwnershipOrReadonlyGuard",
        INIT19C,
        &Cfg19c {
            enforce_ownership_and_readonly: false,
            ..Cfg19c::default()
        },
        &F19C,
        trans19c,
        sinks19c,
        &["C3"],
        &["C1", "C2", "C4"],
        show,
        &mut covered_c,
    );
    ok &= check_model(
        "MutB2ClientMemoryOnlyNoPersist",
        INIT19C,
        &Cfg19c {
            persist_to_server_db: false,
            ..Cfg19c::default()
        },
        &F19C,
        trans19c,
        sinks19c,
        &["C4"],
        &["C1", "C2", "C3"],
        show,
        &mut covered_c,
    );

    let props_a = ["M1", "M2", "M3", "M4", "M5", "M6"];
    let props_b = ["S1", "S2", "S3", "S4", "S5"];
    let props_c = ["C1", "C2", "C3", "C4"];
    let cov_a = props_a.iter().filter(|p| covered_a.contains(**p)).count();
    let cov_b = props_b.iter().filter(|p| covered_b.contains(**p)).count();
    let cov_c = props_c.iter().filter(|p| covered_c.contains(**p)).count();
    let total_cov = cov_a + cov_b + cov_c;
    let total_props = props_a.len() + props_b.len() + props_c.len();
    println!();
    println!(
        "성질별 반례가 나온 설정이 있는 성질: {total_cov} / {total_props} (19a={cov_a}/6, 19b={cov_b}/5, 19c={cov_c}/4)"
    );
    if total_cov != total_props {
        ok = false;
    }

    if ok {
        println!("결과: 기대대로");
        ExitCode::SUCCESS
    } else {
        println!("결과: !! 기대와 다름");
        ExitCode::FAILURE
    }
}
