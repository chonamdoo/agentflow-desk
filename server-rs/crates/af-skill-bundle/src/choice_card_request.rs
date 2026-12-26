use std::collections::HashMap;

const MAX_CHOICE_CARD_SCAN_BYTES: usize = 16 * 1024;
const PICK_AND_ANSWER: &[&str] = &[
    "골라서답",
    "골라답",
    "골라서대답",
    "선택해서답",
    "선택해답",
    "선택해서대답",
    "눌러서답",
];
const ENABLED: &[&str] = &[
    "할수있게",
    "할수있도록",
    "하게",
    "하도록",
    "변할수있게",
    "변할수있도록",
    "변하게",
];
const PICK_ONLY: &[&str] = &[
    "고를수있게",
    "고를수있도록",
    "선택할수있게",
    "선택할수있도록",
];
const AS_CHOICES: &[&str] = &["선택지로", "객관식으로"];
const SHOW_OR_ASK: &[&str] = &[
    "보여",
    "물어",
    "질문해",
    "제시해",
    "제안해",
    "알려",
    "정리해",
];
const REQUEST_ENDINGS: &[&str] = &[
    "봐줘",
    "봐주세요",
    "봐주시겠",
    "봐주고",
    "봐주면",
    "봐줄래",
    "봐줄수있어",
    "봐줄수있을",
    "주세요",
    "주시겠",
    "주고",
    "주면",
    "줄래",
    "줄수있어",
    "줄수있을",
    "줘요",
    "줘",
    "봐",
    "보고",
];
const BUILD: &[&str] = &[
    "만들",
    "구현하",
    "구현해",
    "추가하",
    "추가해",
    "개발하",
    "개발해",
    "작성하",
    "작성해",
    "수정하",
    "수정해",
    "고치",
    "고쳐",
    "바꾸",
    "바꿔",
];
const PEOPLE: &[&str] = &[
    "사용자",
    "유저",
    "고객",
    "회원",
    "방문자",
    "참가자",
    "응답자",
    "학생",
    "이용자",
    "관리자",
    "사람들",
];
const PLACES: &[&str] = &[
    "화면",
    "페이지",
    "웹",
    "폼",
    "목록",
    "메뉴",
    "설정",
    "드롭다운",
    "모달",
    "팝업",
    "다이얼로그",
    "컴포넌트",
    "버튼",
];

fn names_a_product_user_or_place(word: &str) -> bool {
    let ends_with = |nouns: &[&str], particles: &[&str]| {
        particles
            .iter()
            .filter_map(|particle| word.strip_suffix(particle))
            .any(|stem| nouns.iter().any(|noun| stem.ends_with(noun)))
    };
    ends_with(
        PEOPLE,
        &["가", "이", "도", "는", "은", "들이", "들도", "에게", "한테"],
    ) || (!word.starts_with("플랫폼") && ends_with(PLACES, &["에", "에서", "로", "으로"]))
}

fn words_before_byte(sentence: &str, byte_in_compact: usize) -> Vec<&str> {
    let mut start = 0;
    let mut before = Vec::new();
    for word in sentence.split_whitespace() {
        let end = start + word.len();
        if let Some(part) = word.get(..word.len().min(byte_in_compact.saturating_sub(start)))
            && !part.is_empty()
        {
            before.push(part);
        }
        start = end;
    }
    before
}

fn is_pick_adverb(word: &str) -> bool {
    matches!(
        word,
        "직접"
            | "쉽게"
            | "편하게"
            | "바로"
            | "간단히"
            | "간편하게"
            | "빠르게"
            | "자유롭게"
            | "미리"
    )
}

fn someone_else_picks(before: &[&str]) -> bool {
    let mut nearest = before
        .iter()
        .copied()
        .rev()
        .filter(|word| !is_pick_adverb(word))
        .peekable();
    nearest.next_if(|word| word.ends_with(['을', '를']));
    nearest.next().is_some_and(names_a_product_user_or_place)
}

fn why_frames_choice(before: &[&str], rest: &str) -> bool {
    if rest.contains("왜") {
        return true;
    }
    for word in before.iter().rev() {
        if word.ends_with([',', '고']) {
            break;
        }
        if *word == "왜" {
            return true;
        }
    }
    false
}

fn is_direct_request(tail: &str) -> bool {
    tail.is_empty()
        || REQUEST_ENDINGS
            .iter()
            .find_map(|ending| tail.strip_prefix(ending))
            .is_some_and(|rest| {
                !rest.starts_with([
                    '"', '\'', '”', '」', '』', '`', '야', '라', '서', '도', '주', '있', '싶',
                ])
            })
}

fn shows_or_asks(rest: &str) -> bool {
    let Some((at, verb)) = SHOW_OR_ASK
        .iter()
        .filter_map(|verb| rest.find(verb).map(|at| (at, verb)))
        .min()
    else {
        return false;
    };
    let between = &rest[..at];
    !BUILD.iter().any(|build| between.contains(build))
        && !PEOPLE.iter().any(|person| {
            ["에게", "한테"]
                .iter()
                .any(|particle| between.contains(&format!("{person}{particle}")))
        })
        && is_direct_request(&rest[at + verb.len()..])
}

fn korean_request(sentence: &str) -> bool {
    let compact = sentence.split_whitespace().collect::<String>();
    if let Some((lead, _)) = sentence.split_once(':') {
        let lead_compact = lead.split_whitespace().collect::<String>();
        if [
            "번역해줘",
            "번역해주세요",
            "번역해",
            "고쳐줘",
            "고쳐주세요",
            "수정해줘",
            "수정해주세요",
            "바꿔줘",
            "바꿔주세요",
            "다듬어줘",
            "다듬어주세요",
            "문구",
            "라벨",
            "레이블",
            "텍스트",
            "카피",
            "예시",
        ]
        .iter()
        .any(|prefix| lead_compact.ends_with(prefix))
        {
            return false;
        }
    }
    let after = |phrases: &[&str]| {
        phrases
            .iter()
            .find_map(|phrase| compact.split_once(phrase))
            .map(|(before_compact, rest)| {
                (
                    words_before_byte(sentence, before_compact.len()),
                    before_compact,
                    rest,
                )
            })
            .filter(|(before_words, _, rest)| {
                !someone_else_picks(before_words) && !why_frames_choice(before_words, rest)
            })
    };
    if let Some((_, _, rest)) = after(PICK_AND_ANSWER)
        && let Some(rest) = ENABLED.iter().find_map(|ending| rest.strip_prefix(ending))
    {
        if let Some(card) = rest.strip_prefix("카드로") {
            return is_direct_request(card)
                || card.strip_prefix('해').is_some_and(is_direct_request)
                || card.strip_prefix("만들어").is_some_and(is_direct_request)
                || shows_or_asks(card);
        }
        return rest.is_empty()
            || rest.strip_prefix('해').is_some_and(is_direct_request)
            || (!rest.starts_with(['하', '한']) && shows_or_asks(rest));
    }
    if let Some((before_words, _, rest)) = after(PICK_ONLY) {
        if before_words
            .last()
            .is_some_and(|word| matches!(*word, "내가" | "제가"))
            && rest.strip_prefix('해').is_some_and(is_direct_request)
        {
            return true;
        }
        return !rest.starts_with(['하', '한', '해']) && shows_or_asks(rest);
    }
    after(AS_CHOICES).is_some_and(|(before_words, before, rest)| {
        !before.ends_with(['번', '째', '이', '그', '저'])
            && !before_words
                .last()
                .is_some_and(|word| word.len() == 1 && word.as_bytes()[0].is_ascii_alphanumeric())
            && ["보여", "물어", "질문해", "제시해"]
                .iter()
                .find_map(|verb| rest.strip_prefix(verb))
                .is_some_and(is_direct_request)
    })
}

const ENGLISH_ASK: &[&str] = &[
    "show",
    "give",
    "ask",
    "list",
    "offer",
    "present",
    "suggest",
    "propose",
    "compare",
    "summarize",
    "outline",
    "recommend",
    "explain",
    "tell",
    "i",
    "i'd",
    "what",
    "which",
];
const ENGLISH_BUILD: &[&str] = &[
    "build",
    "create",
    "make",
    "add",
    "implement",
    "write",
    "fix",
    "refactor",
    "design",
    "update",
    "change",
    "develop",
    "how",
    "why",
];
const ENGLISH_PICK: &[&str] = &[
    "let me pick",
    "let me choose",
    "let me select",
    "so i can pick",
    "so i can choose",
    "so i can select",
    "so that i can pick",
    "so that i can choose",
    "so that i can select",
    "for me to pick",
    "for me to choose",
    "for me to select",
    "to pick from",
    "to choose from",
    "to select from",
];

const UI_THINGS: &[&str] = &[
    "app",
    "button",
    "checkbox",
    "component",
    "dialog",
    "dropdown",
    "form",
    "list",
    "menu",
    "modal",
    "page",
    "picker",
    "screen",
    "ui",
];
const SEVERAL: &[&str] = &[
    "options",
    "choices",
    "ways",
    "ideas",
    "alternatives",
    "approaches",
    "few",
    "some",
    "several",
    "two",
    "three",
    "four",
    "five",
];

fn is_filler(word: &str) -> bool {
    matches!(word, "please" | "can" | "could" | "would" | "you" | "just")
}

fn wants_something_built(before_picking: &str) -> bool {
    let words = before_picking.split_whitespace().collect::<Vec<_>>();
    let first = words.first().copied();
    let mut checked_to_build = false;
    let mut seen_several = false;
    let mut article_countdown = 0u8;
    for (at, &word) in words.iter().enumerate() {
        if at >= 2
            && !checked_to_build
            && matches!(first, Some("i" | "i'd"))
            && !matches!(word, "you" | "it" | "to")
        {
            if ENGLISH_BUILD.contains(&word) {
                return true;
            }
            checked_to_build = true;
        }
        if word == "checkboxes" && !seen_several {
            return true;
        }
        if UI_THINGS.contains(&word) && article_countdown > 0 && !seen_several {
            let is_options_container = matches!(word, "list" | "menu" | "page")
                && words.get(at + 1) == Some(&"of")
                && words
                    .get(at + 2..words.len().min(at + 4))
                    .is_some_and(|after_of| after_of.iter().any(|w| SEVERAL.contains(w)));
            if !is_options_container {
                return true;
            }
        }
        if SEVERAL.contains(&word) {
            seen_several = true;
        }
        if matches!(word, "a" | "an") {
            article_countdown = 3;
        } else {
            article_countdown = article_countdown.saturating_sub(1);
        }
    }
    false
}

fn english_request(sentence: &str) -> bool {
    let quotes_text = sentence.split_once(':').is_some_and(|(lead, _)| {
        lead.split_whitespace()
            .find(|word| !is_filler(word))
            .is_some_and(|word| {
                matches!(
                    word,
                    "translate"
                        | "label"
                        | "copy"
                        | "error"
                        | "log"
                        | "message"
                        | "string"
                        | "text"
                        | "quote"
                        | "example"
                        | "sample"
                        | "literal"
                ) || ENGLISH_BUILD.contains(&word)
            })
    });
    if quotes_text || sentence.trim_start().starts_with("translate") {
        return false;
    }
    let words = sentence
        .replace([',', ';', ':'], " then ")
        .replace('-', " ");
    let words = words
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '\'')
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>();
    let mut asked = false;
    for clause in words.split(|word| matches!(*word, "then" | "and" | "but")) {
        let lead = clause.iter().position(|word| !is_filler(word));
        let Some(clause) = lead.map(|lead| &clause[lead..]) else {
            continue;
        };
        let text = format!(" {} ", clause.join(" "));
        let says = |phrases: &[&str]| {
            phrases
                .iter()
                .any(|phrase| text.contains(&format!(" {phrase} ")))
        };
        if says(&["don't", "do not", "without"]) {
            asked = false;
            continue;
        }
        if ENGLISH_BUILD.contains(&clause[0]) {
            asked = false;
        } else if ENGLISH_ASK.contains(&clause[0]) {
            asked = if matches!(clause[0], "explain" | "tell") && says(&["how"]) {
                false
            } else {
                matches!(clause[0], "list" | "compare" | "summarize" | "outline")
                    || says(&["me", "want", "need", "are"])
                    || says(SEVERAL)
            };
        } else if clause[0] == "let" && says(&["options", "choices", "answers"]) {
            asked = true;
        }
        let picking_at = ENGLISH_PICK
            .iter()
            .filter_map(|phrase| text.find(&format!(" {phrase} ")))
            .min();
        if asked
            && (picking_at.is_some_and(|at| !wants_something_built(&text[..at]))
                || says(&["ask me"]) && says(&["multiple choice"]))
        {
            return true;
        }
    }
    false
}

fn fence_marker(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_start();
    let mut chars = trimmed.chars();
    let ch = chars.next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let count = 1 + chars.take_while(|c| *c == ch).count();
    (count >= 3).then_some((ch, count))
}

fn backtick_close_positions(chars: &[char]) -> Vec<Option<usize>> {
    let mut runs = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '`' {
            let start = i;
            while i < chars.len() && chars[i] == '`' {
                i += 1;
            }
            runs.push((start, i - start));
        } else {
            i += 1;
        }
    }
    let mut closes = vec![None; chars.len()];
    if runs.is_empty() {
        return closes;
    }
    let mut next_by_len: HashMap<usize, usize> = HashMap::new();
    for (start, len) in runs.into_iter().rev() {
        if let Some(&close_end) = next_by_len.get(&len) {
            closes[start] = Some(close_end);
        }
        next_by_len.insert(len, start + len);
    }
    closes
}

fn strip_inline_quotes(line: &str) -> String {
    let chars = line.chars().collect::<Vec<_>>();
    let has_backtick = chars.contains(&'`');
    let backtick_closes = has_backtick.then(|| backtick_close_positions(&chars));
    let mut out = String::with_capacity(line.len());
    let mut unclosed = [false; 5];
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '`' {
            if let Some(end_idx) = backtick_closes.as_ref().and_then(|closes| closes[i]) {
                out.push(' ');
                i = end_idx;
                continue;
            }
            while i < chars.len() && chars[i] == '`' {
                out.push('`');
                i += 1;
            }
            continue;
        }
        let prev = i.checked_sub(1).and_then(|idx| chars.get(idx).copied());
        let slot = match ch {
            '"' => Some((0, '"')),
            '“' => Some((1, '”')),
            '「' => Some((2, '」')),
            '『' => Some((3, '』')),
            '\'' if !prev.is_some_and(|c| c.is_ascii_alphanumeric()) => Some((4, '\'')),
            _ => None,
        };
        if let Some((slot_idx, end_ch)) = slot
            && !unclosed[slot_idx]
        {
            let mut j = i + 1;
            let mut found = None;
            while j < chars.len() {
                if chars[j] == end_ch {
                    let is_apostrophe = end_ch == '\''
                        && chars[j - 1].is_ascii_alphanumeric()
                        && chars.get(j + 1).is_some_and(|c| c.is_ascii_alphanumeric());
                    if !is_apostrophe {
                        found = Some(j);
                        break;
                    }
                }
                j += 1;
            }
            if let Some(end_idx) = found {
                out.push(' ');
                i = end_idx + 1;
                continue;
            }
            unclosed[slot_idx] = true;
        }
        out.push(ch);
        i += 1;
    }
    out
}

fn strip_code_and_quotes(prompt: &str) -> String {
    let mut out = String::with_capacity(prompt.len());
    let mut fence: Option<(char, usize)> = None;
    for line in prompt.lines() {
        let trimmed = line.trim_start();
        if let Some((ch, count)) = fence_marker(trimmed) {
            if let Some((fc, fcount)) = fence {
                if ch == fc && count >= fcount && trimmed[count..].trim().is_empty() {
                    fence = None;
                }
                continue;
            }
            if !(ch == '`' && trimmed[count..].contains('`')) {
                fence = Some((ch, count));
                continue;
            }
        }
        if fence.is_some() || trimmed.starts_with('>') {
            continue;
        }
        out.push_str(&strip_inline_quotes(line));
        out.push('\n');
    }
    out
}

fn bounded_prefix(prompt: &str, max_bytes: usize) -> &str {
    let mut end = prompt.len().min(max_bytes);
    while end > 0 && !prompt.is_char_boundary(end) {
        end -= 1;
    }
    &prompt[..end]
}

pub fn requests_choice_card(prompt: &str) -> bool {
    let bounded = bounded_prefix(prompt, MAX_CHOICE_CARD_SCAN_BYTES);
    let normalized = bounded.to_lowercase().replace(['’', '‘'], "'");
    strip_code_and_quotes(&normalized)
        .split(['.', '!', '?', '\n'])
        .any(|sentence| korean_request(sentence) || english_request(sentence))
}

#[cfg(test)]
mod tests {
    use super::requests_choice_card;

    #[test]
    fn plain_requests_to_answer_by_picking_ask_for_a_card() {
        for prompt in [
            "골라서 답할 수 있게 보여 줘",
            "배포 방법을 골라서 답할 수 있게 보여줘",
            "내가 골라서 답할 수 있게 해 줘",
            "세 가지 안을 정리하고, 골라서 답할 수 있게 카드로 만들어 줘",
            "선택해서 답할 수 있게 질문해 주세요",
            "화면 구성 후보를 내가 고를 수 있게 보여 줘",
            "다음에 할 일을 선택지로 보여 줘",
            "필요한 건 객관식으로 물어봐 줘",
            "설명은 짧게. 고를 수 있도록 제시해 줘!",
            "Show me the options so I can pick one",
            "Let me choose from a few options.",
            "Ask me a multiple-choice question before you start",
            "Give me three choices and let me select one",
            "List the deployment strategies so that I can choose an answer",
            "내가 고를 수 있게 방법을 세 가지 보여 줘",
            "골라서 답할 수 있게 해결 방법을 보여 줘",
            "골라서 답할 수 있게 수정 방향을 보여 줘",
            "골라서 답할 수 있게 보여 주고, 내가 고르면 구현해 줘",
            "사용자 인증 방식을 고를 수 있게 보여 줘",
            "모달 문구를 고를 수 있게 세 개 제안해 줘",
            "골라서 답하게 물어봐 줘",
            "Show me a few ways to fix this so I can pick one",
            "Give me options to add caching and let me choose",
            "Show me the options so I can pick one, then implement it",
            "Fix the bug, then show me the next steps so I can choose",
            "Could you please show me names for the dropdown so I can pick one?",
            "Summarize the approaches and let me pick",
            "웹으로 할지 앱으로 할지 골라서 답할 수 있게 물어봐 줘",
            "이 화면에 쓸 색을 골라서 답할 수 있게 보여 줘",
            "플랫폼에 맞는 배포 방법을 골라서 답할 수 있게 보여 줘",
            "설정에 넣을 항목을 골라서 답할 수 있게 보여 줘",
            "사용자가 겪는 문제를 골라서 답할 수 있게 보여 줘",
            "앱에 쓸 이름을 고를 수 있게 제안해 줘",
            "골라서 답할 수 있게 카드로 보여 줘",
            "고를 수 있게 보여 줄 수 있어?",
            "I want ways to fix this so I can pick one",
            "I want you to show me the options so I can pick one",
            "Show me three layouts for a settings page so I can pick one",
            "I need to add a dropdown, give me options so I can pick one",
            "로그인 화면 색을 내가 고를 수 있게 몇 가지 보여줘",
            "테스트 전략을 골라서 답할 수 있게 물어봐줘",
            "다음 단계를 골라서 답할 수 있게 정리해 줘",
            "이름 후보 다섯 개를 고를 수 있게 보여줄래?",
            "앱에서 쓸 글꼴을 고를 수 있게 보여 줘",
            "고객이 좋아할 문구를 골라서 답할 수 있게 보여 줘",
            "이 버그를 고치는 방법을 내가 고를 수 있게 알려 줘",
            "먼저 원인을 찾고, 해결 방법을 골라서 답할 수 있게 보여 줘",
            "궁금한 점은 선택지로 물어봐 줘",
            "어떤 순서로 할지 객관식으로 질문해 줘",
            "두 가지 안을 제가 선택할 수 있게 제시해 주세요",
            "Give me a few names so I can pick one",
            "Please ask me multiple-choice questions about the requirements",
            "Show me two color palettes so I can choose",
            "I'd like you to show me the choices so I can select one",
            "What are my options? List them so I can pick",
            "Suggest some titles and let me choose",
            "Compare the libraries so that I can pick one",
            "이 화면에 쓸 \"저장\" 버튼 문구를 골라서 답할 수 있게 보여 줘",
            "Show me button labels like \"Continue\" so I can pick one",
            "I'd like 'Save' or 'Cancel', show me the options so I can pick one",
            "```rust\nlet x = 1;\n```\n어떻게 고칠지 골라서 답할 수 있게 보여 줘",
            "> 이전 제안은 길었어\n골라서 답할 수 있게 보여 줘",
            "Give me a list of options so I can pick one",
            "Give me a list of three options so I can pick one",
            "Can you show me a menu of options so I can pick one",
            "Give me options to choose from",
            "```foo```\n골라서 답할 수 있게 보여 줘",
            "골라서 답할 수 있게 카드로 해 줘",
            "내가 고를 수 있게 해 줘",
            "앱에서 골라서 답할 수 있게 보여 줘",
            "왜 느린지 찾고 해결책을 고를 수 있게 보여 줘",
        ] {
            assert!(requests_choice_card(prompt), "{prompt}");
        }
    }

    #[test]
    fn requests_that_need_no_card_do_not_ask_for_one() {
        for prompt in [
            "선택 카드를 만들어줘",
            "사용자가 색을 고를 수 있게 화면을 만들어 줘",
            "사용자가 골라서 답할 수 있게 보여 줘",
            "설정 화면에서 언어를 선택할 수 있게 해 줘",
            "드롭다운으로 고를 수 있게 보여 줘",
            "골라서 답할 수 있게 하는 기능을 구현해 줘",
            "골라서 답할 수 있게 하는 방법을 알려 줘",
            "\"골라서 답할 수 있게 보여 줘\"라는 문구를 고쳐 줘",
            "번역해 줘: 골라서 답할 수 있게 보여 줘",
            "선택지로 보여 주지 말고 네가 정해 줘",
            "이 함수를 고쳐 줘",
            "선택지를 비교해서 알려 줘",
            "답을 골라 줘",
            "Let users pick a color and show options",
            "Add a dropdown so I can pick options",
            "How can I pick from the options in git rebase?",
            "Fix the choice parser",
            "Build a web UI with an input form",
            "Translate: let me pick from the options",
            "Don't let me pick; show me your answer",
            "Choose the best option and show me the result",
            "Write an answer for the reviewer",
            "설정에서 언어를 선택할 수 있게 목록을 보여 주는 화면을 만들어 줘",
            "파일을 고를 수 있게 목록을 보여 주는 CLI를 만들어 줘",
            "파일을 고를 수 있게 목록을 추가하고 결과를 보여 줘",
            "언어를 선택할 수 있게 해 주고 결과를 보여 줘",
            "두 번째 선택지로 진행하고 결과를 알려 줘",
            "1번 선택지로 정리해 줘",
            "1번 선택지로 보여 줘",
            "드롭다운으로 골라서 답할 수 있게 보여 줘",
            "모달에서 골라서 답할 수 있게 해 줘",
            "골라서 답할 수 있게 사용자에게 보여 줘",
            "Build a page so I can choose options",
            "Create a form so I can select an option",
            "Show a dropdown in the settings page so I can pick an option",
            "Show me the diff and build a page so I can choose options",
            "Don’t let me pick; show me your answer",
            "Do not ask me a multiple-choice question",
            "골라서 답할 수 있게 카드로 보여 주는 기능을 만들어 줘",
            "골라서 답할 수 있게 카드로 렌더링하는 컴포넌트를 구현해 줘",
            "골라서 답할 수 있게 카드로 만드는 기능을 구현해 줘",
            "골라서 답할 수 있게 카드로 보여주지 마",
            "골라서 답할 수 있게 카드로 보여 주지 말고 글로 써 줘",
            "\"골라서 답할 수 있게 카드로 만들어 줘\"라는 문구를 고쳐 줘",
            "객관식으로 보여주고 있는 부분을 고쳐 줘",
            "선택할 수 있게 보여 주고 있는데 버그를 고쳐 줘",
            "고를 수 있게 보여줄 수 있는 화면을 만들어 줘",
            "골라서 답할 수 있게 물어봐 주는 화면을 만들어 줘",
            "사용자가 언어를 고를 수 있게 보여 줘",
            "사용자에게 선택지로 보여 줘",
            "I want a dropdown so I can pick a color",
            "I need a settings page so I can choose options",
            "I want you to build a page so I can choose options",
            "I want to build a page so I can choose options",
            "I need to add a dropdown so I can pick options",
            "Show me the code for a dropdown so I can pick an option",
            "Please translate: let me pick from the options",
            "Fix this label: let me pick from the options",
            "고객이 상품을 고를 수 있게 보여 줘",
            "회원이 직접 날짜를 선택할 수 있게 보여 줘",
            "필터를 선택할 수 있게 하는 버튼을 추가해 줘",
            "날짜를 고를 수 있게 달력을 만들어 줘",
            "객관식으로 물어보는 퀴즈 앱을 만들어 줘",
            "선택지로 보여 주는 코드가 어디 있는지 찾아 줘",
            "골라서 답할 수 있게 되어 있는지 확인해 줘",
            "고를 수 있게 보여 주도록 고쳐 줘",
            "3번 선택지로 해 줘",
            "그 선택지로 진행해 줘",
            "왜 객관식으로 물어봐?",
            "팝업에서 파일을 고를 수 있게 보여 줘",
            "Create a modal so users can choose a theme",
            "Make the list selectable so I can pick rows",
            "I'd like to add a menu so I can choose a theme",
            "Where is the code that lets me pick a theme?",
            "Write a test for the picker",
            "Update the page so that I can select a date",
            "Explain how the dropdown works",
            "Give me the code for a menu so I can pick a color",
            "```\n골라서 답할 수 있게 보여 줘\n```",
            "```text\nShow me the options so I can pick one\n```",
            "~~~\n골라서 답할 수 있게 보여 줘\n~~~",
            "> 골라서 답할 수 있게 보여 줘\n이 문구의 띄어쓰기를 고쳐 줘",
            "> Show me the options so I can pick one\nPlease shorten this copy",
            "`골라서 답할 수 있게 보여 줘`라는 문구를 고쳐 줘",
            "`Show me the options so I can pick one` is truncated on mobile",
            "\"Show me the options so I can pick one\" is the button text, fix its typo",
            "Rename the label. \"Show me the options so I can pick one\" should be shorter.",
            "『골라서 답할 수 있게 보여 줘』라는 문구를 고쳐 줘",
            "‘골라서 답할 수 있게 보여 줘’라는 문구를 고쳐 줘",
            "저 선택지로 보여 줘",
            "번역해: 골라서 답할 수 있게 보여 줘",
            "고쳐 줘: 골라서 답할 수 있게 보여 줘",
            "Label: show me the options so I can pick one",
            "Error: let me pick from the options",
            "Example: show me the options so I can pick one",
            "Explain how to let me pick from options",
            "Tell me how to let me pick from the options",
            "``골라서 답할 수 있게 보여 줘``라는 문구를 고쳐 줘",
            "I want a color picker so I can pick a color",
            "I need checkboxes so I can select rows",
            "build a dropdown menu so users can pick",
            "관리자가 고를 수 있게 보여 줘",
            "버튼으로 고를 수 있게 보여 줘",
            "사용자가 쉽게 고를 수 있게 보여 줘",
            "A 선택지로 보여 줘",
            "버튼 문구: 골라서 답할 수 있게 보여 줘",
        ] {
            assert!(!requests_choice_card(prompt), "{prompt}");
        }
    }

    #[test]
    fn oversized_unclosed_quotes_finish_quickly_without_matching() {
        let start = std::time::Instant::now();
        assert!(!requests_choice_card(&"“".repeat(256 * 1024)));
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
    }
}
