const PICK_AND_ANSWER: &[&str] = &[
    "골라서답할수있",
    "골라답할수있",
    "골라서답하게",
    "골라서답하도록",
    "골라서답변할수있",
    "골라서대답할수있",
    "골라서대답하게",
    "선택해서답할수있",
    "선택해답할수있",
    "선택해서답하게",
    "선택해서답하도록",
    "선택해서답변할수있",
    "선택해서대답할수있",
    "눌러서답할수있",
    "눌러서답하게",
];

const PICK_ONLY: &[&str] = &[
    "고를수있게",
    "고를수있도록",
    "선택할수있게",
    "선택할수있도록",
    "선택지로",
    "객관식으로",
];

const OTHER_PEOPLE: &[&str] = &[
    "사용자",
    "유저",
    "고객",
    "회원",
    "방문자",
    "참가자",
    "응답자",
    "학생",
    "사람들",
    "이용자",
];

const PRODUCT_PLACES: &[&str] = &[
    "화면에",
    "페이지에",
    "앱에",
    "웹에",
    "폼에",
    "목록에서",
    "메뉴",
    "드롭다운",
    "버튼을",
    "버튼이",
    "컴포넌트",
    "다이얼로그",
    "팝업",
    "모달",
    "필터",
];

const NOT_A_REPLY: &[&str] = &[
    "방법",
    "기능",
    "어떻게",
    "코드",
    "구현",
    "개발",
    "추가",
    "수정",
    "고쳐",
    "바꿔",
    "테스트",
    "문구",
    "문장",
    "라는",
    "말고",
    "지마",
    "지말",
    "\"",
    "'",
    "”",
    "’",
];

const SHOW_OR_ASK: &[&str] = &[
    "보여",
    "물어",
    "질문해",
    "제시해",
    "알려",
    "정리해",
    "제안해",
];

fn asks_for_reply(rest: &str, bare_request: bool) -> bool {
    let rest = rest.trim_start_matches(['게', '도', '록']);
    if NOT_A_REPLY.iter().any(|word| rest.contains(word)) {
        return false;
    }
    SHOW_OR_ASK.iter().any(|verb| rest.contains(verb))
        || rest.starts_with("카드로")
        || (bare_request
            && ["", "해", "해줘", "해주세요", "해줄래", "부탁해", "부탁해요"].contains(&rest))
}

fn korean_request(sentence: &str) -> bool {
    let after = |phrases: &[&str]| {
        phrases.iter().find_map(|phrase| {
            sentence
                .split_once(phrase)
                .map(|(before, rest)| (before.to_owned(), rest.to_owned()))
        })
    };
    if sentence.contains("번역") {
        return false;
    }
    if let Some((before, rest)) = after(PICK_AND_ANSWER) {
        return !OTHER_PEOPLE.iter().any(|word| before.contains(word))
            && asks_for_reply(&rest, true);
    }
    after(PICK_ONLY).is_some_and(|(before, rest)| {
        !OTHER_PEOPLE.iter().any(|word| before.contains(word))
            && !PRODUCT_PLACES.iter().any(|word| sentence.contains(word))
            && asks_for_reply(&rest, false)
    })
}

fn english_request(sentence: &str) -> bool {
    let words = sentence
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '\'')
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>();
    let has = |choices: &[&str]| words.iter().any(|word| choices.contains(word));
    let says = |phrases: &[&str]| {
        let text = format!(" {} ", words.join(" "));
        phrases
            .iter()
            .any(|phrase| text.contains(&format!(" {phrase} ")))
    };
    if has(&[
        "don't",
        "translate",
        "users",
        "customers",
        "dropdown",
        "menu",
        "modal",
        "dialog",
        "component",
        "settings",
        "add",
        "implement",
        "fix",
        "refactor",
    ]) || says(&["do not", "how can i", "how do i"])
    {
        return false;
    }
    let picks = says(&[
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
        "i can pick from",
        "i can choose from",
    ]);
    let reply = has(&[
        "options", "option", "choices", "choice", "answer", "answers", "reply", "respond",
    ]) || says(&["show me", "give me", "ask me"]);
    (picks && reply) || (says(&["ask me"]) && says(&["multiple choice"]))
}

pub fn requests_choice_card(prompt: &str) -> bool {
    prompt
        .to_lowercase()
        .split(['.', '!', '?', '\n'])
        .any(|sentence| {
            let compact = sentence.split_whitespace().collect::<String>();
            korean_request(&compact) || english_request(sentence)
        })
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
        ] {
            assert!(!requests_choice_card(prompt), "{prompt}");
        }
    }
}
