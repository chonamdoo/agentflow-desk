use std::collections::BTreeSet;

const MARK_ATTRIBUTE: &str = "data-provider-logo=\"";

pub(super) fn license_comment_blocks(source: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut open: Option<Vec<&str>> = None;
    for line in source.lines() {
        if open.is_none() && line.trim_start().starts_with("/*") {
            open = Some(Vec::new());
        }
        let Some(lines) = open.as_mut() else {
            continue;
        };
        lines.push(line);
        if line.contains("*/") {
            let block = lines.join("\n");
            if block.contains("@license") {
                blocks.push(block);
            }
            open = None;
        }
    }
    blocks
}

pub(super) fn inline_marks(source: &str) -> BTreeSet<&str> {
    source
        .split(MARK_ATTRIBUTE)
        .skip(1)
        .filter_map(|rest| rest.split_once('"'))
        .map(|(id, _)| id)
        .filter(|id| !id.is_empty())
        .collect()
}

pub(super) fn names_mark(blocks: &[String], id: &str) -> bool {
    blocks.iter().any(|block| {
        block
            .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '-')
            .any(|word| word.eq_ignore_ascii_case(id))
    })
}

fn without_block_comments(css: &str) -> String {
    let mut parts = css.split("/*");
    let mut kept = parts.next().unwrap_or_default().to_string();
    for part in parts {
        if let Some((_, after)) = part.split_once("*/") {
            kept.push_str(after);
        }
    }
    kept
}

fn package_name(specifier: &str) -> Option<String> {
    let local = specifier.starts_with(['.', '/', '~', '#']) || specifier.starts_with("@/");
    if local || specifier.contains(':') {
        return None;
    }
    let segments = if specifier.starts_with('@') { 2 } else { 1 };
    let name: Vec<&str> = specifier.split('/').take(segments).collect();
    (!specifier.is_empty()).then(|| name.join("/"))
}

pub(super) fn imported_packages(css: &str) -> Vec<String> {
    without_block_comments(css)
        .split("@import")
        .skip(1)
        .filter_map(|rest| {
            let statement = rest.split(';').next()?;
            let start = statement.find(['"', '\''])?;
            let quote = statement[start..].chars().next()?;
            let (specifier, _) = statement[start + 1..].split_once(quote)?;
            package_name(specifier)
        })
        .collect()
}
