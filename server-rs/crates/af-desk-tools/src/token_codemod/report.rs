use std::fmt::Write as _;

use super::scan::{Class, FileScan, Group, Resolution, Usage};

pub struct FileSummary {
    pub path: String,
    pub scan: FileScan,
}

struct Observation<'a> {
    usage: Usage,
    value: f32,
    resolution: &'a Resolution,
}

pub fn render(root: &str, token_count: usize, files: &[FileSummary]) -> String {
    let px: Vec<Observation> = files
        .iter()
        .flat_map(|f| f.scan.px_literals.iter())
        .map(|s| Observation {
            usage: s.usage,
            value: s.value,
            resolution: &s.resolution,
        })
        .collect();
    let helpers: Vec<Observation> = files
        .iter()
        .flat_map(|f| f.scan.helpers.iter())
        .map(|s| Observation {
            usage: s.usage,
            value: s.value,
            resolution: &s.resolution,
        })
        .collect();
    let expressions: usize = files.iter().map(|f| f.scan.px_expressions).sum();
    let substitutable = px
        .iter()
        .chain(helpers.iter())
        .filter(|o| o.resolution.class.substitutable() && o.value > 0.0)
        .count();

    let mut out = String::new();
    let _ = writeln!(out, "af-token-codemod report");
    let _ = writeln!(out, "root: {root}");
    let _ = writeln!(out, "theme tokens: {token_count}");
    let _ = writeln!(out, "files: {}", files.len());
    let _ = writeln!(out);
    let _ = writeln!(out, "[px literal] usage x class");
    usage_class_table(&mut out, &px);
    let _ = writeln!(out);
    let _ = writeln!(out, "[px literal] share by group");
    group_share(&mut out, &px);
    let _ = writeln!(out);
    let _ = writeln!(out, "[px literal] group x value");
    value_table(&mut out, &px);
    let _ = writeln!(out);
    let _ = writeln!(out, "[px literal] other by receiving call");
    other_contexts(&mut out, files);
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "[px expression] px(...) holding a non-zero literal inside an expression: {expressions}"
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "[numeric helper] usage x class (1rem = 16px)");
    usage_class_table(&mut out, &helpers);
    let _ = writeln!(out);
    let _ = writeln!(out, "[numeric helper] group x value (1rem = 16px)");
    value_table(&mut out, &helpers);
    let _ = writeln!(out);
    let _ = writeln!(out, "[files] path  px-literal  substitutable  helper");
    for file in files {
        let literal = file.scan.px_literals.len();
        let subs = file
            .scan
            .px_literals
            .iter()
            .filter(|s| s.resolution.class.substitutable() && !s.negative)
            .count()
            + file
                .scan
                .helpers
                .iter()
                .filter(|h| h.resolution.class.substitutable() && h.value > 0.0)
                .count();
        let _ = writeln!(
            out,
            "{}  {literal}  {subs}  {}",
            file.path,
            file.scan.helpers.len()
        );
    }
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "totals: px-literal={} px-expression={expressions} helper={} substitutable-now={substitutable}",
        px.len(),
        helpers.len()
    );
    out
}

const USAGES: [Usage; 10] = [
    Usage::Padding,
    Usage::Margin,
    Usage::Gap,
    Usage::Offset,
    Usage::Size,
    Usage::Radius,
    Usage::Text,
    Usage::LineHeight,
    Usage::Border,
    Usage::Other,
];

const GROUPS: [Group; 7] = [
    Group::Spacing,
    Group::Size,
    Group::Text,
    Group::Radius,
    Group::LineHeight,
    Group::Border,
    Group::Other,
];

fn usage_class_table(out: &mut String, observations: &[Observation]) {
    let _ = write!(out, "{:<12} {:<12} {:>6}", "usage", "group", "total");
    for class in Class::ALL {
        let _ = write!(out, " {:>12}", class.label());
    }
    let _ = writeln!(out);
    for usage in USAGES {
        let rows: Vec<&Observation> = observations.iter().filter(|o| o.usage == usage).collect();
        if rows.is_empty() {
            continue;
        }
        let _ = write!(
            out,
            "{:<12} {:<12} {:>6}",
            usage.label(),
            usage.group().label(),
            rows.len()
        );
        for class in Class::ALL {
            let n = rows.iter().filter(|o| o.resolution.class == class).count();
            let _ = write!(out, " {n:>12}");
        }
        let _ = writeln!(out);
    }
    let _ = write!(out, "{:<12} {:<12} {:>6}", "total", "", observations.len());
    for class in Class::ALL {
        let n = observations
            .iter()
            .filter(|o| o.resolution.class == class)
            .count();
        let _ = write!(out, " {n:>12}");
    }
    let _ = writeln!(out);
}

fn group_share(out: &mut String, observations: &[Observation]) {
    let total = observations.len();
    for group in GROUPS {
        let n = observations
            .iter()
            .filter(|o| o.usage.group() == group)
            .count();
        if n == 0 {
            continue;
        }
        let share = if total == 0 {
            0.0
        } else {
            n as f64 * 100.0 / total as f64
        };
        let _ = writeln!(out, "{:<12} {n:>6} {share:>6.1}%", group.label());
    }
    let _ = writeln!(out, "{:<12} {total:>6}", "total");
}

fn other_contexts(out: &mut String, files: &[FileSummary]) {
    let mut counts: Vec<(String, usize)> = Vec::new();
    let others = files
        .iter()
        .flat_map(|f| f.scan.px_literals.iter())
        .filter(|s| s.usage == Usage::Other);
    for site in others {
        let call = site.method.as_deref().map_or_else(
            || "(not a method argument)".to_string(),
            |m| format!(".{m}()"),
        );
        match counts.iter_mut().find(|(c, _)| *c == call) {
            Some(entry) => entry.1 += 1,
            None => counts.push((call, 1)),
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    for (call, count) in counts {
        let _ = writeln!(out, "{call:<32} {count:>6}");
    }
}

fn value_table(out: &mut String, observations: &[Observation]) {
    let mut rows: Vec<(Group, f32, Class, String, usize)> = Vec::new();
    for o in observations {
        let group = o.usage.group();
        let token = o.resolution.token.clone().unwrap_or_else(|| "-".into());
        let found = rows.iter_mut().find(|(g, v, c, t, _)| {
            *g == group
                && v.to_bits() == o.value.to_bits()
                && *c == o.resolution.class
                && *t == token
        });
        match found {
            Some(row) => row.4 += 1,
            None => rows.push((group, o.value, o.resolution.class, token, 1)),
        }
    }
    rows.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.1.total_cmp(&b.1))
            .then(a.2.cmp(&b.2))
            .then(a.3.cmp(&b.3))
    });
    let _ = writeln!(
        out,
        "{:<12} {:>8} {:<12} {:<26} {:>6}",
        "group", "value", "class", "token", "count"
    );
    for (group, value, class, token, count) in rows {
        let _ = writeln!(
            out,
            "{:<12} {:>8} {:<12} {:<26} {count:>6}",
            group.label(),
            value,
            class.label(),
            token
        );
    }
}
