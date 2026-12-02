pub fn normalize_posix_path(raw: &str) -> String {
    let mut s = raw.replace('\\', "/");
    while let Some(stripped) = s.strip_prefix("./") {
        s = stripped.to_string();
    }
    while s.contains("//") {
        s = s.replace("//", "/");
    }
    s.trim_end_matches('/').to_string()
}

pub fn glob_matches(pattern: &str, text: &str) -> bool {
    let norm_pat = normalize_posix_path(pattern);
    let norm_text = normalize_posix_path(text);
    if norm_pat.is_empty() {
        return norm_text.is_empty();
    }
    let pat_segs: Vec<&str> = norm_pat.split('/').collect();
    let txt_segs: Vec<&str> = norm_text.split('/').collect();
    match_segments(&pat_segs, &txt_segs)
}

pub fn matches_any_glob(patterns: &[String], text: &str) -> bool {
    patterns.iter().any(|p| glob_matches(p, text))
}

pub fn glob_matches_node(pattern: &str, node: &str) -> bool {
    if pattern == "*" || pattern == "**" {
        return true;
    }
    if pattern.contains('/') {
        return glob_matches(pattern, node);
    }
    match_segment(pattern.as_bytes(), node.as_bytes())
}

pub fn matches_any_node(patterns: &[String], node: &str) -> bool {
    patterns.iter().any(|p| glob_matches_node(p, node))
}

fn match_segments(pat: &[&str], txt: &[&str]) -> bool {
    let mut memo = vec![vec![None; txt.len() + 1]; pat.len() + 1];
    match_segments_dp(pat, txt, 0, 0, &mut memo)
}

fn match_segments_dp(
    pat: &[&str],
    txt: &[&str],
    pi: usize,
    ti: usize,
    memo: &mut [Vec<Option<bool>>],
) -> bool {
    if let Some(cached) = memo[pi][ti] {
        return cached;
    }
    let res = if pi == pat.len() && ti == txt.len() {
        true
    } else if pi == pat.len() {
        false
    } else if pat[pi] == "**" {
        let skip_star = match_segments_dp(pat, txt, pi + 1, ti, memo);
        let consume_one = ti < txt.len() && match_segments_dp(pat, txt, pi, ti + 1, memo);
        skip_star || consume_one
    } else if ti == txt.len() {
        false
    } else if match_segment(pat[pi].as_bytes(), txt[ti].as_bytes()) {
        match_segments_dp(pat, txt, pi + 1, ti + 1, memo)
    } else {
        false
    };
    memo[pi][ti] = Some(res);
    res
}

fn match_segment(pat: &[u8], txt: &[u8]) -> bool {
    let mut pi = 0usize;
    let mut ti = 0usize;
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;

    while ti < txt.len() {
        if pi < pat.len() && (pat[pi] == b'?' || pat[pi] == txt[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pat.len() && pat[pi] == b'*' {
            star_pi = Some(pi);
            pi += 1;
            star_ti = ti;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }

    while pi < pat.len() && pat[pi] == b'*' {
        pi += 1;
    }
    pi == pat.len()
}
