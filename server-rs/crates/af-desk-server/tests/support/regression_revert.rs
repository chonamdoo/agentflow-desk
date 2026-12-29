use super::regression_watch::{
    listed_post_merge, loop_field, merge_and_fail, merge_sha, notices, open_watch, record, resume,
    run, save_limits, stage, watch_on, watching_env,
};
use super::*;
use af_desk_server::factory::revert_port::{
    Commit, CreateOutcome, DraftRevert, FakeReverts, PrLink, PullRequest, RevertCall,
};
use af_desk_server::providers::SupportedProvider;
use af_factory_core::{
    ChangedFile, HumanReason, PreviousPath, RevertCheck, RevertCreation, TreeFile, TreeListing,
};

const LATER: &str = "dddddddddddddddddddddddddddddddddddddddd";

pub(super) fn parent_sha(num: u64) -> String {
    format!("a{num:039}")
}

fn revert_head(num: u64) -> String {
    format!("b{num:039}")
}

fn revert_number(num: u64) -> u64 {
    num + 5_000
}

fn marker(num: u64) -> String {
    format!("<!-- afdesk-revert:item-{num} -->")
}

fn changed(path: &str) -> ChangedFile {
    ChangedFile {
        path: path.to_string(),
        previous_path: PreviousPath::NotRenamed,
        additions: 3,
        deletions: 1,
    }
}

fn tree(files: &[(&str, &str)]) -> TreeListing {
    let entry = |(path, object_id): &(&str, &str)| {
        let file = TreeFile {
            mode: "100644".to_string(),
            object_id: (*object_id).to_string(),
        };
        ((*path).to_string(), file)
    };
    TreeListing {
        truncated: false,
        files: files.iter().map(entry).collect(),
    }
}

fn shop(app: &str) -> TreeListing {
    tree(&[
        ("src/app.rs", app),
        ("db/migrations/001_init.sql", "schema"),
    ])
}

fn pull(num: u64, commits: usize) -> PullRequest {
    PullRequest {
        title: format!("Seeded #{num}"),
        body: "Closes #3".to_string(),
        base_branch: "main".to_string(),
        changed_files: 1,
        commits,
    }
}

fn set_change(env: &BuildEnv, num: u64, path: &str) {
    env.gh.revert_data.set_pull(
        num,
        pull(num, 1),
        vec![changed(path)],
        vec!["feat: cart".to_string()],
    );
}

fn revert_snapshot(num: u64, state: PrState) -> PrSnapshot {
    PrSnapshot {
        base: Some(("main".to_string(), merge_sha(num))),
        state,
        ..open_pr_snapshot(revert_number(num), &revert_head(num), CiSnapshot::default())
    }
}

fn set_revert(env: &BuildEnv, snapshot: PrSnapshot) {
    env.gh.upsert_pr(&env.repo, snapshot);
}

pub(super) fn revertable(env: &BuildEnv, num: u64) {
    let (sha, parent) = (merge_sha(num), parent_sha(num));
    let data = &env.gh.revert_data;
    let commit = Commit {
        message: format!("Seeded (#{num})"),
        parents: vec![parent.clone()],
    };
    data.set_commit(&sha, commit, vec![changed("src/app.rs")]);
    set_change(env, num, "src/app.rs");
    data.set_tip("main", &sha);
    data.set_tree(&sha, shop("broken"));
    data.set_tree(&parent, shop("before"));
    data.set_tree(&revert_head(num), shop("before"));
    data.set_create(CreateOutcome::Created(revert_number(num)));
    set_revert(env, revert_snapshot(num, PrState::Open));
    env.gh
        .set_commit_runs(&env.repo, parent, vec![run(1, "success")]);
}

async fn failed_env(label: &str, num: u64) -> BuildEnv {
    let env = watching_env(label, watch_on()).await;
    revertable(&env, num);
    merge_and_fail(&env, num).await;
    env
}

async fn linked_env(label: &str, num: u64) -> BuildEnv {
    let env = failed_env(label, num).await;
    env.pass().await;
    assert_eq!(linked(&env, num), Some(revert_number(num)));
    env
}

async fn restart(env: &BuildEnv) {
    let inbox = Arc::new(DbInboxPort::new(env.db()));
    env.restarted_pass(HostMode::Normal, inbox, true).await;
}

pub(super) fn drafts(env: &BuildEnv) -> Vec<DraftRevert> {
    env.gh
        .revert_data
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            RevertCall::Create(draft) => Some(draft),
            _ => None,
        })
        .collect()
}

fn searches(env: &BuildEnv) -> usize {
    env.gh
        .revert_data
        .calls()
        .iter()
        .filter(|call| matches!(call, RevertCall::Find { .. }))
        .count()
}

fn linked(env: &BuildEnv, num: u64) -> Option<u64> {
    record(env, num).revert.map(|revert| revert.number)
}

fn check(env: &BuildEnv, num: u64) -> Option<RevertCheck> {
    record(env, num).revert.map(|revert| revert.check)
}

pub(super) fn reason(env: &BuildEnv, num: u64) -> Option<HumanReason> {
    record(env, num).human_reason
}

fn creation(env: &BuildEnv, num: u64) -> Option<(bool, u32)> {
    record(env, num)
        .creation
        .map(|RevertCreation { called, lookups }| (called, lookups))
}

async fn notice(env: &BuildEnv, num: u64) -> Value {
    let mut open = notices(env, num).await;
    assert_eq!(open.len(), 1, "{open:?}");
    let notice = open.remove(0);
    assert_eq!(notice["attempts"], 1, "{notice}");
    notice
}

async fn notice_kind(env: &BuildEnv, num: u64) -> Value {
    notice(env, num).await["kind"].clone()
}

fn when_searching(env: &BuildEnv, change: impl Fn(&DeskDb, &FakeReverts) + Send + 'static) {
    let db = env.db();
    env.gh.revert_data.on_call(move |data, call| {
        if matches!(call, RevertCall::Find { .. }) {
            change(&db, data);
        }
    });
}

fn command_failed(message: &str) -> PortError {
    PortError::CommandFailed {
        code: Some(1),
        message: message.to_string(),
    }
}

#[tokio::test]
async fn regression_revert_creates_one_draft_and_is_ready_only_after_the_exact_comparison() {
    let num = 1_101;
    let env = failed_env("revert-draft", num).await;
    assert_eq!(drafts(&env), Vec::new());
    env.pass().await;
    let created = drafts(&env);
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].pr, num);
    assert_eq!(created[0].title, format!("Revert \"Seeded #{num}\""));
    assert!(created[0].body.contains(&marker(num)));
    assert!(created[0].body.contains(&merge_sha(num)));
    assert_eq!(linked(&env, num), Some(revert_number(num)));
    assert_eq!(check(&env, num), Some(RevertCheck::Pending));
    let waiting = notice(&env, num).await;
    assert_eq!(waiting["kind"], "message");
    assert_eq!(waiting["pr"]["number"], revert_number(num));

    env.pass().await;
    let url = format!("https://github.com/acme/demo/pull/{}", revert_number(num));
    let api = listed_post_merge(&env, num).await;
    assert_eq!(api["result"], "failed");
    assert_eq!(api["humanReason"], Value::Null);
    assert_eq!(
        api["revert"],
        json!({ "number": revert_number(num), "url": url, "check": "exact" })
    );
    let ready = notice(&env, num).await;
    assert_eq!(ready["kind"], "pr_review");
    assert_eq!(
        ready["title"],
        format!("되돌리기 준비됨: #{num} Seeded #{num}")
    );
    assert_eq!(ready["pr"]["url"], url);

    env.gh.revert_data.clear_calls();
    let before = env.item(num).rev;
    env.pass().await;
    restart(&env).await;
    let unchanged = [
        RevertCall::PullRequest(num),
        RevertCall::BranchTip("main".to_string()),
    ];
    assert_eq!(
        env.gh.revert_data.calls(),
        [unchanged.clone(), unchanged].concat()
    );
    assert_eq!(env.item(num).rev, before);
    assert_eq!(notice(&env, num).await, ready);
    assert_eq!(env.starts(), Vec::new());

    set_revert(&env, revert_snapshot(num, PrState::Merged));
    env.pass().await;
    assert_eq!(stage(&env, num), ItemStage::Reverted);
    assert_eq!(notices(&env, num).await, Vec::<Value>::new());
    assert_eq!(loop_field(&env, "pausedReason"), "regression");
    assert_eq!(drafts(&env), Vec::new());
    env.finish().await;
}

type Spoil = fn(&BuildEnv, u64);

const FALSE_CONDITIONS: [(HumanReason, Spoil); 12] = [
    (HumanReason::PreviousNotGreen, |env, num| {
        env.gh.revert_data.drop_commit(&merge_sha(num));
    }),
    (HumanReason::PreviousNotGreen, |env, num| {
        env.gh
            .set_commit_runs(&env.repo, parent_sha(num), vec![run(1, "failure")]);
    }),
    (HumanReason::PreviousNotGreen, |env, num| {
        env.gh
            .set_commit_runs(&env.repo, parent_sha(num), Vec::new());
    }),
    (HumanReason::LaterMerge, |env, _| {
        env.gh.revert_data.set_tip("main", LATER);
    }),
    (HumanReason::MigrationChanged, |env, num| {
        set_change(env, num, "db/migrations/002_cart.sql");
    }),
    (HumanReason::MigrationChanged, |env, num| {
        let without_database = tree(&[("src/app.rs", "broken")]);
        env.gh
            .revert_data
            .set_tree(&merge_sha(num), without_database);
    }),
    (HumanReason::MigrationChanged, |env, num| {
        env.gh.revert_data.drop_tree(&merge_sha(num));
    }),
    (HumanReason::ProtectedPath, |env, num| {
        set_change(env, num, ".github/workflows/ci.yml");
    }),
    (HumanReason::IsRevert, |env, num| {
        let again = PullRequest {
            title: "Revert \"Fix cart\"".to_string(),
            ..pull(num, 1)
        };
        let message = vec!["feat: cart".to_string()];
        env.gh
            .revert_data
            .set_pull(num, again, vec![changed("src/app.rs")], message);
    }),
    (HumanReason::IsRevert, |env, num| {
        env.gh
            .revert_data
            .set_pull(num, pull(num, 1), vec![changed("src/app.rs")], Vec::new());
    }),
    (HumanReason::MultiCommitRebase, |env, num| {
        let messages = vec!["feat: cart".to_string(), format!("Seeded (#{num})")];
        env.gh
            .revert_data
            .set_pull(num, pull(num, 2), vec![changed("src/app.rs")], messages);
    }),
    (HumanReason::LaterMerge, |env, num| {
        let other_base = PullRequest {
            base_branch: "gone".to_string(),
            ..pull(num, 1)
        };
        let message = vec!["feat: cart".to_string()];
        env.gh
            .revert_data
            .set_pull(num, other_base, vec![changed("src/app.rs")], message);
    }),
];

#[tokio::test]
async fn regression_revert_is_not_created_when_any_condition_is_false_or_unread() {
    let env = watching_env("revert-conditions", watch_on()).await;
    for (num, (expected, spoil)) in (1_110..).zip(FALSE_CONDITIONS) {
        revertable(&env, num);
        spoil(&env, num);
        merge_and_fail(&env, num).await;
        env.pass().await;
        assert_eq!(reason(&env, num), Some(expected), "{num}");
        assert_eq!(creation(&env, num), None, "{num}");
        revertable(&env, num);
        env.gh.revert_data.clear_calls();
        env.pass().await;
        restart(&env).await;
        assert_eq!(env.gh.revert_data.calls(), Vec::new(), "{num}");
        assert_eq!(notice_kind(&env, num).await, "message");
        assert_eq!(stage(&env, num), ItemStage::Watching);
        resume(&env).await;
        env.pass().await;
        assert_eq!(stage(&env, num), ItemStage::Merged, "{num}");
        assert_eq!(env.gh.revert_data.calls(), Vec::new(), "{num}");
    }
    env.finish().await;
}

#[tokio::test]
async fn regression_revert_accepts_an_owner_answer_that_there_is_no_database() {
    let limits = json!({
        "dailyBudgetUsd": 20.0,
        "postMergeWatch": { "enabled": true, "migrationPaths": [] }
    });
    let num = 1_130;
    let env = watching_env("revert-no-database", limits).await;
    revertable(&env, num);
    env.gh.revert_data.drop_tree(&merge_sha(num));
    merge_and_fail(&env, num).await;
    env.pass().await;
    assert_eq!(drafts(&env).len(), 1);
    assert_eq!(linked(&env, num), Some(revert_number(num)));
    env.finish().await;
}

#[tokio::test]
async fn regression_revert_checks_the_stops_again_right_before_creating() {
    type Switch = fn(&DeskDb, &str, bool);
    let stops: [(StopReason, Switch); 3] = [
        (StopReason::Estop, |db, _, on| {
            db.set_estop(on).expect("estop");
        }),
        (StopReason::ProjectKillSwitch, |db, pid, on| {
            db.set_project_kill_switch(pid, on).expect("kill switch");
        }),
        (StopReason::ManualOrAssisted, |db, pid, on| {
            let mode = if on { "assisted" } else { "software_factory" };
            db.set_project_factory_mode(pid, mode, None).expect("mode");
        }),
    ];
    for (num, (expected, switch)) in (1_140..).zip(stops) {
        let env = failed_env(&format!("revert-stop-{num}"), num).await;
        assert_eq!(
            env.boot_hold_pass().await.stop_reason,
            Some(StopReason::BootHold)
        );
        assert_eq!(env.gh.revert_data.calls(), Vec::new());

        let pid = env.pid.clone();
        when_searching(&env, move |db, _| switch(db, &pid, true));
        assert_eq!(env.pass().await.stop_reason, Some(expected));
        assert_eq!(searches(&env), 1);
        assert_eq!(drafts(&env), Vec::new());
        assert_eq!(creation(&env, num), Some((false, 0)));
        env.gh.revert_data.clear_calls();
        assert_eq!(env.pass().await.stop_reason, Some(expected));
        assert_eq!(env.gh.revert_data.calls(), Vec::new());

        when_searching(&env, |_, _| {});
        switch(&env.db(), &env.pid, false);
        env.pass().await;
        assert_eq!(searches(&env), 1);
        assert_eq!(drafts(&env).len(), 1, "{expected:?}");
        assert_eq!(linked(&env, num), Some(revert_number(num)));
        env.finish().await;
    }
}

#[tokio::test]
async fn regression_revert_checks_the_conditions_again_right_before_creating() {
    let num = 1_150;
    let env = failed_env("revert-recheck", num).await;
    when_searching(&env, |_, data| data.set_tip("main", LATER));
    env.pass().await;
    assert_eq!(drafts(&env), Vec::new());
    assert_eq!(reason(&env, num), Some(HumanReason::LaterMerge));
    assert_eq!(creation(&env, num), Some((false, 0)));
    env.finish().await;
}

#[tokio::test]
async fn regression_revert_is_not_created_when_a_person_resumes_or_turns_it_off_in_time() {
    let num = 1_151;
    let env = failed_env("revert-resumed-midway", num).await;
    let pid = env.pid.clone();
    when_searching(&env, move |db, _| {
        db.resume_project_factory(&pid).expect("resume");
    });
    env.pass().await;
    env.pass().await;
    assert_eq!(drafts(&env), Vec::new());
    assert_eq!(stage(&env, num), ItemStage::Merged);
    env.finish().await;

    let num = 1_152;
    let env = failed_env("revert-off-midway", num).await;
    let pid = env.pid.clone();
    when_searching(&env, move |db, _| {
        let off = json!({ "factoryLimits": { "postMergeWatch": { "enabled": false } } });
        db.update_project(&pid, &off).expect("off");
    });
    env.pass().await;
    env.pass().await;
    assert_eq!(drafts(&env), Vec::new());
    assert_eq!(searches(&env), 1);
    assert_eq!(creation(&env, num), Some((false, 0)));
    assert_eq!(reason(&env, num), None);

    when_searching(&env, |_, _| {});
    let (status, body) = save_limits(&env, &env.token, watch_on()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    open_watch(&env, false);
    env.pass().await;
    assert_eq!(searches(&env), 1);
    open_watch(&env, true);
    env.pass().await;
    assert_eq!(drafts(&env).len(), 1);
    env.finish().await;
}

#[tokio::test]
async fn regression_revert_created_just_before_a_crash_is_found_and_never_created_twice() {
    let num = 1_160;
    let env = failed_env("revert-crash", num).await;
    let unseen = PortError::TimedOut("gh pr".to_string());
    env.gh
        .revert_data
        .set_create(CreateOutcome::CreatedUnseen(revert_number(num), unseen));
    env.pass().await;
    assert_eq!(creation(&env, num), Some((true, 0)));
    assert_eq!(linked(&env, num), None);
    restart(&env).await;
    assert_eq!(linked(&env, num), Some(revert_number(num)));
    env.pass().await;
    assert_eq!(check(&env, num), Some(RevertCheck::Exact));
    assert_eq!(drafts(&env).len(), 1);
    env.finish().await;
}

#[tokio::test]
async fn regression_revert_that_never_shows_up_asks_a_person_after_three_searches() {
    let unknown = PortError::TimedOut("gh pr".to_string());
    for (num, unread) in [(1_161, false), (1_162, true)] {
        let env = failed_env(&format!("revert-missing-{num}"), num).await;
        env.gh
            .revert_data
            .set_create(CreateOutcome::NotCreated(unknown.clone()));
        env.pass().await;
        if unread {
            env.gh.revert_data.set_find_error(Some(unknown.clone()));
        }
        for lookups in 1..=2 {
            env.pass().await;
            assert_eq!(creation(&env, num), Some((true, lookups)));
            assert_eq!(reason(&env, num), None);
        }
        env.pass().await;
        assert_eq!(creation(&env, num), Some((true, 3)));
        assert_eq!(reason(&env, num), Some(HumanReason::CreateFailed));
        env.gh.revert_data.clear_calls();
        env.pass().await;
        assert_eq!(env.gh.revert_data.calls(), Vec::new());

        resume(&env).await;
        if unread {
            env.pass().await;
            assert_eq!(searches(&env), 1);
            assert_eq!(stage(&env, num), ItemStage::Watching);
            env.gh.revert_data.set_find_error(None);
            env.pass().await;
            assert_eq!(stage(&env, num), ItemStage::Merged);
        } else {
            env.gh
                .revert_data
                .list_pull(revert_number(num), &marker(num));
            env.pass().await;
            assert_eq!(linked(&env, num), Some(revert_number(num)));
            assert_eq!(reason(&env, num), None);
            env.pass().await;
            assert_eq!(check(&env, num), Some(RevertCheck::Exact));
        }
        assert_eq!(drafts(&env), Vec::new());
        env.finish().await;
    }
}

#[tokio::test]
async fn regression_revert_refusals_ask_a_person_once_and_are_not_tried_another_way() {
    let refusals = [
        (PortError::GhNotFound, HumanReason::GhUnavailable),
        (
            command_failed("unknown command \"revert\" for \"gh pr\""),
            HumanReason::GhUnavailable,
        ),
        (
            command_failed("HTTP 403: Resource not accessible by personal access token"),
            HumanReason::GhPermission,
        ),
        (
            command_failed("GraphQL: merge conflict"),
            HumanReason::Conflict,
        ),
        (
            PortError::NotFound("pull request".to_string()),
            HumanReason::CreateFailed,
        ),
    ];
    let env = watching_env("revert-refused", watch_on()).await;
    for (num, (err, expected)) in (1_170..).zip(refusals) {
        revertable(&env, num);
        env.gh
            .revert_data
            .set_create(CreateOutcome::NotCreated(err));
        merge_and_fail(&env, num).await;
        env.gh.revert_data.clear_calls();
        env.pass().await;
        assert_eq!(reason(&env, num), Some(expected), "{num}");
        assert_eq!(creation(&env, num), Some((false, 0)));
        revertable(&env, num);
        env.pass().await;
        restart(&env).await;
        assert_eq!(drafts(&env).len(), 1, "{num}");
        assert_eq!(searches(&env), 1, "{num}");
        assert_eq!(notice_kind(&env, num).await, "message");
        resume(&env).await;
        env.pass().await;
        assert_eq!(stage(&env, num), ItemStage::Merged);
        assert_eq!(searches(&env), 1, "{num}");
    }
    env.finish().await;
}

#[tokio::test]
async fn regression_revert_is_not_created_when_the_list_was_not_read_to_the_end() {
    let unread = [
        (
            PortError::ParseError("incomplete PR list".to_string()),
            HumanReason::CreateFailed,
        ),
        (PortError::GhNotFound, HumanReason::GhUnavailable),
        (
            PortError::GhUnauthenticated(Some(4), "gh auth login".to_string()),
            HumanReason::GhPermission,
        ),
    ];
    let env = watching_env("revert-unread-list", watch_on()).await;
    for (num, (err, expected)) in (1_180..).zip(unread) {
        revertable(&env, num);
        merge_and_fail(&env, num).await;
        env.gh.revert_data.set_find_error(Some(err));
        env.pass().await;
        assert_eq!(reason(&env, num), Some(expected), "{num}");
        env.gh.revert_data.set_find_error(None);
        env.pass().await;
        assert_eq!(drafts(&env), Vec::new(), "{num}");
        resume(&env).await;
        env.pass().await;
        assert_eq!(stage(&env, num), ItemStage::Merged);
    }
    env.finish().await;
}

#[tokio::test]
async fn regression_revert_that_already_exists_is_linked_instead_of_created() {
    let num = 1_190;
    let env = failed_env("revert-existing", num).await;
    for number in [num - 1, revert_number(num), revert_number(num) + 1] {
        env.gh.revert_data.list_pull(number, &marker(num));
    }
    env.pass().await;
    assert_eq!(linked(&env, num), Some(revert_number(num)));
    assert_eq!(creation(&env, num), Some((false, 0)));
    env.pass().await;
    assert_eq!(check(&env, num), Some(RevertCheck::Exact));
    assert_eq!(drafts(&env), Vec::new());
    env.finish().await;
}

#[tokio::test]
async fn regression_revert_ready_notice_is_taken_back_when_the_contents_change() {
    let num = 1_200;
    let env = linked_env("revert-changes", num).await;
    let data = &env.gh.revert_data;
    env.pass().await;
    assert_eq!(notice_kind(&env, num).await, "pr_review");

    let mut later = shop("broken");
    later.files.extend(tree(&[("docs/new.md", "note")]).files);
    data.set_tree(LATER, later);
    data.set_tip("main", LATER);
    env.pass().await;
    assert_eq!(check(&env, num), Some(RevertCheck::Different));
    assert_eq!(notice_kind(&env, num).await, "message");

    data.set_tip("main", &merge_sha(num));
    env.pass().await;
    assert_eq!(check(&env, num), Some(RevertCheck::Exact));
    assert_eq!(notice_kind(&env, num).await, "pr_review");

    env.gh
        .set_pr_status_error(Some(PortError::TimedOut("gh pr".to_string())));
    env.pass().await;
    assert_eq!(check(&env, num), Some(RevertCheck::Pending));
    assert_eq!(notice_kind(&env, num).await, "message");
    env.gh.set_pr_status_error(None);
    env.pass().await;
    assert_eq!(notice_kind(&env, num).await, "pr_review");

    let pushed = PrSnapshot {
        head_sha: "f".repeat(40),
        ..revert_snapshot(num, PrState::Open)
    };
    set_revert(&env, pushed.clone());
    env.pass().await;
    assert_eq!(check(&env, num), Some(RevertCheck::Pending));
    data.set_tree(&pushed.head_sha, shop("something else"));
    env.pass().await;
    assert_eq!(check(&env, num), Some(RevertCheck::Different));
    let conflicting = PrSnapshot {
        head_sha: "c".repeat(40),
        mergeable: PrMergeable::Conflicting,
        ..pushed
    };
    set_revert(&env, conflicting);
    env.pass().await;
    assert_eq!(check(&env, num), Some(RevertCheck::Conflict));
    assert_eq!(notice_kind(&env, num).await, "message");
    assert_eq!(drafts(&env).len(), 1);
    env.finish().await;
}

#[tokio::test]
async fn regression_revert_aimed_at_another_branch_is_not_ready_until_it_is_aimed_back() {
    let num = 1_202;
    let env = linked_env("revert-other-branch", num).await;
    env.pass().await;
    assert_eq!(notice_kind(&env, num).await, "pr_review");

    env.gh.revert_data.set_tip("release", &merge_sha(num));
    let moved = PrSnapshot {
        base: Some(("release".to_string(), merge_sha(num))),
        ..revert_snapshot(num, PrState::Open)
    };
    set_revert(&env, moved);
    env.pass().await;
    assert_eq!(check(&env, num), Some(RevertCheck::Pending));
    assert_eq!(notice_kind(&env, num).await, "message");
    let before = env.item(num).rev;
    env.pass().await;
    assert_eq!(env.item(num).rev, before);

    set_revert(&env, revert_snapshot(num, PrState::Open));
    env.pass().await;
    assert_eq!(check(&env, num), Some(RevertCheck::Exact));
    assert_eq!(notice_kind(&env, num).await, "pr_review");
    env.finish().await;
}

#[tokio::test]
async fn regression_revert_does_not_read_a_cut_file_list_again_until_something_changes() {
    let num = 1_201;
    let env = linked_env("revert-cut-list", num).await;
    let data = &env.gh.revert_data;
    let cut = TreeListing {
        truncated: true,
        ..shop("before")
    };
    data.set_tree(&revert_head(num), cut);
    env.pass().await;
    assert_eq!(check(&env, num), Some(RevertCheck::Pending));
    data.clear_calls();
    env.pass().await;
    assert_eq!(
        data.calls(),
        vec![
            RevertCall::PullRequest(num),
            RevertCall::BranchTip("main".to_string())
        ]
    );
    assert_eq!(notice_kind(&env, num).await, "message");
    env.finish().await;
}

#[tokio::test]
async fn regression_revert_closed_by_a_person_can_be_reopened_and_is_never_replaced() {
    let num = 1_210;
    let env = linked_env("revert-closed", num).await;
    env.pass().await;
    assert_eq!(notice_kind(&env, num).await, "pr_review");
    set_revert(&env, revert_snapshot(num, PrState::Closed));
    env.pass().await;
    assert_eq!(reason(&env, num), Some(HumanReason::RevertClosed));
    let closed = notice(&env, num).await;
    assert_eq!(closed["kind"], "message");
    assert_eq!(closed["pr"]["state"], "closed");
    env.pass().await;
    assert_eq!(stage(&env, num), ItemStage::Watching);

    set_revert(&env, revert_snapshot(num, PrState::Open));
    env.pass().await;
    assert_eq!(reason(&env, num), None);
    assert_eq!(check(&env, num), Some(RevertCheck::Exact));
    assert_eq!(notice_kind(&env, num).await, "pr_review");

    set_revert(&env, revert_snapshot(num, PrState::Closed));
    env.pass().await;
    resume(&env).await;
    env.pass().await;
    assert_eq!(stage(&env, num), ItemStage::Merged);
    assert_eq!(notices(&env, num).await, Vec::<Value>::new());
    assert_eq!(drafts(&env).len(), 1);
    env.finish().await;
}

#[tokio::test]
async fn regression_revert_is_followed_after_a_resume_and_after_the_watch_is_turned_off() {
    let num = 1_211;
    let env = linked_env("revert-followed", num).await;
    resume(&env).await;
    open_watch(&env, false);
    env.pass().await;
    assert_eq!(loop_field(&env, "pausedReason"), Value::Null);
    assert_eq!(stage(&env, num), ItemStage::Watching);
    assert_eq!(check(&env, num), Some(RevertCheck::Exact));
    let ready = notice(&env, num).await;
    let body = ready["body"].as_str().expect("body");
    assert!(!body.contains("멈춰 있어요"), "{body}");
    assert!(body.contains("저절로 다시 시작하지 않아요"), "{body}");
    set_revert(&env, revert_snapshot(num, PrState::Merged));
    env.pass().await;
    assert_eq!(stage(&env, num), ItemStage::Reverted);
    assert_eq!(loop_field(&env, "pausedReason"), Value::Null);
    assert_eq!(drafts(&env).len(), 1);
    env.finish().await;
}

#[tokio::test]
async fn regression_revert_resumed_before_it_starts_closes_without_asking_github() {
    let num = 1_212;
    let env = failed_env("revert-resumed-first", num).await;
    resume(&env).await;
    env.pass().await;
    assert_eq!(stage(&env, num), ItemStage::Merged);
    assert_eq!(env.gh.revert_data.calls(), Vec::new());
    env.finish().await;
}

#[tokio::test]
async fn regression_revert_is_not_read_after_the_project_moves_to_another_repository() {
    let num = 1_213;
    let env = linked_env("revert-moved", num).await;
    env.post_ok(
        &format!("/api/projects/{}/disconnect-github", env.pid),
        json!({}),
    )
    .await;
    fs::write(
        env.root.join("repo/.git/config"),
        "[remote \"origin\"]\n\turl = https://github.com/acme/other.git\n",
    )
    .expect("new origin");
    env.gh.revert_data.clear_calls();
    env.gh.clear_calls();
    env.pass().await;
    env.pass().await;
    assert_eq!(reason(&env, num), Some(HumanReason::RepoChanged));
    assert_eq!(env.gh.revert_data.calls(), Vec::new());
    assert!(
        !env.gh
            .calls()
            .iter()
            .any(|call| matches!(call, GithubCall::PrStatus { .. }))
    );
    resume(&env).await;
    env.pass().await;
    assert_eq!(stage(&env, num), ItemStage::Merged);
    env.finish().await;
}

#[tokio::test]
async fn regression_revert_behaves_the_same_for_every_provider() {
    let env = watching_env("revert-providers", watch_on()).await;
    let mut seen: Vec<(&str, String)> = Vec::new();
    let providers = SupportedProvider::ALL.map(SupportedProvider::id);
    for (num, provider) in (1_301..).zip(providers.into_iter().chain(["first-seen"])) {
        if provider == "first-seen" {
            seed_legacy_default_provider(&env, provider);
        } else {
            set_default_provider(&env, Some(provider));
        }
        revertable(&env, num);
        merge_and_fail(&env, num).await;
        env.gh.revert_data.clear_calls();
        env.pass().await;
        env.pass().await;
        let ready = notice(&env, num).await;
        let outcome = format!(
            "{:?} {} {} {} {}",
            env.gh.revert_data.calls(),
            listed_post_merge(&env, num).await,
            ready["kind"],
            ready["title"],
            ready["body"],
        );
        assert_eq!(ready["kind"], "pr_review", "{provider}");
        let neutral = outcome
            .replace(&revert_number(num).to_string(), "R")
            .replace(&num.to_string(), "N");
        seen.push((provider, neutral));
        set_revert(&env, revert_snapshot(num, PrState::Merged));
        env.pass().await;
        assert_eq!(stage(&env, num), ItemStage::Reverted, "{provider}");
        resume(&env).await;
        env.pass().await;
    }
    assert_eq!(seen.len(), providers.len() + 1);
    for (provider, outcome) in &seen {
        assert_eq!(outcome, &seen[0].1, "{provider}");
    }
    assert_eq!(env.starts(), Vec::new());
    env.finish().await;
}

pub(super) struct FakeGh {
    root: PathBuf,
    pub(super) gh: GhCli,
    pub(super) repo: RepoRef,
}

impl FakeGh {
    pub(super) fn new(label: &str, replies: &[(&str, Value)]) -> Self {
        let root = unique_temp_dir(label);
        let mut cases = String::new();
        for (index, (args, reply)) in replies.iter().enumerate() {
            let file = root.join(format!("reply-{index}.json"));
            fs::write(&file, reply.to_string()).expect("reply");
            cases.push_str(&format!("  '{args}') cat '{}' ;;\n", file.display()));
        }
        Self::with_cases(root, &cases)
    }

    fn with_cases(root: PathBuf, cases: &str) -> Self {
        let log = root.join("gh.log");
        let bin = root.join("gh.sh");
        let script = format!(
            "#!/bin/sh\nfor arg in \"$@\"; do printf '[%s]' \"$arg\" >> '{log}'; done\nprintf '\\n' >> '{log}'\ncase \"$*\" in\n{cases}  *) echo \"unexpected: $*\" >&2; exit 1 ;;\nesac\n",
            log = log.display()
        );
        fs::write(&bin, script).expect("script");
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod");
        Self {
            root,
            gh: GhCli::with_bin(bin),
            repo: RepoRef::parse("acme/demo").expect("repo"),
        }
    }

    pub(super) fn log(&self) -> String {
        fs::read_to_string(self.root.join("gh.log")).unwrap_or_default()
    }
}

impl Drop for FakeGh {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn file_row(name: &str) -> Value {
    json!({ "filename": name, "status": "modified", "additions": 3, "deletions": 1 })
}

#[tokio::test]
async fn regression_revert_gh_reads_every_page_and_only_with_get_requests() {
    let sha = "1".repeat(40);
    let parent = "2".repeat(40);
    let first_page: Vec<Value> = (0..100).map(|n| file_row(&format!("src/{n}.rs"))).collect();
    let second_page = json!([
        { "filename": "b.rs", "status": "renamed", "previous_filename": "a.rs", "additions": 0, "deletions": 0 },
        { "filename": "d.rs", "status": "renamed", "additions": 0, "deletions": 0 }
    ]);
    let commit = |files: Value| {
        json!({
            "sha": sha,
            "commit": { "message": "Fix cart (#7)\n\nbody" },
            "parents": [{ "sha": parent }],
            "files": files
        })
    };
    let commit_path = format!("api repos/acme/demo/commits/{sha}");
    let fake = FakeGh::new(
        "revert-gh-reads",
        &[
            (
                "api repos/acme/demo/pulls/7",
                json!({
                    "number": 7, "title": "Fix cart", "body": null,
                    "base": { "ref": "release/1.0" }, "changed_files": 102, "commits": 1
                }),
            ),
            (
                "api repos/acme/demo/pulls/7/files?per_page=100&page=1",
                Value::Array(first_page),
            ),
            (
                "api repos/acme/demo/pulls/7/files?per_page=100&page=2",
                second_page,
            ),
            (
                "api repos/acme/demo/pulls/7/commits?per_page=100&page=1",
                json!([{ "commit": { "message": "feat: cart\n\nwhy" } }]),
            ),
            (&commit_path, commit(json!([]))),
            (
                &format!("{commit_path}?per_page=100&page=1"),
                commit(json!([file_row("src/app.rs")])),
            ),
            (
                &format!("{commit_path}?per_page=100&page=2"),
                commit(json!([file_row("src/app.rs")])),
            ),
            (
                "api repos/acme/demo/git/ref/heads/release/1.0%23a",
                json!({ "object": { "sha": parent } }),
            ),
            (
                &format!("api repos/acme/demo/git/trees/{sha}?recursive=1"),
                json!({
                    "truncated": false,
                    "tree": [
                        { "path": "src", "mode": "040000", "type": "tree", "sha": "t1" },
                        { "path": "src/app.rs", "mode": "100644", "type": "blob", "sha": "b1" },
                        { "path": "vendor/lib", "mode": "160000", "type": "commit", "sha": "c1" }
                    ]
                }),
            ),
        ],
    );
    let (port, repo) = (fake.gh.reverts(), &fake.repo);
    let pull = port.pull_request(repo, 7).await.expect("pull request");
    assert_eq!(
        pull,
        PullRequest {
            title: "Fix cart".to_string(),
            body: String::new(),
            base_branch: "release/1.0".to_string(),
            changed_files: 102,
            commits: 1,
        }
    );
    let files = port.pull_request_files(repo, 7).await.expect("files");
    assert_eq!(files.len(), 102);
    assert_eq!(files[0], changed("src/0.rs"));
    let renamed = PreviousPath::Renamed("a.rs".to_string());
    assert_eq!(files[100].previous_path, renamed);
    assert_eq!(files[101].previous_path, PreviousPath::Unread);
    assert_eq!(
        port.pull_request_messages(repo, 7).await.expect("messages"),
        vec!["feat: cart\n\nwhy".to_string()]
    );
    let read = port.commit(repo, &sha).await.expect("commit");
    assert_eq!(read.message, "Fix cart (#7)\n\nbody");
    assert_eq!(read.parents, vec![parent.clone()]);
    assert_eq!(
        port.commit_files(repo, &sha).await.expect("commit files"),
        vec![changed("src/app.rs")]
    );
    assert_eq!(
        port.branch_tip(repo, "release/1.0#a").await.expect("tip"),
        parent
    );
    let listing = port.tree(repo, &sha).await.expect("tree");
    assert!(!listing.truncated);
    let paths: Vec<&String> = listing.files.keys().collect();
    assert_eq!(paths, ["src/app.rs", "vendor/lib"]);
    assert_eq!(listing.files["vendor/lib"].mode, "160000");
    let log = fake.log();
    assert_eq!(log.lines().count(), 9);
    assert!(log.lines().all(|line| line.starts_with("[api][repos/")));
}

#[tokio::test]
async fn regression_revert_gh_search_reads_down_to_the_original_pull_request() {
    let row = |number: u64, body: &str| {
        let url = format!("https://github.com/acme/demo/pull/{number}");
        json!({ "number": number, "body": body, "html_url": url })
    };
    let ours = format!("Reverts acme/demo#7\r\n\r\n{}\r\n", marker(7));
    let mut first: Vec<Value> = (201..=300).rev().map(|n| row(n, "other")).collect();
    first[10] = row(290, &ours);
    let mut second: Vec<Value> = (101..=200).rev().map(|n| row(n, "other")).collect();
    second[99] = row(101, &ours);
    let list = "api repos/acme/demo/pulls?state=all&sort=created&direction=desc&per_page=100&page=";
    let (page_1, page_2, page_3) = (format!("{list}1"), format!("{list}2"), format!("{list}3"));
    let fake = FakeGh::new(
        "revert-gh-search",
        &[
            (&page_1, Value::Array(first)),
            (&page_2, Value::Array(second)),
        ],
    );
    let port = fake.gh.reverts();
    let link = |number: u64| PrLink {
        number,
        url: format!("https://github.com/acme/demo/pull/{number}"),
    };
    let found = port.find_by_marker(&fake.repo, &marker(7), 101).await;
    assert_eq!(found.expect("found"), Some(link(290)));
    let found = port.find_by_marker(&fake.repo, &marker(8), 150).await;
    assert_eq!(found.expect("read to the end"), None);
    port.find_by_marker(&fake.repo, &marker(7), 7)
        .await
        .expect_err("the third page was not read");
    drop(fake);

    let older = json!([row(100, "other"), row(8, &ours), row(6, "other")]);
    let fake = FakeGh::new(
        "revert-gh-search-end",
        &[
            (&page_1, Value::Array(vec![row(9, "x"); 100])),
            (&page_2, older),
            (&page_3, json!([])),
        ],
    );
    let found = fake
        .gh
        .reverts()
        .find_by_marker(&fake.repo, &marker(7), 7)
        .await;
    assert_eq!(found.expect("found"), Some(link(8)));
    assert_eq!(fake.log().lines().count(), 2);
}

#[tokio::test]
async fn regression_revert_gh_creates_only_a_draft_with_the_agreed_arguments() {
    let draft = DraftRevert {
        pr: 7,
        title: "Revert \"Fix cart\"".to_string(),
        body: format!("Reverts acme/demo#7\n\n{}", marker(7)),
    };
    let created = "  'pr revert '*) echo 'https://github.com/acme/demo/pull/12' ;;\n";
    let fake = FakeGh::with_cases(unique_temp_dir("revert-gh-create"), created);
    let link = fake
        .gh
        .reverts()
        .create_draft_revert(&fake.repo, &draft)
        .await
        .expect("created");
    assert_eq!(link.number, 12);
    let expected = format!(
        "[pr][revert][7][--repo][acme/demo][--draft][--title][{}][--body][{}]\n",
        draft.title, draft.body
    );
    assert_eq!(fake.log(), expected);

    let elsewhere = "  'pr revert '*) echo 'https://github.com/other/demo/pull/12' ;;\n";
    let silent = "  'pr revert '*) exit 0 ;;\n";
    let old = "  'pr revert '*) echo 'unknown command \"revert\" for \"gh pr\"' >&2; exit 1 ;;\n";
    for (label, cases) in [("elsewhere", elsewhere), ("silent", silent), ("old", old)] {
        let fake = FakeGh::with_cases(unique_temp_dir(&format!("revert-gh-{label}")), cases);
        let err = fake
            .gh
            .reverts()
            .create_draft_revert(&fake.repo, &draft)
            .await
            .expect_err(label);
        assert_eq!(
            matches!(err, PortError::CommandFailed { .. }),
            label == "old",
            "{err}"
        );
    }
}
