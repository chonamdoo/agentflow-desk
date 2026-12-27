use desk_protocol::DeskConfig;

use super::*;

fn local(port: u16, token: char, identity: Option<&str>) -> Arc<str> {
    let url = format!("http://127.0.0.1:{port}");
    let config = DeskConfig::new(&url, token.to_string().repeat(64)).expect("local address");
    let mode = ConnectionMode::Local {
        is_standalone: false,
        identity: identity.map(Arc::from),
    };
    inbox_server_of(&DeskClient::new(config).expect("client"), &mode)
}

fn remote(port: u16, instance: &str) -> Arc<str> {
    let url = format!("http://127.0.0.1:{port}");
    let config = DeskConfig::new_remote_attach(&url, "af_attach=one".to_string(), url.clone())
        .expect("forwarded address");
    let mode = ConnectionMode::Remote {
        destination: "me@example".to_string(),
        instance_id: instance.to_string(),
        local_port: port,
    };
    inbox_server_of(&DeskClient::new(config).expect("client"), &mode)
}

#[test]
fn a_local_server_is_the_same_one_after_it_restarts() {
    let before = local(4317, 'a', Some("local-instance:one"));
    assert_eq!(before, local(4317, 'a', None));
    assert_eq!(before, local(50123, 'a', Some("local-instance:one")));
    assert_ne!(before, local(4317, 'b', Some("local-instance:one")));
}

#[test]
fn a_remote_server_is_told_apart_by_where_it_runs() {
    let before = remote(3001, "one");
    assert_eq!(before, remote(3002, "one"));
    assert_ne!(before, remote(3001, "two"));
    assert_ne!(before, local(3001, 'a', None));
}
