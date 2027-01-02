const DAY_LETTERS: [char; 7] = ['일', '월', '화', '수', '목', '금', '토'];

const DAYPARTS: [&str; 8] = ["새벽", "아침", "오전", "점심", "낮", "오후", "저녁", "밤"];

const NOW_WORDS: [&str; 5] = ["내일", "모레", "글피", "오늘", "금일"];

const ENGLISH_DAYS: [(&str, &str, u32); 7] = [
    ("sunday", "sun", 0),
    ("monday", "mon", 1),
    ("tuesday", "tue", 2),
    ("wednesday", "wed", 3),
    ("thursday", "thu", 4),
    ("friday", "fri", 5),
    ("saturday", "sat", 6),
];

const ENGLISH_MONTHS: [(&str, &str, u32); 12] = [
    ("january", "jan", 1),
    ("february", "feb", 2),
    ("march", "mar", 3),
    ("april", "apr", 4),
    ("may", "may", 5),
    ("june", "jun", 6),
    ("july", "jul", 7),
    ("august", "aug", 8),
    ("september", "sep", 9),
    ("october", "oct", 10),
    ("november", "nov", 11),
    ("december", "dec", 12),
];

const MONTH_LENGTHS: [u32; 12] = [31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

const KOREAN_COUNTS: [&str; 11] = [
    "한", "두", "세", "네", "다섯", "여섯", "일곱", "여덟", "아홉", "열", "몇",
];

const ENGLISH_COUNTS: [&str; 11] = [
    "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "few",
];

const CONNECTORS: [&str; 13] = [
    "과",
    "와",
    "및",
    "랑",
    "하고",
    "그리고",
    "·",
    "ㆍ",
    "/",
    "&",
    "+",
    ",",
    "and",
];

const PARTICLES: [&str; 9] = ["에는", "에만", "마다", "에", "은", "는", "도", "만", "로"];

const CYCLE_WORDS: [&str; 12] = [
    "매일",
    "매주",
    "매주말",
    "매월",
    "매달",
    "매년",
    "매해",
    "daily",
    "weekly",
    "monthly",
    "yearly",
    "annually",
];

const DAY_PARTICLES: [&str; 13] = [
    "마다", "에는", "에만", "에", "과", "와", "랑", "하고", "부터", "까지", "은", "는", "만",
];

const CLOCK_TAILS: [&str; 12] = [
    "", "에", "에는", "부터", "까지", "와", "과", "랑", "마다", "경", "쯤", "에만",
];

const EVERY_UNITS: [&str; 7] = ["분", "시간", "일", "주", "주일", "개월", "달"];

const WEEKDAYS: [u32; 5] = [1, 2, 3, 4, 5];

const WEEKEND: [u32; 2] = [0, 6];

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
pub(crate) enum Change {
    Weekly(Vec<u32>),
    Monthly(Vec<u32>),
    Yearly {
        month: u32,
        day: u32,
    },
    Interval {
        minute: String,
        hour: String,
        days: Option<Vec<u32>>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Revision {
    pub(crate) change: Change,
    pub(crate) task: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Mark {
    Clock,
    Range,
    Bound,
    Once,
    Daily,
    Week,
    Month,
    Year,
    Filler,
    MonthDays(Vec<u32>),
    Days {
        days: Vec<u32>,
        listed: bool,
    },
    Date {
        month_day: Option<(u32, u32)>,
        bound: bool,
        every: bool,
    },
    Hourly(u32),
    Minutes(u32),
    Hours(u32),
    Refuse(Unreadable),
}

impl Mark {
    const fn repeats(&self) -> bool {
        matches!(
            self,
            Self::Daily
                | Self::Week
                | Self::Month
                | Self::Year
                | Self::MonthDays(_)
                | Self::Days { .. }
                | Self::Hourly(_)
                | Self::Minutes(_)
                | Self::Hours(_)
        )
    }

    const fn steps(&self) -> bool {
        matches!(self, Self::Hourly(_) | Self::Minutes(_) | Self::Hours(_))
    }
}

type Unit = (usize, Vec<Mark>);

struct Words {
    words: Vec<String>,
    origins: Vec<usize>,
}

impl Words {
    fn read(text: &str) -> Self {
        let mut words = Vec::new();
        let mut origins = Vec::new();
        for (index, raw) in text.split_whitespace().enumerate() {
            let mut lower = raw.to_ascii_lowercase();
            for letter in DAY_LETTERS {
                lower = lower.replace(&format!("({letter})"), " ");
            }
            for piece in lower.split_whitespace() {
                let piece = piece.trim_matches(['.', ',', '!', '?', '"', '\'', '(', ')']);
                if piece.is_empty() {
                    continue;
                }
                let mut pieces = Vec::new();
                split_glued(piece, &mut pieces);
                for word in pieces {
                    words.push(word.to_string());
                    origins.push(index);
                }
            }
        }
        Self { words, origins }
    }

    fn len(&self) -> usize {
        self.words.len()
    }

    fn at(&self, index: usize) -> &str {
        self.words.get(index).map_or("", String::as_str)
    }

    fn before(&self, index: usize) -> &str {
        index
            .checked_sub(1)
            .map_or("", |previous| self.at(previous))
    }
}

fn split_glued<'a>(word: &'a str, pieces: &mut Vec<&'a str>) {
    for head in NOW_WORDS.iter().chain(&DAYPARTS) {
        if let Some(rest) = word.strip_prefix(head)
            && (rest.starts_with(|c: char| c.is_ascii_digit())
                || NOW_WORDS.contains(head) && DAYPARTS.iter().any(|part| rest.starts_with(part)))
        {
            pieces.push(head);
            split_glued(rest, pieces);
            return;
        }
    }
    pieces.push(word);
}

fn strip_particle<'a>(word: &'a str, particles: &[&'static str]) -> (&'a str, &'static str) {
    particles
        .iter()
        .find_map(|particle| {
            word.strip_suffix(*particle)
                .filter(|core| !core.is_empty())
                .map(|core| (core, *particle))
        })
        .unwrap_or((word, ""))
}

fn digits(word: &str) -> (Option<u32>, &str) {
    let end = word
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(word.len());
    if end == 0 || end > 4 {
        return (None, word);
    }
    let (number, rest) = word.split_at(end);
    (number.parse().ok(), rest)
}

fn english_day(word: &str) -> Option<u32> {
    let stem = word
        .strip_suffix('s')
        .filter(|_| word.len() > 3)
        .unwrap_or(word);
    if stem == "thur" {
        return Some(4);
    }
    ENGLISH_DAYS
        .iter()
        .find(|(long, short, _)| stem == *long || stem == *short)
        .map(|(_, _, day)| *day)
}

fn english_month(word: &str) -> Option<u32> {
    ENGLISH_MONTHS
        .iter()
        .find(|(long, short, _)| word == *long || word == *short)
        .map(|(_, _, month)| *month)
}

fn week_order(day: u32) -> u32 {
    if day == 0 { 7 } else { day }
}

fn span(first: u32, last: u32) -> Vec<u32> {
    let length = (last + 7 - first) % 7;
    (0..=length).map(|step| (first + step) % 7).collect()
}

fn day_letter(mark: char) -> Option<u32> {
    (0..)
        .zip(DAY_LETTERS)
        .find_map(|(day, letter)| (letter == mark).then_some(day))
}

fn korean_letters(core: &str) -> Option<(Vec<u32>, bool, bool)> {
    let mut days: Vec<u32> = Vec::new();
    let mut plain = true;
    let mut named = false;
    let mut ranged = false;
    let mut rest = core;
    while let Some(mark) = rest.chars().next() {
        rest = &rest[mark.len_utf8()..];
        if let Some(day) = day_letter(mark) {
            match days.last().copied().filter(|_| ranged) {
                Some(first) => {
                    days.extend(span(first, day));
                    ranged = false;
                }
                None => days.push(day),
            }
            if let Some(after) = rest.strip_prefix("요일") {
                rest = after;
                named = true;
                plain = false;
            }
        } else if matches!(mark, ',' | '·' | 'ㆍ' | '/' | '&' | '+') && !days.is_empty() {
            plain = false;
        } else if matches!(mark, '~' | '-' | '–') && !days.is_empty() {
            plain = false;
            ranged = true;
        } else {
            return None;
        }
    }
    (!days.is_empty() && !ranged).then_some((days, plain, named))
}

struct DayWord {
    days: Vec<u32>,
    plain: bool,
    named: bool,
    particle: &'static str,
}

fn korean_day(word: &str) -> Option<DayWord> {
    let (core, particle) = DAY_PARTICLES
        .iter()
        .find_map(|particle| {
            word.strip_suffix(*particle)
                .filter(|core| korean_letters(core).is_some())
                .map(|core| (core, *particle))
        })
        .unwrap_or((word, ""));
    korean_letters(core).map(|(days, plain, named)| DayWord {
        days,
        plain,
        named,
        particle,
    })
}

fn english_list(word: &str) -> Option<Vec<u32>> {
    for mark in ['-', '~', '–'] {
        if let Some((first, last)) = word.split_once(mark)
            && let (Some(first), Some(last)) = (english_day(first), english_day(last))
        {
            return Some(span(first, last));
        }
    }
    let days: Option<Vec<u32>> = word
        .split([',', '/', '&'])
        .filter(|part| !part.is_empty())
        .map(english_day)
        .collect();
    days.filter(|days| !days.is_empty())
}

fn is_time_word(word: &str) -> bool {
    let (number, rest) = digits(word);
    DAYPARTS.iter().any(|part| word.starts_with(part))
        || matches!(word, "정오" | "자정" | "noon" | "midnight")
        || word.contains("마다")
        || number.is_some() && (rest.starts_with('시') || rest.starts_with(':'))
}

fn schedule_follows(words: &Words, index: usize) -> bool {
    let word = words.at(index);
    index >= words.len()
        || is_time_word(word)
        || english_day(word).is_some()
        || korean_day(word).is_some_and(|day| day.named)
}

fn day_run(words: &Words, start: usize) -> Option<Unit> {
    let mut days: Vec<u32> = Vec::new();
    let mut weekend = false;
    let mut opened: Option<u32> = None;
    let mut until_only = false;
    let mut count = 0;
    let mut first_compact = false;
    let mut at = start;
    loop {
        let word = words.at(at);
        let base = strip_particle(word, &["에는", "마다", "에"]).0;
        let last = days.last().copied().filter(|_| at > start);
        let dash = matches!(word, "~" | "-" | "–");
        if matches!(base, "주말" | "평일" | "주중")
            || matches!(word, "weekend" | "weekends" | "weekday" | "weekdays")
        {
            if base == "주말" || word.starts_with("weekend") {
                days.extend(WEEKEND);
                weekend = true;
            } else {
                days.extend(WEEKDAYS);
            }
            at += 1;
        } else if let Some(found) = korean_day(word) {
            if count == 0 {
                first_compact = found.plain && found.days.len() >= 2;
            }
            match found.particle {
                "까지" => match opened.take() {
                    Some(first) => {
                        days.extend(found.days.first().into_iter().flat_map(|&d| span(first, d)));
                    }
                    None => until_only = true,
                },
                "부터" => opened = found.days.first().copied(),
                _ => days.extend(found.days),
            }
            count += 1;
            at += 1;
        } else if let Some(found) = english_list(word) {
            days.extend(found);
            count += 1;
            at += 1;
        } else if let Some(first) = last.filter(|_| dash || word == "to")
            && let Some(next) = english_day(words.at(at + 1))
        {
            days.extend(span(first, next));
            at += 2;
        } else if let Some(first) = last.filter(|_| dash)
            && let Some(next) = korean_day(words.at(at + 1))
        {
            days.extend(next.days.first().into_iter().flat_map(|&d| span(first, d)));
            at += 2;
        } else if at > start
            && CONNECTORS.contains(&word)
            && (korean_day(words.at(at + 1)).is_some() || english_day(words.at(at + 1)).is_some())
        {
            at += 1;
        } else {
            break;
        }
    }
    if at == start {
        return None;
    }
    let used = at - start;
    if opened.is_some() || until_only {
        return Some((used, vec![Mark::Bound]));
    }
    days.sort_unstable();
    days.dedup();
    if days.is_empty() {
        return None;
    }
    if count == 1
        && !weekend
        && let Some(head) = korean_day(words.at(start))
    {
        if head.plain && head.days.len() == 1 && head.particle != "마다" {
            return None;
        }
        let ordered = head
            .days
            .windows(2)
            .all(|pair| week_order(pair[0]) < week_order(pair[1]));
        let scheduled = head.days.len() >= 3 && ordered
            || head.particle == "마다"
            || words.before(start).starts_with("매주")
            || is_time_word(words.at(at));
        if first_compact && !head.named && !scheduled {
            return None;
        }
    }
    if weekend
        && count == 0
        && used == 1
        && words.at(start) == "주말"
        && !words.before(start).starts_with("매주")
        && !schedule_follows(words, at)
    {
        return None;
    }
    let listed = weekend || days.len() >= 2 && count > 0;
    Some((used, vec![Mark::Days { days, listed }]))
}

const fn one_date(month_day: Option<(u32, u32)>, bound: bool, every: bool) -> Mark {
    Mark::Date {
        month_day,
        bound,
        every,
    }
}

fn dated(words: &Words, start: usize) -> Option<(usize, Mark)> {
    if matches!(
        words.at(start),
        "until" | "till" | "from" | "starting" | "through"
    ) {
        if let Some((used, Mark::Date { month_day, .. })) = dated_body(words, start + 1) {
            return Some((used + 1, one_date(month_day, true, false)));
        }
        if english_day(words.at(start + 1)).is_some() {
            return Some((2, Mark::Bound));
        }
        return None;
    }
    dated_body(words, start)
}

fn dated_body(words: &Words, start: usize) -> Option<(usize, Mark)> {
    let word = words.at(start);
    let next = words.at(start + 1);
    let (base, suffix) = strip_particle(word, &["부터", "까지", "에는", "에", "은", "도"]);
    let bound = matches!(suffix, "부터" | "까지");
    if matches!(base, "내일" | "모레" | "글피" | "tomorrow" | "today") {
        return Some((1, one_date(None, bound, false)));
    }
    if matches!(base, "오늘" | "금일") {
        let mark = if suffix == "부터" {
            Mark::Filler
        } else {
            one_date(None, bound, false)
        };
        return Some((1, mark));
    }
    if matches!(base, "다음" | "이번") && strip_particle(next, &["에는", "에"]).0 == "주" {
        return Some((2, one_date(None, false, false)));
    }
    if matches!(base, "다음주" | "이번주") {
        return Some((1, one_date(None, bound, false)));
    }
    if matches!(word, "next" | "this")
        && (english_day(next).is_some() || matches!(next, "week" | "month"))
    {
        return Some((2, one_date(None, false, false)));
    }
    let (number, rest) = digits(word);
    if let Some(month) = number
        && let Some(tail) = rest.strip_prefix('월')
    {
        let (used, day_word) = if tail.is_empty() {
            (2, next)
        } else {
            (1, tail)
        };
        if let (Some(day), after) = digits(day_word)
            && let Some(mark) = after.strip_prefix('일')
            && matches!(mark, "" | "에" | "은" | "부터" | "까지" | "마다")
        {
            let bound = matches!(mark, "부터" | "까지");
            return Some((used, one_date(Some((month, day)), bound, mark == "마다")));
        }
    }
    if let Some(month) = number
        && let Some(after) = rest.strip_prefix('/')
        && let (Some(day), tail) = digits(after)
        && (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && matches!(tail, "" | "에")
    {
        return Some((1, one_date(Some((month, day)), false, false)));
    }
    if number.is_some_and(|year| year >= 1900)
        && matches!(
            word.as_bytes(),
            [
                b'0'..=b'9',
                b'0'..=b'9',
                b'0'..=b'9',
                b'0'..=b'9',
                b'-',
                b'0'..=b'9',
                b'0'..=b'9',
                b'-',
                b'0'..=b'9',
                b'0'..=b'9',
                ..
            ]
        )
    {
        return Some((1, one_date(None, false, false)));
    }
    if matches!(next, "뒤" | "후" | "뒤에" | "후에")
        && (number.is_some() && rest == "일" || matches!(word, "일주일" | "하루" | "이틀" | "사흘"))
    {
        return Some((2, one_date(None, false, false)));
    }
    if number.is_some_and(|day| (1..=31).contains(&day))
        && let Some(mark) = rest.strip_prefix('일')
        && matches!(mark, "" | "에" | "부터" | "까지")
    {
        return Some((1, one_date(None, matches!(mark, "부터" | "까지"), false)));
    }
    if word == "in"
        && digits(next).0.is_some()
        && matches!(words.at(start + 2), "day" | "days" | "weeks")
    {
        return Some((3, one_date(None, false, false)));
    }
    if let Some(month) = english_month(word)
        && let (Some(day), after) = digits(next)
        && matches!(after, "" | "st" | "nd" | "rd" | "th")
    {
        return Some((2, one_date(Some((month, day)), false, false)));
    }
    None
}

fn date_unit(words: &Words, start: usize) -> Option<Unit> {
    let (used, mark) = dated(words, start)?;
    if !matches!(mark, Mark::Date { .. }) {
        return Some((used, vec![mark]));
    }
    let last = words.at(start + used - 1);
    let adverbial = ["에", "에는", "부터", "까지", "마다", "은", "도"]
        .iter()
        .any(|particle| last.ends_with(particle));
    let first = words.at(start);
    let written_date = !first.is_ascii() || digits(first).0.is_some();
    let modifies_task = written_date
        && !adverbial
        && !words.before(start).starts_with('매')
        && !schedule_follows(words, start + used);
    let mark = if modifies_task { Mark::Filler } else { mark };
    Some((used, vec![mark]))
}

fn refusal(words: &Words, start: usize) -> Option<(usize, Mark)> {
    let word = words.at(start);
    let next = words.at(start + 1);
    let third = words.at(start + 2);
    let base = strip_particle(word, &PARTICLES).0;
    let (number, rest) = digits(word);
    let refuse = |used: usize, reason| {
        Some((
            used.min(words.len().saturating_sub(start)),
            Mark::Refuse(reason),
        ))
    };
    let weekdays_only = || Mark::Days {
        days: WEEKDAYS.to_vec(),
        listed: true,
    };
    let spaced = usize::from(next == "한");
    if matches!(word, "격주" | "격일" | "격월" | "분기" | "말일" | "월말")
        && !words.before(start).starts_with('매')
        && !schedule_follows(words, start + 1)
    {
        return None;
    }
    if matches!(
        base,
        "격주" | "격일" | "격월" | "분기" | "biweekly" | "fortnightly"
    ) {
        return refuse(1, Unreadable::Period);
    }
    if word == "every" && next == "other" {
        return refuse(3, Unreadable::Period);
    }
    if matches!(word, "이틀에" | "사흘에" | "나흘에") && matches!(next, "한" | "한번") {
        return refuse(2 + spaced, Unreadable::Period);
    }
    if word == "두" && next == "주에" {
        return refuse(2, Unreadable::Period);
    }
    if matches!(base, "말일" | "월말" | "매월말" | "매월말일" | "매달말") {
        return refuse(1, Unreadable::MonthPosition);
    }
    if word == "마지막" && (next.starts_with('날') || next.starts_with('주'))
        || matches!(word, "첫째" | "둘째" | "셋째" | "넷째" | "첫")
            && (next.starts_with('주') || next.starts_with("번째"))
    {
        return refuse(2, Unreadable::MonthPosition);
    }
    if matches!(word, "first" | "second" | "third" | "fourth" | "last")
        && third == "of"
        && (english_day(next).is_some() || next == "day")
    {
        return refuse(3, Unreadable::MonthPosition);
    }
    if base.starts_with("영업일") {
        return refuse(1, Unreadable::Holiday);
    }
    if word == "business" && matches!(next, "day" | "days") {
        return refuse(2, Unreadable::Holiday);
    }
    if next.starts_with("제외") || next.starts_with('빼') {
        if base == "주말" {
            return Some((2, weekdays_only()));
        }
        if matches!(base, "공휴일" | "휴일") {
            return refuse(2, Unreadable::Holiday);
        }
        if korean_day(base).is_some_and(|day| day.named) {
            return refuse(2, Unreadable::ExcludedDay);
        }
    }
    if matches!(word, "except" | "excluding") {
        if matches!(next, "weekend" | "weekends") {
            return Some((2, weekdays_only()));
        }
        if matches!(next, "holiday" | "holidays") {
            return refuse(2, Unreadable::Holiday);
        }
        if english_day(next).is_some() {
            return refuse(2, Unreadable::ExcludedDay);
        }
    }
    if matches!(word, "일주일에" | "주") {
        if next == "한번" || next == "한" && third.starts_with('번') {
            return Some((2 + spaced, Mark::Week));
        }
        if let (Some(times), mark) = digits(next)
            && (mark.starts_with('번') || mark.starts_with('회'))
        {
            let mark = if times == 1 {
                Mark::Week
            } else {
                Mark::Refuse(Unreadable::CountPerPeriod)
            };
            return Some((2, mark));
        }
        if KOREAN_COUNTS.contains(&next) && third.starts_with('번') {
            return refuse(3, Unreadable::CountPerPeriod);
        }
    }
    if matches!(word, "매분" | "시간마다" | "분마다") {
        return refuse(1, Unreadable::Interval);
    }
    if (KOREAN_COUNTS.contains(&word) || word == "반")
        && ["시간마다", "시간에", "분마다"]
            .iter()
            .any(|unit| next.starts_with(unit))
    {
        return refuse(2, Unreadable::Interval);
    }
    if number.is_none()
        && KOREAN_COUNTS.iter().any(|count| word.starts_with(count))
        && (word.ends_with("시간마다") || word.ends_with("분마다"))
    {
        return refuse(1, Unreadable::Interval);
    }
    if number.is_some() && rest == "분에" && matches!(next, "한" | "한번") {
        return refuse(2 + spaced, Unreadable::Interval);
    }
    if number.is_some() && rest == "분" && next.starts_with("간격") {
        return refuse(2, Unreadable::Interval);
    }
    None
}

const fn every_minutes(number: u32) -> Mark {
    match number {
        1..=59 => Mark::Minutes(number),
        60 => Mark::Hourly(0),
        _ => Mark::Refuse(Unreadable::Period),
    }
}

const fn every_hours(number: u32) -> Mark {
    match number {
        1..=23 => Mark::Hours(number),
        24 => Mark::Daily,
        _ => Mark::Refuse(Unreadable::Period),
    }
}

fn only_every_one(number: u32, single: Mark) -> Mark {
    if number == 1 {
        single
    } else {
        Mark::Refuse(Unreadable::Period)
    }
}

fn interval_unit(words: &Words, start: usize) -> Option<Unit> {
    let word = words.at(start);
    let next = words.at(start + 1);
    let one = |used, mark| Some((used, vec![mark]));
    if let (Some(number), rest) = digits(word) {
        match (rest, next) {
            ("분", "마다") => return one(2, every_minutes(number)),
            ("시간", "마다") => return one(2, every_hours(number)),
            ("분마다", _) => return one(1, every_minutes(number)),
            ("시간마다", _) => return one(1, every_hours(number)),
            ("일마다", _) => return one(1, only_every_one(number, Mark::Daily)),
            ("주마다" | "주일마다", _) => return one(1, only_every_one(number, Mark::Week)),
            ("개월마다" | "달마다", _) => {
                return one(1, only_every_one(number, Mark::Month));
            }
            ("주에", _) if number >= 2 => return one(1, Mark::Refuse(Unreadable::Period)),
            _ => {}
        }
    }
    if matches!(word, "매시간" | "매시") || word == "매" && matches!(next, "시간" | "시간마다")
    {
        let used = if word == "매" { 2 } else { 1 };
        if let (Some(minute @ 0..=59), "분" | "분에") = digits(words.at(start + used)) {
            return one(used + 1, Mark::Hourly(minute));
        }
        return one(used, Mark::Hourly(0));
    }
    if let Some(tail) = word.strip_prefix("매시")
        && let (Some(minute @ 0..=59), "분" | "분에") = digits(tail)
    {
        return one(1, Mark::Hourly(minute));
    }
    if word == "hourly" {
        return one(1, Mark::Hourly(0));
    }
    if word != "every" {
        return None;
    }
    if next == "hour" {
        return one(2, Mark::Hourly(0));
    }
    if next == "minute" {
        return one(2, Mark::Refuse(Unreadable::Interval));
    }
    let unit = words.at(start + 2).trim_end_matches('s');
    if ENGLISH_COUNTS.contains(&next)
        && matches!(unit, "minute" | "hour" | "day" | "week" | "month")
    {
        return one(3, Mark::Refuse(Unreadable::Interval));
    }
    let (Some(number), "") = digits(next) else {
        return None;
    };
    let mark = match unit {
        "minute" | "min" => match number {
            1..=59 => Mark::Minutes(number),
            60 => Mark::Hourly(0),
            _ => Mark::Refuse(Unreadable::Interval),
        },
        "hour" | "hr" => every_hours(number),
        "day" => only_every_one(number, Mark::Daily),
        "week" => only_every_one(number, Mark::Week),
        "month" => only_every_one(number, Mark::Month),
        _ => return None,
    };
    one(3, mark)
}

fn month_days(word: &str) -> Option<Vec<u32>> {
    let core = ["마다", "에는", "에", "과", "와"]
        .iter()
        .find_map(|particle| word.strip_suffix(particle))
        .unwrap_or(word);
    let core = ["st", "nd", "rd", "th"]
        .iter()
        .find_map(|ordinal| {
            core.strip_suffix(ordinal)
                .filter(|number| number.chars().all(|c| c.is_ascii_digit()))
        })
        .unwrap_or(core);
    let mut days: Vec<u32> = Vec::new();
    let mut opened: Option<u32> = None;
    let mut number = String::new();
    for mark in core.chars().chain(['\0']) {
        if mark.is_ascii_digit() {
            number.push(mark);
            continue;
        }
        if !number.is_empty() {
            let value: u32 = number.parse().ok()?;
            if !(1..=31).contains(&value) {
                return None;
            }
            match opened.take() {
                Some(first) => {
                    if first > value {
                        return None;
                    }
                    days.extend(first..=value);
                }
                None => days.push(value),
            }
            number.clear();
        }
        if matches!(mark, '~' | '-') {
            opened = Some(*days.last()?);
        } else if !matches!(mark, '일' | ',' | '·' | 'ㆍ' | '/' | '&' | '+' | '\0') {
            return None;
        }
    }
    (!days.is_empty() && opened.is_none()).then_some(days)
}

fn looks_like_month_range(word: &str) -> bool {
    let core = ["마다", "에는", "에", "과", "와"]
        .iter()
        .find_map(|particle| word.strip_suffix(particle))
        .unwrap_or(word);
    core.starts_with(|c: char| c.is_ascii_digit())
        && core.contains(['~', '-'])
        && core.chars().all(|c| {
            c.is_ascii_digit() || matches!(c, '~' | '-' | '일' | ',' | '·' | 'ㆍ' | '/' | '&' | '+')
        })
}

fn monthly_unit(words: &Words, start: usize, after: usize) -> Unit {
    let mut at = after;
    let mut days: Vec<u32> = Vec::new();
    let mut ranged = false;
    loop {
        let word = words.at(at);
        if word == "on" && words.at(at + 1) == "the" {
            at += 2;
            continue;
        }
        let dash = matches!(word, "~" | "-");
        if !days.is_empty() && (dash || CONNECTORS.contains(&word)) {
            ranged = ranged || dash;
            at += 1;
            continue;
        }
        let Some(found) = month_days(word) else {
            if looks_like_month_range(word) {
                return (
                    at + 1 - start,
                    vec![Mark::Refuse(Unreadable::MonthPosition)],
                );
            }
            break;
        };
        if ranged && let (Some(&first), Some(&last)) = (days.last(), found.first()) {
            if first > last {
                return (
                    at + 1 - start,
                    vec![Mark::Refuse(Unreadable::MonthPosition)],
                );
            }
            days.extend(first..=last);
            ranged = false;
        }
        days.extend(found);
        at += 1;
    }
    if ranged {
        return (at - start, vec![Mark::Refuse(Unreadable::MonthPosition)]);
    }
    let mut marks = vec![Mark::Month];
    if !days.is_empty() {
        days.sort_unstable();
        days.dedup();
        marks.push(Mark::MonthDays(days));
    }
    (at - start, marks)
}

fn cycle(words: &Words, start: usize) -> Option<Unit> {
    let word = words.at(start);
    let next = words.at(start + 1);
    let base = strip_particle(word, &PARTICLES).0;
    let every = word == "every";
    if matches!(base, "매일" | "daily") || word == "날마다" {
        return Some((1, vec![Mark::Daily]));
    }
    if every && next == "day" {
        return Some((2, vec![Mark::Daily]));
    }
    if base == "매주말" {
        let weekend = Mark::Days {
            days: WEEKEND.to_vec(),
            listed: true,
        };
        return Some((1, vec![Mark::Week, weekend]));
    }
    if matches!(base, "매주" | "weekly") || word == "주마다" {
        return Some((1, vec![Mark::Week]));
    }
    if every && next == "week" {
        return Some((2, vec![Mark::Week]));
    }
    if every && next == "month" {
        return Some(monthly_unit(words, start, start + 2));
    }
    if matches!(base, "매월" | "매달" | "monthly") {
        return Some(monthly_unit(words, start, start + 1));
    }
    if matches!(base, "매년" | "매해" | "yearly" | "annually") || word == "해마다" {
        return Some((1, vec![Mark::Year]));
    }
    if every && english_month(next).is_some() {
        return Some((1, vec![Mark::Year]));
    }
    if every
        && (english_day(next).is_some()
            || english_list(next).is_some()
            || matches!(next, "weekend" | "weekday" | "weekends" | "weekdays"))
    {
        return Some((1, vec![Mark::Week]));
    }
    None
}

fn clock_at(words: &Words, start: usize) -> Option<(usize, &str)> {
    if words.at(start) == "at" {
        if let Some((used, tail)) = clock_body(words, start + 1) {
            return Some((used + 1, tail));
        }
        return matches!(digits(words.at(start + 1)), (Some(0..=23), "")).then_some((2, ""));
    }
    clock_body(words, start)
}

fn clock_body(words: &Words, start: usize) -> Option<(usize, &str)> {
    let word = words.at(start);
    let next = words.at(start + 1);
    if matches!(
        strip_particle(word, &PARTICLES).0,
        "정오" | "자정" | "noon" | "midnight"
    ) {
        return Some((1, ""));
    }
    let (number, rest) = digits(word);
    let number = number?;
    if let Some(after) = rest.strip_prefix('시')
        && !rest.starts_with("시간")
        && number <= 24
    {
        let (minute, mark) = digits(after);
        let written = minute
            .and(mark.strip_prefix('분'))
            .or_else(|| after.strip_prefix('반'));
        let mut tail = written.unwrap_or(after);
        if !CLOCK_TAILS.contains(&tail) {
            return None;
        }
        let mut used = 1;
        if written.is_none() {
            if let Some(left) = next
                .strip_prefix('반')
                .filter(|left| matches!(*left, "" | "에" | "부터" | "까지"))
            {
                used = 2;
                tail = left;
            } else if let (Some(_), mark) = digits(next)
                && let Some(left) = mark.strip_prefix('분')
                && matches!(left, "" | "에" | "과" | "와" | "부터" | "까지" | "에는")
            {
                used = 2;
                tail = left;
            }
        }
        return Some((used, tail));
    }
    let half = matches!(next, "am" | "pm");
    if let Some(after) = rest.strip_prefix(':') {
        let (minute, mark) = digits(after);
        let minute = minute?;
        if number > 23 || minute > 59 {
            return None;
        }
        if matches!(mark, "am" | "pm") {
            return (1..=12).contains(&number).then_some((1, ""));
        }
        if !CLOCK_TAILS.contains(&mark) {
            return None;
        }
        if half && mark.is_empty() {
            return (1..=12).contains(&number).then_some((2, ""));
        }
        return Some((1, mark));
    }
    if matches!(rest, "am" | "pm") {
        return (1..=12).contains(&number).then_some((1, ""));
    }
    (rest.is_empty() && half && (1..=12).contains(&number)).then_some((2, ""))
}

fn clock_unit(words: &Words, start: usize) -> Option<Unit> {
    let (used, tail) = clock_at(words, start)?;
    if tail == "부터" {
        let mut at = start + used;
        while DAYPARTS.contains(&words.at(at)) {
            at += 1;
        }
        if let Some((end, "까지")) = clock_at(words, at) {
            return Some((at + end - start, vec![Mark::Range]));
        }
    }
    Some((used, vec![Mark::Clock]))
}

fn filler_unit(words: &Words, start: usize) -> Option<Unit> {
    let word = words.at(start);
    (DAYPARTS.contains(&strip_particle(word, &["에는", "에"]).0)
        || matches!(word, "on" | "the" | "of" | "every" | "에" | "그리고"))
    .then(|| (1, vec![Mark::Filler]))
}

fn unit(words: &Words, start: usize) -> Option<Unit> {
    if start >= words.len() {
        return None;
    }
    if let Some((used, mark)) = refusal(words, start) {
        return Some((used, vec![mark]));
    }
    date_unit(words, start)
        .or_else(|| interval_unit(words, start))
        .or_else(|| cycle(words, start))
        .or_else(|| clock_unit(words, start))
        .or_else(|| day_run(words, start))
        .or_else(|| filler_unit(words, start))
}

fn after_clock_unit(words: &Words, start: usize) -> Option<Unit> {
    if let Some((used, mark)) = refusal(words, start)
        && matches!(
            mark,
            Mark::Days { .. } | Mark::Refuse(Unreadable::Holiday | Unreadable::ExcludedDay)
        )
    {
        return Some((used, vec![mark]));
    }
    let word = words.at(start);
    if matches!(word, "한번만" | "1회만" | "once") {
        return Some((1, vec![Mark::Once]));
    }
    if matches!(word, "한" | "1") && words.at(start + 1).starts_with("번만") {
        return Some((2, vec![Mark::Once]));
    }
    if matches!(word, "until" | "till" | "from" | "starting" | "through") {
        return date_unit(words, start);
    }
    None
}

fn scan(words: &Words, start: usize) -> (usize, Vec<Mark>) {
    let mut marks = Vec::new();
    let mut at = start;
    let mut closed = false;
    while let Some((used, found)) = if closed {
        after_clock_unit(words, at)
    } else {
        unit(words, at)
    } {
        at += used;
        closed = closed || found.contains(&Mark::Clock);
        marks.extend(found);
    }
    (at, marks)
}

fn scan_to_end(words: &Words, start: usize, failed: &mut [[bool; 2]]) -> Option<Vec<Mark>> {
    let mut marks = Vec::new();
    let mut path: Vec<(usize, usize)> = Vec::new();
    let mut at = start;
    let mut closed = false;
    while at < words.len() {
        let slot = usize::from(closed);
        if failed[at][slot] {
            for (state_at, state_slot) in path {
                failed[state_at][state_slot] = true;
            }
            return None;
        }
        path.push((at, slot));
        let step = if closed {
            after_clock_unit(words, at)
        } else {
            unit(words, at)
        };
        let Some((used, found)) = step.filter(|(used, _)| *used > 0 && at + *used <= words.len())
        else {
            for (state_at, state_slot) in path {
                failed[state_at][state_slot] = true;
            }
            return None;
        };
        at += used;
        closed = closed || found.contains(&Mark::Clock);
        marks.extend(found);
    }
    (at == words.len()).then_some(marks)
}

fn edge_phrases(words: &Words) -> (usize, Vec<Vec<Mark>>) {
    let (front_end, front) = scan(words, 0);
    let mut found = Vec::new();
    if front_end > 0 {
        found.push(front);
    }
    let mut failed = vec![[false; 2]; words.len() + 1];
    let back = (front_end..words.len()).find_map(|start| scan_to_end(words, start, &mut failed));
    found.extend(back);
    (front_end, found)
}

fn repeats_after_task(words: &Words) -> bool {
    let (end, front) = scan(words, 0);
    let timed = front
        .iter()
        .any(|mark| matches!(mark, Mark::Clock | Mark::Range));
    let named = front.iter().any(|mark| *mark != Mark::Filler);
    named
        && !timed
        && (end..words.len()).any(|index| {
            let word = words.at(index);
            matches!(word, "every" | "날마다" | "주마다" | "해마다")
                || CYCLE_WORDS.contains(&strip_particle(word, &PARTICLES).0)
        })
}

fn governing_marks(phrases: &[Vec<Mark>]) -> Vec<Mark> {
    let clocked = |marks: &[Mark]| {
        marks
            .iter()
            .any(|mark| matches!(mark, Mark::Clock | Mark::Range))
    };
    let any_clocked = phrases.iter().any(|marks| clocked(marks));
    let governs = |marks: &[Mark]| !any_clocked || clocked(marks);
    let mut marks: Vec<Mark> = phrases
        .iter()
        .filter(|phrase| governs(phrase))
        .flatten()
        .cloned()
        .collect();
    if !marks.iter().any(Mark::repeats) {
        let others = phrases
            .iter()
            .filter(|phrase| !governs(phrase))
            .flatten()
            .filter(|mark| mark.repeats())
            .cloned();
        marks.extend(others);
    }
    marks
}

fn sorted_days<'a>(found: impl Iterator<Item = &'a Vec<u32>>) -> Vec<u32> {
    let mut days: Vec<u32> = found.flatten().copied().collect();
    days.sort_unstable();
    days.dedup();
    days
}

fn yearly(marks: &[Mark]) -> Result<Change, Unreadable> {
    let mut named: Vec<(u32, u32)> = marks
        .iter()
        .filter_map(|mark| match mark {
            Mark::Date { month_day, .. } => *month_day,
            _ => None,
        })
        .collect();
    named.sort_unstable();
    named.dedup();
    let [(month, day)] = named[..] else {
        return Err(Unreadable::YearlyDate);
    };
    let length = MONTH_LENGTHS
        .iter()
        .zip(1..)
        .find_map(|(length, number)| (number == month).then_some(*length));
    if length.is_some_and(|length| (1..=length).contains(&day)) {
        Ok(Change::Yearly { month, day })
    } else {
        Err(Unreadable::YearlyDate)
    }
}

fn names_every_unit(words: &Words) -> bool {
    (0..words.len()).any(|index| {
        let word = words.at(index);
        let next = words.at(index + 1);
        if let (Some(number), rest) = digits(word)
            && let Some(unit) = rest.strip_suffix("마다")
            && EVERY_UNITS.contains(&unit)
            && !matches!(
                (number, unit),
                (24, "시간") | (1, "일") | (1, "주") | (1, "주일") | (1, "개월") | (1, "달")
            )
        {
            return true;
        }
        if KOREAN_COUNTS.contains(&word)
            && next
                .strip_suffix("마다")
                .is_some_and(|unit| EVERY_UNITS.contains(&unit))
        {
            return true;
        }
        if KOREAN_COUNTS.iter().any(|count| word.starts_with(count))
            && (word.ends_with("시간마다") || word.ends_with("달마다"))
        {
            return true;
        }
        let (number, rest) = digits(next);
        let counted = number.is_some() && rest.is_empty() || ENGLISH_COUNTS.contains(&next);
        let unit = words.at(index + 2).trim_end_matches('s');
        word == "every"
            && counted
            && matches!(
                unit,
                "minute" | "min" | "hour" | "hr" | "day" | "week" | "month"
            )
            && !matches!(
                (number, unit),
                (Some(24), "hour") | (Some(1), "day") | (Some(1), "week") | (Some(1), "month")
            )
    })
}

fn decide(
    words: &Words,
    phrases: &[Vec<Mark>],
    found_clock: bool,
    fell_back: bool,
    already_monthly: bool,
) -> Result<Option<Change>, Unreadable> {
    let marks = governing_marks(phrases);
    if let Some(reason) = marks.iter().find_map(|mark| match mark {
        Mark::Refuse(reason) => Some(*reason),
        _ => None,
    }) {
        return Err(reason);
    }
    let bounded = marks
        .iter()
        .any(|mark| matches!(mark, Mark::Bound | Mark::Date { bound: true, .. }));
    if bounded || marks.contains(&Mark::Range) && marks.iter().any(Mark::steps) {
        return Err(Unreadable::Bounded);
    }
    if marks.contains(&Mark::Year)
        || marks
            .iter()
            .any(|mark| matches!(mark, Mark::Date { every: true, .. }))
    {
        return yearly(&marks).map(Some);
    }
    let single =
        marks.contains(&Mark::Once) || marks.iter().any(|mark| matches!(mark, Mark::Date { .. }));
    let recurring = [Mark::Daily, Mark::Week, Mark::Month];
    if single && !recurring.iter().any(|mark| marks.contains(mark)) {
        return Err(Unreadable::OneTime);
    }
    let dates = sorted_days(marks.iter().filter_map(|mark| match mark {
        Mark::MonthDays(days) => Some(days),
        _ => None,
    }));
    if !dates.is_empty() {
        return Ok(Some(Change::Monthly(dates)));
    }
    let days = sorted_days(marks.iter().filter_map(|mark| match mark {
        Mark::Days { days, .. } => Some(days),
        _ => None,
    }));
    if let Some(step) = marks.iter().find(|mark| mark.steps()) {
        let chosen = (!days.is_empty() && days.len() < 7).then_some(days);
        let (minute, hour) = match step {
            Mark::Hourly(minute) if !found_clock => (minute.to_string(), "*".to_string()),
            Mark::Minutes(number) if chosen.is_some() => (format!("*/{number}"), "*".to_string()),
            Mark::Hours(number) if chosen.is_some() => ("0".to_string(), format!("*/{number}")),
            _ => return Ok(None),
        };
        return Ok(Some(Change::Interval {
            minute,
            hour,
            days: chosen,
        }));
    }
    let listed = sorted_days(marks.iter().filter_map(|mark| match mark {
        Mark::Days { days, listed: true } => Some(days),
        _ => None,
    }));
    if !listed.is_empty() {
        return Ok(Some(Change::Weekly(listed)));
    }
    if days.is_empty() && marks.contains(&Mark::Week) {
        return Ok(Some(Change::Weekly(vec![1])));
    }
    if dates.is_empty() && marks.contains(&Mark::Month) {
        return Ok((!already_monthly).then(|| Change::Monthly(vec![1])));
    }
    if fell_back && names_every_unit(words) {
        return Err(Unreadable::Interval);
    }
    Ok(None)
}

pub(crate) fn revise(
    text: &str,
    found_clock: bool,
    fell_back: bool,
    already_monthly: bool,
) -> Result<Option<Revision>, Unreadable> {
    let words = Words::read(text);
    if repeats_after_task(&words) {
        return Ok(None);
    }
    let (front_end, phrases) = edge_phrases(&words);
    let Some(change) = decide(&words, &phrases, found_clock, fell_back, already_monthly)? else {
        return Ok(None);
    };
    let task_from = front_end
        .checked_sub(1)
        .and_then(|last| words.origins.get(last))
        .map_or(0, |origin| origin + 1);
    let task = text
        .split_whitespace()
        .skip(task_from)
        .collect::<Vec<_>>()
        .join(" ");
    Ok(Some(Revision { change, task }))
}

pub(crate) fn with_numeric_counts(text: &str) -> String {
    let mut read: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let counted = KOREAN_COUNTS
            .iter()
            .zip(1..=10)
            .find_map(|(count, number)| {
                let unit = word.strip_prefix(count)?;
                ["시간마다", "시간"]
                    .contains(&unit)
                    .then(|| format!("{number}{unit}"))
            });
        match (counted, read.last_mut()) {
            (Some(counted), _) => read.push(counted),
            (None, Some(last)) if word.starts_with("시간마다") || word == "시간" => {
                match KOREAN_COUNTS
                    .iter()
                    .zip(1..=10)
                    .find(|(count, _)| *count == last)
                {
                    Some((_, number)) => *last = format!("{number}{word}"),
                    None => read.push(word.to_string()),
                }
            }
            (None, _) => read.push(word.to_string()),
        }
    }
    read.join(" ")
}

const SPELLED_HOURS: [(&str, u32); 12] = [
    ("열두", 12),
    ("열한", 11),
    ("열", 10),
    ("아홉", 9),
    ("여덟", 8),
    ("일곱", 7),
    ("여섯", 6),
    ("다섯", 5),
    ("네", 4),
    ("세", 3),
    ("두", 2),
    ("한", 1),
];

const NAMED_CLOCKS: [(&str, (u32, u32)); 4] = [
    ("정오", (12, 0)),
    ("자정", (0, 0)),
    ("noon", (12, 0)),
    ("midnight", (0, 0)),
];

const CLOCK_JOINS: [&str; 21] = [
    ",", "·", "ㆍ", "・", "、", "/", "~", "-", "&", "와", "과", "랑", "하고", "이나", "나", "및",
    "또는", "부터", "에서", "and", "or",
];

pub(crate) fn stated_clocks(text: &str) -> Vec<Option<(u32, u32)>> {
    let text = text.to_ascii_lowercase();
    let mut clocks: Vec<Option<(u32, u32)>> = NAMED_CLOCKS
        .iter()
        .filter(|(name, _)| {
            text.match_indices(name)
                .any(|(at, _)| !text[..at].ends_with(char::is_alphabetic))
        })
        .map(|(_, clock)| Some(*clock))
        .collect();
    for (at, mark) in text.char_indices() {
        let after = &text[at + mark.len_utf8()..];
        let Some((before, hour)) = hour_before(&text[..at], mark) else {
            continue;
        };
        if mark == '시' && after.starts_with('간') {
            continue;
        }
        let read = match mark {
            '시' => minute_after_hour(after),
            ':' => after
                .get(..2)
                .filter(|_| !after[2..].starts_with(|c: char| c.is_ascii_digit()))
                .and_then(|minute| Some((minute.parse().ok()?, &after[2..]))),
            'a' | 'p' if half_of_day(&text[at..]).is_some() => Some((0, &text[at..])),
            _ => None,
        };
        let clock = read
            .map(|(minute, rest)| (hour_of_day(hour, before, rest), minute))
            .filter(|(hour, minute)| *hour < 24 && *minute < 60);
        if clock.is_none() && mark != '시' {
            continue;
        }
        if joins_an_earlier_hour(before) {
            clocks.push(None);
        }
        if !clocks.contains(&clock) {
            clocks.push(clock);
        }
    }
    clocks
}

fn joins_an_earlier_hour(before: &str) -> bool {
    let before = before.trim_end();
    let before = DAYPARTS
        .iter()
        .find_map(|part| before.strip_suffix(part))
        .unwrap_or(before)
        .trim_end();
    let joined = CLOCK_JOINS
        .iter()
        .find_map(|join| before.strip_suffix(join));
    joined.is_some_and(|earlier| hour_before(earlier, '시').is_some())
        || before.ends_with(|c: char| c.is_ascii_digit())
}

fn hour_of_day(hour: u32, before: &str, rest: &str) -> u32 {
    match half_of_day(rest).or_else(|| daypart_before(before)) {
        Some("am" | "오전" | "새벽" | "아침") if hour == 12 => 0,
        Some("밤") if hour == 12 => 0,
        Some("밤") if hour < 5 => hour,
        Some("낮" | "점심") if (6..=11).contains(&hour) => hour,
        Some("pm" | "오후" | "저녁" | "밤" | "낮" | "점심") if (1..=11).contains(&hour) => {
            hour + 12
        }
        _ => hour,
    }
}

fn hour_before(before: &str, mark: char) -> Option<(&str, u32)> {
    let before = if mark == ':' {
        before
    } else {
        before.trim_end()
    };
    let start = before.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let (head, number) = before.split_at(start);
    if !number.is_empty() {
        return (!head.ends_with(':')).then_some((head, number.parse().ok()?));
    }
    if mark != '시' {
        return None;
    }
    SPELLED_HOURS.iter().find_map(|(word, hour)| {
        let head = before.strip_suffix(word)?;
        (!head.ends_with(char::is_alphabetic)).then_some((head, *hour))
    })
}

fn ends_clock(rest: &str) -> bool {
    !rest.starts_with(char::is_alphabetic)
        || ["반", "정각", "로", "의"]
            .iter()
            .chain(&CLOCK_TAILS)
            .any(|tail| !tail.is_empty() && rest.starts_with(tail))
}

fn minute_after_hour(after: &str) -> Option<(u32, &str)> {
    if !ends_clock(after) {
        return None;
    }
    let next = after.trim_start();
    if let Some(rest) = next.strip_prefix('반').filter(|rest| ends_clock(rest)) {
        return Some((30, rest));
    }
    let (Some(minute), rest) = digits(next) else {
        return Some((0, after));
    };
    let Some(rest) = rest
        .trim_start()
        .strip_prefix('분')
        .filter(|rest| ends_clock(rest))
    else {
        return Some((0, after));
    };
    (!rest.trim_start().starts_with('전')).then_some((minute, rest))
}

fn half_of_day(rest: &str) -> Option<&'static str> {
    ["am", "pm"].into_iter().find(|half| {
        rest.trim_start()
            .strip_prefix(half)
            .is_some_and(|tail| !tail.starts_with(|c: char| c.is_ascii_alphanumeric()))
    })
}

fn daypart_before(before: &str) -> Option<&'static str> {
    let word = before.split_whitespace().next_back()?;
    let word = strip_particle(word, &PARTICLES).0;
    DAYPARTS.into_iter().find(|part| word.ends_with(part))
}

pub(crate) struct NamedCycle {
    pub(crate) day: bool,
    pub(crate) monday: bool,
    pub(crate) first_day: bool,
    pub(crate) hourly: bool,
    pub(crate) once: bool,
}

pub(crate) fn named_cycle(text: &str) -> NamedCycle {
    let words = Words::read(text);
    let has = |found: &dyn Fn(usize, &str) -> bool| {
        (0..words.len()).any(|index| found(index, words.at(index)))
    };
    NamedCycle {
        day: has(&|index, word| {
            matches!(
                strip_particle(word, &PARTICLES).0,
                "매일" | "날" | "1일" | "daily" | "everyday"
            ) && word != "날"
                && word != "1일"
                || word == "day" && words.before(index) == "every"
        }),
        monday: has(&|_, word| {
            strip_particle(word, &DAY_PARTICLES).0 == "월"
                || word.starts_with("월요")
                || english_day(word) == Some(1)
        }),
        first_day: has(&|_, word| {
            matches!(
                strip_particle(word, &PARTICLES).0,
                "1일" | "첫날" | "1st" | "first" | "1"
            )
        }),
        hourly: has(&|index, word| {
            word.starts_with("매시간")
                || strip_particle(word, &PARTICLES).0 == "매시"
                || word.starts_with("시간") && words.before(index) == "매"
                || word == "hourly"
                || word == "hour" && words.before(index) == "every"
        }),
        once: has(&|index, word| {
            NOW_WORDS.contains(&strip_particle(word, &PARTICLES).0)
                || matches!(word, "once" | "tomorrow" | "today" | "이따" | "이따가")
                || word.starts_with("한번")
                || word.starts_with("번") && words.before(index) == "한"
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_at_rejects_out_of_range_and_trailing_garbage() {
        for raw in ["1:100", "99:99", "12:34abc", "99am"] {
            let words = Words::read(raw);
            assert!(clock_at(&words, 0).is_none(), "{raw}");
        }
    }
}
