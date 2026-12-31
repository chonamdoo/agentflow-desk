#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SttQueryEngine {
    Omitted,
    Local,
    ElevenLabs,
    OpenAi,
    Invalid,
}

const ALL_STT_QUERY_ENGINES: [SttQueryEngine; 5] = [
    SttQueryEngine::Omitted,
    SttQueryEngine::Local,
    SttQueryEngine::ElevenLabs,
    SttQueryEngine::OpenAi,
    SttQueryEngine::Invalid,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SttSettingsState {
    OkLocal,
    OkBrowser,
    OkElevenLabs,
    OkOpenAi,
    OkMissing,
    OkInvalid,
    ReadError,
}

const ALL_STT_SETTINGS: [SttSettingsState; 7] = [
    SttSettingsState::OkLocal,
    SttSettingsState::OkBrowser,
    SttSettingsState::OkElevenLabs,
    SttSettingsState::OkOpenAi,
    SttSettingsState::OkMissing,
    SttSettingsState::OkInvalid,
    SttSettingsState::ReadError,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Actor {
    Owner,
    SshAttach,
    MobileStandard,
    MobileReadonly,
}

const ALL_ACTORS: [Actor; 4] = [
    Actor::Owner,
    Actor::SshAttach,
    Actor::MobileStandard,
    Actor::MobileReadonly,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SttMut {
    None,
    BaselineLegacyVoiceRs,
    FallbackOnBrowser,
    FallbackOnReadError,
    FallbackOnSavedCloud,
    FallbackOnLocalFail,
    SkipKeyCheck,
    AllowReadonly,
    UseOtherKey,
    WrongProvider,
    IgnoreLocal,
    AcceptInvalid,
    SwallowReadError,
}

const STT_MUTATIONS: [(SttMut, &str, &str); 11] = [
    (
        SttMut::FallbackOnBrowser,
        "V1",
        "mut_v1_fallback_on_unconfirmed 생략+browser·미기재·비정상 값 저장 시 외부 폴백",
    ),
    (
        SttMut::FallbackOnReadError,
        "V1",
        "mut_v1_fallback_on_read_error 생략+설정 읽기 오류 시 외부 폴백",
    ),
    (
        SttMut::FallbackOnSavedCloud,
        "V1",
        "mut_v1_fallback_on_saved_cloud 생략+외부 저장값으로 자동 외부 전송",
    ),
    (
        SttMut::FallbackOnLocalFail,
        "V2",
        "mut_v2_fallback_on_local_fail 로컬 실패 시 외부 폴백",
    ),
    (
        SttMut::SkipKeyCheck,
        "V3",
        "mut_v3_skip_key_check 외부 명시 요청에서 키 부재 검사 생략",
    ),
    (
        SttMut::AllowReadonly,
        "V5",
        "mut_v5_allow_readonly mobile:readonly POST /api/stt 허용",
    ),
    (
        SttMut::UseOtherKey,
        "V3",
        "mut_v3_use_other_key 다른 제공자의 키로 폴백",
    ),
    (
        SttMut::WrongProvider,
        "V4",
        "mut_v4_wrong_provider 명시한 곳과 다른 제공자에게 전송",
    ),
    (
        SttMut::IgnoreLocal,
        "V6",
        "mut_v6_ignore_local 준비된 로컬 인식 거절",
    ),
    (
        SttMut::AcceptInvalid,
        "V7",
        "mut_v7_accept_invalid 미지원 요청 수락",
    ),
    (
        SttMut::SwallowReadError,
        "V8",
        "mut_v8_swallow_read_error 조회 실패를 미지정으로 처리",
    ),
];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LocalState {
    Unavailable,
    RunFailed,
    Ready,
}

#[derive(Clone, Copy, Debug)]
struct Keys {
    el: bool,
    oa: bool,
}
const KEY_STATES: [Keys; 4] = [
    Keys {
        el: false,
        oa: false,
    },
    Keys {
        el: true,
        oa: false,
    },
    Keys {
        el: false,
        oa: true,
    },
    Keys { el: true, oa: true },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SttResolved {
    Local,
    ElevenLabs,
    OpenAi,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SttOutcome {
    status: u16,
    code: &'static str,
    local_exec: u8,
    ext_el: u8,
    ext_oa: u8,
}

fn eval_stt(
    query: SttQueryEngine,
    settings: SttSettingsState,
    keys: Keys,
    local: LocalState,
    actor: Actor,
    mut_kind: SttMut,
) -> SttOutcome {
    let response = |status, code| SttOutcome {
        status,
        code,
        local_exec: 0,
        ext_el: 0,
        ext_oa: 0,
    };
    if actor == Actor::MobileReadonly && mut_kind != SttMut::AllowReadonly {
        return response(403, "forbidden");
    }

    let legacy = mut_kind == SttMut::BaselineLegacyVoiceRs;
    let resolved = match query {
        SttQueryEngine::Local => SttResolved::Local,
        SttQueryEngine::ElevenLabs => SttResolved::ElevenLabs,
        SttQueryEngine::OpenAi => SttResolved::OpenAi,
        SttQueryEngine::Invalid if mut_kind == SttMut::AcceptInvalid => SttResolved::Local,
        SttQueryEngine::Invalid => return response(400, "invalid_engine"),
        SttQueryEngine::Omitted => match settings {
            SttSettingsState::OkLocal => SttResolved::Local,
            SttSettingsState::ReadError => {
                if mut_kind == SttMut::SwallowReadError {
                    return response(400, "stt_engine_required");
                }
                if !legacy && mut_kind != SttMut::FallbackOnReadError {
                    return response(503, "settings_unreadable");
                }
                SttResolved::ElevenLabs
            }
            SttSettingsState::OkElevenLabs | SttSettingsState::OkOpenAi => {
                if !legacy && mut_kind != SttMut::FallbackOnSavedCloud {
                    return response(400, "stt_engine_required");
                }
                if settings == SttSettingsState::OkOpenAi {
                    SttResolved::OpenAi
                } else {
                    SttResolved::ElevenLabs
                }
            }
            SttSettingsState::OkBrowser
            | SttSettingsState::OkMissing
            | SttSettingsState::OkInvalid => {
                if !legacy && mut_kind != SttMut::FallbackOnBrowser {
                    return response(400, "stt_engine_required");
                }
                SttResolved::ElevenLabs
            }
        },
    };

    let sent = |el: bool| SttOutcome {
        status: 200,
        code: "ok",
        local_exec: 0,
        ext_el: u8::from(el),
        ext_oa: u8::from(!el),
    };
    if resolved == SttResolved::Local {
        if mut_kind == SttMut::FallbackOnLocalFail && local != LocalState::Ready && keys.el {
            return sent(true);
        }
        return match local {
            LocalState::Unavailable => response(503, "local_unavailable"),
            LocalState::RunFailed => SttOutcome {
                local_exec: 1,
                ..response(502, "local_stt_failed")
            },
            LocalState::Ready if mut_kind == SttMut::IgnoreLocal => {
                response(503, "local_unavailable")
            }
            LocalState::Ready => SttOutcome {
                local_exec: 1,
                ..response(200, "ok")
            },
        };
    }
    let el = resolved == SttResolved::ElevenLabs;
    let has_key = if el { keys.el } else { keys.oa };
    if !has_key {
        if mut_kind == SttMut::UseOtherKey && (keys.el || keys.oa) {
            return sent(!el);
        }
        if mut_kind != SttMut::SkipKeyCheck {
            return response(409, "missing_api_key");
        }
    }
    sent(if mut_kind == SttMut::WrongProvider && keys.el && keys.oa {
        !el
    } else {
        el
    })
}

fn violation(
    query: SttQueryEngine,
    settings: SttSettingsState,
    keys: Keys,
    local: LocalState,
    actor: Actor,
    out: SttOutcome,
) -> Option<&'static str> {
    let traffic = (out.local_exec, out.ext_el, out.ext_oa);
    let response = (out.status, out.code);
    let idle = traffic == (0, 0, 0);
    if actor == Actor::MobileReadonly {
        return (!idle || response != (403, "forbidden")).then_some("V5");
    }
    match query {
        SttQueryEngine::Invalid => (!idle || response != (400, "invalid_engine")).then_some("V7"),
        SttQueryEngine::Omitted if settings != SttSettingsState::OkLocal => {
            if !idle || out.status == 200 {
                return Some("V1");
            }
            let expected = if settings == SttSettingsState::ReadError {
                (503, "settings_unreadable")
            } else {
                (400, "stt_engine_required")
            };
            (response != expected).then_some("V8")
        }
        SttQueryEngine::Local | SttQueryEngine::Omitted => match local {
            LocalState::Ready => (traffic != (1, 0, 0) || response != (200, "ok")).then_some("V6"),
            LocalState::Unavailable => (!idle || out.status != 503).then_some("V2"),
            LocalState::RunFailed => {
                (traffic != (1, 0, 0) || response != (502, "local_stt_failed")).then_some("V2")
            }
        },
        SttQueryEngine::ElevenLabs if keys.el => {
            (traffic != (0, 1, 0) || response != (200, "ok")).then_some("V4")
        }
        SttQueryEngine::OpenAi if keys.oa => {
            (traffic != (0, 0, 1) || response != (200, "ok")).then_some("V4")
        }
        SttQueryEngine::ElevenLabs | SttQueryEngine::OpenAi => {
            (!idle || response != (409, "missing_api_key")).then_some("V3")
        }
    }
}

fn check_stt_matrix(mut_kind: SttMut) -> (usize, Vec<(&'static str, String)>) {
    let mut cases = 0;
    let mut violations = Vec::new();
    for query in ALL_STT_QUERY_ENGINES {
        for settings in ALL_STT_SETTINGS {
            for keys in KEY_STATES {
                for local in [
                    LocalState::Unavailable,
                    LocalState::RunFailed,
                    LocalState::Ready,
                ] {
                    for actor in ALL_ACTORS {
                        cases += 1;
                        let out = eval_stt(query, settings, keys, local, actor, mut_kind);
                        if let Some(property) = violation(query, settings, keys, local, actor, out)
                        {
                            violations.push((
                                property,
                                format!(
                                    "{query:?} {settings:?} {keys:?} {local:?} {actor:?} -> {out:?}"
                                ),
                            ));
                        }
                    }
                }
            }
        }
    }
    (cases, violations)
}

pub(super) fn run_all(show_trace: bool) -> bool {
    let mut ok = true;

    println!();
    println!("== 모델 #4732: 음성 STT 목적지 명시 및 생략 호환(V1~V8, 로컬 실패 외부 폴백 0) ==");
    let (stt_base_n, stt_base_v) = check_stt_matrix(SttMut::BaselineLegacyVoiceRs);
    let unsafe_routes = stt_base_v.iter().filter(|(k, _)| *k == "V1").count();
    let wrong_errors = stt_base_v.iter().filter(|(k, _)| *k == "V8").count();
    let stt_base_hit =
        unsafe_routes > 0 && wrong_errors > 0 && unsafe_routes + wrong_errors == stt_base_v.len();
    println!(
        "변경 전 기준선(voice.rs) 조합 {stt_base_n}  목적지 위반 {unsafe_routes}  오류 불일치 {}  기대 V1·V8: {}",
        wrong_errors,
        if stt_base_hit {
            "나옴"
        } else {
            "!! 안 나옴"
        }
    );
    if show_trace && let Some((k, d)) = stt_base_v.iter().find(|(k, _)| *k == "V1") {
        println!("    기준선 표본 {k}: {d}");
    }
    ok &= stt_base_hit;

    let (stt_fix_n, stt_fix_v) = check_stt_matrix(SttMut::None);
    println!(
        "설계(#4732 Option A, 모든 불변식 활성)       조합 {:>8}  반례 {}",
        stt_fix_n,
        stt_fix_v.len()
    );
    ok &= stt_fix_v.is_empty();
    println!("-- 변이(#4732): 지정한 성질의 반례가 나와야 한다");
    for (m, expected, name) in STT_MUTATIONS {
        let (n, v) = check_stt_matrix(m);
        let hit = v.iter().any(|(k, _)| *k == expected);
        println!(
            "{name} 조합 {:>8}  위반 {:>9}  기대 {expected}: {}",
            n,
            v.len(),
            if hit { "나옴" } else { "!! 안 나옴" }
        );
        ok &= hit;
    }

    ok
}

#[cfg(test)]
pub(super) fn assert_all_clean() {
    assert!(run_all(false), "voice_stt model check failed");
}
