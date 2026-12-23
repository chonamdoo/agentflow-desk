const DAY_LETTERS: [(char, u32); 7] = [
    ('월', 1),
    ('화', 2),
    ('수', 3),
    ('목', 4),
    ('금', 5),
    ('토', 6),
    ('일', 7),
];

const LIST_MARKS: [&str; 8] = ["·", "ㆍ", "•", "/", "&", "+", "및", "그리고"];

const ENGLISH_DAYS: [(&str, &str, u32); 7] = [
    ("sunday", "sun", 0),
    ("monday", "mon", 1),
    ("tuesday", "tue", 2),
    ("wednesday", "wed", 3),
    ("thursday", "thu", 4),
    ("friday", "fri", 5),
    ("saturday", "sat", 6),
];

const ENGLISH_MONTHS: [(&str, &str); 12] = [
    ("january", "jan"),
    ("february", "feb"),
    ("march", "mar"),
    ("april", "apr"),
    ("may", "may"),
    ("june", "jun"),
    ("july", "jul"),
    ("august", "aug"),
    ("september", "sep"),
    ("october", "oct"),
    ("november", "nov"),
    ("december", "dec"),
];

const TIME_WORDS: [&str; 17] = [
    "오전",
    "오후",
    "아침",
    "점심",
    "저녁",
    "밤",
    "새벽",
    "낮",
    "정오",
    "자정",
    "noon",
    "midnight",
    "morning",
    "afternoon",
    "evening",
    "night",
    "o'clock",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Repeat {
    Daily,
    Weekdays,
    Weekly(Vec<u32>),
    Monthly(Vec<u32>),
    Yearly { month: u32, day: u32 },
    Interval { days: Option<Vec<u32>> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unreadable {
    OneTime,
    Period,
    MonthPosition,
    Holiday,
    Bounded,
    ExcludedDay,
    CountPerPeriod,
    YearlyDate,
    Interval,
}

impl Unreadable {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::OneTime => {
                "한 번만 하는 예약은 아직 만들 수 없어요. 반복할 때를 적어 주세요. 예: 매일 15시, 매주 월요일 15시"
            }
            Self::Period => {
                "격주, 며칠마다, 몇 달마다 같은 주기는 아직 예약할 수 없어요. 매일, 평일, 요일, 매월 날짜 가운데 골라 적어 주세요."
            }
            Self::MonthPosition => {
                "말일이나 몇째 주 요일은 아직 예약할 수 없어요. 매월 며칠인지 적어 주세요."
            }
            Self::Holiday => "공휴일과 영업일은 가려낼 수 없어요. 평일이나 요일을 적어 주세요.",
            Self::Bounded => {
                "시작하는 날이나 끝나는 날은 아직 정할 수 없어요. 반복할 때만 적어 주세요."
            }
            Self::ExcludedDay => "빼는 요일은 아직 읽지 못해요. 실행할 요일을 적어 주세요.",
            Self::CountPerPeriod => {
                "몇 번만 적으면 언제 할지 알 수 없어요. 요일이나 날짜를 적어 주세요. 예: 월수금 9시"
            }
            Self::YearlyDate => "매년 반복은 달력에 있는 몇 월 며칠인지 적어 주세요.",
            Self::Interval => {
                "이 간격은 아직 읽지 못해요. 30분마다, 2시간마다, 매시간처럼 적어 주세요."
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    Daily,
    Weekdays,
    Days(Vec<u32>),
    Week,
    Month,
    Year,
    Interval,
}

#[derive(Debug, Clone)]
struct Marker {
    start: usize,
    end: usize,
    kind: Kind,
    strong: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Edge {
    Plain,
    At,
    From,
    Until,
    Content,
}

#[derive(Debug, Clone)]
struct DateMention {
    start: usize,
    end: usize,
    edge: Edge,
    month_day: Option<(u32, u32)>,
    today: bool,
    delayed: bool,
}

#[derive(Debug, Clone, Copy)]
struct Blocker {
    start: usize,
    reason: Unreadable,
    qualifier: bool,
}

struct DayItem {
    days: Vec<u32>,
    full: bool,
    separated: bool,
    particle: bool,
    ordered: bool,
    joined: bool,
}

struct Sentence {
    words: Vec<String>,
}

impl Sentence {
    fn read(text: &str) -> Self {
        let lower = text.to_ascii_lowercase().replace(['(', ')'], " ");
        let mut words: Vec<String> = Vec::new();
        let mut listing = false;
        for token in lower.split_whitespace() {
            let trimmed = token.trim_matches(|c: char| ".,!?()[]\";…。".contains(c));
            let letter = is_day_letter(trimmed);
            match words.last_mut() {
                Some(last) if listing && letter => {
                    last.push(',');
                    last.push_str(trimmed);
                }
                _ => split_glued(trimmed, &mut words),
            }
            listing = letter && token.ends_with(',');
        }
        Self { words }
    }

    fn word(&self, index: usize) -> &str {
        self.words.get(index).map_or("", String::as_str)
    }

    fn before(&self, index: usize) -> &str {
        index.checked_sub(1).map_or("", |prev| self.word(prev))
    }

    fn is_time(&self, index: usize) -> bool {
        let word = self.word(index);
        if TIME_WORDS
            .iter()
            .any(|time| word == *time || word.strip_suffix("에") == Some(*time))
        {
            return true;
        }
        let Some((_, rest)) = leading_number(word) else {
            return false;
        };
        (rest.starts_with('시') && !rest.starts_with("시간"))
            || rest.starts_with(':')
            || rest.starts_with("am")
            || rest.starts_with("pm")
            || (rest.is_empty()
                && (matches!(self.word(index + 1), "am" | "pm") || self.before(index) == "at"))
    }

    fn time_follows(&self, index: usize) -> bool {
        self.is_time(index) || (self.word(index) == "at" && self.is_time(index + 1))
    }

    fn has_clock(&self) -> bool {
        (0..self.words.len()).any(|index| self.is_time(index))
    }

    fn only_time_between(&self, from: usize, to: usize) -> bool {
        (from..to).all(|index| {
            let word = self.word(index);
            self.is_time(index)
                || LIST_MARKS.contains(&word)
                || matches!(word, "at" | "and" | "과" | "랑" | "하고" | "반")
        })
    }

    fn numbered_time_before(&self, to: usize) -> bool {
        (0..to).any(|index| leading_number(self.word(index)).is_some() && self.is_time(index))
    }

    fn bounded_clock(&self) -> bool {
        (0..self.words.len()).any(|index| {
            let word = self.word(index);
            (word.ends_with("부터") || word.ends_with("까지")) && self.is_time(index)
        })
    }

    fn asks(&self, index: usize) -> bool {
        let word = self.word(index);
        word.is_empty()
            || ["알려", "보내", "실행", "반복", "돌려", "해"]
                .iter()
                .any(|verb| word.starts_with(verb))
    }

    fn adverb(&self, index: usize) -> bool {
        index == 0
            || index + 1 == self.words.len()
            || matches!(self.word(index + 1), "at" | "on")
            || self.is_time(index + 1)
    }
}

fn split_glued(token: &str, words: &mut Vec<String>) {
    const HEADS: [&str; 14] = [
        "다음주",
        "이번주",
        "다음달",
        "이번달",
        "내일",
        "모레",
        "오늘",
        "매일",
        "매주",
        "매월",
        "매달",
        "매년",
        "평일",
        "격주",
    ];
    for head in HEADS {
        if let Some(rest) = token.strip_prefix(head)
            && (rest.starts_with(|c: char| c.is_ascii_digit())
                || TIME_WORDS.iter().any(|time| rest.starts_with(time))
                || full_day(rest).is_some())
        {
            words.push(head.to_string());
            split_glued(rest, words);
            return;
        }
    }
    let mut previous: Option<char> = None;
    for (pos, c) in token.char_indices() {
        if c.is_ascii_digit() && previous.is_some_and(is_hangul) {
            split_glued(&token[..pos], words);
            split_glued(&token[pos..], words);
            return;
        }
        previous = Some(c);
    }
    if !token.is_empty() {
        words.push(token.to_string());
    }
}

fn is_day_letter(word: &str) -> bool {
    let mut letters = word.chars();
    letters
        .next()
        .is_some_and(|letter| DAY_LETTERS.iter().any(|(day, _)| *day == letter))
        && letters.next().is_none()
}

fn is_hangul(c: char) -> bool {
    ('가'..='힣').contains(&c)
}

fn leading_number(word: &str) -> Option<(u32, &str)> {
    let end = word
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(word.len());
    let number = word[..end].parse::<u32>().ok()?;
    Some((number, &word[end..]))
}

fn counted(word: &str) -> Option<(u32, &str)> {
    if let Some(found) = leading_number(word) {
        return Some(found);
    }
    const NAMED: [(&str, u32); 8] = [
        ("한", 1),
        ("두", 2),
        ("세", 3),
        ("네", 4),
        ("one", 1),
        ("two", 2),
        ("three", 3),
        ("four", 4),
    ];
    NAMED
        .iter()
        .find_map(|(name, value)| word.strip_prefix(name).map(|rest| (*value, rest)))
}

fn date_edge(rest: &str) -> Option<Edge> {
    match rest {
        "" | "은" | "도" | "날" | "과" | "와" | "랑" | "하고" => Some(Edge::Plain),
        "에" | "에는" | "엔" | "날에" | "에만" => Some(Edge::At),
        "부터" => Some(Edge::From),
        "까지" => Some(Edge::Until),
        "의" | "치" | "자" | "'s" => Some(Edge::Content),
        _ => None,
    }
}

fn full_day(word: &str) -> Option<(u32, &str)> {
    for (letter, number) in DAY_LETTERS {
        if let Some(rest) = word
            .strip_prefix(letter)
            .and_then(|rest| rest.strip_prefix("요일"))
        {
            return Some((number % 7, rest));
        }
    }
    None
}

fn english_day(word: &str) -> Option<u32> {
    let base = word.strip_suffix("'s").unwrap_or(word);
    let base = base.strip_suffix('s').unwrap_or(base);
    ENGLISH_DAYS
        .iter()
        .find(|(full, short, _)| base == *full || word == *short)
        .map(|(_, _, number)| *number)
}

fn english_month(word: &str) -> Option<u32> {
    let base = word.trim_end_matches('.');
    (1u32..)
        .zip(ENGLISH_MONTHS)
        .find(|(_, (full, short))| base == *full || base == *short)
        .map(|(number, _)| number)
}

fn ordinal_day(word: &str) -> Option<u32> {
    let (number, rest) = leading_number(word)?;
    ((1..=31).contains(&number) && matches!(rest, "" | "st" | "nd" | "rd" | "th")).then_some(number)
}

fn dates(sentence: &Sentence) -> Vec<DateMention> {
    let mut out: Vec<DateMention> = Vec::new();
    let mut index = 0;
    while index < sentence.words.len() {
        match date_at(sentence, index) {
            Some(mut mention) => {
                if mention.edge != Edge::Content
                    && let Some(edge) = weekday_after_date(sentence, mention.end)
                {
                    mention.end += 1;
                    if edge != Edge::Plain {
                        mention.edge = edge;
                    }
                }
                index = mention.end;
                out.push(mention);
            }
            None => index += 1,
        }
    }
    out
}

fn weekday_after_date(sentence: &Sentence, index: usize) -> Option<Edge> {
    let word = sentence.word(index);
    if let Some((_, rest)) = full_day(word) {
        return date_edge(rest);
    }
    let mut letters = word.chars();
    let letter = letters.next()?;
    if !DAY_LETTERS.iter().any(|(day, _)| *day == letter) {
        return None;
    }
    let ends = index + 1 == sentence.words.len() || sentence.time_follows(index + 1);
    date_edge(letters.as_str()).filter(|_| ends)
}

fn after_edge(word: &str) -> Option<Edge> {
    match word {
        "뒤" | "후" | "뒤에" | "후에" | "뒤엔" | "후엔" | "뒤에는" | "후에는" => {
            Some(Edge::At)
        }
        "뒤부터" | "후부터" => Some(Edge::From),
        _ => None,
    }
}

fn after_quantity(word: &str) -> Option<(&str, &'static [&'static str])> {
    const UNITS: &[&str] = &["초", "분", "시간", "주일", "개월", "주", "달", "년", "일"];
    const NAMES: &[&str] = &[
        "열한", "열두", "한", "두", "세", "네", "다섯", "여섯", "일곱", "여덟", "아홉", "열", "몇",
        "반", "일",
    ];
    if let Some((_, rest)) = leading_number(word) {
        return Some((rest, UNITS));
    }
    NAMES
        .iter()
        .find_map(|name| word.strip_prefix(name))
        .map(|rest| (rest, &UNITS[..8]))
}

fn korean_delay(sentence: &Sentence, start: usize) -> Option<(usize, Edge)> {
    let mut at = start;
    loop {
        let word = sentence.word(at);
        let days = ["하루", "이틀", "사흘", "나흘", "열흘", "보름"]
            .iter()
            .find_map(|name| word.strip_prefix(name));
        let (tail, used) = match days {
            Some(tail) => (tail, 1),
            None => {
                let (rest, units) = after_quantity(word)?;
                let (unit, used) = if rest.is_empty() {
                    (sentence.word(at + 1), 2)
                } else {
                    (rest, 1)
                };
                let tail = units.iter().find_map(|name| unit.strip_prefix(name))?;
                (tail, used)
            }
        };
        at += used;
        if let Some(edge) = after_edge(tail) {
            return Some((at - start, edge));
        }
        if !tail.is_empty() && tail != "반" {
            return None;
        }
        if sentence.word(at) == "반" {
            at += 1;
        }
        if let Some(edge) = after_edge(sentence.word(at)) {
            return Some((at + 1 - start, edge));
        }
    }
}

fn says_when_to_act(sentence: &Sentence, index: usize) -> bool {
    let index = index + usize::from(sentence.word(index) == "다시");
    let word = sentence.word(index);
    word.is_empty()
        || ["알려", "보내", "실행", "돌려", "해줘"]
            .iter()
            .any(|verb| word.starts_with(verb))
        || sentence.time_follows(index)
}

fn vague_delay(sentence: &Sentence, start: usize) -> Option<(usize, Edge)> {
    let word = sentence.word(start);
    let next = sentence.word(start + 1);
    if matches!(word, "이따" | "이따가") {
        return Some((1, Edge::At));
    }
    if matches!(word, "나중에" | "곧") {
        return says_when_to_act(sentence, start + 1).then_some((1, Edge::Plain));
    }
    let rest = ["잠시", "잠깐", "조금", "좀", "한참", "얼마"]
        .iter()
        .find_map(|head| word.strip_prefix(head))?;
    if !rest.is_empty() {
        return after_edge(rest).map(|edge| (1, edge));
    }
    if matches!(next, "있다" | "있다가" | "이따" | "이따가") {
        return Some((2, Edge::At));
    }
    after_edge(next).map(|edge| (2, edge))
}

fn english_duration(word: &str) -> bool {
    english_time_unit(word)
        || matches!(
            word,
            "second"
                | "seconds"
                | "day"
                | "days"
                | "week"
                | "weeks"
                | "month"
                | "months"
                | "year"
                | "years"
        )
}

fn english_delay(sentence: &Sentence, start: usize) -> Option<(usize, Edge)> {
    let word = sentence.word(start);
    let next = sentence.word(start + 1);
    if matches!(word, "in" | "after") {
        let edge = if word == "in" { Edge::At } else { Edge::Plain };
        let mut at = start + 1;
        if sentence.word(at) == "half" {
            at += 1;
        }
        let amount = sentence.word(at);
        if leading_number(amount)
            .is_some_and(|(_, rest)| matches!(rest, "m" | "min" | "mins" | "h" | "hr" | "hrs"))
        {
            return Some((at + 1 - start, edge));
        }
        if counted(amount).is_some() || matches!(amount, "a" | "an") {
            at += 1;
        } else if at == start + 1 {
            return None;
        }
        return english_duration(sentence.word(at)).then_some((at + 1 - start, edge));
    }
    if counted(word).is_some() && english_duration(next) {
        if sentence.word(start + 2) == "later" {
            return Some((3, Edge::At));
        }
        if sentence.word(start + 2) == "from" && sentence.word(start + 3) == "now" {
            return Some((4, Edge::At));
        }
    }
    (word == "later" && (next.is_empty() || next == "today")).then_some((1, Edge::Plain))
}

fn delay_at(sentence: &Sentence, start: usize) -> Option<(usize, Edge)> {
    korean_delay(sentence, start)
        .or_else(|| vague_delay(sentence, start))
        .or_else(|| english_delay(sentence, start))
}

fn date_at(sentence: &Sentence, start: usize) -> Option<DateMention> {
    let word = sentence.word(start);
    let next = sentence.word(start + 1);
    let mention = |end: usize, edge: Edge| DateMention {
        start,
        end,
        edge,
        month_day: None,
        today: false,
        delayed: false,
    };
    if let Some((len, edge)) = delay_at(sentence, start) {
        let modifies = sentence.word(start + len).ends_with('는');
        let mut found = mention(start + len, if modifies { Edge::Content } else { edge });
        found.delayed = true;
        return Some(found);
    }
    for base in [
        "내일모레",
        "내일",
        "낼",
        "모레",
        "글피",
        "오늘",
        "금일",
        "익일",
        "명일",
    ] {
        if let Some(edge) = word.strip_prefix(base).and_then(date_edge) {
            let mut found = mention(start + 1, edge);
            found.today = matches!(base, "오늘" | "금일");
            if next == "할" && sentence.word(start + 2).starts_with('일') {
                found.edge = Edge::Content;
            }
            return Some(found);
        }
    }
    for base in ["tomorrow", "today", "tonight"] {
        if let Some(rest) = word.strip_prefix(base)
            && matches!(rest, "" | "'s")
        {
            let possessive =
                rest == "'s" || matches!(sentence.before(start), "for" | "of" | "from" | "about");
            let mut found = mention(
                start + 1,
                if possessive {
                    Edge::Content
                } else {
                    Edge::Plain
                },
            );
            found.today = base == "today";
            return Some(found);
        }
    }
    if let Some(found) = relative_week(sentence, start) {
        return Some(found);
    }
    if matches!(word, "지난" | "저번" | "last")
        && (english_day(next).is_some()
            || full_day(next).is_some()
            || matches!(next, "week" | "week's" | "month" | "month's" | "주" | "달"))
        && !matches!(sentence.before(start), "every" | "each" | "the")
    {
        return Some(mention(start + 2, Edge::Content));
    }
    if let Some((number, rest)) = leading_number(word) {
        if rest == "월"
            && (1..=12).contains(&number)
            && let Some((day, day_rest)) = leading_number(next)
            && let Some(tail) = day_rest.strip_prefix('일')
            && let Some(edge) = date_edge(tail.strip_suffix("마다").unwrap_or(tail))
        {
            let reference = matches!(sentence.word(start + 2), "기준" | "자" | "기준으로");
            let mut found = mention(start + 2, if reference { Edge::Content } else { edge });
            found.month_day = Some((number, day));
            return Some(found);
        }
        if (1..=31).contains(&number)
            && let Some(tail) = rest.strip_prefix('일')
        {
            return date_edge(tail).map(|edge| mention(start + 1, edge));
        }
        if let Some(found) = numeric_date(word) {
            let mut dated = mention(start + 1, Edge::Plain);
            dated.month_day = Some(found);
            return Some(dated);
        }
    }
    let english = match (english_month(word), english_month(next)) {
        (Some(month), _) => ordinal_day(next).map(|day| (month, day)),
        (None, Some(month)) => ordinal_day(word).map(|day| (month, day)),
        (None, None) => None,
    };
    english.map(|month_day| {
        let mut found = mention(start + 2, Edge::Plain);
        found.month_day = Some(month_day);
        found
    })
}

fn numeric_date(word: &str) -> Option<(u32, u32)> {
    let parts: Vec<&str> = word.trim_end_matches('에').split(['-', '/']).collect();
    let (month, day) = match parts.as_slice() {
        [year, month, day] if year.len() == 4 => (month, day),
        [month, day] if word.contains('/') => (month, day),
        _ => return None,
    };
    let month = month.parse::<u32>().ok()?;
    let day = day.parse::<u32>().ok()?;
    ((1..=12).contains(&month) && (1..=31).contains(&day)).then_some((month, day))
}

fn relative_week(sentence: &Sentence, start: usize) -> Option<DateMention> {
    let word = sentence.word(start);
    let next = sentence.word(start + 1);
    let (mut end, rest) = if matches!(word, "next" | "this") {
        let day = next.strip_suffix("'s").unwrap_or(next);
        if english_day(day).is_none()
            && !matches!(
                day,
                "week" | "month" | "weekend" | "morning" | "afternoon" | "evening"
            )
        {
            return None;
        }
        (start + 2, if next.ends_with("'s") { "'s" } else { "" })
    } else {
        let glued = ["다다음주", "다음주", "이번주", "담주", "다음달", "이번달"]
            .into_iter()
            .find_map(|base| word.strip_prefix(base));
        match glued {
            Some(rest) => (start + 1, rest),
            None if matches!(word, "다음" | "이번" | "다다음") => {
                let rest = next
                    .strip_prefix('주')
                    .or_else(|| next.strip_prefix('달'))?;
                (start + 2, rest)
            }
            None => return None,
        }
    };
    let mut edge = date_edge(rest)?;
    if let Some((_, day_rest)) = full_day(sentence.word(end))
        && let Some(day_edge) = date_edge(day_rest)
    {
        edge = day_edge;
        end += 1;
    }
    Some(DateMention {
        start,
        end,
        edge,
        month_day: None,
        today: false,
        delayed: false,
    })
}

fn is_when(sentence: &Sentence, date: &DateMention) -> bool {
    match date.edge {
        Edge::Content => false,
        Edge::At | Edge::From | Edge::Until => true,
        Edge::Plain => sentence.time_follows(date.end) || !sentence.has_clock(),
    }
}

fn stripped<'a>(word: &'a str, endings: &[&str]) -> (&'a str, bool) {
    endings
        .iter()
        .find_map(|ending| word.strip_suffix(ending).map(|body| (body, true)))
        .unwrap_or((word, false))
}

fn day_item(word: &str) -> Option<DayItem> {
    const MARKS: [char; 4] = [',', '/', '·', 'ㆍ'];
    let (body, joined) = stripped(word, &["이랑", "랑", "하고", "과", "와"]);
    let (body, particle) = stripped(body, &["마다", "에는", "에", "엔"]);
    let body = ["날", "은", "도", "만"]
        .iter()
        .find_map(|ending| {
            body.strip_suffix(ending)
                .filter(|rest| rest.ends_with("요일"))
        })
        .unwrap_or(body);
    let mut item = DayItem {
        days: Vec::new(),
        full: false,
        separated: body.contains(MARKS),
        particle,
        ordered: true,
        joined,
    };
    for segment in body.split(MARKS).filter(|segment| !segment.is_empty()) {
        let named = segment.strip_suffix("요일");
        item.full |= named.is_some();
        let letters = named.unwrap_or(segment);
        if letters.is_empty() {
            return None;
        }
        let mut previous = 0;
        for letter in letters.chars() {
            let number = DAY_LETTERS
                .iter()
                .find(|(day, _)| *day == letter)
                .map(|(_, number)| *number)?;
            item.ordered &= number > previous;
            previous = number;
            item.days.push(number % 7);
        }
    }
    (!item.days.is_empty()).then_some(item)
}

fn listed_days(sentence: &Sentence, start: usize, chained: bool) -> Option<Marker> {
    let word = sentence.word(start);
    let first = day_item(word)?;
    let before = sentence.before(start);
    let led = before == "매주" || chained;
    let mut days = first.days.clone();
    let mut full = first.full;
    let mut separated = first.separated;
    let mut last_full = first.full;
    let mut last_joined = first.joined;
    let mut last_count = first.days.len();
    let mut every = word.ends_with("마다");
    let mut items = 1;
    let mut end = start + 1;
    loop {
        let mut at = end;
        while LIST_MARKS.contains(&sentence.word(at)) {
            at += 1;
        }
        let Some(next) = day_item(sentence.word(at)) else {
            break;
        };
        let tied = at > end || last_joined;
        let loose = !tied && !next.full && (last_full || last_count > 1 || next.days.len() > 1);
        if loose || next.days.len() > 1 && !next.ordered && !next.separated {
            break;
        }
        days.extend_from_slice(&next.days);
        full |= next.full;
        separated |= next.separated || at > end;
        every |= sentence.word(at).ends_with("마다");
        last_full = next.full;
        last_joined = next.joined;
        last_count = next.days.len();
        items += 1;
        end = at + 1;
    }
    let marked = first.separated || first.particle;
    let listed = match (items, first.full, days.len()) {
        (1, true, _) => true,
        (1, false, 1) => before == "매주" || chained && is_day_letter(before),
        (1, false, 2) => marked || led || first.ordered && sentence.time_follows(end),
        (1, false, _) => marked || led || first.ordered,
        _ => full || separated || every || led || days.len() >= 3 || sentence.time_follows(end),
    };
    let lone_name = items == 1 && first.full && days.len() == 1;
    listed.then(|| Marker {
        start,
        end,
        kind: Kind::Days(days),
        strong: !lone_name || every || led || sentence.time_follows(end),
    })
}

fn day_range(from: u32, to: u32) -> Vec<u32> {
    let mut days = vec![from];
    let mut current = from;
    while current != to && days.len() < 7 {
        current = (current + 1) % 7;
        days.push(current);
    }
    days
}

fn day_letter(word: &str) -> Option<u32> {
    let mut letters = word.chars();
    let letter = letters.next()?;
    if !matches!(letters.as_str(), "" | "요일") {
        return None;
    }
    DAY_LETTERS
        .iter()
        .find(|(day, _)| *day == letter)
        .map(|(_, number)| number % 7)
}

fn range_at(sentence: &Sentence, index: usize) -> Option<(Vec<u32>, usize)> {
    let word = sentence.word(index);
    let trimmed = word.trim_end_matches("마다").trim_end_matches('에');
    if let Some((from, to)) = trimmed.split_once(['~', '-']) {
        let ends = day_letter(from)
            .zip(day_letter(to))
            .or_else(|| english_day(from).zip(english_day(to)));
        if let Some((from, to)) = ends {
            return Some((day_range(from, to), index + 1));
        }
    }
    let next = sentence.word(index + 1);
    if let Some(from) = word.strip_suffix("부터").and_then(day_letter)
        && let Some(to) = next.split("까지").next().and_then(day_letter)
    {
        return Some((day_range(from, to), index + 2));
    }
    if matches!(next, "to" | "through" | "thru" | "~" | "-")
        && let Some(from) = english_day(word).or_else(|| day_letter(word))
        && let Some(to) =
            english_day(sentence.word(index + 2)).or_else(|| day_letter(sentence.word(index + 2)))
    {
        return Some((day_range(from, to), index + 3));
    }
    None
}

fn day_marker(sentence: &Sentence, start: usize, chained: bool) -> Option<Marker> {
    let word = sentence.word(start);
    let before = sentence.before(start);
    let led = matches!(before, "매주" | "every" | "each" | "on") || chained;
    let marker = |end: usize, days: Vec<u32>, strong: bool| Marker {
        start,
        end,
        kind: Kind::Days(days),
        strong: strong || led || sentence.time_follows(end),
    };
    if let Some((days, end)) = range_at(sentence, start) {
        return Some(marker(end, days, true));
    }
    if let Some(found) = listed_days(sentence, start, chained) {
        return Some(found);
    }
    if day_item(word).is_some() {
        return None;
    }
    let named: Vec<u32> = DAY_LETTERS
        .iter()
        .filter(|(letter, _)| word.contains(&format!("{letter}요일")))
        .map(|(_, number)| number % 7)
        .collect();
    if !named.is_empty() {
        return Some(marker(start + 1, named, word.contains("마다")));
    }
    let parts: Vec<&str> = word.split([',', '/', '&', '+']).collect();
    if parts.len() > 1
        && let Some(days) = parts
            .iter()
            .map(|part| english_day(part))
            .collect::<Option<Vec<u32>>>()
    {
        return Some(marker(start + 1, days, true));
    }
    let after = if matches!(sentence.word(start + 1), "and" | "&" | "+") {
        start + 2
    } else {
        start + 1
    };
    let followed = english_day(sentence.word(after)).is_some();
    for (full, short, number) in ENGLISH_DAYS {
        let plural = word == format!("{full}s") || word == format!("{full}s'");
        let short_form = word == short && (led || followed);
        if (word.starts_with(full) && !word.ends_with("'s")) || short_form {
            return Some(marker(start + 1, vec![number], plural));
        }
    }
    if matches!(word, "주말" | "주말마다" | "주말에" | "주말에는" | "주말엔") {
        return Some(marker(start + 1, vec![0, 6], word != "주말"))
            .filter(|found| found.strong || before == "매주");
    }
    if word == "weekends" || (word == "weekend" && matches!(before, "every" | "each" | "the")) {
        return Some(marker(start + 1, vec![0, 6], true));
    }
    None
}

fn markers(sentence: &Sentence, dates: &[DateMention]) -> Vec<Marker> {
    let mut out: Vec<Marker> = Vec::new();
    let mut index = 0;
    while index < sentence.words.len() {
        if let Some(date) = dates
            .iter()
            .find(|date| date.start <= index && index < date.end)
        {
            if date.month_day.is_some()
                && (sentence.word(date.end - 1).ends_with("마다")
                    || matches!(sentence.before(date.start), "every" | "each"))
            {
                out.push(Marker {
                    start: date.start,
                    end: date.end,
                    kind: Kind::Year,
                    strong: true,
                });
            }
            index = date.end;
            continue;
        }
        let chained = out.last().is_some_and(|last| {
            matches!(last.kind, Kind::Days(_)) && sentence.only_time_between(last.end, index)
        });
        let found = cycle_marker(sentence, index)
            .or_else(|| day_marker(sentence, index, chained))
            .filter(|found| found.end > index);
        match found {
            Some(marker) => {
                index = marker.end;
                out.push(marker);
            }
            None => index += 1,
        }
    }
    for index in (1..out.len()).rev() {
        let (head, tail) = out.split_at_mut(index);
        if let (Some(earlier), Some(later)) = (head.last_mut(), tail.first())
            && later.strong
            && matches!(earlier.kind, Kind::Days(_))
            && matches!(later.kind, Kind::Days(_))
            && sentence.only_time_between(earlier.end, later.start)
        {
            earlier.strong = true;
        }
    }
    out
}

fn cycle_marker(sentence: &Sentence, start: usize) -> Option<Marker> {
    let word = sentence.word(start);
    let next = sentence.word(start + 1);
    let third = sentence.word(start + 2);
    let once = |first: &str, second: &str| {
        matches!(first, "한" | "1") && second.starts_with('번') || first.starts_with("1회")
    };
    let marker = |len: usize, kind: Kind, strong: bool| {
        Some(Marker {
            start,
            end: start + len,
            kind,
            strong,
        })
    };
    if matches!(
        word,
        "매일"
            | "매일매일"
            | "매일마다"
            | "날마다"
            | "하루마다"
            | "1일마다"
            | "24시간마다"
            | "everyday"
    ) {
        return marker(1, Kind::Daily, true);
    }
    if let Some(len) = interval_length(sentence, start) {
        return marker(len, Kind::Interval, true);
    }
    if word == "daily" {
        return marker(1, Kind::Daily, sentence.adverb(start));
    }
    if matches!(word, "every" | "each") {
        return match next {
            "day" | "morning" | "night" | "evening" | "afternoon" => marker(2, Kind::Daily, true),
            "weekday" => marker(2, Kind::Weekdays, true),
            "week" => marker(2, Kind::Week, true),
            "month" => marker(2, Kind::Month, true),
            "year" => marker(2, Kind::Year, true),
            _ => None,
        };
    }
    if word == "once" && matches!(next, "a" | "per" | "every") {
        return match third {
            "day" => marker(3, Kind::Daily, true),
            "week" => marker(3, Kind::Week, true),
            "month" => marker(3, Kind::Month, true),
            "year" => marker(3, Kind::Year, true),
            _ => None,
        };
    }
    if matches!(word, "하루" | "하루에") && once(next, third) {
        return marker(2, Kind::Daily, true);
    }
    if matches!(word, "일주일에" | "주에") && once(next, third) {
        return marker(2, Kind::Week, true);
    }
    if word == "주" && next.starts_with("1회") {
        return marker(2, Kind::Week, true);
    }
    if word == "달" && next.starts_with("에") && once(third, sentence.word(start + 3)) {
        return marker(3, Kind::Month, true);
    }
    if sentence.before(start) == "한" && word == "달에" && once(next, third) {
        return marker(2, Kind::Month, true);
    }
    if word == "월" && next.starts_with("1회") {
        return marker(2, Kind::Month, true);
    }
    if word.contains("평일") || word.contains("주중") {
        return marker(1, Kind::Weekdays, true);
    }
    if matches!(word, "weekday" | "weekdays") {
        return marker(1, Kind::Weekdays, true);
    }
    if word == "주말" && (next.starts_with("제외") || next.starts_with("빼")) {
        return marker(2, Kind::Weekdays, true);
    }
    if word == "except" && next.starts_with("weekend") {
        return marker(2, Kind::Weekdays, true);
    }
    if word.starts_with("매주") || matches!(word, "주마다" | "1주마다" | "일주일마다")
    {
        return marker(1, Kind::Week, true);
    }
    if word == "weekly" {
        return marker(1, Kind::Week, sentence.adverb(start));
    }
    if word.contains("매월")
        || word.contains("매달")
        || matches!(word, "달마다" | "1개월마다" | "한달마다")
    {
        return marker(1, Kind::Month, true);
    }
    if word == "monthly" {
        return marker(1, Kind::Month, sentence.adverb(start));
    }
    if matches!(word, "매년" | "매해" | "해마다" | "yearly" | "annually") {
        return marker(1, Kind::Year, true);
    }
    None
}

fn english_time_unit(word: &str) -> bool {
    matches!(
        word,
        "min" | "mins" | "minute" | "minutes" | "hr" | "hrs" | "hour" | "hours"
    )
}

fn interval_length(sentence: &Sentence, start: usize) -> Option<usize> {
    let word = sentence.word(start);
    let next = sentence.word(start + 1);
    if matches!(word, "매시간" | "매시" | "시간마다" | "매분" | "hourly") {
        return Some(1);
    }
    if word == "매" && (next.starts_with("시간") || next.starts_with("분마다") || next == "분")
    {
        return Some(2);
    }
    if matches!(word, "every" | "each") {
        if english_time_unit(next) {
            return Some(2);
        }
        let counted_unit = english_time_unit(sentence.word(start + 2));
        return (counted(next).is_some() && counted_unit).then_some(3);
    }
    let (_, rest) = counted(word)?;
    let (unit, used) = if rest.is_empty() {
        (next, 2)
    } else {
        (rest, 1)
    };
    let tail = unit
        .strip_prefix("분")
        .or_else(|| unit.strip_prefix("시간"))?;
    let after = sentence.word(start + used);
    let repeats = tail.starts_with("마다")
        || matches!(tail, "" | "에")
            && (after.starts_with("마다")
                || after.starts_with("간격")
                || after.starts_with("한번")
                || after.starts_with("1번")
                || matches!(after, "한" | "1")
                    && sentence.word(start + used + 1).starts_with('번'));
    repeats.then_some(used)
}

fn blockers(sentence: &Sentence) -> Vec<Blocker> {
    (0..sentence.words.len())
        .filter_map(|index| {
            period_blocker(sentence, index)
                .or_else(|| position_blocker(sentence, index))
                .or_else(|| holiday_blocker(sentence, index))
                .or_else(|| count_blocker(sentence, index))
                .or_else(|| excluded_blocker(sentence, index))
        })
        .collect()
}

fn period_blocker(sentence: &Sentence, start: usize) -> Option<Blocker> {
    let word = sentence.word(start);
    let next = sentence.word(start + 1);
    let blocker = |qualifier: bool| {
        Some(Blocker {
            start,
            reason: Unreadable::Period,
            qualifier,
        })
    };
    let repeats = |first: &str, second: &str| {
        first.starts_with("마다")
            || first == "간격"
            || first == "간격으로"
            || (first == "한" && second.starts_with('번'))
    };
    for base in ["격주", "격일", "격월"] {
        if let Some(rest) = word.strip_prefix(base) {
            return blocker(matches!(rest, "로" | "마다"));
        }
    }
    if word.starts_with("분기마다") || word.starts_with("반기마다") || word.ends_with("초마다")
    {
        return blocker(true);
    }
    if matches!(word, "매" | "매번") && (next.starts_with("분기") || next.starts_with("반기"))
    {
        return blocker(true);
    }
    if matches!(word, "biweekly" | "bi-weekly" | "fortnightly" | "quarterly") {
        return blocker(false);
    }
    if matches!(word, "every" | "each") {
        let unit = sentence.word(start + 2);
        let counted_unit = counted(next).is_some_and(|(n, rest)| n >= 2 && rest.is_empty())
            && matches!(unit, "days" | "weeks" | "months" | "years");
        if next == "other" || next == "quarter" || next == "fortnight" || counted_unit {
            return blocker(true);
        }
        return None;
    }
    if word == "하루" && next.starts_with("걸러") {
        return blocker(true);
    }
    for base in ["이틀", "사흘", "나흘", "열흘", "보름"] {
        if let Some(rest) = word.strip_prefix(base)
            && (rest == "마다" || rest == "에" && repeats(next, sentence.word(start + 2)))
        {
            return blocker(true);
        }
    }
    let (number, rest) = counted(word)?;
    let (unit, tail) = ["주일", "개월", "시간", "일", "주", "달", "년", "분"]
        .iter()
        .find_map(|unit| rest.strip_prefix(unit).map(|tail| (*unit, tail)))
        .unwrap_or_else(|| {
            ["주일", "개월", "주", "달"]
                .iter()
                .find_map(|unit| next.strip_prefix(unit).map(|tail| (*unit, tail)))
                .filter(|_| rest.is_empty())
                .unwrap_or(("", ""))
        });
    let too_long = match unit {
        "" => false,
        "시간" => number > 24,
        "분" => number > 59 && number != 60,
        _ => number >= 2,
    };
    let before = sentence.before(start);
    let dated = before.contains("매월")
        || before.contains("매달")
        || leading_number(before).is_some_and(|(_, rest)| rest == "월");
    if !too_long || unit == "일" && dated {
        return None;
    }
    let after = if rest.is_empty() {
        start + 2
    } else {
        start + 1
    };
    let spelled = tail.starts_with("마다")
        || (matches!(tail, "" | "에") && repeats(sentence.word(after), sentence.word(after + 1)));
    spelled.then_some(Blocker {
        start,
        reason: Unreadable::Period,
        qualifier: true,
    })
}

fn position_blocker(sentence: &Sentence, start: usize) -> Option<Blocker> {
    let word = sentence.word(start);
    let next = sentence.word(start + 1);
    let third = sentence.word(start + 2);
    let blocker = |qualifier: bool| {
        Some(Blocker {
            start,
            reason: Unreadable::MonthPosition,
            qualifier,
        })
    };
    if ["말일마다", "월말마다", "매월말", "매달말"]
        .iter()
        .any(|head| word.starts_with(head))
    {
        return blocker(true);
    }
    let month_before = (0..start).any(|index| {
        let earlier = sentence.word(index);
        (earlier.contains("매월") || earlier.contains("매달"))
            && sentence.only_time_between(index + 1, start)
    });
    if month_before
        && (word.starts_with("말일")
            || matches!(word, "말" | "말에" | "마지막") && !next.starts_with("주"))
    {
        return blocker(true);
    }
    if matches!(word, "말일에" | "말일엔" | "월말에" | "월말엔")
        || matches!(word, "말일" | "월말")
            && (sentence.time_follows(start + 1) || !sentence.has_clock())
    {
        return blocker(false);
    }
    let ordinal = matches!(
        word,
        "첫" | "첫째"
            | "첫째주"
            | "둘째"
            | "둘째주"
            | "셋째"
            | "셋째주"
            | "넷째"
            | "넷째주"
            | "마지막"
            | "첫번째"
            | "두번째"
    );
    if ordinal {
        let after_week = next.starts_with('주') || matches!(next, "번째");
        if (after_week
            && (full_day(third).is_some() || full_day(sentence.word(start + 3)).is_some()))
            || (word.ends_with('주') && full_day(next).is_some())
            || (month_before && full_day(next).is_some())
        {
            return blocker(true);
        }
    }
    if leading_number(word).is_some_and(|(_, rest)| rest == "주차") && full_day(next).is_some() {
        return blocker(true);
    }
    if matches!(word, "first" | "second" | "third" | "fourth" | "last")
        && !next.ends_with("'s")
        && english_day(next).is_some()
        && (matches!(sentence.before(start), "every" | "each" | "the") || word != "last")
    {
        return blocker(true);
    }
    if word == "last" && next == "day" && third == "of" {
        return blocker(false);
    }
    if word == "end" && next == "of" && matches!(third, "every" | "each") {
        return blocker(false);
    }
    None
}

fn holiday_blocker(sentence: &Sentence, start: usize) -> Option<Blocker> {
    let word = sentence.word(start);
    let next = sentence.word(start + 1);
    let skipped = |value: &str| {
        ["제외", "빼", "말고", "포함"]
            .iter()
            .any(|verb| value.starts_with(verb))
    };
    let named = (word.starts_with("공휴일") && skipped(next))
        || (["영업일", "근무일"].iter().any(|base| {
            word.strip_prefix(base)
                .is_some_and(|rest| rest == "마다" || sentence.before(start) == "매")
        }))
        || (matches!(word, "매영업일" | "매근무일"))
        || (word == "business" && next.starts_with("day"))
        || (matches!(word, "except" | "excluding" | "skip") && next.starts_with("holiday"));
    named.then_some(Blocker {
        start,
        reason: Unreadable::Holiday,
        qualifier: true,
    })
}

fn count_blocker(sentence: &Sentence, start: usize) -> Option<Blocker> {
    let word = sentence.word(start);
    let next = sentence.word(start + 1);
    let many = |value: &str| {
        counted(value)
            .is_some_and(|(n, rest)| n >= 2 && (rest.starts_with('번') || rest.starts_with('회')))
            || counted(value).is_some_and(|(n, rest)| n >= 2 && rest.is_empty())
    };
    let korean = matches!(word, "주" | "일주일에" | "하루" | "하루에" | "달에" | "월")
        && many(next)
        && (next.contains('번')
            || next.contains('회')
            || sentence.word(start + 2).starts_with('번'));
    let english = word == "twice" && matches!(next, "a" | "per" | "daily" | "weekly" | "monthly");
    let times = counted(word).is_some_and(|(n, _)| n >= 2)
        && next == "times"
        && matches!(sentence.word(start + 2), "a" | "per");
    (korean || english || times).then_some(Blocker {
        start,
        reason: Unreadable::CountPerPeriod,
        qualifier: false,
    })
}

fn excluded_blocker(sentence: &Sentence, start: usize) -> Option<Blocker> {
    let word = sentence.word(start);
    let next = sentence.word(start + 1);
    let korean = full_day(word).is_some()
        && ["제외", "빼", "말고", "뺀"]
            .iter()
            .any(|verb| next.starts_with(verb));
    let english = matches!(word, "except" | "excluding") && english_day(next).is_some();
    (korean || english).then_some(Blocker {
        start,
        reason: Unreadable::ExcludedDay,
        qualifier: true,
    })
}

fn blocks(sentence: &Sentence, blocker: &Blocker, lead: Option<&Marker>) -> bool {
    let Some(lead) = lead else {
        return true;
    };
    if blocker.reason == Unreadable::Period
        && lead.kind == Kind::Daily
        && blocker.start >= lead.end
        && (lead.end..blocker.start).any(|index| sentence.is_time(index))
        && sentence.word(blocker.start + 1).ends_with('는')
    {
        return false;
    }
    if blocker.qualifier || blocker.start < lead.end {
        return true;
    }
    match (&lead.kind, blocker.reason) {
        (Kind::Month | Kind::Week, Unreadable::MonthPosition) => {
            sentence.only_time_between(lead.end, blocker.start)
        }
        (Kind::Month | Kind::Week, _) => blocker.start == lead.end,
        _ => false,
    }
}

fn date_numbers(word: &str) -> Vec<u32> {
    let Some(first) = word.find(|c: char| c.is_ascii_digit()) else {
        return Vec::new();
    };
    let Some(last) = word.rfind('일').filter(|last| *last > first) else {
        return Vec::new();
    };
    let number = |text: &str| {
        text.trim_end_matches('일')
            .parse::<u32>()
            .ok()
            .filter(|day| (1..=31).contains(day))
    };
    let mut days = Vec::new();
    for part in word[first..last].split([',', '/', '·', 'ㆍ']) {
        match part.split_once(['~', '-']) {
            Some((from, to)) => match number(from).zip(number(to)) {
                Some((from, to)) if from <= to => days.extend(from..=to),
                _ => return Vec::new(),
            },
            None => match number(part) {
                Some(day) => days.push(day),
                None => return Vec::new(),
            },
        }
    }
    days
}

fn month_days(sentence: &Sentence, lead: &Marker) -> Vec<u32> {
    let mut days = Vec::new();
    if let Some(first) = (lead.start..sentence.words.len())
        .find(|index| !date_numbers(sentence.word(*index)).is_empty())
    {
        let mut earlier = first;
        while earlier > lead.end
            && let Ok(day) = sentence.before(earlier).parse::<u32>()
            && (1..=31).contains(&day)
        {
            days.push(day);
            earlier -= 1;
        }
        let mut index = first;
        loop {
            let found = date_numbers(sentence.word(index));
            if found.is_empty() {
                break;
            }
            days.extend(found);
            index += 1;
            if matches!(sentence.word(index), "and" | "과" | "랑" | "그리고" | "및") {
                index += 1;
            }
        }
    }
    if days.is_empty() {
        let numbered = |index: usize| {
            let word = sentence.word(index);
            if sentence.is_time(index) || sentence.before(index) == "at" {
                return None;
            }
            ordinal_day(word)
        };
        if let Some(first) = (0..sentence.words.len()).find(|index| numbered(*index).is_some()) {
            let mut index = first;
            while let Some(day) = numbered(index) {
                days.push(day);
                index += 1;
                if sentence.word(index) == "and" {
                    index += 1;
                    if sentence.word(index) == "the" {
                        index += 1;
                    }
                }
            }
        }
    }
    days.sort_unstable();
    days.dedup();
    if days.is_empty() {
        days.push(1);
    }
    days
}

fn week_days(sentence: &Sentence, markers: &[Marker], first: usize) -> Vec<u32> {
    let mut days = Vec::new();
    let mut reached = markers.get(first).map_or(0, |marker| marker.start);
    for marker in &markers[first..] {
        let Kind::Days(found) = &marker.kind else {
            continue;
        };
        if !days.is_empty() && !sentence.only_time_between(reached, marker.start) {
            break;
        }
        days.extend_from_slice(found);
        reached = marker.end;
    }
    days.sort_unstable();
    days.dedup();
    days
}

fn weekly(days: Vec<u32>) -> Repeat {
    if days == [1, 2, 3, 4, 5] {
        Repeat::Weekdays
    } else {
        Repeat::Weekly(days)
    }
}

fn yearly_date(sentence: &Sentence, dates: &[DateMention]) -> Option<(u32, u32)> {
    let mut found: Option<((u32, u32), usize)> = None;
    for date in dates {
        let Some(month_day) = date.month_day else {
            continue;
        };
        match found {
            None => found = Some((month_day, date.end)),
            Some((first, end)) => {
                if month_day != first && sentence.only_time_between(end, date.start) {
                    return None;
                }
            }
        }
    }
    found.map(|(month_day, _)| month_day)
}

fn repeat_from(
    sentence: &Sentence,
    dates: &[DateMention],
    markers: &[Marker],
    at: usize,
    lead: &Marker,
) -> Result<Repeat, Unreadable> {
    let specific = markers.get(at + 1).filter(|next| next.start == lead.end);
    Ok(match &lead.kind {
        Kind::Daily | Kind::Interval => match specific.map(|next| &next.kind) {
            Some(Kind::Weekdays) => Repeat::Weekdays,
            Some(Kind::Days(_)) => weekly(week_days(sentence, markers, at + 1)),
            _ => Repeat::Daily,
        },
        Kind::Weekdays => Repeat::Weekdays,
        Kind::Days(_) => weekly(week_days(sentence, markers, at)),
        Kind::Week => week_after(sentence, markers, at),
        Kind::Month => Repeat::Monthly(month_days(sentence, lead)),
        Kind::Year => {
            let (month, day) = yearly_date(sentence, dates).ok_or(Unreadable::YearlyDate)?;
            Repeat::Yearly { month, day }
        }
    })
}

pub(crate) fn read_repeat(text: &str) -> Result<Repeat, Unreadable> {
    let sentence = Sentence::read(text);
    let dates = dates(&sentence);
    let markers = markers(&sentence, &dates);
    if markers.iter().any(|marker| marker.kind == Kind::Interval) && sentence.bounded_clock() {
        return Err(Unreadable::Bounded);
    }
    let interval = markers.iter().find(|marker| {
        let word = sentence.word(marker.start);
        let worded = matches!(word, "매시간" | "매시" | "매분" | "hourly")
            || word == "every" && matches!(sentence.word(marker.start + 1), "hour" | "minute");
        marker.kind == Kind::Interval && !(worded && sentence.numbered_time_before(marker.start))
    });
    let lead_at = markers.iter().position(|marker| {
        marker.strong
            && marker.kind != Kind::Interval
            && interval.is_none_or(|every| marker.start < every.start || marker.start == every.end)
    });
    let lead = lead_at.and_then(|at| markers.get(at));
    if let Some(blocker) = blockers(&sentence)
        .iter()
        .find(|blocker| blocks(&sentence, blocker, lead))
    {
        return Err(blocker.reason);
    }
    let yearly = markers.iter().any(|marker| marker.kind == Kind::Year);
    let repeating = lead.is_some() || interval.is_some();
    for date in &dates {
        let opens_cycle = date.start == 0 && markers.iter().any(|marker| marker.start == date.end);
        if date.delayed && date.edge != Edge::Content && repeating && opens_cycle {
            return Err(Unreadable::Bounded);
        }
        if !is_when(&sentence, date) || yearly && date.month_day.is_some() {
            continue;
        }
        let bounds = date.edge == Edge::Until || date.edge == Edge::From && !date.today;
        let limits = sentence.time_follows(date.end)
            || sentence.asks(date.end)
            || markers.iter().any(|marker| marker.start == date.end);
        match lead {
            None if interval.is_none() => return Err(Unreadable::OneTime),
            _ if bounds && limits => return Err(Unreadable::Bounded),
            None if interval.is_some_and(|every| every.start == date.end) => {
                return Err(Unreadable::OneTime);
            }
            _ => {}
        }
    }
    let single = (0..sentence.words.len()).any(|index| {
        matches!(sentence.word(index), "한번만" | "1회만" | "once")
            || sentence.word(index) == "한" && sentence.word(index + 1).starts_with("번만")
    });
    if single && lead.is_none() && interval.is_none() {
        return Err(Unreadable::OneTime);
    }
    let repeat = match lead_at.zip(lead) {
        Some((at, lead)) => repeat_from(&sentence, &dates, &markers, at, lead)?,
        None if interval.is_some() => Repeat::Daily,
        None => return Ok(weak_repeat(&sentence, &markers)),
    };
    if interval.is_none() {
        return Ok(repeat);
    }
    let days = match repeat {
        Repeat::Daily => None,
        Repeat::Weekdays => Some(vec![1, 2, 3, 4, 5]),
        Repeat::Weekly(days) => Some(days),
        _ => return Err(Unreadable::Interval),
    };
    Ok(Repeat::Interval { days })
}

fn week_after(sentence: &Sentence, markers: &[Marker], at: usize) -> Repeat {
    let named = markers
        .iter()
        .enumerate()
        .skip(at + 1)
        .find(|(_, marker)| matches!(marker.kind, Kind::Days(_) | Kind::Weekdays));
    match named {
        Some((_, marker)) if marker.kind == Kind::Weekdays => Repeat::Weekdays,
        Some((index, _)) => weekly(week_days(sentence, markers, index)),
        None => Repeat::Weekly(vec![1]),
    }
}

fn weak_repeat(sentence: &Sentence, markers: &[Marker]) -> Repeat {
    if let Some(month) = markers.iter().find(|marker| marker.kind == Kind::Month) {
        return Repeat::Monthly(month_days(sentence, month));
    }
    let mut days: Vec<u32> = markers
        .iter()
        .filter_map(|marker| match &marker.kind {
            Kind::Days(found) => Some(found.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    days.sort_unstable();
    days.dedup();
    if days.is_empty() {
        Repeat::Daily
    } else {
        weekly(days)
    }
}

pub(crate) fn daily_after_delay(text: &str) -> bool {
    let sentence = Sentence::read(text);
    let dates = dates(&sentence);
    let Some(delay) = dates.iter().find(|date| date.delayed) else {
        return false;
    };
    let daily = markers(&sentence, &dates)
        .iter()
        .find(|marker| marker.strong)
        .is_some_and(|marker| marker.kind == Kind::Daily && marker.start >= delay.end);
    daily && !sentence.numbered_time_before(sentence.words.len())
}

pub(crate) fn is_schedule_word(word: &str) -> bool {
    matches!(
        word,
        "매년"
            | "매해"
            | "해마다"
            | "날마다"
            | "주말"
            | "주말마다"
            | "주말에"
            | "매시간"
            | "매시"
    ) || day_item(word).is_some_and(|item| {
        item.separated
            || item.particle
            || item.full && item.joined
            || item.ordered && item.days.len() >= 3
    }) || leading_number(word).is_some_and(|(_, rest)| rest == "월")
}
