//! HostEvent normalization (PR 3, af-host) on arbitrary payload bytes for
//! every 1a adapter. Oracles: no panic; every input is an event (never
//! `None` for a 1a host); normalization is deterministic; attribution never
//! panics whatever the registered host.
#![no_main]

use af_host::{ADAPTERS_1A, KNOWN_HOSTS, event, input};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = input::replace_lone_surrogates(data);
    let _ = input::parse_object(data);
    for host in ADAPTERS_1A {
        let ev = event::normalize(host, data).expect("a 1a adapter always yields an event");
        assert_eq!(
            Some(&ev),
            event::normalize(host, data).as_ref(),
            "not deterministic"
        );
        for registered in [None, Some(host)].into_iter().chain(KNOWN_HOSTS.map(Some)) {
            let mut copy = ev.clone();
            event::attribute(&mut copy, host, registered);
        }
    }
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = event::output_lines(text);
        let _ = event::failure_exit_code(text);
        let _ = af_host::time::parse_rfc3339(text);
    }
});
