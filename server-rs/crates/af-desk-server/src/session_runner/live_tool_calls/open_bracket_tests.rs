use af_redact::{RedactedText, redacted_marker};

use super::redact_text;
use crate::session_runner::known_secrets::KnownSecrets;

const SEED: u64 = 0x2963_2875_0dd5_eed5;
const CASES: usize = 1_500;
const TAIL_CHARS: usize = 10;
const WORD_LETTERS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const LEADS: [&str; 18] = [
    "",
    "",
    "see ",
    "ok\\n",
    "col\\t",
    "cr\\r",
    "bs\\b",
    "ff\\f",
    "sl\\/",
    "bk\\\\",
    "q\\\" ",
    "u\\u00e9 ",
    "pair\\ud83d\\ude00 ",
    "open{ ",
    "open[ ",
    "close}] ",
    "q\\\"{\\\" ",
    "a}\\\": ",
];
const PREFIXES: [&str; 10] = [
    "",
    "say: ",
    "x \" ",
    "> ",
    "note \"quoted\" then ",
    "odd \" mark\n",
    "C:\\\\tmp ",
    "fn f() { ",
    "log = ",
    "top\n",
];
const FILLERS: [&str; 8] = [
    "\"n\": 1",
    "\"ok\": true",
    "\"s\": \"x[0] {y}\"",
    "\"t\": \"a}\\\": \"",
    "\"u\": \"[\"",
    "\"p\": \"C:\\\\dir\"",
    "\"v\": \"line\\n\"",
    "\"w\": \"}]\"",
];
const WRAPPERS: [(&str, &str); 5] = [
    ("{\"a\":", "}"),
    ("[", "]"),
    ("{\"b}\":", "}"),
    ("{\"c[\":", "}"),
    ("{\"d{\\\"\":", "}"),
];

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides as u64) as usize
    }

    fn pick(&mut self, choices: &[&'static str]) -> &'static str {
        choices[self.roll(choices.len())]
    }

    fn word(&mut self, chars: usize) -> String {
        (0..chars)
            .map(|_| char::from(WORD_LETTERS[self.roll(WORD_LETTERS.len())]))
            .collect()
    }
}

struct Planted {
    key: &'static str,
    value: String,
    body: String,
    known: bool,
    tail: String,
}

fn token_prefix() -> String {
    ["gh", "p_"].concat()
}

fn plant(dice: &mut Dice) -> Planted {
    let tail = dice.word(TAIL_CHARS);
    let lead = dice.pick(&LEADS);
    let password = format!("Pw7{tail}");
    let (key, value, body, known) = match dice.roll(7) {
        0 => {
            let value = format!("violet-harbor-{tail}");
            let body = format!("{lead}{value}");
            ("note", value, body, true)
        }
        1 => {
            let mark = dice.pick(&["/", "\"", "\\"]);
            let value = format!("violet{mark}harbor{mark}{tail}");
            let mut written = value.replace('\\', "\\\\").replace('"', "\\\"");
            if dice.roll(2) == 0 {
                written = written.replace('/', "\\/");
            }
            ("note", value, format!("{lead}{written}"), true)
        }
        2 => {
            let value = format!("{}{}{tail}", token_prefix(), dice.word(26));
            let head = dice.pick(&["g", "g", "g", "\\u0067"]);
            let body = format!("{lead}{head}{}", &value[1..]);
            ("msg", value, body, false)
        }
        3 => {
            let value = format!("{}{{{}{tail}", dice.word(3), dice.word(8));
            let gap = dice.pick(&[" ", "\\t", "\\u0020"]);
            let body = format!("{lead}Bearer{gap}{value}");
            ("h", value, body, false)
        }
        4 => {
            let body = format!("{lead}{password}");
            ("password", password, body, false)
        }
        5 => {
            let name = dice.pick(&["password=", "note password: "]);
            let body = format!("{lead}{name}{password}");
            ("log", password, body, false)
        }
        _ => {
            let body = format!("{lead}machine api.invalid\\nlogin alice\\npassword {password}");
            ("netrc", password, body, false)
        }
    };
    Planted {
        key,
        value,
        body,
        known,
        tail,
    }
}

fn closed_text(dice: &mut Dice, planted: &Planted) -> String {
    let (newline, comma) = if dice.roll(2) == 0 {
        ("\n", ",\n")
    } else {
        ("", ", ")
    };
    let mut key = planted.key;
    let mut literal = format!("\"{}\"", planted.body);
    if dice.roll(4) == 0 {
        let inner = format!("{{\"{key}\":{literal}}}");
        literal = format!("\"{}\"", inner.replace('\\', "\\\\").replace('"', "\\\""));
        key = "wrapped";
    }
    let member = match dice.roll(3) {
        0 => format!("\"{key}\": {literal}"),
        1 => format!("\"{key}\": [1,{newline}{literal}]"),
        _ => format!("\"outer\": {{{newline}\"{key}\": {literal}}}"),
    };
    let before = dice.pick(&FILLERS);
    let after = dice.pick(&FILLERS);
    let mut json = format!("{{{newline}{before}{comma}{member}{comma}{after}{newline}}}");
    let layers = if dice.roll(8) == 0 {
        dice.roll(70)
    } else {
        dice.roll(5)
    };
    for _ in 0..layers {
        let (open, close) = WRAPPERS[dice.roll(WRAPPERS.len())];
        json = format!("{open}{newline}{json}{newline}{close}");
    }
    format!("{}{json}", dice.pick(&PREFIXES))
}

fn goes_through_the_exception(known: &KnownSecrets, text: &str, shown: &str) -> bool {
    let seen = known.hide(text);
    let whole = redacted_marker(&seen);
    shown != whole && RedactedText::redact(&seen).as_str() == whole
}

#[test]
fn what_a_closed_json_hides_stays_hidden_when_it_is_cut_open() {
    let mut dice = Dice(SEED);
    let (mut hidden_when_closed, mut shown_in_part_when_cut) = (0_usize, 0_usize);
    for case in 0..CASES {
        let planted = plant(&mut dice);
        let text = closed_text(&mut dice, &planted);
        let known = if planted.known {
            KnownSecrets::holding(&[&planted.value])
        } else {
            KnownSecrets::default()
        };
        if redact_text(&known, &text).contains(&planted.tail) {
            continue;
        }
        hidden_when_closed += 1;
        let after_secret = text.find(&planted.tail).expect("planted secret") + TAIL_CHARS;
        let cut = &text[..after_secret + dice.roll(text.len() - after_secret)];
        let shown = redact_text(&known, cut);
        assert!(
            !shown.contains(&planted.tail) && !shown.contains(&planted.value),
            "seed {SEED:#x} case {case}\nclosed: {text:?}\ncut: {cut:?}\nshown: {shown:?}"
        );
        if goes_through_the_exception(&known, cut, &shown) {
            shown_in_part_when_cut += 1;
        }
    }
    assert!(
        hidden_when_closed > 0 && shown_in_part_when_cut > 0,
        "hidden when closed {hidden_when_closed}, shown in part when cut {shown_in_part_when_cut}"
    );
}

#[test]
fn inputs_from_the_reviews_keep_their_secret() {
    let token = [
        token_prefix().as_str(),
        "A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8",
    ]
    .concat();
    let none = KnownSecrets::default();
    let lantern = KnownSecrets::holding(&["violet-harbor-lantern"]);
    let slashed = KnownSecrets::holding(&["violet/harbor/lantern"]);
    for (known, text, secret) in [
        (
            &none,
            format!(r#"{{"body":"see\n{token}","next":{{"#),
            token.as_str(),
        ),
        (
            &none,
            r#"{"log":"ok\npassword: violet-harbor-one","next":{"#.to_string(),
            "violet-harbor-one",
        ),
        (
            &none,
            r#"{"log":"ok\napi_key=violet-harbor-one","next":{"#.to_string(),
            "violet-harbor-one",
        ),
        (
            &none,
            r#"{"msg":"Bearer\tmy_super_secret_token_12345","next":{"#.to_string(),
            "my_super_secret_token_12345",
        ),
        (
            &none,
            r#"{"netrc":"machine api.example.com\nlogin alice\npassword my_plain_netrc_pass","next":{"#
                .to_string(),
            "my_plain_netrc_pass",
        ),
        (
            &lantern,
            r#"{"a":"violet-har\nbor-lantern","b":{"#.to_string(),
            "bor-lantern",
        ),
        (
            &none,
            r#"{"a":"Bearer abc{defghijk","b":{"#.to_string(),
            "defghijk",
        ),
        (
            &none,
            r#"{"a":"Bearer\u0020abc{defghijk","b":{"#.to_string(),
            "defghijk",
        ),
        (
            &slashed,
            r#"{"note":"violet\/harbor\/lantern"}"#.to_string(),
            "lantern",
        ),
    ] {
        let shown = redact_text(known, &text);
        assert!(!shown.contains(secret), "{text:?} -> {shown:?}");
    }
}

#[test]
fn deep_nesting_is_hidden_whole_whatever_the_quotes_before_it() {
    for (lead, layer) in [
        ("", r#"{"a}":"#),
        (r#"x " "#, r#"{"a}":"#),
        (r#"x " "#, r#"{"a":"#),
        (r#"x " "#, r#"{"a\"}":"#),
    ] {
        let text = format!("{lead}{}", layer.repeat(70));
        let shown = redact_text(&KnownSecrets::default(), &text);
        assert!(shown == redacted_marker(&text), "{lead}{layer}: {shown}");
    }
}

#[test]
fn only_the_line_holding_a_backslash_is_hidden() {
    let text = "{\n  \"before\": \"kept\",\n  \"line\": \"a\\n\",\n  \"after\": {\n";
    assert_eq!(
        redact_text(&KnownSecrets::default(), text),
        format!(
            "{{\n  \"before\": \"kept\",\n{}\n  \"after\": {{\n",
            redacted_marker("  \"line\": \"a\\n\",")
        )
    );
}
