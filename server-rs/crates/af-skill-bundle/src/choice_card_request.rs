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
    "봐주",
    "주세요",
    "주시",
    "주고",
    "주면",
    "줄래",
    "줄수",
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
    "사람들",
];
const PLACES: &[&str] = &[
    "화면",
    "페이지",
    "앱",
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
];

fn describes_a_product(word: &str) -> bool {
    let ends_with = |nouns: &[&str], particles: &[&str]| {
        particles
            .iter()
            .filter_map(|particle| word.strip_suffix(particle))
            .any(|stem| nouns.iter().any(|noun| stem.ends_with(noun)))
    };
    ends_with(
        PEOPLE,
        &["가", "이", "도", "는", "은", "들이", "들도", "에게", "한테"],
    ) || ends_with(PLACES, &["에", "에서", "로", "으로"])
}

fn is_direct_request(tail: &str) -> bool {
    tail.is_empty()
        || REQUEST_ENDINGS
            .iter()
            .find_map(|ending| tail.strip_prefix(ending))
            .is_some_and(|rest| {
                !rest.starts_with(['"', '\'', '”', '」', '야', '라']) && !rest.starts_with("서")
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
    !BUILD.iter().any(|build| rest[..at].contains(build))
        && is_direct_request(&rest[at + verb.len()..])
}

fn korean_request(sentence: &str) -> bool {
    if sentence.split_whitespace().any(describes_a_product) {
        return false;
    }
    let compact = sentence.split_whitespace().collect::<String>();
    if compact.contains("번역해줘:") || compact.contains("번역해주세요:") {
        return false;
    }
    let after = |phrases: &[&str]| phrases.iter().find_map(|phrase| compact.split_once(phrase));
    if let Some(rest) = after(PICK_AND_ANSWER)
        .and_then(|(_, rest)| ENABLED.iter().find_map(|ending| rest.strip_prefix(ending)))
    {
        return rest.is_empty()
            || rest.strip_prefix('해').is_some_and(is_direct_request)
            || rest.starts_with("카드로")
            || (!rest.starts_with(['하', '한']) && shows_or_asks(rest));
    }
    if let Some((_, rest)) = after(PICK_ONLY) {
        return !rest.starts_with(['하', '한', '해']) && shows_or_asks(rest);
    }
    after(AS_CHOICES).is_some_and(|(before, rest)| {
        !before.ends_with(['번', '째', '이', '그'])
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
];

fn english_request(sentence: &str) -> bool {
    if sentence.trim_start().starts_with("translate") {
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
        let lead = clause.iter().position(|word| {
            !matches!(*word, "please" | "can" | "could" | "would" | "you" | "just")
        });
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
            asked = matches!(clause[0], "list" | "compare" | "summarize" | "outline")
                || says(&["me", "options", "choices", "want", "need", "are"]);
        } else if clause[0] == "let" && says(&["options", "choices", "answers"]) {
            asked = true;
        }
        if asked && (says(ENGLISH_PICK) || says(&["ask me"]) && says(&["multiple choice"])) {
            return true;
        }
    }
    false
}

pub fn requests_choice_card(prompt: &str) -> bool {
    prompt
        .to_lowercase()
        .replace(['’', '‘'], "'")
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
        ] {
            assert!(requests_choice_card(prompt), "{prompt}");
        }
    }

    #[test]
    fn requests_that_need_no_card_do_not_ask_for_one() {
        for prompt in [
            "",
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
        ] {
            assert!(!requests_choice_card(prompt), "{prompt}");
        }
    }
}
