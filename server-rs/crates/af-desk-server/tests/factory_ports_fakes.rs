use std::sync::Arc;

use af_desk_server::factory::ports::{
    AfPort, FactoryClock, FakeAf, FakeClock, FakeGithub, FakeInbox, GithubPort, InboxPort,
    ProjectRef,
};

#[tokio::test]
async fn integration_tests_can_wire_factory_port_fakes_via_test_support() {
    let gh: Arc<dyn GithubPort> = Arc::new(FakeGithub::new("integration-user"));
    let af: Arc<dyn AfPort> = Arc::new(FakeAf::new());
    let clock: Arc<dyn FactoryClock> = Arc::new(FakeClock::new(1_764_892_800));
    let inbox: Arc<dyn InboxPort> = Arc::new(FakeInbox::new());

    assert_eq!(gh.viewer_login().await.expect("gh"), "integration-user");
    let project = ProjectRef::new("proj-int", "/nonexistent");
    assert!(af.board(&project).await.expect("af").runs.is_empty());
    assert_eq!(clock.now(), 1_764_892_800);
    assert_eq!(
        inbox.open_kind("proj-int", "item-1").await.expect("inbox"),
        None
    );
}
