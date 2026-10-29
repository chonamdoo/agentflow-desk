//! Strict declaration loader (PR 6, af-decl): `yaml::load` and every schema
//! above it on arbitrary bytes. Oracles: no panic; the loader is
//! deterministic; a document the YAML loader accepts round-trips through the
//! JSON loader (JSON is the YAML 1.2 subset `load_json` reads) to the same
//! value.
#![no_main]

use af_decl::schema::Cx;
use af_decl::{profile, skills, stacks, staging, team, yaml};
use libfuzzer_sys::fuzz_target;

/// Serialise `value` as JSON with every non-ASCII character escaped, so the
/// text stays within the loader's c-printable set whatever the strings hold
/// (an escaped character is a valid YAML/JSON string either way).
fn ascii_json(value: &serde_json::Value) -> String {
    let text = serde_json::to_string(value).expect("a JSON value serialises");
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut units = [0u16; 2];
            for unit in c.encode_utf16(&mut units) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    out
}

fuzz_target!(|data: &[u8]| {
    let Some((&selector, body)) = data.split_first() else {
        return;
    };
    let first = yaml::load(body, "f.yaml", 0);
    let again = yaml::load(body, "f.yaml", 0);
    assert_eq!(first, again, "the loader is not deterministic");

    if let Ok(node) = &first {
        let json = node.to_json();
        let text = ascii_json(&json);
        match yaml::load_json(text.as_bytes(), "f.json", 0) {
            Ok(back) => assert_eq!(
                back.to_json(),
                json,
                "YAML → JSON → loader changed the value"
            ),
            Err(e) => panic!("the JSON form of an accepted document is refused: {e}\n{text}"),
        }

        let mut cx = Cx::new();
        cx.add("f.yaml");
        match selector % 6 {
            0 => {
                let _ = profile::validate(&cx, node, None);
                let _ = profile::validate_override(&cx, node, "python");
            }
            1 => {
                let _ = team::validate(&cx, node).map(|t| team::report(&t));
            }
            2 => {
                if let Ok(local) = stacks::local(&cx, node) {
                    let _ = local.to_json();
                    let _ = stacks::merge(&cx, &[], &local);
                }
                let _ = stacks::stack_list(&cx, node, "stacks");
            }
            3 => {
                let _ = skills::local(&cx, node);
                let _ = skills::manifest(&cx, node);
                let _ = skills::overlay(&cx, node, "skills");
            }
            4 => {
                let _ = staging::validate(&cx, staging::Kind::Skills, node);
                let _ = staging::validate(&cx, staging::Kind::Stacks, node);
            }
            _ => {
                let mut merged = node.clone();
                merged.src = 0;
                profile::merge(&mut merged, node);
                let _ = profile::validate(&cx, &merged, None);
            }
        }
    }

    // The staging JSON reader and `resolve` (base + local override) on the
    // same bytes.
    let _ = staging::parse(staging::Kind::Stacks, body, "stacks.json");
    if selector & 0x80 != 0 {
        let src = |label: &str| profile::Source {
            label: label.to_owned(),
            bytes: body.to_vec(),
        };
        let _ = profile::resolve(
            "python",
            Some(profile::Source {
                label: "python.yaml".into(),
                bytes: include_bytes!("../../assets/profiles/python.yaml").to_vec(),
            }),
            None,
            Some(src("python.local.yaml")),
            None,
        );
        let _ = profile::resolve("python", None, Some(src("python.yaml")), None, None);
    }
});
