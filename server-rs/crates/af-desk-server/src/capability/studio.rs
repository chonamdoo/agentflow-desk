use super::{
    Capability, ProbeCtx, Row, State, Verb, available, capability_state, live_browser_available,
    route,
};

fn voice_stt_explicit_engine(probe: &ProbeCtx<'_>) -> State {
    capability_state(Capability::VoiceSpeech, probe)
}

pub(super) const ROWS: &[Row] = &[
    Row {
        capability: Capability::WorkbenchBrowser,
        routes: &[
            route(Verb::Any, "/api/sessions/**/browser/**"),
            route(Verb::Any, "/api/browser/**"),
            route(Verb::Any, "/ws/browser"),
        ],
        state: live_browser_available,
    },
    Row {
        capability: Capability::VoiceSpeech,
        routes: &[
            route(Verb::Any, "/api/stt"),
            route(Verb::Any, "/api/tts"),
            route(Verb::Get, "/api/voice/voices"),
            route(Verb::Post, "/api/utility/speech-summary"),
        ],
        state: available,
    },
    Row {
        capability: Capability::VoiceLocalStt,
        routes: &[
            route(Verb::Any, "/api/voice/local"),
            route(Verb::Any, "/api/voice/local/**"),
        ],
        state: available,
    },
    Row {
        capability: Capability::VoiceSttExplicitEngine,
        routes: &[],
        state: voice_stt_explicit_engine,
    },
    Row {
        capability: Capability::StudiosBackupVerify,
        routes: &[route(Verb::Post, "/api/studios/backup/verify")],
        state: available,
    },
    Row {
        capability: Capability::StudiosBotCommand,
        routes: &[route(Verb::Post, "/api/studios/bot/command")],
        state: available,
    },
];
