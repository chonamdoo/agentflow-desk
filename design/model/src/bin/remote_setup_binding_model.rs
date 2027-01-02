use Event::*;
use af_design_model::{Outcome, Step, StepKind, explore, trace};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Guard {
    All,
    SetupGen,
    FetchErrorDistinction,
    IsolatedProfileAuth,
    DisabledProvider,
    CallbackHostGen,
    CallbackProfileDir,
    CallbackReplay,
    HostMode,
    SetupWriteScope,
    SettingsSetupScope,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    RegisterHostA,
    SwitchHostB,
    GoOffline,
    GoOnline,
    EnterRestrictedMode,
    EnterNormalMode,
    UseMobileScope,
    UseOwnerScope,
    DisableProvider,
    EnableProvider,
    InstallCli,
    UninstallCli,
    GlobalCliLogin,
    UseIsolatedProfile,
    StartSetupRead,
    DeliverSetupIncomplete,
    DeliverSetupCompleted,
    DeliverSetupError,
    CompleteSetup,
    PatchSettingsSetup,
    StartLogin,
    EditProfileDir,
    SendCallback,
}

const EVENTS: [Event; 23] = [
    RegisterHostA,
    SwitchHostB,
    GoOffline,
    GoOnline,
    EnterRestrictedMode,
    EnterNormalMode,
    UseMobileScope,
    UseOwnerScope,
    DisableProvider,
    EnableProvider,
    InstallCli,
    UninstallCli,
    GlobalCliLogin,
    UseIsolatedProfile,
    StartSetupRead,
    DeliverSetupIncomplete,
    DeliverSetupCompleted,
    DeliverSetupError,
    CompleteSetup,
    PatchSettingsSetup,
    StartLogin,
    EditProfileDir,
    SendCallback,
];

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
enum HostId {
    #[default]
    None,
    A,
    B,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
enum HostModeKind {
    #[default]
    Normal,
    Restricted,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
enum Scope {
    #[default]
    Owner,
    Mobile,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
enum SetupFlag {
    #[default]
    Unknown,
    Incomplete,
    Completed,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
enum Class7 {
    #[default]
    Unregistered,
    Offline,
    SetupFetchFailed,
    SetupIncomplete,
    ProviderDisabled,
    CliMissing,
    ProfileUnauthed,
    Ready,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
struct State {
    host: HostId,
    host_gen: u8,
    online: bool,
    host_mode: HostModeKind,
    scope: Scope,
    setup_fetch_err: bool,
    setup_completed: SetupFlag,
    committed_setup_gen: u8,
    provider_disabled: bool,
    cli_installed: bool,
    global_cli_authed: bool,
    isolated_profile: bool,
    profile_dir_gen: u8,
    profile_authed: bool,
    pending_setup_gen: u8,
    login_gen: u8,
    login_dir_gen: u8,
    relay_count: u8,
    ui_state: Class7,
    auto_entered_setup: bool,
    setup_writes: u8,
    settings_setup_writes: u8,
}

fn classify_ui(s: &State, omit: Guard) -> Class7 {
    if s.host == HostId::None {
        return Class7::Unregistered;
    }
    if !s.online {
        return Class7::Offline;
    }
    if s.setup_fetch_err {
        return if omit == Guard::FetchErrorDistinction {
            Class7::SetupIncomplete
        } else {
            Class7::SetupFetchFailed
        };
    }
    if s.host_mode != HostModeKind::Normal {
        return Class7::SetupFetchFailed;
    }
    if s.setup_completed != SetupFlag::Completed {
        return Class7::SetupIncomplete;
    }
    if s.provider_disabled && omit != Guard::DisabledProvider {
        return Class7::ProviderDisabled;
    }
    if !s.cli_installed {
        return Class7::CliMissing;
    }
    let authed = if s.isolated_profile {
        s.profile_authed || (omit == Guard::IsolatedProfileAuth && s.global_cli_authed)
    } else {
        s.profile_authed || s.global_cli_authed
    };
    if !authed {
        return Class7::ProfileUnauthed;
    }
    Class7::Ready
}

fn transition(mut s: State, event: Event, omit: Guard) -> State {
    match event {
        RegisterHostA if s.host == HostId::None => {
            s.host = HostId::A;
            s.host_gen = 1;
            s.online = true;
            s.host_mode = HostModeKind::Normal;
        }
        SwitchHostB if s.host == HostId::A => {
            s.host = HostId::B;
            s.host_gen = 2;
            s.online = true;
            s.setup_fetch_err = false;
            s.setup_completed = SetupFlag::Unknown;
            s.committed_setup_gen = 0;
            s.profile_authed = false;
            s.auto_entered_setup = false;
        }
        GoOffline if s.host != HostId::None && s.online => {
            s.online = false;
        }
        GoOnline if s.host != HostId::None && !s.online => {
            s.online = true;
        }
        EnterRestrictedMode if s.host != HostId::None && s.host_mode == HostModeKind::Normal => {
            s.host_mode = HostModeKind::Restricted;
        }
        EnterNormalMode if s.host != HostId::None && s.host_mode != HostModeKind::Normal => {
            s.host_mode = HostModeKind::Normal;
        }
        UseMobileScope if s.host != HostId::None && s.scope == Scope::Owner => {
            s.scope = Scope::Mobile;
        }
        UseOwnerScope if s.host != HostId::None && s.scope == Scope::Mobile => {
            s.scope = Scope::Owner;
        }
        DisableProvider if s.host != HostId::None && !s.provider_disabled => {
            s.provider_disabled = true;
        }
        EnableProvider if s.host != HostId::None && s.provider_disabled => {
            s.provider_disabled = false;
        }
        InstallCli if s.host != HostId::None && !s.cli_installed => {
            s.cli_installed = true;
        }
        UninstallCli if s.host != HostId::None && s.cli_installed => {
            s.cli_installed = false;
        }
        GlobalCliLogin if s.host != HostId::None && s.cli_installed && !s.global_cli_authed => {
            s.global_cli_authed = true;
        }
        UseIsolatedProfile if s.host != HostId::None && !s.isolated_profile => {
            s.isolated_profile = true;
        }
        StartSetupRead
            if s.host != HostId::None
                && s.online
                && s.pending_setup_gen == 0
                && s.setup_completed == SetupFlag::Unknown =>
        {
            s.pending_setup_gen = s.host_gen;
        }
        DeliverSetupIncomplete | DeliverSetupCompleted if s.pending_setup_gen != 0 => {
            let reply_gen = s.pending_setup_gen;
            s.pending_setup_gen = 0;
            if reply_gen == s.host_gen || omit == Guard::SetupGen {
                s.setup_fetch_err = false;
                s.committed_setup_gen = reply_gen;
                s.setup_completed = if event == DeliverSetupCompleted {
                    SetupFlag::Completed
                } else {
                    SetupFlag::Incomplete
                };
                if event == DeliverSetupIncomplete
                    && s.host_mode == HostModeKind::Normal
                    && s.scope == Scope::Owner
                    && s.online
                {
                    s.auto_entered_setup = true;
                }
            }
        }
        DeliverSetupError if s.pending_setup_gen != 0 => {
            let reply_gen = s.pending_setup_gen;
            s.pending_setup_gen = 0;
            if reply_gen == s.host_gen {
                s.setup_fetch_err = true;
                if omit == Guard::FetchErrorDistinction {
                    s.auto_entered_setup = true;
                }
            }
        }
        CompleteSetup
            if s.host != HostId::None
                && s.online
                && s.setup_completed != SetupFlag::Completed
                && (s.host_mode == HostModeKind::Normal || omit == Guard::HostMode)
                && (s.scope == Scope::Owner || omit == Guard::SetupWriteScope) =>
        {
            s.setup_fetch_err = false;
            s.setup_completed = SetupFlag::Completed;
            s.committed_setup_gen = s.host_gen;
            s.setup_writes = s.setup_writes.saturating_add(1).min(2);
        }
        PatchSettingsSetup
            if s.host != HostId::None
                && s.online
                && s.setup_completed != SetupFlag::Completed
                && (s.host_mode == HostModeKind::Normal || omit == Guard::HostMode)
                && (s.scope == Scope::Owner || omit == Guard::SettingsSetupScope) =>
        {
            s.setup_fetch_err = false;
            s.setup_completed = SetupFlag::Completed;
            s.committed_setup_gen = s.host_gen;
            s.settings_setup_writes = s.settings_setup_writes.saturating_add(1).min(2);
        }
        StartLogin
            if s.host != HostId::None
                && s.online
                && s.cli_installed
                && !s.provider_disabled
                && s.login_gen != s.host_gen
                && !s.profile_authed
                && (s.host_mode == HostModeKind::Normal || omit == Guard::HostMode) =>
        {
            s.login_gen = s.host_gen;
            s.login_dir_gen = s.profile_dir_gen;
            s.relay_count = 0;
        }
        EditProfileDir if s.login_gen != 0 && s.profile_dir_gen == 0 => {
            s.profile_dir_gen = 1;
            if s.isolated_profile {
                s.profile_authed = false;
            }
        }
        SendCallback
            if s.login_gen != 0
                && (s.host_mode == HostModeKind::Normal || omit == Guard::HostMode)
                && ((s.online && s.login_gen == s.host_gen) || omit == Guard::CallbackHostGen)
                && (s.login_dir_gen == s.profile_dir_gen || omit == Guard::CallbackProfileDir)
                && (s.relay_count == 0 || omit == Guard::CallbackReplay) =>
        {
            s.relay_count = s.relay_count.saturating_add(1).min(2);
            s.profile_authed = true;
        }
        _ => {}
    }
    s.ui_state = classify_ui(&s, omit);
    s
}

fn violation(old: State, new: State) -> Option<&'static str> {
    if new.committed_setup_gen != 0 && new.committed_setup_gen != new.host_gen {
        Some("stale_setup_committed")
    } else if new.setup_fetch_err
        && (new.ui_state == Class7::SetupIncomplete || new.auto_entered_setup)
    {
        Some("fetch_error_treated_as_incomplete")
    } else if old.host_mode != HostModeKind::Normal
        && (new.setup_writes > old.setup_writes
            || new.settings_setup_writes > old.settings_setup_writes
            || new.login_gen != old.login_gen
            || new.relay_count > old.relay_count)
    {
        Some("non_normal_host_mode_mutation")
    } else if old.scope == Scope::Mobile && new.setup_writes > old.setup_writes {
        Some("mobile_setup_write_bypass")
    } else if old.scope == Scope::Mobile && new.settings_setup_writes > old.settings_setup_writes {
        Some("mobile_settings_setup_bypass")
    } else if new.relay_count > 1 {
        Some("duplicate_callback_relay")
    } else if new.relay_count > old.relay_count && (!old.online || old.login_gen != old.host_gen) {
        Some("stale_or_cross_host_callback_accepted")
    } else if new.relay_count > old.relay_count && old.login_dir_gen != old.profile_dir_gen {
        Some("profile_dir_drift_callback_accepted")
    } else if new.ui_state == Class7::Ready && new.provider_disabled {
        Some("disabled_provider_ready")
    } else if new.ui_state == Class7::Ready && new.isolated_profile && !new.profile_authed {
        Some("global_auth_satisfies_isolated_profile")
    } else {
        None
    }
}

fn check(guard: Guard, expected: Option<&str>) -> bool {
    let result = explore(
        State::default(),
        &guard,
        true,
        |state, &omit| {
            EVENTS
                .iter()
                .filter_map(|&event| {
                    let next = transition(*state, event, omit);
                    if next == *state {
                        return None;
                    }
                    Some(Step {
                        label: format!("{event:?}"),
                        kind: StepKind::Env,
                        target: violation(*state, next).map_or(Outcome::State(next), Outcome::Viol),
                    })
                })
                .collect()
        },
        |_| Vec::new(),
        None::<fn(&State) -> &'static str>,
        None::<fn(&State) -> bool>,
    );
    println!(
        "{guard:?} states={} transitions={} violations={}",
        result.states,
        result.transitions,
        result.viol.len()
    );
    for (key, (_, sid, last)) in &result.viol {
        let mut path = trace(&result.parent, *sid);
        path.push(last.clone());
        println!("  {key} {}", path.join(" -> "));
    }
    result.viol.keys().map(String::as_str).eq(expected)
}

fn verify() -> bool {
    let mut ok = check(Guard::All, None);
    for (guard, expected) in [
        (Guard::SetupGen, "stale_setup_committed"),
        (
            Guard::FetchErrorDistinction,
            "fetch_error_treated_as_incomplete",
        ),
        (
            Guard::IsolatedProfileAuth,
            "global_auth_satisfies_isolated_profile",
        ),
        (Guard::DisabledProvider, "disabled_provider_ready"),
        (
            Guard::CallbackHostGen,
            "stale_or_cross_host_callback_accepted",
        ),
        (
            Guard::CallbackProfileDir,
            "profile_dir_drift_callback_accepted",
        ),
        (Guard::CallbackReplay, "duplicate_callback_relay"),
        (Guard::HostMode, "non_normal_host_mode_mutation"),
        (Guard::SetupWriteScope, "mobile_setup_write_bypass"),
        (Guard::SettingsSetupScope, "mobile_settings_setup_bypass"),
    ] {
        ok &= check(guard, Some(expected));
    }
    ok
}

fn main() -> std::process::ExitCode {
    if verify() {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_guard_has_a_counterexample() {
        assert!(verify());
    }

    #[test]
    fn happy_path_reaches_ready_through_isolated_profile_login_and_host_b_relogin() {
        let mut s = State::default();
        for event in [
            RegisterHostA,
            UseIsolatedProfile,
            InstallCli,
            GlobalCliLogin,
            StartSetupRead,
            DeliverSetupIncomplete,
        ] {
            s = transition(s, event, Guard::All);
        }
        assert_eq!(s.ui_state, Class7::SetupIncomplete);
        assert!(s.auto_entered_setup);

        s = transition(s, CompleteSetup, Guard::All);
        assert_eq!(s.ui_state, Class7::ProfileUnauthed);

        s = transition(s, StartLogin, Guard::All);
        s = transition(s, SendCallback, Guard::All);
        assert_eq!(s.ui_state, Class7::Ready);
        assert_eq!(s.relay_count, 1);

        let replayed = transition(s, SendCallback, Guard::All);
        assert_eq!(replayed.relay_count, 1);

        let dir_changed = transition(s, EditProfileDir, Guard::All);
        assert_eq!(dir_changed.ui_state, Class7::ProfileUnauthed);

        let mut host_b = transition(s, SwitchHostB, Guard::All);
        for event in [CompleteSetup, StartLogin, SendCallback] {
            host_b = transition(host_b, event, Guard::All);
        }
        assert_eq!(host_b.host, HostId::B);
        assert_eq!(host_b.ui_state, Class7::Ready);
    }

    #[test]
    fn host_switch_and_profile_dir_change_block_stale_setup_and_callbacks() {
        let mut s = State::default();
        for event in [
            RegisterHostA,
            UseIsolatedProfile,
            InstallCli,
            StartSetupRead,
            StartLogin,
            SwitchHostB,
            DeliverSetupCompleted,
            SendCallback,
        ] {
            s = transition(s, event, Guard::All);
        }
        assert_eq!(s.host, HostId::B);
        assert_eq!(s.setup_completed, SetupFlag::Unknown);
        assert_eq!(s.relay_count, 0);
        assert!(!s.profile_authed);

        let mut dir_edit = State::default();
        for event in [
            RegisterHostA,
            UseIsolatedProfile,
            InstallCli,
            CompleteSetup,
            StartLogin,
            EditProfileDir,
            SendCallback,
        ] {
            dir_edit = transition(dir_edit, event, Guard::All);
        }
        assert_eq!(dir_edit.relay_count, 0);
        assert!(!dir_edit.profile_authed);
        assert_eq!(dir_edit.ui_state, Class7::ProfileUnauthed);
    }

    #[test]
    fn fetch_error_and_mobile_scope_never_bypass_setup_or_settings_guards() {
        let mut s = State::default();
        for event in [RegisterHostA, StartSetupRead, DeliverSetupError] {
            s = transition(s, event, Guard::All);
        }
        assert_eq!(s.ui_state, Class7::SetupFetchFailed);
        assert!(!s.auto_entered_setup);

        let mut mobile = State::default();
        for event in [
            RegisterHostA,
            UseMobileScope,
            CompleteSetup,
            PatchSettingsSetup,
        ] {
            mobile = transition(mobile, event, Guard::All);
        }
        assert_ne!(mobile.setup_completed, SetupFlag::Completed);
        assert_eq!(mobile.setup_writes, 0);
        assert_eq!(mobile.settings_setup_writes, 0);
    }
}
