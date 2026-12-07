use std::sync::OnceLock;

use chrono::{DateTime, Datelike, NaiveDate, TimeDelta, Utc};
use regex::{Captures, Regex, RegexBuilder};
use serde_json::{Map, Number, Value};

pub const A2UI_MAX_EXPR_DEPTH: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum A2UiExpressionErrorCode {
    UnregisteredFunction,
    InvalidArgs,
    UnsafePath,
    DepthExceeded,
    SizeLimitExceeded,
    InvalidExpression,
}

impl A2UiExpressionErrorCode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::UnregisteredFunction => "unregistered_function",
            Self::InvalidArgs => "invalid_args",
            Self::UnsafePath => "unsafe_path",
            Self::DepthExceeded => "depth_exceeded",
            Self::SizeLimitExceeded => "size_limit_exceeded",
            Self::InvalidExpression => "invalid_expression",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A2UiExpressionError {
    pub code: A2UiExpressionErrorCode,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A2UiCheckFailure {
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A2UiChecksOutcome {
    pub valid: bool,
    pub failures: Vec<A2UiCheckFailure>,
}

use A2UiExpressionErrorCode as E;
type ExRes<T> = Result<T, A2UiExpressionError>;

macro_rules! ensure {
    ($c:expr, $e:ident) => {{
        let ok: bool = $c;
        if !ok {
            return Err(err(E::$e));
        }
    }};
}

macro_rules! re {
    ($p:literal) => {{
        static R: OnceLock<Regex> = OnceLock::new();
        R.get_or_init(|| Regex::new($p).unwrap())
    }};
}

fn err(code: E) -> A2UiExpressionError {
    A2UiExpressionError {
        code,
        message: code.as_str().into(),
    }
}
fn need<T>(opt: Option<T>) -> ExRes<T> {
    opt.ok_or_else(|| err(E::InvalidArgs))
}
fn opt_u(m: &Map<String, Value>, k: &str, max: usize) -> ExRes<Option<usize>> {
    let Some(v) = m.get(k) else { return Ok(None) };
    let ok = |f: f64| f.is_finite() && f >= 0.0 && f.fract() == 0.0 && f < 9_007_199_254_740_992.0;
    let u = v.as_f64().filter(|&f| ok(f)).map(|f| f as usize);
    Ok(Some(need(u.filter(|&n| n <= max))?))
}
fn has_unsafe(m: &Map<String, Value>) -> bool {
    m.keys()
        .any(|k| matches!(k.as_str(), "__proto__" | "constructor" | "prototype"))
}
fn check_ptr(p: &str) -> ExRes<()> {
    ensure!(
        p.len() <= 256 && super::decode_pointer_segments(p).is_some(),
        UnsafePath
    );
    Ok(())
}
pub fn is_allowed_a2ui_expression_function(f: &str) -> bool {
    "formatString formatNumber formatCurrency formatDate upper lower trim pluralize required length regex email numeric and or not eq neq gt gte lt lte if"
        .split(' ')
        .any(|x| x == f)
}
pub fn is_a2ui_call_expression(v: &Value) -> bool {
    v.as_object().is_some_and(|m| m.contains_key("@call"))
        && validate_a2ui_expression_ast(v, 0, 0).is_ok()
}
pub fn canonical_number_string(n: f64) -> String {
    if !n.is_finite() {
        String::new()
    } else if n == 0.0 {
        "0".into()
    } else if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
        format!("{}", n as i64)
    } else {
        n.to_string()
    }
}
fn canon_json(v: &Value) -> Value {
    match v {
        Value::Number(n) if n.is_f64() => match n.as_f64().filter(|x| x.is_finite()) {
            None => Value::Null,
            Some(0.0) => Value::Number(Number::from(0)),
            Some(f) if f.fract() == 0.0 && f.abs() < 9_007_199_254_740_992.0 => {
                Value::Number(Number::from(f as i64))
            }
            _ => v.clone(),
        },
        Value::Array(a) => Value::Array(a.iter().map(canon_json).collect()),
        Value::Object(m) => {
            let mut ks: Vec<&String> = m.keys().collect();
            ks.sort();
            Value::Object(
                ks.into_iter()
                    .map(|k| (k.clone(), canon_json(&m[k])))
                    .collect(),
            )
        }
        _ => v.clone(),
    }
}
pub fn coerce_a2ui_string(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => if *b { "true" } else { "false" }.into(),
        Some(Value::Number(n)) if n.is_f64() => canonical_number_string(n.as_f64().unwrap_or(0.0)),
        Some(Value::Number(n)) => n.to_string(),
        Some(x) => serde_json::to_string(&canon_json(x)).unwrap_or_default(),
    }
}
fn to_num(v: &Value) -> Option<f64> {
    let f = match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let t = s.trim();
            let rx = re!(r"^[+-]?(?:\d+(?:\.\d+)?|\.\d+)(?:[eE][+-]?\d+)?$");
            rx.is_match(t).then(|| t.parse().ok()).flatten()
        }
        _ => None,
    }?;
    f.is_finite().then_some(if f == 0.0 { 0.0 } else { f })
}
fn format_decimal(value: f64, dec: Option<usize>, grouping: bool) -> String {
    let (ip, fp) = match dec {
        Some(d) => {
            let s = format!(
                "{:0w$}",
                (value.abs() * 10f64.powi(d as i32) + 0.5).floor() as u128,
                w = d + 1
            );
            (s[..s.len() - d].to_string(), s[s.len() - d..].to_string())
        }
        None => {
            let raw = canonical_number_string(value.abs());
            raw.split_once('.')
                .map_or((raw.clone(), String::new()), |(a, b)| (a.into(), b.into()))
        }
    };
    let zero = ip.bytes().chain(fp.bytes()).all(|b| b == b'0');
    let mut out = if value < 0.0 && !zero {
        "-".to_string()
    } else {
        String::new()
    };
    for (i, b) in ip.bytes().enumerate() {
        if grouping && i > 0 && (ip.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(b as char);
    }
    if !fp.is_empty() {
        out.push('.');
        out.push_str(&fp);
    }
    out
}
fn parse_utc_date(v: &Value) -> Option<DateTime<Utc>> {
    if let Some(ms) = v.as_f64() {
        let ok = ms.is_finite() && (-62_135_596_800_000.0..=253_402_300_799_999.0).contains(&ms);
        let dt = ok.then(|| DateTime::from_timestamp((ms / 1000.0).floor() as i64, 0))??;
        return (1..=9999).contains(&dt.year()).then_some(dt);
    }
    let s = v.as_str()?.trim();
    let dr = re!(
        r"^(\d{4})-(\d{2})-(\d{2})(?:[T ](\d{2}):(\d{2})(?::(\d{2})(?:\.\d{1,9})?)?(Z|z|[+-]\d{2}:\d{2})?)?$"
    );
    let c = (s.len() <= 64).then(|| dr.captures(s))??;
    let g = |k| c.get(k).map_or(Some(0u32), |m| m.as_str().parse().ok());
    let d = NaiveDate::from_ymd_opt(c[1].parse().ok()?, c[2].parse().ok()?, c[3].parse().ok()?)?;
    let mut dt = d.and_hms_opt(g(4)?, g(5)?, g(6)?)?.and_utc();
    let tz = c.get(7).map_or("", |m| m.as_str());
    if !tz.is_empty() && !tz.eq_ignore_ascii_case("z") {
        let (th, tm): (i64, i64) = (tz[1..3].parse().ok()?, tz[4..6].parse().ok()?);
        if th > 23 || tm > 59 {
            return None;
        }
        let sgn = if tz.starts_with('+') { 1 } else { -1 };
        dt -= TimeDelta::seconds(sgn * (th * 3600 + tm * 60));
    }
    (1..=9999).contains(&dt.year()).then_some(dt)
}
fn safe_regex_ok(pat: &str) -> bool {
    let mut ok = true;
    let norm = re!(r"\\(.)|\[(\^?)((?:\\.|[^\]\\])*)\]").replace_all(pat, |c: &Captures| {
        let bad = c.get(1).map_or_else(
            || {
                c.get(3).is_none_or(|m| {
                    m.as_str().is_empty()
                        || re!(r"(?:^|[^\\])(?:\\\\)*\\[1-9]").is_match(m.as_str())
                })
            },
            |e| (b'1'..=b'9').contains(&e.as_str().as_bytes()[0]),
        );
        ok &= !bad;
        "a"
    });
    if !ok || norm.contains(['\\', '[']) || re!(r"\(\?(?:[^:]|$)").is_match(&norm) {
        return false;
    }
    let norm = norm.replace("(?:", "(");
    let norm = re!(r"\{(\d+)(?:,(\d*))?\}").replace_all(&norm, |c: &Captures| {
        let lo = c[1].parse::<usize>().ok().filter(|&n| n <= 64);
        let hi = match c.get(2).map(|m| m.as_str()) {
            None => Some(lo),
            Some("") => None,
            Some(s) => Some(s.parse::<usize>().ok().filter(|&n| n <= 64)),
        };
        ok &= lo.is_some_and(|l| hi.is_none_or(|h| h.is_some_and(|x| x >= l)));
        if hi.is_none_or(|h| h.is_some_and(|x| x > 1)) {
            "*"
        } else {
            "?"
        }
    });
    if !ok || norm.contains('{') || re!(r"(?:^|[(\|^$?*+])[?*+]").is_match(&norm) {
        return false;
    }
    let (mut gq, mut risk) = (vec![false], false);
    for b in norm.bytes() {
        if b == b'(' {
            gq.push(false);
            risk = false;
        } else if b == b')' {
            let Some(r) = (gq.len() > 1).then(|| gq.pop()).flatten() else {
                return false;
            };
            risk = r;
            *gq.last_mut().unwrap() |= r;
        } else if matches!(b, b'*' | b'+') {
            if risk {
                return false;
            }
            *gq.last_mut().unwrap() = true;
            risk = false;
        } else {
            *gq.last_mut().unwrap() |= matches!(b, b'|' | b'?');
            risk = false;
        }
    }
    gq.len() == 1
}
fn scan_fmt(tpl: &str, mut res: Option<&mut dyn FnMut(&str) -> String>) -> ExRes<String> {
    ensure!(tpl.chars().count() <= 4096, SizeLimitExceeded);
    let (mut cnt, mut fail_err) = (0usize, None);
    let out = re!(r"\\\$\{|\$\{([^}]*)\}|\$\{").replace_all(tpl, |c: &Captures| {
        if fail_err.is_some() {
            return String::new();
        }
        if &c[0] == "\\${" {
            return "${".into();
        }
        let expr = c.get(1).map(|m| m.as_str().trim());
        cnt += 1;
        fail_err = match expr {
            None | Some("") => Some(E::InvalidArgs),
            _ if cnt > 64 => Some(E::SizeLimitExceeded),
            Some(e) if e.starts_with('/') => check_ptr(e).err().map(|x| x.code),
            Some(e) if !re!(r"^[A-Za-z_][A-Za-z0-9_]*$").is_match(e) => Some(E::InvalidArgs),
            Some("__proto__" | "constructor" | "prototype") => Some(E::UnsafePath),
            _ => None,
        };
        if fail_err.is_some() {
            return String::new();
        }
        res.as_mut()
            .map_or_else(String::new, |f| f(expr.unwrap_or("")))
    });
    if let Some(code) = fail_err {
        return Err(err(code));
    }
    ensure!(
        res.is_none() || out.chars().count() <= 4096,
        SizeLimitExceeded
    );
    Ok(out.into_owned())
}
pub fn validate_a2ui_expression_ast(v: &Value, depth: usize, c_depth: usize) -> ExRes<()> {
    ensure!(depth <= A2UI_MAX_EXPR_DEPTH && c_depth <= 32, DepthExceeded);
    match v {
        Value::Null | Value::Bool(_) | Value::String(_) => Ok(()),
        Value::Number(n) => {
            ensure!(n.as_f64().is_some_and(f64::is_finite), InvalidArgs);
            Ok(())
        }
        Value::Array(a) => {
            ensure!(a.len() <= 32, SizeLimitExceeded);
            a.iter()
                .try_for_each(|x| validate_a2ui_expression_ast(x, depth, c_depth + 1))
        }
        Value::Object(m) => {
            ensure!(!has_unsafe(m), UnsafePath);
            let (hp, hc) = (m.contains_key("@path"), m.contains_key("@call"));
            ensure!(!(hp && hc), InvalidExpression);
            if hp {
                ensure!(m.len() == 1, InvalidExpression);
                return check_ptr(
                    m.get("@path")
                        .and_then(Value::as_str)
                        .ok_or_else(|| err(E::UnsafePath))?,
                );
            }
            if !hc {
                return m
                    .values()
                    .try_for_each(|x| validate_a2ui_expression_ast(x, depth, c_depth + 1));
            }
            ensure!(depth < A2UI_MAX_EXPR_DEPTH, DepthExceeded);
            ensure!(m.keys().all(|k| k == "@call" || k == "args"), InvalidArgs);
            let f = m.get("@call").and_then(Value::as_str).unwrap_or_default();
            ensure!(is_allowed_a2ui_expression_function(f), UnregisteredFunction);
            let Some(av) = m.get("args") else {
                return Ok(());
            };
            let args = need(av.as_object())?;
            ensure!(!has_unsafe(args), UnsafePath);
            ensure!(args.len() <= 32, SizeLimitExceeded);
            if f == "formatString"
                && let Some(t) = args.get("value").and_then(Value::as_str)
            {
                scan_fmt(t, None)?;
            }
            args.values()
                .try_for_each(|x| validate_a2ui_expression_ast(x, depth + 1, c_depth + 1))
        }
    }
}
fn allowed_keys(fn_name: &str) -> Option<&'static str> {
    Some(match fn_name {
        "formatNumber" => "value decimals grouping",
        "formatCurrency" => "value currency decimals grouping",
        "formatDate" => "value format",
        "upper" | "lower" | "trim" | "required" | "email" | "not" => "value",
        "pluralize" => "count zero one other",
        "length" => "value min max",
        "regex" => "value pattern",
        "numeric" => "value min max integer",
        "and" | "or" => "values",
        "if" => "condition then else",
        _ => return None,
    })
}
fn eval_inner(node: &Value, dm: &Value, depth: usize) -> ExRes<Value> {
    ensure!(depth <= A2UI_MAX_EXPR_DEPTH, DepthExceeded);
    let Some(map) = node.as_object() else {
        return Ok(node.clone());
    };
    if let Some(ptr) = map.get("@path").and_then(Value::as_str) {
        return Ok(super::resolve_json_pointer(dm, ptr)
            .cloned()
            .unwrap_or(Value::Null));
    }
    let Some(fn_name) = map.get("@call").and_then(Value::as_str) else {
        return Ok(node.clone());
    };
    let empty = Map::new();
    let raw = map.get("args").and_then(Value::as_object).unwrap_or(&empty);
    let next = depth + 1;
    if let Some(ks) = allowed_keys(fn_name) {
        ensure!(
            raw.keys().all(|k| ks.split(' ').any(|a| a == k)),
            InvalidArgs
        );
    }
    match fn_name {
        "if" => {
            let (cr, tr) = (need(raw.get("condition"))?, need(raw.get("then"))?);
            if need(eval_inner(cr, dm, next)?.as_bool())? {
                return eval_inner(tr, dm, next);
            }
            return raw
                .get("else")
                .map_or(Ok(Value::Null), |e| eval_inner(e, dm, next));
        }
        "and" | "or" => {
            let items = need(
                need(raw.get("values"))?
                    .as_array()
                    .filter(|a| !a.is_empty()),
            )?;
            let mut acc = fn_name == "and";
            for it in items {
                let b = need(eval_inner(it, dm, next)?.as_bool())?;
                acc = if fn_name == "and" { acc && b } else { acc || b };
            }
            return Ok(Value::Bool(acc));
        }
        "not" => {
            return Ok(Value::Bool(!need(
                eval_inner(need(raw.get("value"))?, dm, next)?.as_bool(),
            )?));
        }
        "eq" | "neq" | "gt" | "gte" | "lt" | "lte" => {
            let p = raw
                .get("a")
                .zip(raw.get("b"))
                .or_else(|| raw.get("left").zip(raw.get("right")));
            let (a_r, b_r) = need((raw.len() == 2).then_some(p).flatten())?;
            let (av, bv) = (eval_inner(a_r, dm, next)?, eval_inner(b_r, dm, next)?);
            if fn_name == "eq" || fn_name == "neq" {
                return Ok(Value::Bool(
                    (fn_name == "eq") == (canon_json(&av) == canon_json(&bv)),
                ));
            }
            let (an, bn) = (need(to_num(&av))?, need(to_num(&bv))?);
            let res = match fn_name {
                "gt" => an > bn,
                "gte" => an >= bn,
                "lt" => an < bn,
                _ => an <= bn,
            };
            return Ok(Value::Bool(res));
        }
        _ => {}
    }
    let mut ev = Map::new();
    for (k, v) in raw {
        ev.insert(k.clone(), eval_inner(v, dm, next)?);
    }
    match fn_name {
        "formatString" => {
            let tpl = coerce_a2ui_string(Some(need(ev.get("value"))?));
            let mut r = |e: &str| {
                let v = if e.starts_with('/') {
                    super::resolve_json_pointer(dm, e)
                } else if e != "value" {
                    ev.get(e)
                } else {
                    None
                };
                coerce_a2ui_string(v)
            };
            Ok(Value::String(scan_fmt(&tpl, Some(&mut r))?))
        }
        "formatNumber" | "formatCurrency" => {
            let num = need(to_num(need(ev.get("value"))?))?;
            ensure!(num.abs() <= 1e15, SizeLimitExceeded);
            let grp = ev.get("grouping").map_or(Ok(true), |v| need(v.as_bool()))?;
            if fn_name == "formatNumber" {
                return Ok(Value::String(format_decimal(
                    num,
                    opt_u(&ev, "decimals", 10)?,
                    grp,
                )));
            }
            let code = need(need(ev.get("currency"))?.as_str())?;
            ensure!(
                code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase()),
                InvalidArgs
            );
            let def_d = if matches!(code, "KRW" | "JPY") { 0 } else { 2 };
            let fmt = format_decimal(num, Some(opt_u(&ev, "decimals", 6)?.unwrap_or(def_d)), grp);
            let pfx = match code {
                "USD" => "$",
                "KRW" => "₩",
                "EUR" => "€",
                "GBP" => "£",
                "JPY" => "¥",
                _ => "",
            };
            let pre = if pfx.is_empty() {
                format!("{code} ")
            } else {
                pfx.into()
            };
            Ok(Value::String(if let Some(r) = fmt.strip_prefix('-') {
                format!("-{pre}{r}")
            } else {
                format!("{pre}{fmt}")
            }))
        }
        "formatDate" => {
            let dt = need(parse_utc_date(need(ev.get("value"))?))?;
            let fmt = ev
                .get("format")
                .map(|v| need(v.as_str()))
                .transpose()?
                .unwrap_or("yyyy-MM-dd");
            ensure!(fmt.chars().count() <= 64, SizeLimitExceeded);
            let pat = match fmt {
                "date" | "short" => "yyyy-MM-dd",
                "datetime" | "medium" => "yyyy-MM-dd HH:mm",
                "iso" => "yyyy-MM-ddTHH:mm:ssZ",
                "time" => "HH:mm",
                o => o,
            };
            let spec = pat
                .replace('%', "%%")
                .replace("yyyy", "%Y")
                .replace("MM", "%m")
                .replace("dd", "%d")
                .replace("HH", "%H")
                .replace("mm", "%M")
                .replace("ss", "%S");
            Ok(Value::String(dt.format(&spec).to_string()))
        }
        "upper" | "lower" | "trim" => {
            let s = coerce_a2ui_string(Some(need(ev.get("value"))?));
            ensure!(s.chars().count() <= 4096, SizeLimitExceeded);
            let out = match fn_name {
                "upper" => s.to_uppercase(),
                "lower" => s.to_lowercase(),
                _ => s.trim().into(),
            };
            Ok(Value::String(out))
        }
        "pluralize" => {
            let cnt = need(to_num(need(ev.get("count"))?))?;
            let opt_s = |k: &str| ev.get(k).map(|v| need(v.as_str())).transpose();
            let (other, zero, one) = (need(opt_s("other")?)?, opt_s("zero")?, opt_s("one")?);
            let sel = if cnt == 0.0 {
                zero
            } else if cnt == 1.0 {
                one
            } else {
                None
            }
            .unwrap_or(other);
            let out = sel.replace("{count}", &canonical_number_string(cnt));
            ensure!(out.chars().count() <= 4096, SizeLimitExceeded);
            Ok(Value::String(out))
        }
        "required" => Ok(Value::Bool(match need(ev.get("value"))? {
            Value::Null => false,
            Value::String(s) => !s.trim().is_empty(),
            Value::Bool(b) => *b,
            Value::Number(n) => n.as_f64().is_some_and(f64::is_finite),
            Value::Array(a) => !a.is_empty(),
            Value::Object(o) => !o.is_empty(),
        })),
        "length" => {
            let (v, min, max) = (
                need(ev.get("value"))?,
                opt_u(&ev, "min", usize::MAX)?,
                opt_u(&ev, "max", usize::MAX)?,
            );
            let ok_b = (min.is_some() || max.is_some())
                && !matches!((min, max), (Some(lo), Some(hi)) if lo > hi);
            ensure!(ok_b, InvalidArgs);
            let len = match v {
                Value::Null => 0,
                Value::String(s) => s.chars().count(),
                Value::Array(a) => a.len(),
                _ => return Err(err(E::InvalidArgs)),
            };
            Ok(Value::Bool(
                min.is_none_or(|lo| len >= lo) && max.is_none_or(|hi| len <= hi),
            ))
        }
        "regex" => {
            let pat = need(need(ev.get("pattern"))?.as_str())?;
            let input = coerce_a2ui_string(Some(need(ev.get("value"))?));
            let p_len = pat.chars().count();
            ensure!(p_len > 0, InvalidArgs);
            let ok_len = p_len <= 128 && input.chars().count() <= 512;
            ensure!(ok_len, SizeLimitExceeded);
            ensure!(safe_regex_ok(pat), InvalidArgs);
            let re = RegexBuilder::new(pat)
                .size_limit(65_536)
                .dfa_size_limit(65_536)
                .nest_limit(16)
                .build()
                .map_err(|_| err(E::InvalidArgs))?;
            Ok(Value::Bool(re.is_match(&input)))
        }
        "email" => {
            let raw_s = coerce_a2ui_string(Some(need(ev.get("value"))?));
            ensure!(raw_s.chars().count() <= 4096, SizeLimitExceeded);
            let s = raw_s.trim();
            let loc = s.split_once('@').map_or("", |(l, _)| l);
            let er = re!(
                r"^[A-Za-z0-9.!#$%&'*+/=?^_`{|}~-]{1,64}@[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?(?:\.[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?)*\.[A-Za-z]{2,}$"
            );
            let ok = s.len() <= 254
                && er.is_match(s)
                && !loc.starts_with('.')
                && !loc.ends_with('.')
                && !loc.contains("..");
            Ok(Value::Bool(ok))
        }
        "numeric" => {
            let v = need(ev.get("value"))?;
            let f_arg = |k: &str| {
                ev.get(k)
                    .map(|x| need(x.as_f64().filter(|n| n.is_finite())))
                    .transpose()
            };
            let (min, max) = (f_arg("min")?, f_arg("max")?);
            ensure!(
                !matches!((min, max), (Some(lo), Some(hi)) if lo > hi),
                InvalidArgs
            );
            let req_int = ev.get("integer").map_or(Ok(false), |x| need(x.as_bool()))?;
            let Some(num) = to_num(v) else {
                return Ok(Value::Bool(false));
            };
            let ok = (!req_int || num.fract() == 0.0)
                && min.is_none_or(|lo| num >= lo)
                && max.is_none_or(|hi| num <= hi);
            Ok(Value::Bool(ok))
        }
        _ => Err(err(E::UnregisteredFunction)),
    }
}
pub fn evaluate_a2ui_expression(bound: &Value, dm: &Value) -> ExRes<Value> {
    validate_a2ui_expression_ast(bound, 0, 0)?;
    eval_inner(bound, dm, 0)
}
pub fn evaluate_a2ui_checks(raw_checks: Option<&Value>, dm: &Value) -> ExRes<A2UiChecksOutcome> {
    let Some(raw) = raw_checks else {
        return Ok(A2UiChecksOutcome {
            valid: true,
            failures: Vec::new(),
        });
    };
    let items = need(raw.as_array())?;
    ensure!(items.len() <= 32, SizeLimitExceeded);
    let mut failures = Vec::new();
    for entry in items {
        let map = need(entry.as_object())?;
        ensure!(!has_unsafe(map), UnsafePath);
        let (cr, mr) = (need(map.get("condition"))?, need(map.get("message"))?);
        ensure!(map.len() == 2, InvalidArgs);
        let cond = need(evaluate_a2ui_expression(cr, dm)?.as_bool())?;
        let text = coerce_a2ui_string(Some(&evaluate_a2ui_expression(mr, dm)?));
        ensure!(text.chars().count() <= 4096, SizeLimitExceeded);
        if !cond {
            let t = text.trim();
            let message = if t.is_empty() {
                "입력값을 확인해 주세요."
            } else {
                t
            }
            .into();
            failures.push(A2UiCheckFailure { message });
        }
    }
    Ok(A2UiChecksOutcome {
        valid: failures.is_empty(),
        failures,
    })
}
fn walk_prop(v: &Value, dm: &Value, d: usize) -> ExRes<()> {
    ensure!(d <= A2UI_MAX_EXPR_DEPTH, DepthExceeded);
    if let Some(a) = v.as_array() {
        return a.iter().try_for_each(|x| walk_prop(x, dm, d + 1));
    }
    let Some(m) = v.as_object() else {
        return Ok(());
    };
    ensure!(!has_unsafe(m), UnsafePath);
    if m.contains_key("@path") || m.contains_key("@call") {
        evaluate_a2ui_expression(v, dm).map(|_| ())
    } else {
        m.values().try_for_each(|x| walk_prop(x, dm, d + 1))
    }
}
pub fn validate_a2ui_component_props_expressions(
    props: &Map<String, Value>,
    dm: &Value,
) -> ExRes<()> {
    ensure!(!has_unsafe(props), UnsafePath);
    props.iter().try_for_each(|(k, v)| {
        if k == "@checks" {
            evaluate_a2ui_checks(Some(v), dm).map(|_| ())
        } else {
            walk_prop(v, dm, 0)
        }
    })
}
