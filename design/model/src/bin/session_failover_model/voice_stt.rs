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
}

const STT_MUTATIONS: [(SttMut, &str, &str); 6] = [
    (
        SttMut::FallbackOnBrowser,
        "V1",
        "mut_v1_fallback_on_browser 생략+browser 저장 시 외부 폴백",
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
    has_key: bool,
    local_ready: bool,
    actor: Actor,
    mut_kind: SttMut,
) -> SttOutcome {
    let reject = |status, code| SttOutcome {
        status,
        code,
        local_exec: 0,
        ext_el: 0,
        ext_oa: 0,
    };
    if actor == Actor::MobileReadonly && mut_kind != SttMut::AllowReadonly {
        return reject(403, "forbidden");
    }

    let legacy = mut_kind == SttMut::BaselineLegacyVoiceRs;
    let resolved = match query {
        SttQueryEngine::Local => SttResolved::Local,
        SttQueryEngine::ElevenLabs => SttResolved::ElevenLabs,
        SttQueryEngine::OpenAi => SttResolved::OpenAi,
        SttQueryEngine::Invalid => return reject(400, "invalid_engine"),
        SttQueryEngine::Omitted => match settings {
            SttSettingsState::OkLocal => SttResolved::Local,
            SttSettingsState::ReadError => {
                if !legacy && mut_kind != SttMut::FallbackOnReadError {
                    return reject(503, "settings_unreadable");
                }
                SttResolved::ElevenLabs
            }
            SttSettingsState::OkElevenLabs | SttSettingsState::OkOpenAi => {
                if !legacy && mut_kind != SttMut::FallbackOnSavedCloud {
                    return reject(400, "stt_engine_required");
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
                    return reject(400, "stt_engine_required");
                }
                SttResolved::ElevenLabs
            }
        },
    };

    if resolved == SttResolved::Local {
        if local_ready {
            return SttOutcome {
                status: 200,
                code: "ok",
                local_exec: 1,
                ext_el: 0,
                ext_oa: 0,
            };
        }
        if mut_kind == SttMut::FallbackOnLocalFail && has_key {
            return SttOutcome {
                status: 200,
                code: "ok",
                local_exec: 0,
                ext_el: 1,
                ext_oa: 0,
            };
        }
        return reject(503, "local_unavailable");
    }

    if !has_key && mut_kind != SttMut::SkipKeyCheck {
        return reject(409, "missing_api_key");
    }
    if resolved == SttResolved::ElevenLabs {
        SttOutcome {
            status: 200,
            code: "ok",
            local_exec: 0,
            ext_el: 1,
            ext_oa: 0,
        }
    } else {
        SttOutcome {
            status: 200,
            code: "ok",
            local_exec: 0,
            ext_el: 0,
            ext_oa: 1,
        }
    }
}

fn check_stt_matrix(mut_kind: SttMut) -> (usize, Vec<(&'static str, String)>) {
    let mut cases = 0usize;
    let mut viols = Vec::new();
    for query in ALL_STT_QUERY_ENGINES {
        for settings in ALL_STT_SETTINGS {
            for has_key in [false, true] {
                for local_ready in [false, true] {
                    for actor in ALL_ACTORS {
                        cases += 1;
                        let out = eval_stt(query, settings, has_key, local_ready, actor, mut_kind);
                        let ext = out.ext_el + out.ext_oa;
                        let desc = format!(
                            "q={query:?} s={settings:?} key={has_key} local={local_ready} actor={actor:?} -> {} {} loc={} el={} oa={}",
                            out.status, out.code, out.local_exec, out.ext_el, out.ext_oa
                        );
                        if actor == Actor::MobileReadonly {
                            if out.status != 403
                                || out.code != "forbidden"
                                || out.local_exec != 0
                                || ext != 0
                            {
                                viols.push(("V5", desc));
                            }
                            continue;
                        }
                        if query == SttQueryEngine::Omitted && settings != SttSettingsState::OkLocal
                        {
                            let error = if settings == SttSettingsState::ReadError {
                                (503, "settings_unreadable")
                            } else {
                                (400, "stt_engine_required")
                            };
                            if ext != 0 || out.local_exec != 0 || out.status == 200 {
                                viols.push(("V1", desc.clone()));
                            } else if (out.status, out.code) != error {
                                viols.push(("V8", desc.clone()));
                            }
                        }
                        let local = query == SttQueryEngine::Local
                            || (query == SttQueryEngine::Omitted
                                && settings == SttSettingsState::OkLocal);
                        if local
                            && !local_ready
                            && (ext != 0 || out.status != 503 || out.local_exec != 0)
                        {
                            viols.push(("V2", desc.clone()));
                        }
                        if matches!(query, SttQueryEngine::ElevenLabs | SttQueryEngine::OpenAi)
                            && !has_key
                            && (out.status != 409
                                || out.code != "missing_api_key"
                                || out.local_exec != 0
                                || ext != 0)
                        {
                            viols.push(("V3", desc.clone()));
                        }
                        if query == SttQueryEngine::ElevenLabs
                            && has_key
                            && (out.status != 200
                                || out.ext_el != 1
                                || out.ext_oa != 0
                                || out.local_exec != 0)
                        {
                            viols.push(("V4", desc.clone()));
                        }
                        if query == SttQueryEngine::OpenAi
                            && has_key
                            && (out.status != 200
                                || out.ext_oa != 1
                                || out.ext_el != 0
                                || out.local_exec != 0)
                        {
                            viols.push(("V4", desc.clone()));
                        }
                        if local
                            && local_ready
                            && (out.status != 200 || out.local_exec != 1 || ext != 0)
                        {
                            viols.push(("V6", desc.clone()));
                        }
                        if query == SttQueryEngine::Invalid
                            && (out.status != 400
                                || out.code != "invalid_engine"
                                || out.local_exec != 0
                                || ext != 0)
                        {
                            viols.push(("V7", desc));
                        }
                    }
                }
            }
        }
    }
    (cases, viols)
}

pub(super) fn run_all(show_trace: bool) -> bool {
    let mut ok = true;

    println!();
    println!("== 모델 #4732: 음성 STT 목적지 명시 및 생략 호환(V1~V8, 로컬 실패 외부 폴백 0) ==");
    let (stt_base_n, stt_base_v) = check_stt_matrix(SttMut::BaselineLegacyVoiceRs);
    let unsafe_routes = stt_base_v.iter().filter(|(k, _)| *k == "V1").count();
    let stt_base_hit = unsafe_routes > 0;
    println!(
        "변경 전 기준선(voice.rs) 조합 {stt_base_n}  목적지 위반 {unsafe_routes}  오류 불일치 {}  기대 V1: {}",
        stt_base_v.len() - unsafe_routes,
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
