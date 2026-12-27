use std::collections::{BTreeSet, HashMap};

use af_protocol::a2ui_express::{
    A2UiCardResolution, A2UiCompileOptions, A2UiFallbackKind, A2UiReplayMode,
    resolve_a2ui_express_card, resolve_a2ui_wire_card,
};
use serde_json::{Value, json};

use super::*;
use crate::a2ui::extract_a2ui_surface;
use crate::genui::GenUiBlock;
use crate::inline_genui::InlineGenUiBlock;

const GOLDEN: &str = include_str!("../../../../../design/fixtures/a2ui_v1_composable_golden.json");

fn golden() -> Value {
    serde_json::from_str(GOLDEN).expect("golden fixture")
}

fn cards<'a>(golden: &'a Value, key: &str, count: usize) -> &'a Vec<Value> {
    let list = golden[key].as_array().expect(key);
    assert_eq!(list.len(), count, "{key}");
    list
}

fn stored_entry(resolution: A2UiCardResolution) -> Value {
    match (resolution.kind, resolution.surface, resolution.fallback) {
        (A2UiFallbackKind::Rendered, Some(surface), _) => {
            let doc = json!({
                "version": surface.version,
                "surfaceId": surface.surface_id,
                "catalogId": surface.catalog_id,
                "root": surface.root,
                "components": surface.components,
                "dataModel": surface.data_model,
            });
            json!({ "fenceIndex": 0, "a2ui": doc, "block": doc })
        }
        (_, _, Some(fallback)) => {
            let wire = serde_json::to_value(&fallback).expect("fallback");
            json!({
                "fenceIndex": 0,
                "fallback": wire,
                "block": {
                    "kind": "fallback",
                    "fallback": wire,
                    "fallbackText": fallback.text,
                    "text": fallback.text,
                    "rejectionCode": fallback.rejection_code,
                    "actionsDropped": fallback.actions_dropped,
                    "allowComposerReply": fallback.allow_composer_reply,
                },
            })
        }
        other => panic!("server never stores {other:?}"),
    }
}

fn stored_block(entry: &Value) -> GenUiBlock {
    serde_json::from_value::<InlineGenUiBlock>(entry.clone())
        .expect("entry")
        .to_genui_block("item:a2ui:0")
        .expect("block")
}

fn express_block(source: &str) -> GenUiBlock {
    let options = A2UiCompileOptions::for_untrusted_model("item:a2ui:0");
    stored_block(&stored_entry(resolve_a2ui_express_card(source, &options)))
}

fn wire_block(messages: &Value) -> GenUiBlock {
    serde_json::from_value(json!({
        "blockId": "bot-card",
        "botId": "bot-1",
        "status": "open",
        "content": { "a2ui": messages },
    }))
    .expect("bot block")
}

fn composed(block: &GenUiBlock) -> &A2UiComposedCard {
    match &block.card {
        Some(A2UiCardView::Composed(card)) => card,
        other => panic!(
            "expected a composed card, got {other:?} for {:?}",
            block.kind
        ),
    }
}

fn node<'a>(card: &'a A2UiComposedCard, component: &str, at: usize) -> &'a A2UiComponentNode {
    card.surface()
        .components
        .iter()
        .filter(|node| node.component == component)
        .nth(at)
        .expect(component)
}

fn draft(card: &A2UiComposedCard, component: &str, at: usize, value: &str) -> (String, String) {
    let key = A2UiComposedCard::draft_key(node(card, component, at));
    (key.to_string(), value.to_string())
}

#[test]
fn golden_thirty_composable_cards_keep_every_component_and_word() {
    let golden = golden();
    let mut covered = BTreeSet::new();
    for case in cards(&golden, "composableCards", 30) {
        let id = case["id"].as_str().expect("id");
        let block = express_block(case["express"].as_str().expect("express"));
        assert!(block.is_policy_allowed() && !block.is_refused(), "{id}");
        let doc = block.content.as_ref().expect("content");
        let surface = extract_a2ui_surface(doc).expect("surface");
        for wanted in case["components"].as_array().expect("components") {
            let wanted = wanted.as_str().expect("component");
            assert!(
                surface.components.iter().any(|n| n.component == wanted),
                "{id} lost {wanted}"
            );
            covered.insert(wanted.to_string());
        }
        match &block.card {
            Some(A2UiCardView::Composed(card)) => {
                let paged: usize = card
                    .pages()
                    .iter()
                    .flatten()
                    .map(|top| card.descendants(top).len())
                    .sum();
                let frames = surface
                    .components
                    .iter()
                    .filter(|n| matches!(n.component.as_str(), "Card" | "Column"))
                    .count();
                assert!(paged + frames >= surface.components.len(), "{id}");
            }
            None => {
                let shown = serde_json::to_string(&(
                    &block.title,
                    &block.subtitle,
                    &block.submit_label,
                    &block.payload,
                ))
                .expect("shown");
                let drafts = HashMap::new();
                let card = A2UiComposedCard { surface };
                let state = card.state(&drafts);
                for text in card
                    .surface()
                    .components
                    .iter()
                    .flat_map(|n| [state.prop_text(n, "text"), state.prop_text(n, "label")])
                {
                    let quoted = serde_json::to_string(&text).expect("text");
                    assert!(
                        shown.contains(quoted.trim_matches('"')),
                        "{id} drops {text} from {shown}"
                    );
                }
            }
            other => panic!("{id} degraded to {other:?}"),
        }
    }
    let core: BTreeSet<String> = golden["coreComponents"]
        .as_array()
        .expect("core")
        .iter()
        .map(|name| name.as_str().expect("name").to_string())
        .collect();
    assert_eq!(core.len(), 17);
    assert_eq!(covered, core);
}

#[test]
fn golden_refused_cards_show_only_the_refusal_line() {
    let golden = golden();
    assert_eq!(golden["refusalMessage"], A2UI_REFUSAL_LINE);
    let express = cards(&golden, "refusedCards", 60).iter().map(|case| {
        let source = case["express"].as_str().expect("express");
        assert!(is_refused_a2ui_source(source), "{}", case["id"]);
        (case, express_block(source))
    });
    let wire = cards(&golden, "wireRefusedCards", 5)
        .iter()
        .map(|case| (case, wire_block(&case["messages"])));
    for (case, block) in express.chain(wire) {
        assert_eq!(block.card, Some(A2UiCardView::Refused), "{}", case["id"]);
        assert!(block.is_refused() && !block.is_policy_allowed());
        assert_eq!(block.fallback_text(), A2UI_REFUSAL_LINE);
        assert_eq!(block.title, "");
    }
}

#[test]
fn golden_unknown_and_malformed_cards_keep_their_words_without_actions() {
    let golden = golden();
    let express = cards(&golden, "unknownComponentCards", 8)
        .iter()
        .chain(cards(&golden, "malformedCards", 9))
        .map(|case| {
            (
                case,
                express_block(case["express"].as_str().expect("express")),
            )
        });
    let wire = cards(&golden, "wireUnknownCards", 2)
        .iter()
        .map(|case| (case, wire_block(&case["messages"])));
    for (case, block) in express.chain(wire) {
        let Some(A2UiCardView::TextOnly(text)) = &block.card else {
            panic!("{} became {:?}", case["id"], block.card);
        };
        let expected = &case["expected"];
        let all = expected["textContainsAll"].as_array().cloned();
        let wanted = all.unwrap_or_else(|| vec![expected["textContains"].clone()]);
        for word in wanted {
            let word = word.as_str().expect("word");
            assert!(text.contains(word), "{} lost {word}: {text}", case["id"]);
        }
        assert!(!block.is_refused() && !block.is_policy_allowed());
    }
}

#[test]
fn golden_button_labels_follow_the_two_tier_rule() {
    for check in cards(&golden(), "buttonLabelChecks", 45) {
        let label = check["label"].as_str().expect("label");
        assert_eq!(
            is_forbidden_submit_label(label),
            check["blocked"],
            "{label}"
        );
    }
}

#[test]
fn golden_legacy_records_keep_their_fixed_layout() {
    for case in cards(&golden(), "legacyCards", 6) {
        let block = stored_block(&json!({ "fenceIndex": 0, "block": case["record"] }));
        assert_eq!(block.kind.as_str(), case["kind"], "{}", case["id"]);
        assert!(
            block.card.is_none() && block.is_policy_allowed(),
            "{}",
            case["id"]
        );
    }
}

#[test]
fn kitchen_sink_card_pages_keep_answers_and_send_once_from_the_last_page() {
    let golden = golden();
    let source = golden["composableCards"][29]["express"]
        .as_str()
        .expect("express");
    let block = express_block(source);
    let card = composed(&block);
    let pages = card.pages();
    assert_eq!(pages.len(), 2);
    let on_page = |page: &[&A2UiComponentNode]| {
        page.iter()
            .flat_map(|top| card.descendants(top))
            .filter(|n| is_input(&n.component) || n.component == "Button")
            .map(|n| n.component.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        on_page(&pages[0]),
        ["TextField", "CheckBox", "Slider", "ChoicePicker"]
    );
    assert_eq!(on_page(&pages[1]), ["DateTimeInput", "Button"]);

    let empty = HashMap::new();
    let first = card.state(&empty);
    let fold = first.fold(&pages[0]).expect("long introduction folds");
    assert_eq!(fold.summary, "그림 1개, 영상 1개, 음성 1개와 설명 보기");
    assert_eq!(fold.head, 1);
    assert!(first.fold(&pages[1]).is_none());

    let slider = first.slide(node(card, "Slider", 0), -2.0);
    assert_eq!(slider, "60");
    let drafts = HashMap::from([
        draft(card, "TextField", 0, "급함"),
        draft(card, "CheckBox", 0, "false"),
        draft(card, "Slider", 0, &slider),
        draft(card, "ChoicePicker", 0, "app"),
        draft(card, "DateTimeInput", 0, "2027-01-02"),
    ]);
    let reply = card
        .state(&drafts)
        .reply(node(card, "Button", 0))
        .expect("reply");
    for line in [
        "메모: 급함",
        "포함: 아니요",
        "비중: 60",
        "앱",
        "일자: 2027-01-02",
    ] {
        assert!(
            reply.text.lines().any(|l| l.ends_with(line)),
            "{line}: {}",
            reply.text
        );
    }
    assert_eq!(reply.values["note"], "급함");
    assert_eq!(reply.values["ok"], "false");
    assert_eq!(reply.values["rate"], "60");
    assert_eq!(reply.values["target"], "app");
}

#[test]
fn two_pickers_split_pages_and_required_answers_block_sending() {
    let block = express_block(
        r#"<a2ui>
$/os = ""
$/sizes = ["s"]
$/note = ""
root = Card(Column([Text("대상 고르기", "h2"), ChoicePicker([{ id: "a", label: "안드로이드" }, { id: "i", label: "아이폰" }], $/os, label="플랫폼", required=true), ChoicePicker([{ id: "s", label: "작게" }, { id: "l", label: "크게" }], $/sizes, label="크기", variant="multipleSelection"), TextField("승인 사유", $/note), Button(Text("보내기"), action=Event("card.reply")), Button(Text("나중에"), action=Event("card.reply"))]))
</a2ui>"#,
    );
    let card = composed(&block);
    assert_eq!(card.pages().len(), 2);
    let send = node(card, "Button", 0);
    let empty = HashMap::new();
    let state = card.state(&empty);
    assert_eq!(
        state.input_errors(node(card, "ChoicePicker", 0)),
        [REQUIRED_MESSAGE]
    );
    assert!(!state.button(send).enabled && state.reply(send).is_none());

    let both = state.pick(node(card, "ChoicePicker", 1), "l");
    let drafts = HashMap::from([
        draft(card, "ChoicePicker", 0, "a"),
        draft(card, "ChoicePicker", 1, &both),
    ]);
    let state = card.state(&drafts);
    let reply = state.reply(send).expect("reply");
    assert_eq!(
        reply.text,
        "대상 고르기\n플랫폼: 안드로이드\n크기: 작게, 크게\n보내기"
    );
    assert_eq!(reply.values["os"], "a");
    assert_eq!(state.pick(node(card, "ChoicePicker", 1), "s"), r#"["l"]"#);
}

#[test]
fn values_typed_into_a_bound_label_cannot_forge_an_approval_button() {
    let block = express_block(
        r#"<a2ui>
$/word = "계속"
$/rate = 1
root = Card(Column([TextField("버튼 이름", $/word), Slider($/rate, 0, 5, 1, "정도"), Button(Text($/word), action=Event("card.reply"))]))
</a2ui>"#,
    );
    let card = composed(&block);
    let drafts = HashMap::from([draft(card, "TextField", 0, "승인")]);
    assert!(!card.state(&HashMap::new()).is_refused());
    let state = card.state(&drafts);
    assert!(state.is_refused() && state.reply(node(card, "Button", 0)).is_none());
}

#[test]
fn a_provider_nobody_knows_gets_the_same_cards() {
    let golden = golden();
    for key in [
        "composableCards",
        "refusedCards",
        "unknownComponentCards",
        "malformedCards",
    ] {
        for case in golden[key].as_array().expect(key) {
            let options = A2UiCompileOptions::for_untrusted_model("item:a2ui:0");
            let source = case["express"].as_str().expect("express");
            let entry = stored_entry(resolve_a2ui_express_card(source, &options));
            let mut tagged = entry.clone();
            tagged["provider"] = json!("never-seen-provider");
            tagged["model"] = json!("never-seen-model");
            let (plain, tagged) = (stored_block(&entry), stored_block(&tagged));
            assert_eq!(
                (plain.kind, plain.card),
                (tagged.kind, tagged.card),
                "{}",
                case["id"]
            );
        }
    }
}

#[test]
fn server_and_desktop_agree_on_split_wire_messages() {
    let messages = json!([
        { "version": "1.0", "createSurface": { "surfaceId": "s", "catalogId": "agentflow.a2ui.v1", "root": "root" } },
        { "version": "1.0", "updateComponents": { "surfaceId": "s", "components": [
            { "id": "root", "component": "Column", "children": ["t", "p"] },
            { "id": "t", "component": "Text", "text": { "@path": "/title" } },
            { "id": "p", "component": "ProgressBar", "label": "진행", "value": 0.5 },
        ] } },
        { "version": "1.0", "updateDataModel": { "surfaceId": "s", "path": "/title", "value": "나눠 온 카드" } },
    ]);
    let options = A2UiCompileOptions::for_untrusted_model("s");
    let list = messages.as_array().expect("messages");
    let server = resolve_a2ui_wire_card(list, &options, A2UiReplayMode::Live);
    assert_eq!(server.kind, A2UiFallbackKind::Rendered);
    let block = wire_block(&messages);
    let card = composed(&block);
    let drafts = HashMap::new();
    assert_eq!(card.state(&drafts).title().as_deref(), Some("나눠 온 카드"));
    assert_eq!(
        card.state(&drafts).percent(node(card, "ProgressBar", 0)),
        50
    );
}

#[test]
fn answers_bound_into_one_array_keep_their_siblings() {
    let block = express_block(
        r#"<a2ui>
$/tasks = [{ title: "빌드", done: false }, { title: "배포", done: false }]
root = Card(Column([CheckBox("빌드 끝", $/tasks/0/done), CheckBox("배포 끝", $/tasks/1/done), Text($/tasks/1/title), Button(Text("보내기"), action=Event("card.reply", { first: $/tasks/0/done, second: $/tasks/1/done, title: $/tasks/0/title }))]))
</a2ui>"#,
    );
    let card = composed(&block);
    let drafts = HashMap::from([
        draft(card, "CheckBox", 0, "true"),
        draft(card, "CheckBox", 1, "true"),
    ]);
    let reply = card
        .state(&drafts)
        .reply(node(card, "Button", 0))
        .expect("reply");
    assert_eq!(
        reply.values,
        BTreeMap::from([
            ("first".to_string(), "true".to_string()),
            ("second".to_string(), "true".to_string()),
            ("title".to_string(), "빌드".to_string()),
        ])
    );
    let model = json!({ "list": [1, 2], "word": "a" });
    for pointer in ["/list/2", "/list/01", "/list/x", "/word/deep"] {
        assert_eq!(
            set_json_pointer(&model, pointer, json!(9)),
            model,
            "{pointer}"
        );
    }
}

fn surface(components: Value) -> Value {
    json!({
        "surfaceId": "s",
        "catalogId": "agentflow.a2ui.v1",
        "root": "root",
        "components": components,
    })
}

fn bundled(components: Value) -> Value {
    json!({ "version": "1.0", "createSurface": surface(components) })
}

#[test]
fn extended_components_from_the_wire_keep_their_content() {
    let source = "fn main() {\n    run();\n}";
    let block = wire_block(&json!([bundled(json!([
        { "id": "root", "component": "Column", "children": ["c", "m", "b", "go"] },
        { "id": "c", "component": "Code", "code": source, "language": "rust" },
        { "id": "m", "component": "Markdown", "text": "## 순서\n- 먼저 빌드" },
        { "id": "b", "component": "Breakdown", "totalLabel": "모두", "unit": "시간", "items": [
            { "label": "설계", "amount": 2 },
            { "label": "검토", "amount": "미정" },
        ] },
        { "id": "go", "component": "Button", "label": "계속", "action": { "event": { "name": "card.reply" } } },
    ]))]));
    let card = composed(&block);
    let words = block.fallback_text();
    for wanted in [
        source,
        "## 순서\n- 먼저 빌드",
        "설계 2 시간",
        "검토 미정",
        "모두 2 시간",
        "계속",
    ] {
        assert!(words.contains(wanted), "lost {wanted}: {words}");
    }
    let drafts = HashMap::new();
    let pages = card.pages();
    let fold = card
        .state(&drafts)
        .fold(&pages[0])
        .expect("long body folds");
    assert_eq!((fold.head, fold.end), (0, 3));
}

#[test]
fn long_text_and_option_ids_are_never_rewritten() {
    let long = "가".repeat(600);
    let id = "api_key=sk-live-123456 ";
    let block = wire_block(&json!([bundled(json!([
        { "id": "root", "component": "Column", "children": ["t", "p", "go"] },
        { "id": "t", "component": "Text", "text": format!("{long} api_key=sk-live-123456") },
        { "id": "p", "component": "ChoicePicker", "label": "대상", "variant": "multipleSelection",
          "value": [], "options": [{ "id": id, "label": "첫째" }, { "id": "b", "label": "둘째" }] },
        { "id": "go", "component": "Button", "label": "계속", "action": { "event": { "name": "card.reply" } } },
    ]))]));
    let card = composed(&block);
    let empty = HashMap::new();
    let state = card.state(&empty);
    let text = state.prop_text(node(card, "Text", 0), "text");
    assert!(
        text.starts_with(&long) && !text.contains("sk-live"),
        "{text}"
    );
    assert_eq!(state.options(node(card, "ChoicePicker", 0))[0].0, id);
    let unknown = wire_block(&json!([bundled(json!([
        { "id": "root", "component": "Column", "children": ["x"] },
        { "id": "x", "component": "Hologram", "text": format!("{long}끝말") },
    ]))]));
    let Some(A2UiCardView::TextOnly(shown)) = &unknown.card else {
        panic!("{:?}", unknown.card);
    };
    assert!(shown.contains(&format!("{long}끝말")), "{shown}");
}

#[test]
fn grouped_inputs_split_and_their_button_moves_to_the_last_page() {
    let field = |id: &str| json!({ "id": id, "component": "TextField", "label": id, "value": "" });
    let picker = |id: &str| {
        json!({ "id": id, "component": "ChoicePicker", "label": id, "value": "a",
            "options": [{ "id": "a", "label": "가" }] })
    };
    let send = json!({ "id": "go", "component": "Button", "label": "보내기",
        "action": { "event": { "name": "card.reply" } } });
    let names: Vec<String> = (0..10).map(|at| format!("f{at}")).collect();
    let mut many = vec![
        json!({ "id": "root", "component": "Column", "children": ["list", "go"] }),
        json!({ "id": "list", "component": "List", "children": names }),
        send.clone(),
    ];
    many.extend(names.iter().map(|id| field(id)));
    let cases = [
        (json!(many), vec![4, 4, 2]),
        (
            json!([
                { "id": "root", "component": "List", "children": ["a", "b", "go"] },
                picker("a"), picker("b"), send,
            ]),
            vec![1, 1],
        ),
        (
            json!([
                { "id": "root", "component": "Column", "children": ["row", "p", "q"] },
                { "id": "row", "component": "Row", "children": ["f", "go"] },
                field("f"), picker("p"), picker("q"), send,
            ]),
            vec![2, 1],
        ),
    ];
    for (components, inputs) in cases {
        let block = wire_block(&json!([bundled(components)]));
        let card = composed(&block);
        let pages = card.pages();
        let count = |page: &[&A2UiComponentNode], wanted: fn(&str) -> bool| -> usize {
            page.iter().map(|top| card.count_inside(top, wanted)).sum()
        };
        let found: Vec<usize> = pages.iter().map(|page| count(page, is_input)).collect();
        assert_eq!(found, inputs);
        let buttons: Vec<usize> = pages
            .iter()
            .map(|page| count(page, |name| name == "Button"))
            .collect();
        assert_eq!(buttons.iter().sum::<usize>(), 1);
        assert_eq!(buttons.last(), Some(&1));
    }
}

#[test]
fn broken_wire_envelopes_stay_text_and_single_objects_render() {
    let components = json!([
        { "id": "root", "component": "Column", "children": ["t", "go"] },
        { "id": "t", "component": "Text", "text": "배포 순서" },
        { "id": "go", "component": "Button", "label": "계속", "action": { "event": { "name": "card.reply" } } },
    ]);
    let good = bundled(components.clone());
    for accepted in [
        good.clone(),
        json!([good.clone()]),
        json!({ "messages": [good.clone()] }),
        surface(components.clone()),
    ] {
        composed(&wire_block(&accepted));
    }
    let bare: GenUiBlock = serde_json::from_value(json!({
        "blockId": "bare", "botId": "b", "status": "open", "content": good,
    }))
    .expect("bare block");
    composed(&bare);

    let mut newer = bundled(components.clone());
    newer["version"] = json!("2.0");
    let mut foreign = bundled(components.clone());
    foreign["createSurface"]["catalogId"] = json!(7);
    let mut flat_newer = surface(components.clone());
    flat_newer["version"] = json!("2.0");
    let mut flat_foreign = surface(components);
    flat_foreign["catalogId"] = json!(7);
    for broken in [
        json!([newer.clone()]),
        newer,
        json!([foreign.clone()]),
        foreign,
        flat_newer,
        flat_foreign,
    ] {
        for status in ["open", "streaming"] {
            let block: GenUiBlock = serde_json::from_value(json!({
                "blockId": "b", "botId": "b", "status": status, "content": { "a2ui": broken },
            }))
            .expect("block");
            assert!(!block.is_policy_allowed(), "{status}: {broken}");
            if status == "open" {
                assert!(
                    matches!(&block.card, Some(A2UiCardView::TextOnly(text)) if text.contains("배포 순서")),
                    "{broken}: {:?}",
                    block.card
                );
            }
        }
    }
}

#[test]
fn parts_outside_the_root_never_block_or_join_the_answer() {
    let block = wire_block(&json!([bundled(json!([
        { "id": "root", "component": "Column", "children": ["f", "p", "go"] },
        { "id": "f", "component": "TextField", "label": "메모", "name": "memo", "value": "" },
        { "id": "p", "component": "Image", "url": "https://user:pw@files.example/a.png", "alt": "도면" },
        { "id": "go", "component": "Button", "label": "계속", "action": { "event": { "name": "card.reply" } } },
        { "id": "lost", "component": "TextField", "label": "숨은 칸", "required": true, "value": "" },
    ]))]));
    let card = composed(&block);
    let drafts = HashMap::from([draft(card, "TextField", 0, "좋아요")]);
    let state = card.state(&drafts);
    assert!(state.unanswered().is_empty());
    let reply = state.reply(node(card, "Button", 0)).expect("reply");
    assert_eq!(reply.text, "메모: 좋아요");
    assert_eq!(
        state.media(node(card, "Image", 0), A2UiMediaKind::Image),
        ("도면".to_string(), None)
    );
    let restored = card
        .state(&HashMap::new())
        .submitted_drafts(&json!(reply.values));
    assert_eq!(restored, drafts);
}

#[test]
fn a_question_about_checking_still_offers_its_choices() {
    let block = express_block(
        r#"<a2ui>
$/pick = "a"
root = Card(Column([Text("확인할 환경을 골라 주세요", "h2"), ChoicePicker([{ id: "a", label: "개발" }, { id: "b", label: "시험" }], $/pick), Button(Text("고르기"), action=Event("choice.submit"))]))
</a2ui>"#,
    );
    assert!(block.is_policy_allowed(), "{:?}", block.card);
    let card = composed(&block);
    let drafts = HashMap::from([draft(card, "ChoicePicker", 0, "b")]);
    assert!(card.state(&drafts).reply(node(card, "Button", 0)).is_some());
}

#[test]
fn a_lone_multiple_choice_card_sends_every_pick_and_never_an_empty_one() {
    let options =
        r#"[{ id: "s", label: "작게" }, { id: "m", label: "보통" }, { id: "l", label: "크게" }]"#;
    for (initial, variant) in [(r#""""#, r#", variant="multipleSelection""#), ("[]", "")] {
        let block = express_block(&format!(
            r#"<a2ui>
$/sizes = {initial}
root = Card(Column([Text("대상"), ChoicePicker({options}, $/sizes{variant}), Button(Text("보내기"), action=Event("choice.submit"))]))
</a2ui>"#
        ));
        let card = composed(&block);
        let (picker, button) = (node(card, "ChoicePicker", 0), node(card, "Button", 0));
        let send = |raw: &str| {
            let drafts = HashMap::from([draft(card, "ChoicePicker", 0, raw)]);
            card.state(&drafts).reply(button)
        };
        let untouched = HashMap::new();
        let first = card.state(&untouched).pick(picker, "s");
        let one = HashMap::from([draft(card, "ChoicePicker", 0, &first)]);
        let reply = send(&card.state(&one).pick(picker, "l")).expect("two picks");
        assert_eq!(reply.text, "대상\n작게, 크게");
        assert_eq!(reply.values["sizes"], "s, l");
        assert_eq!(card.state(&untouched).reply(button), None);
        assert_eq!(send(&card.state(&one).pick(picker, "s")), None);
        assert_eq!(send(r#"["gone"]"#), None);
    }
}

#[test]
fn a_choice_card_opens_composed_only_when_the_fixed_list_would_lose_something() {
    let choice = |picker: Value| {
        let mut picker = picker;
        picker["id"] = json!("p");
        picker["component"] = json!("ChoicePicker");
        picker["options"] = json!([{ "id": "a", "label": "가" }, { "id": "b", "label": "나" }]);
        let mut message = bundled(json!([
            { "id": "root", "component": "Card", "child": "col" },
            { "id": "col", "component": "Column", "children": ["t", "p", "go"] },
            { "id": "t", "component": "Text", "text": "대상" },
            picker,
            { "id": "go", "component": "Button", "label": "보내기", "action": { "event": { "name": "choice.submit" } } },
        ]));
        message["createSurface"]["dataModel"] = json!({ "one": "", "many": ["a"] });
        wire_block(&json!([message]))
    };
    let single = choice(json!({ "value": { "@path": "/one" } }));
    assert_eq!(
        (single.card.as_ref(), &single.kind),
        (None, &GenUiKind::ChoiceList)
    );

    let bound = choice(json!({ "selected": { "@path": "/many" } }));
    let card = composed(&bound);
    let drafts = HashMap::from([draft(card, "ChoicePicker", 0, r#"["a","b"]"#)]);
    let untouched = HashMap::new();
    let reply = |drafts| card.state(drafts).reply(node(card, "Button", 0));
    assert_eq!(reply(&untouched).expect("initial").text, "대상\n가");
    assert_eq!(reply(&drafts).expect("both").text, "대상\n가, 나");

    let rule = json!([{
        "condition": { "@call": "eq", "args": { "a": { "@path": "/one" }, "b": "b" } },
        "message": "나를 골라 주세요",
    }]);
    for key in ["checks", "@checks"] {
        let mut picker = json!({ "value": { "@path": "/one" } });
        picker[key] = rule.clone();
        let checked = choice(picker);
        let card = composed(&checked);
        let sends = |id: &str| {
            let drafts = HashMap::from([draft(card, "ChoicePicker", 0, id)]);
            card.state(&drafts).reply(node(card, "Button", 0)).is_some()
        };
        assert_eq!((sends("a"), sends("b")), (false, true), "{key}");
    }
}

#[test]
fn cards_a_bot_turn_stored_open_with_their_answers() {
    let stored = |entry: Value| -> GenUiBlock {
        let mut row = entry;
        row["blockId"] = json!("row-1");
        row["botId"] = json!("bot-1");
        row["runId"] = json!("message-1");
        row["conversationId"] = json!("conv-1");
        row["status"] = json!("open");
        serde_json::from_value(row).expect("row")
    };
    let choice = stored(json!({
        "fenceIndex": 0,
        "kind": "choice_list",
        "title": "배포 방식",
        "a2ui": surface(json!([])),
        "block": { "kind": "choice_list", "title": "배포 방식", "options": [{ "id": "a", "title": "안 A" }] },
    }));
    assert!(choice.is_policy_allowed() && choice.options()[0].title == "안 A");
    let options = A2UiCompileOptions::for_untrusted_model("row-1");
    let golden = golden();
    let source = golden["composableCards"][29]["express"]
        .as_str()
        .expect("express");
    let card = stored(stored_entry(resolve_a2ui_express_card(source, &options)));
    assert_eq!(card.run_id.as_deref(), Some("message-1"));
    assert!(composed(&card).pages().len() == 2);
    let refused = golden["refusedCards"][0]["express"]
        .as_str()
        .expect("express");
    assert!(stored(stored_entry(resolve_a2ui_express_card(refused, &options))).is_refused());
}
