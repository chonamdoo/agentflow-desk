//! The common secret check (af-core `secret`; design §5·§13(d), G-P7) on
//! arbitrary argv and free strings. Oracles: no panic; a redacted argv
//! always passes the writer's re-check (`argv_secret` is `None`), so the
//! spool's redaction never makes `seal_next` refuse an `evidence.command`;
//! an argv reported unchanged is returned as is.
#![no_main]

use af_core::secret;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|argv: Vec<String>| {
    for word in &argv {
        let _ = secret::secret_shaped(word);
    }
    let _ = secret::secret_shaped(&argv.join(" "));
    let (out, changed) = secret::redact_argv(&argv);
    assert_eq!(out.len(), argv.len(), "redaction changed the argv length");
    if !changed {
        assert_eq!(out, argv, "an unchanged argv was rewritten");
    }
    assert_eq!(
        secret::argv_secret(&out),
        None,
        "the redacted argv {out:?} (from {argv:?}) is still secret-shaped"
    );
});
