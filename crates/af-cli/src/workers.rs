//! The coding worker of a run (design §8.4): which provider, on which path,
//! and `af providers --json`. Decisions read the descriptor values of
//! `af_host::launcher`, never a provider name.

use af_core::ledger::Record;
use af_core::record::{Payload, WorkerChoice, WorkerModelOrigin, WorkerPath};
use af_host::launcher::{self, ManagedLauncherSpec, SupportedBackends, WORKERS};
use af_sandbox::Backend;
use serde_json::{Value, json};

use crate::{Outcome, line};

const MANAGED_PATH_COMPOSITION: &str = "core-stage1";
const LANDLOCK_MIN_ABI: u32 = 6;

#[derive(Clone, Copy, Debug)]
pub struct WorkerAsk<'a> {
    pub provider: Option<&'a str>,
    /// The `run.created.providers` pin of the role `worker`.
    pub model_pin: Option<&'a str>,
    pub managed: bool,
    /// `None` while the composition is not resolved yet.
    pub composition: Option<&'a str>,
    /// The arguments of the attached session (`--exec-arg`).
    pub exec_args: &'a [String],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkerRefusal {
    pub code: &'static str,
    pub message: String,
}

impl WorkerAsk<'_> {
    fn path(&self) -> WorkerPath {
        if self.managed
            && self
                .composition
                .is_none_or(|id| id == MANAGED_PATH_COMPOSITION)
        {
            WorkerPath::Managed
        } else {
            WorkerPath::Attached
        }
    }

    fn served_by(&self, spec: &ManagedLauncherSpec) -> bool {
        (self.path() == WorkerPath::Managed || spec.attached)
            && (!self.managed || spec.launchable())
    }
}

fn served<'w>(workers: &'w [ManagedLauncherSpec], ask: &WorkerAsk<'_>) -> Vec<&'w str> {
    workers
        .iter()
        .filter(|spec| ask.served_by(spec))
        .map(|spec| spec.id)
        .collect()
}

/// `None` when `--provider` can start a run, else the names that can.
pub fn refused_provider(
    workers: &[ManagedLauncherSpec],
    provider: &str,
    managed: bool,
) -> Option<String> {
    let names = served(
        workers,
        &WorkerAsk {
            provider: Some(provider),
            model_pin: None,
            managed,
            composition: None,
            exec_args: &[],
        },
    );
    (!names.contains(&provider)).then(|| {
        names
            .iter()
            .map(|name| format!("`{name}`"))
            .collect::<Vec<_>>()
            .join(" or ")
    })
}

fn has_attached_model_flag(spec: &ManagedLauncherSpec, args: &[String]) -> bool {
    args.iter().take_while(|arg| *arg != "--").any(|arg| {
        let flag = arg.split_once('=').map_or(arg.as_str(), |(flag, _)| flag);
        spec.attached_model_flags.contains(&flag)
    })
}

pub fn choose(
    workers: &[ManagedLauncherSpec],
    ask: &WorkerAsk<'_>,
) -> Result<WorkerChoice, WorkerRefusal> {
    let pin = ask.model_pin.map(|pin| {
        launcher::split_model_pin(workers, pin).map_or((None, pin), |(p, m)| (Some(p), m))
    });
    let pinned_provider = pin.and_then(|(provider, _)| provider);
    if let (Some(asked), Some(pinned)) = (ask.provider, pinned_provider)
        && asked != pinned
    {
        return Err(WorkerRefusal {
            code: "provider_model_mismatch",
            message: format!(
                "--provider {asked:?} does not serve the model of --model worker, which belongs to {pinned:?} — nothing was recorded"
            ),
        });
    }
    if ask.provider.is_none()
        && let Some((None, model)) = pin
    {
        return Err(WorkerRefusal {
            code: "unknown_model",
            message: format!(
                "model {model:?} names no provider; pass --provider — nothing was recorded"
            ),
        });
    }
    let spec = match ask.provider.or(pinned_provider) {
        Some(id) => launcher::find(workers, id)
            .filter(|spec| ask.served_by(spec))
            .ok_or_else(|| WorkerRefusal {
                code: "invalid_provider",
                message: format!(
                    "provider {id:?} cannot be the worker of this start (usable: {}) — nothing was recorded",
                    served(workers, ask).join(", ")
                ),
            })?,
        None => launcher::default_worker(workers)
            .filter(|spec| ask.served_by(spec))
            .ok_or_else(|| WorkerRefusal {
                code: "invalid_provider",
                message: "no default worker can carry out this start; pass --provider".to_owned(),
            })?,
    };
    let path = ask.path();
    if path == WorkerPath::Managed && pin.is_none() && has_attached_model_flag(spec, ask.exec_args)
    {
        return Err(WorkerRefusal {
            code: "invalid_args",
            message: "managed worker does not take model flags in --exec-arg; pass --model worker=<model> — nothing was recorded".to_owned(),
        });
    }
    let model = pin
        .map(|(_, model)| model)
        .or_else(|| match path {
            WorkerPath::Attached => spec.attached_model(ask.exec_args),
            WorkerPath::Managed => None,
        })
        .map(str::to_owned);
    Ok(WorkerChoice {
        provider: spec.id.to_owned(),
        path,
        model_origin: if model.is_some() {
            WorkerModelOrigin::Requested
        } else {
            WorkerModelOrigin::ProviderDefault
        },
        model,
    })
}

pub fn recorded(records: &[Record]) -> Option<&WorkerChoice> {
    records.iter().find_map(|r| match &r.payload {
        Payload::RunCreated(created) => created.worker.as_ref(),
        _ => None,
    })
}

/// The provider `status` names for a run: the record, else what an earlier
/// kit left (its model pin, then the start request), else the descriptor's
/// `unrecorded_worker`.
pub fn provider_of_run(
    workers: &[ManagedLauncherSpec],
    records: &[Record],
    requested: Option<&str>,
) -> String {
    let pinned = || {
        records.iter().find_map(|r| match &r.payload {
            Payload::RunCreated(created) => created
                .providers
                .iter()
                .find(|p| p.role == "worker")
                .and_then(|p| launcher::split_model_pin(workers, &p.model))
                .map(|(provider, _)| provider.to_owned()),
            _ => None,
        })
    };
    recorded(records)
        .map(|worker| worker.provider.clone())
        .or_else(pinned)
        .unwrap_or_else(|| provider_of_session(workers, &[], requested))
}

pub fn provider_of_session(
    workers: &[ManagedLauncherSpec],
    records: &[Record],
    requested: Option<&str>,
) -> String {
    recorded(records)
        .map(|worker| worker.provider.clone())
        .or_else(|| requested.filter(|p| !p.is_empty()).map(str::to_owned))
        .or_else(|| launcher::unrecorded_worker(workers).map(|spec| spec.id.to_owned()))
        .unwrap_or_default()
}

/// The OS sandbox a managed launch of `spec` would run under on this host.
pub fn usable_backend(spec: &ManagedLauncherSpec, backend: Backend) -> Option<&'static str> {
    match (backend, spec.supported_backends) {
        (Backend::Landlock { abi }, _) if abi >= LANDLOCK_MIN_ABI => Some("landlock"),
        (Backend::Seatbelt, SupportedBackends::MacOsSeatbeltAndLinuxLandlock) => Some("seatbelt"),
        _ => None,
    }
}

pub fn providers_view(
    workers: &[ManagedLauncherSpec],
    backend: Backend,
    pinned: impl Fn(&str) -> bool,
) -> Value {
    let rows: Vec<Value> = workers
        .iter()
        .map(|spec| {
            json!({
                "id": spec.id,
                "attached": spec.attached,
                "managed": spec.managed,
                "transport": spec.transport.name(),
                "enabled": spec.spawn_enabled,
                "unattended_start": spec.unattended_start.name(),
                "backend": usable_backend(spec, backend),
                "pinned": pinned(spec.id),
                "live_gate": spec.live_gate,
                "measured": false,
                "usd_expected": spec.usd_expected,
                "resume": spec.reinject_enabled,
            })
        })
        .collect();
    json!({"format": "af-providers/1", "providers": rows})
}

pub fn run_providers() -> Outcome {
    let view = providers_view(&WORKERS, af_sandbox::probe(), |id| {
        crate::tools::resolve_work_provider_fd(None, id).is_ok()
    });
    Ok((line(&view), 0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use af_host::cli::{ArgvRules, CliLaunch, CliUsage, CliWorker, EffortArg, PrefixChannel};
    use af_host::launcher::{ManagedHost, ManagedTransport};

    fn registry() -> Vec<ManagedLauncherSpec> {
        let mut workers = WORKERS.to_vec();
        let mut fourth = ManagedHost::Codex.descriptor();
        fourth.id = "nova";
        fourth.usd_expected = true;
        fourth.attached = false;
        workers.push(fourth);
        workers
    }

    const START: WorkerAsk<'static> = WorkerAsk {
        provider: None,
        model_pin: None,
        managed: false,
        composition: Some("core-stage1"),
        exec_args: &[],
    };

    fn worker(provider: &str, path: WorkerPath, model: Option<&str>) -> WorkerChoice {
        WorkerChoice {
            provider: provider.to_owned(),
            path,
            model: model.map(str::to_owned),
            model_origin: if model.is_some() {
                WorkerModelOrigin::Requested
            } else {
                WorkerModelOrigin::ProviderDefault
            },
        }
    }

    fn created(extra: &Value) -> Vec<Record> {
        let mut payload = json!({
            "kit_version": "x", "render_format": "r", "pricing_digest": "d",
            "prompt_protocol_digest": "d", "providers": [],
            "host_compat": {"host": "generic", "registered": true, "roles": []},
            "enforcement": "none", "integration_base_oid": "a",
            "cost": {"coverage": "c"},
        });
        for (key, value) in extra.as_object().unwrap() {
            payload[key] = value.clone();
        }
        let run = "0192f3a4-5b6c-7000-8000-000000000053";
        let record = json!({
            "ts": "2026-12-22T00:00:00Z", "type": "run.created", "run": run, "schema": 1,
            "actor": {"kind": "controller"}, "payload": payload,
        });
        let bytes =
            af_core::ledger::seal_genesis(run, record.as_object().unwrap().clone()).unwrap();
        let read = af_core::read(&bytes, run);
        assert_eq!(read.error, None);
        read.ledger.records
    }

    #[test]
    fn fan_out_run_still_attaches() {
        for composition in ["orchestrate", "parallel", "bugfix"] {
            let ask = WorkerAsk {
                managed: true,
                composition: Some(composition),
                ..START
            };
            for (provider, id) in [(None, "claude"), (Some("codex"), "codex")] {
                assert_eq!(
                    choose(&registry(), &WorkerAsk { provider, ..ask }).unwrap(),
                    worker(id, WorkerPath::Attached, None),
                    "{composition}"
                );
            }
            let refused = choose(
                &registry(),
                &WorkerAsk {
                    provider: Some("nova"),
                    ..ask
                },
            )
            .unwrap_err();
            assert_eq!(refused.code, "invalid_provider", "{composition}");
        }
        let managed = WorkerAsk {
            managed: true,
            ..START
        };
        assert_eq!(
            choose(&registry(), &managed).unwrap().path,
            WorkerPath::Managed
        );
        assert_eq!(
            choose(&registry(), &START).unwrap().path,
            WorkerPath::Attached
        );
        for (provider, words) in [
            (None, &["--model", "m-1"][..]),
            (Some("codex"), &["-m", "m-1"]),
            (Some("codex"), &["--model=m-1"]),
        ] {
            let exec_args: Vec<String> = words.iter().map(|w| (*w).to_owned()).collect();
            let refused = choose(
                &registry(),
                &WorkerAsk {
                    provider,
                    exec_args: &exec_args,
                    ..managed
                },
            )
            .unwrap_err();
            assert_eq!(refused.code, "invalid_args", "{words:?}");
            assert!(
                refused.message.contains("--model worker=<model>"),
                "{}",
                refused.message
            );
        }
        let after_sep: Vec<String> = ["--", "--model", "m-1"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert_eq!(
            choose(
                &registry(),
                &WorkerAsk {
                    exec_args: &after_sep,
                    ..managed
                },
            )
            .unwrap(),
            worker("claude", WorkerPath::Managed, None)
        );
        let attached_flag = vec!["-m".to_owned(), "m-1".to_owned()];
        assert_eq!(
            choose(
                &registry(),
                &WorkerAsk {
                    provider: Some("codex"),
                    managed: true,
                    composition: Some("orchestrate"),
                    exec_args: &attached_flag,
                    ..START
                },
            )
            .unwrap(),
            worker("codex", WorkerPath::Attached, Some("m-1"))
        );
    }

    #[test]
    fn a_provider_and_a_model_of_another_provider_are_refused() {
        for (provider, pin) in [
            ("codex", "claude:claude-opus-5-5"),
            ("codex", "claude-opus-5-5"),
            ("claude", "codex:gpt-6.1-sol"),
        ] {
            let refused = choose(
                &registry(),
                &WorkerAsk {
                    provider: Some(provider),
                    model_pin: Some(pin),
                    managed: true,
                    ..START
                },
            )
            .unwrap_err();
            assert_eq!(refused.code, "provider_model_mismatch", "{provider} {pin}");
        }
    }

    #[test]
    fn a_managed_model_flag_is_refused_only_without_a_model_pin() {
        let exec_args = ["-m".to_owned(), "gpt-6.1-sol".to_owned()];
        let ask = WorkerAsk {
            provider: Some("codex"),
            managed: true,
            exec_args: &exec_args,
            ..START
        };
        assert_eq!(choose(&registry(), &ask).unwrap_err().code, "invalid_args");
        let pinned = WorkerAsk {
            model_pin: Some("codex:gpt-6.1-sol"),
            ..ask
        };
        assert_eq!(
            choose(&registry(), &pinned).unwrap(),
            worker("codex", WorkerPath::Managed, Some("gpt-6.1-sol"))
        );
    }

    #[test]
    fn a_model_that_belongs_to_no_provider_is_never_given_to_a_default() {
        let ask = WorkerAsk {
            model_pin: Some("lumen-1"),
            ..START
        };
        let refused = choose(&registry(), &ask).unwrap_err();
        assert_eq!(refused.code, "unknown_model");
        assert_eq!(
            choose(
                &registry(),
                &WorkerAsk {
                    provider: Some("codex"),
                    ..ask
                }
            )
            .unwrap(),
            worker("codex", WorkerPath::Attached, Some("lumen-1"))
        );
    }

    #[test]
    fn a_default_worker_that_cannot_serve_the_start_is_not_chosen() {
        let mut workers = registry();
        for spec in &mut workers {
            spec.default_worker = spec.id == "nova";
        }
        assert_eq!(
            choose(&workers, &START).unwrap_err().code,
            "invalid_provider"
        );
        let managed = WorkerAsk {
            managed: true,
            ..START
        };
        assert_eq!(choose(&workers, &managed).unwrap().provider, "nova");
    }

    #[test]
    fn a_disabled_or_unattachable_provider_starts_no_run() {
        for managed in [false, true] {
            for provider in ["agy", "unknown"] {
                let ask = WorkerAsk {
                    provider: Some(provider),
                    managed,
                    ..START
                };
                assert_eq!(
                    choose(&registry(), &ask).unwrap_err().code,
                    "invalid_provider"
                );
                assert!(refused_provider(&registry(), provider, managed).is_some());
            }
        }
        assert_eq!(
            refused_provider(&WORKERS, "agy", false).as_deref(),
            Some("`claude` or `codex`")
        );
        assert_eq!(refused_provider(&registry(), "nova", true), None);
        assert!(refused_provider(&registry(), "nova", false).is_some());
    }

    #[test]
    fn a_fourth_provider_needs_only_its_descriptor() {
        let workers = registry();
        let chosen = choose(
            &workers,
            &WorkerAsk {
                provider: Some("nova"),
                model_pin: Some("nova:lumen"),
                managed: true,
                ..START
            },
        )
        .unwrap();
        assert_eq!(chosen, worker("nova", WorkerPath::Managed, Some("lumen")));

        let records = created(&json!({"worker": chosen, "managed_worker": true}));
        assert_eq!(provider_of_run(&workers, &records, Some("codex")), "nova");

        let view = providers_view(&workers, Backend::Landlock { abi: 6 }, |id| id == "nova");
        assert_eq!(
            view["providers"][3],
            json!({
                "id": "nova", "attached": false, "managed": true, "transport": "cli_args",
                "enabled": true, "unattended_start": "any", "backend": "landlock",
                "pinned": true, "live_gate": false, "measured": false,
                "usd_expected": true, "resume": true,
            })
        );
        assert_eq!(view["providers"][0]["pinned"], false);
    }

    #[test]
    fn a_local_model_without_login_price_or_usage_is_a_worker() {
        let mut local = ManagedHost::Codex.descriptor();
        local.id = "lamp";
        local.attached = false;
        local.usd_expected = false;
        local.reinject_enabled = false;
        local.bare_model_prefix = None;
        local.model_aliases = &[];
        local.transport = ManagedTransport::CliArgs(CliWorker {
            fixed: &[&["serve-once"]],
            overrides: &[],
            checkout_flag: Some("--dir"),
            model_flag: "--model",
            effort: EffortArg::Flag("--effort"),
            prefix: PrefixChannel::ReadRequest,
            budget_flag: None,
            auth_env: &[],
            env: &[],
            usage: CliUsage::Unreported,
            argv_rules: ArgvRules::Unrestricted,
        });
        let mut workers = WORKERS.to_vec();
        workers.push(local);

        let ask = WorkerAsk {
            provider: Some("lamp"),
            managed: true,
            ..START
        };
        assert_eq!(
            choose(&workers, &ask).unwrap(),
            worker("lamp", WorkerPath::Managed, None)
        );
        let pinned = WorkerAsk {
            provider: None,
            model_pin: Some("lamp:tiny"),
            ..ask
        };
        assert_eq!(
            choose(&workers, &pinned).unwrap(),
            worker("lamp", WorkerPath::Managed, Some("tiny"))
        );

        let ManagedTransport::CliArgs(cli) = local.transport else {
            panic!("the local model is launched by argv");
        };
        let launch = CliLaunch {
            checkout: "/checkout",
            model: None,
            effort: None,
            prefix_file: "/prefix",
            message: "go",
            budget_usd: Some(1.0),
        };
        let prompt = "Read and follow the stable instructions in /prefix before working.\ngo";
        assert_eq!(
            cli.argv(&launch),
            ["serve-once", "--dir", "/checkout", prompt]
        );
        assert_eq!(
            cli.argv(&CliLaunch {
                model: Some("tiny"),
                ..launch
            }),
            [
                "serve-once",
                "--dir",
                "/checkout",
                "--model",
                "tiny",
                prompt
            ]
        );

        let view = providers_view(&workers, Backend::Landlock { abi: 6 }, |_| false);
        assert_eq!(
            view["providers"][3],
            json!({
                "id": "lamp", "attached": false, "managed": true, "transport": "cli_args",
                "enabled": true, "unattended_start": "any", "backend": "landlock",
                "pinned": false, "live_gate": false, "measured": false,
                "usd_expected": false, "resume": false,
            })
        );

        let mut call = json!({"kind": "worker", "usd": null});
        crate::cost::stamp_usd_expected(&mut call, local.usd_expected);
        let cost = crate::cost::summary(&[call]).unwrap();
        assert_eq!(cost["usd"], Value::Null);
        assert_eq!(cost["usd_missing"], 1);
        assert_eq!(cost["usd_missing_unexpected"], 0);
        assert_eq!(cost["total_tokens"], Value::Null);
        assert_eq!(cost["total_tokens_missing"], 1);
    }

    #[test]
    fn a_run_without_a_worker_record_keeps_its_earlier_provider() {
        let pinned = created(&json!({
            "providers": [{"role": "worker", "model": "codex:gpt-6.1-sol"}],
        }));
        let bare = created(&json!({
            "providers": [{"role": "worker", "model": "claude-opus-5-5"}],
        }));
        let silent = created(&json!({}));
        assert_eq!(recorded(&silent), None);
        assert_eq!(provider_of_run(&WORKERS, &pinned, Some("claude")), "codex");
        assert_eq!(provider_of_run(&WORKERS, &bare, Some("codex")), "claude");
        assert_eq!(provider_of_run(&WORKERS, &silent, Some("codex")), "codex");
        assert_eq!(provider_of_run(&WORKERS, &silent, Some("")), "claude");
        assert_eq!(provider_of_run(&WORKERS, &silent, None), "claude");
        for records in [&pinned, &bare, &silent] {
            for (requested, launched) in [
                (Some("codex"), "codex"),
                (Some("claude"), "claude"),
                (Some(""), "claude"),
                (None, "claude"),
            ] {
                assert_eq!(
                    provider_of_session(&WORKERS, records, requested),
                    launched,
                    "{requested:?}"
                );
            }
        }
        let recorded = created(&json!({
            "worker": worker("codex", WorkerPath::Attached, None),
        }));
        assert_eq!(
            provider_of_run(&WORKERS, &recorded, Some("claude")),
            "codex"
        );
    }

    #[test]
    fn a_backend_is_named_only_when_the_provider_supports_it_here() {
        let backends = |backend| WORKERS.map(|spec| usable_backend(&spec, backend));
        assert_eq!(
            backends(Backend::Landlock { abi: 6 }),
            [Some("landlock"); 3]
        );
        assert_eq!(backends(Backend::Landlock { abi: 5 }), [None; 3]);
        assert_eq!(backends(Backend::Seatbelt), [None, None, Some("seatbelt")]);
    }

    #[test]
    fn worker_code_names_no_provider() {
        let sources = [
            ("board.rs", include_str!("board.rs")),
            ("control.rs", include_str!("control.rs")),
            ("cost.rs", include_str!("cost.rs")),
            ("managed.rs", include_str!("managed.rs")),
            ("project.rs", include_str!("project.rs")),
            ("scope.rs", include_str!("scope.rs")),
            ("start.rs", include_str!("start.rs")),
            ("workers.rs", include_str!("workers.rs")),
        ];
        for (file, source) in sources {
            let end = source
                .find("#[cfg(test)]\nmod ")
                .unwrap_or_else(|| panic!("{file} has no test module"));
            for spec in &WORKERS {
                let literal = format!("\"{}\"", spec.id);
                let line = source[..end].lines().position(|l| l.contains(&literal));
                assert_eq!(line.map(|at| at + 1), None, "{file} names {literal}");
            }
        }
    }
}
