mod builder;
use af_review_gate::attribute::{
    AttributeOptions, AttributeReport, attribute_repo, is_class_b_disabled_from_env,
};
use af_review_gate::git_io::resolve_commit_sha;
use af_review_gate::sha256_hex;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, BufRead, Write};
use std::path::Path;
use std::process::{Command, ExitCode};
use std::time::{SystemTime, UNIX_EPOCH};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const DAY: i64 = 86400;
const LABELS: [&str; 4] = [
    "true_defect",
    "false_positive",
    "non_reviewable_escape",
    "unclear",
];

fn now() -> Result<i64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64)
}

fn git(root: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()?;
    if !output.status.success() {
        return Err(format!("git {} failed", args[0]).into());
    }
    let mut output = String::from_utf8(output.stdout)?;
    if output.ends_with('\n') {
        output.pop();
    }
    Ok(output)
}

fn save(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = File::create_new(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(tmp, path)?;
    Ok(())
}

fn load(path: &Path) -> Result<Value> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

fn full(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|v| v.is_ascii_hexdigit())
}

fn head(root: &Path, branch: &str) -> Result<String> {
    if git(root, &["rev-parse", "--is-shallow-repository"])? != "false" {
        return Err("Full Git history required".into());
    }
    let Some(remote) = branch.strip_prefix("origin/") else {
        return Ok(resolve_commit_sha(root, branch)?);
    };
    let reference = format!("refs/heads/{remote}");
    git(root, &["check-ref-format", &reference])?;
    let refs = git(root, &["ls-remote", "--exit-code", "origin", &reference])?;
    let (sha, name) = refs.split_once('\t').ok_or("Missing remote branch")?;
    if !full(sha) || name != reference {
        return Err("Unexpected remote ref".into());
    }
    if resolve_commit_sha(root, sha).is_err() {
        git(
            root,
            &[
                "fetch",
                "--no-tags",
                "--no-recurse-submodules",
                "--no-auto-maintenance",
                "--no-write-fetch-head",
                "origin",
                sha,
            ],
        )?;
    }
    Ok(resolve_commit_sha(root, sha)?)
}

fn check_cases(root: &Path, out: &Path, data: &AttributeReport) -> Result<(Value, Value)> {
    let path = out.join("cases.json");
    let cases: Vec<Value> = if path.exists() {
        serde_json::from_slice(&fs::read(path)?)?
    } else {
        Vec::new()
    };
    let mut links = json!({});
    let mut names = BTreeSet::new();
    for c in &cases {
        let id = c["name"].as_str().ok_or("Missing name")?;
        let base = c["base"].as_str().ok_or("Missing base")?;
        let sha = c["head"].as_str().ok_or("Missing head")?;
        if !names.insert(id.to_owned())
            || !af_review_gate::eval::is_safe_case_id(id)
            || !full(base)
            || !full(sha)
            || git(root, &["rev-parse", &format!("{sha}^1")])? != base
        {
            return Err("Invalid case or base".into());
        }
        git(root, &["merge-base", "--is-ancestor", sha, &data.head_sha])?;
        let active = data.commits.iter().any(|item| item.sha == sha);
        let findings = c["expected_findings"]
            .as_array()
            .ok_or("Missing findings")?;
        for f in findings {
            let fix = c["fix"].as_str().filter(|s| full(s)).ok_or("Missing fix")?;
            let file = f["file"].as_str().ok_or("Missing file")?;
            let line = f["line"].as_u64().ok_or("Missing line")?;
            let diff = git(
                root,
                &[
                    "--literal-pathspecs",
                    "diff",
                    "--no-textconv",
                    "--no-ext-diff",
                    "--no-color",
                    "--no-renames",
                    "-U0",
                    base,
                    sha,
                    "--",
                    file,
                ],
            )?;
            let in_hunk = diff.lines().filter(|l| l.starts_with("@@ ")).any(|l| {
                let Some(range) = l.split_whitespace().nth(2).and_then(|v| v.strip_prefix('+')) else { return false; };
                let (start, n) = range.split_once(',').unwrap_or((range, "1"));
                matches!((start.parse::<u64>(),n.parse::<u64>()),(Ok(a),Ok(b)) if line>=a && line-a<b)
            });
            if !in_hunk {
                return Err(format!("Invalid changed line in {id}").into());
            }
            if active {
                if !data.pairs.iter().any(|p| {
                    p.origin_sha == sha
                        && p.fix_sha == fix
                        && p.within_window
                        && p.files.iter().any(|s| s == file)
                }) {
                    return Err(format!("Missing fix link for {id}").into());
                }
                links[id] = json!(true);
            }
        }
    }
    Ok((links, json!({"cases":cases})))
}

fn summarize(data: &AttributeReport, at: i64) -> (Value, Vec<Value>) {
    let mut counts = json!({"small":{"eligible":0,"direct":0,"upper":0},"large":{"eligible":0,"direct":0,"upper":0},"pending":0});
    let mut recent = BTreeSet::new();
    for c in &data.commits {
        let age = at.saturating_sub(c.timestamp);
        let lines = c.loc_added + c.loc_deleted;
        if age > 28 * DAY || lines == 0 {
            continue;
        }
        recent.insert(&c.sha);
        if age < 14 * DAY {
            counts["pending"] = json!(counts["pending"].as_u64().unwrap_or_default() + 1);
            continue;
        }
        let bucket = &mut counts[if lines <= 949 { "small" } else { "large" }];
        for (k, v) in [
            ("eligible", true),
            ("direct", c.followup_fix_within_window_title),
            ("upper", c.followup_fix_within_window_upper_bound),
        ] {
            bucket[k] = json!(bucket[k].as_u64().unwrap_or_default() + u64::from(v));
        }
    }
    let mut seen = BTreeSet::new();
    let pairs = data
        .pairs
        .iter()
        .filter(|p| {
            p.within_window
                && recent.contains(&p.origin_sha)
                && seen.insert((&p.origin_sha, &p.fix_sha))
        })
        .map(|p| {
            json!({"origin":p.origin_sha,"fix":p.fix_sha,"via_inner_merge":p.via_inner_merge,
            "days":(p.lag_days*100.0).round()/100.0,"owner_verdict":null})
        })
        .collect();
    (counts, pairs)
}

fn replay(out: &Path) -> Result<Value> {
    let dir = out.join("replay");
    if !dir.exists() {
        return Ok(Value::Null);
    }
    let result = Command::new(std::env::current_exe()?)
        .args(["eval", "score", "--cases-dir"])
        .arg(dir.join("cases"))
        .arg("--cassettes-dir")
        .arg(dir.join("cassettes"))
        .output()?;
    if !result.status.success() {
        return Err("Invalid offline review evidence".into());
    }
    let report: Value = serde_json::from_slice(&result.stdout)?;
    if report["score"]["total_cases"].as_u64().unwrap_or_default() == 0 {
        return Err("Empty review set".into());
    }
    Ok(report["score"].clone())
}

fn daily(root: &Path, out: &Path, project: &str, branch: &str, at: i64) -> Result<()> {
    let sha = head(root, branch)?;
    let log = git(root, &["log", "--first-parent", "--format=%ct", &sha])?;
    let mut depth = 1;
    for (idx, row) in log.lines().enumerate() {
        if row.parse::<i64>()? >= at - 28 * DAY {
            depth = idx + 1;
        }
    }
    let opts = AttributeOptions {
        head_ref: sha.clone(),
        max_commits: depth,
        window_days: 14,
        ..Default::default()
    };
    let data = attribute_repo(root, &opts)?;
    if data.disabled
        || !data.skipped_errors.is_empty()
        || data.head_sha != sha
        || data.commits.len() != depth
    {
        return Err("Incomplete attribution".into());
    }
    let (stats, mut pairs) = summarize(&data, at);
    let (links, mut export) = check_cases(root, out, &data)?;
    let mut feedback =
        json!({"true_defect":0,"false_positive":0,"non_reviewable_escape":0,"unclear":0});
    for row in &mut pairs {
        let a = row["origin"].as_str().ok_or("origin")?;
        let b = row["fix"].as_str().ok_or("fix")?;
        let path = out.join("feedback").join(format!("{a}-{b}.json"));
        if path.exists() {
            let saved = load(&path)?;
            let verdict = saved["verdict"].as_str().ok_or("label")?;
            if saved["project"] != project
                || saved["origin"] != a
                || saved["fix"] != b
                || !LABELS.contains(&verdict)
            {
                return Err("Invalid feedback".into());
            }
            feedback[verdict] = json!(feedback[verdict].as_u64().unwrap_or_default() + 1);
            row["owner_verdict"] = json!(verdict);
        }
    }
    let score = replay(out)?;
    let models = builder::scores(out, project)?;
    pairs.sort_by_key(|p| match p["owner_verdict"].as_str() {
        Some("true_defect") => 0,
        Some("unclear") => 1,
        None => 2,
        _ => 3,
    });
    let mut confirmed = Vec::new();
    let dir = out.join("feedback");
    if dir.exists() {
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if path.extension().is_none_or(|s| s != "json") {
                continue;
            }
            let row = load(&path)?;
            if row["project"] != project
                || !row["origin"].as_str().is_some_and(full)
                || !row["fix"].as_str().is_some_and(full)
            {
                return Err("Invalid feedback record".into());
            }
            if row["verdict"] == "true_defect" {
                confirmed.push(row);
            }
        }
    }
    confirmed.sort_by_key(|p| std::cmp::Reverse(p["at"].as_i64()));
    let follow_up = confirmed
        .iter()
        .filter(|p| {
            !export["cases"].as_array().into_iter().flatten().any(|c| {
                c["head"] == p["origin"]
                    && c["fix"] == p["fix"]
                    && c["expected_findings"]
                        .as_array()
                        .is_some_and(|f| !f.is_empty())
            })
        })
        .collect::<Vec<_>>();
    save(
        &out.join("needs-case.json"),
        &serde_json::to_vec_pretty(&follow_up)?,
    )?;
    for case in export["cases"].as_array_mut().ok_or("Invalid cases")? {
        case.as_object_mut()
            .ok_or("Invalid case")?
            .remove("review_files");
        case.as_object_mut().ok_or("Invalid case")?.remove("fix");
    }
    let missing = follow_up.len();
    let mut report = json!({"schema":"outer-loop/1","needs_case":missing,"project":project,"at":at,"head":sha,"source":branch,
        "stats":stats,"feedback":feedback,"case_links":links,"model_scores":models,"review_score":score,"depth":depth,"pair_count":pairs.len()});
    let history = out.join("history");
    fs::create_dir_all(&history)?;
    save(
        &history.join(format!("{}.json", at / DAY)),
        &serde_json::to_vec_pretty(&report)?,
    )?;
    save(
        &out.join("eval-input.yaml"),
        &serde_json::to_vec_pretty(&export)?,
    )?;
    let mut md = format!(
        "# 프로젝트 리뷰 점검\n\n기준 `{sha}` · 최근 28일\n\n14일 관찰 중 {}건 · 기존 수정 연결 확인 {}건\n\n후속 수정은 결함 후보입니다.\n\n|변경 규모|관찰 완료|직접 연결|병합 내부 포함|\n|---|---:|---:|---:|\n",
        stats["pending"],
        links.as_object().map_or(0, |m| m.len())
    );
    for (key, name) in [("small", "949줄 이하"), ("large", "950줄 이상")] {
        let s = &stats[key];
        md += &format!(
            "|{name}|{}|{}|{}|\n",
            s["eligible"], s["direct"], s["upper"]
        );
    }
    md += &format!(
        "\n사용자 판정 · 실제 결함 {}건 · 오탐 {}건\n\n리뷰 채점 {}\n\n## 최근 수정 후보\n",
        feedback["true_defect"],
        feedback["false_positive"],
        if score.is_null() {
            "미측정".to_string()
        } else {
            score.to_string()
        }
    );
    md += &format!("\n평가 사례 추가가 필요한 사용자 확인 결함 {missing}건\n");
    if let Some(rows) = models["models"].as_object() {
        md += &format!(
            "\n공통 평가 결과 {}개 · latest.json의 model_scores에서 확인\n",
            rows.len()
        );
    }
    for row in pairs.iter().take(10) {
        md += &format!(
            "\n- `{}` → `{}` · {}일",
            row["origin"].as_str().unwrap_or_default(),
            row["fix"].as_str().unwrap_or_default(),
            row["days"]
        );
    }
    report["candidates"] = Value::Array(pairs);
    save(&out.join("latest.md"), md.as_bytes())?;
    save(
        &out.join("latest.json"),
        &serde_json::to_vec_pretty(&report)?,
    )?;
    save(
        &out.join("status.json"),
        json!({"state":"ok","at":at,"head":sha})
            .to_string()
            .as_bytes(),
    )?;
    println!("{stats}");
    Ok(())
}

fn current(out: &Path, project: &str) -> Result<Value> {
    let report = load(&out.join("latest.json"))?;
    let state = load(&out.join("status.json"))?;
    let age = now()?.saturating_sub(report["at"].as_i64().ok_or("Missing timestamp")?);
    if report["project"] != project
        || report["schema"] != "outer-loop/1"
        || state["state"] != "ok"
        || state["at"] != report["at"]
        || state["head"] != report["head"]
        || !(0..=36 * 3600).contains(&age)
    {
        return Err("No fresh project report".into());
    }
    Ok(report)
}

fn tool_view(out: &Path, project: &str, params: &Value) -> Result<Value> {
    let r = current(out, project)?;
    let mut view = json!({"at":r["at"],"head":r["head"],"stats":r["stats"],"feedback":r["feedback"],
                            "model_scores":builder::scores(out,project)?,"review_score":r["review_score"],"needs_case":r["needs_case"],"links_checked":r["case_links"].as_object().map_or(0,|m|m.len())});
    if params["name"] == "review_candidates" {
        view["candidates"] = json!(
            r["candidates"]
                .as_array()
                .ok_or("Invalid report")?
                .iter()
                .take(10)
                .collect::<Vec<_>>()
        );
    }
    Ok(view)
}

fn mcp(out: &Path, project: &str) -> Result<()> {
    let tools = [
        (
            "review_outcomes",
            "Read project follow-up counts, user verdicts and any recorded review score. Candidates are not confirmed defects.",
        ),
        (
            "review_candidates",
            "Read up to ten recent origin and fix commit pairs. No policy changes.",
        ),
    ];
    for line in io::stdin().lock().lines() {
        let Ok(req) = serde_json::from_str::<Value>(&line?) else {
            println!(
                "{}",
                json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}})
            );
            continue;
        };
        let Some(id) = req.get("id") else { continue };
        let mut reply = json!({"jsonrpc":"2.0","id":id});
        let params = &req["params"];
        match req["method"].as_str().unwrap_or_default() {
            "initialize" => {
                let supported = [
                    "2024-11-05",
                    "2025-03-26",
                    "2025-06-18",
                    "2025-11-25",
                    "2026-07-28",
                ];
                let ver = params["protocolVersion"]
                    .as_str()
                    .filter(|v| supported.contains(v))
                    .unwrap_or("2025-11-25");
                reply["result"] = json!({"protocolVersion":ver,"capabilities":{"tools":{}},
                    "serverInfo":{"name":"project-review-outcomes","version":"1.0.0"}});
            }
            "ping" => reply["result"] = json!({}),
            "tools/list" => {
                reply["result"] = json!({"tools":tools.iter().map(|(name,desc)|json!({
                "name":name,"description":desc,"annotations":{"readOnlyHint":true},
                "inputSchema":{"type":"object","properties":{},"additionalProperties":false}
            })).collect::<Vec<_>>()})
            }
            "tools/call"
                if tools.iter().any(|(name, _)| params["name"] == *name)
                    && params
                        .get("arguments")
                        .is_none_or(|v| v.is_null() || v == &json!({})) =>
            {
                reply["result"] = match tool_view(out, project, params) {
                    Ok(view) => json!({"content":[{"type":"text","text":view.to_string()}]}),
                    Err(_) => {
                        json!({"isError":true,"content":[{"type":"text","text":"No fresh project report"}]})
                    }
                };
            }
            _ => {
                reply["error"] =
                    json!({"code":-32601,"message":"Unknown method, tool or arguments"})
            }
        }
        println!("{reply}");
    }
    Ok(())
}

fn execute(args: &[String]) -> Result<()> {
    if is_class_b_disabled_from_env() || args.len() < 2 {
        return Err("Disabled or missing destination".into());
    }
    let root = fs::canonicalize(git(
        &std::env::current_dir()?,
        &["rev-parse", "--show-toplevel"],
    )?)?;
    let project = sha256_hex(root.to_str().ok_or("Invalid path")?.as_bytes());
    let out = Path::new(&args[1]);
    let marker = out.join("project");
    if args[0] == "daily" {
        fs::create_dir_all(out)?;
    }
    if args[0] == "mcp" {
        if args.len() != 2 || fs::read_to_string(&marker)? != project {
            return Err("Invalid MCP arguments or project mismatch".into());
        }
        return mcp(out, &project);
    }
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(out.join("run.lock"))?;
    lock.try_lock()?;
    if args[0] == "daily" && !marker.exists() {
        save(&marker, project.as_bytes())?;
    }
    if fs::read_to_string(marker)? != project {
        return Err("Project mismatch".into());
    }
    match (args[0].as_str(), &args[2..]) {
        ("build", [owner,day]) => builder::build(&root,out,&project,owner,day)?,
        ("grade", [provider,model,answers]) => builder::grade(&root,out,&project,provider,model,Path::new(answers))?,
        ("daily", [branch]) => {
            let at = now()?;
            let status = out.join("status.json");
            save(
                &status,
                json!({"state":"running","at":at}).to_string().as_bytes(),
            )?;
            if let Err(error) = daily(&root, out, &project, branch, at) {
                save(
                    &status,
                    json!({"state":"error","at":at}).to_string().as_bytes(),
                )?;
                return Err(error);
            }
        }
        ("label", [a, b, label]) if full(a) && full(b) && LABELS.contains(&label.as_str()) => {
            let r = current(out, &project)?;
            if !r["candidates"]
                .as_array()
                .ok_or("No candidates")?
                .iter()
                .any(|p| p["origin"] == a.as_str() && p["fix"] == b.as_str())
            {
                return Err("Unknown candidate".into());
            }
            let dir = out.join("feedback");
            fs::create_dir_all(&dir)?;
            save(
                &dir.join(format!("{a}-{b}.json")),
                json!({"project":project,"at":now()?,"origin":a,"fix":b,"verdict":label})
                    .to_string()
                    .as_bytes(),
            )?;
        }
        _ => return Err("Expected daily DIR REF, mcp DIR, label DIR ORIGIN FIX VERDICT, build DIR OWNER DATE or grade DIR PROVIDER MODEL ANSWERS".into()),
    }
    Ok(())
}

pub fn run(args: &[String]) -> ExitCode {
    match execute(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("outer-loop: {e}");
            ExitCode::FAILURE
        }
    }
}
