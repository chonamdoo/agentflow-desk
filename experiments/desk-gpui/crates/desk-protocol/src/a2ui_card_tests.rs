use std::collections::{BTreeSet, HashMap};

use af_protocol::a2ui_express::{
    A2UiCardResolution, A2UiCompileOptions, A2UiFallbackKind, A2UiReplayMode,
    resolve_a2ui_express_card, resolve_a2ui_wire_card,
};
use serde_json::{Value, json};

use super::*;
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
