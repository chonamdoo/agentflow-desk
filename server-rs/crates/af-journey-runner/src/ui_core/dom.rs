use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;

use super::{SemanticNode, Surface};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DomNode {
    node_name: String,
    node_type: u16,
    #[serde(default)]
    node_value: String,
    #[serde(default)]
    attributes: Vec<String>,
    #[serde(default)]
    children: Vec<DomNode>,
}

impl DomNode {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attributes
            .as_chunks::<2>()
            .0
            .iter()
            .find(|pair| pair[0].eq_ignore_ascii_case(name))
            .map(|pair| pair[1].as_str())
    }

    fn text(&self, parts: &mut Vec<String>) {
        if self.node_type == 3 {
            parts.extend(self.node_value.split_whitespace().map(str::to_owned));
        }
        if self.hidden() {
            return;
        }
        for child in &self.children {
            child.text(parts);
        }
    }

    fn text_content(&self) -> String {
        let mut parts = Vec::new();
        self.text(&mut parts);
        parts.join(" ")
    }

    fn hidden(&self) -> bool {
        self.attr("hidden").is_some()
            || self.attr("aria-hidden") == Some("true")
            || matches!(self.node_name.as_str(), "STYLE" | "SCRIPT" | "TEMPLATE")
    }

    fn collect_labels(&self, labels: &mut BTreeMap<String, String>) -> Result<(), String> {
        if !self.attributes.len().is_multiple_of(2) {
            return Err("DOM attributes must contain name/value pairs".into());
        }
        if self.hidden() {
            return Ok(());
        }
        if self.node_name.eq_ignore_ascii_case("label")
            && let Some(id) = self.attr("for")
        {
            labels.insert(id.to_owned(), self.text_content());
        }
        for child in &self.children {
            child.collect_labels(labels)?;
        }
        Ok(())
    }

    fn role(&self) -> Option<&str> {
        if let Some(role) = self.attr("role") {
            return Some(role);
        }
        match self.node_name.as_str() {
            "BUTTON" => Some("button"),
            "TEXTAREA" => Some("textbox"),
            "SELECT" => Some("combobox"),
            "OPTION" => Some("option"),
            "A" if self.attr("href").is_some() => Some("link"),
            "INPUT" => match self.attr("type").unwrap_or("text") {
                "hidden" => None,
                "checkbox" => Some("checkbox"),
                "radio" => Some("radio"),
                "submit" | "reset" | "button" => Some("button"),
                "search" => Some("searchbox"),
                _ => Some("textbox"),
            },
            _ if self.attr("data-testid").is_some() => Some("generic"),
            _ => None,
        }
    }

    fn collect(
        &self,
        labels: &BTreeMap<String, String>,
        parent: Option<&str>,
        out: &mut Vec<SemanticNode>,
    ) {
        if self.hidden() {
            return;
        }
        let test_id = self.attr("data-testid").unwrap_or_default();
        if let Some(kind) = self.role() {
            let text = self.text_content();
            let label = self
                .attr("aria-label")
                .or_else(|| {
                    self.attr("id")
                        .and_then(|key| labels.get(key).map(String::as_str))
                })
                .unwrap_or(&text);
            let checked = self
                .attr("aria-checked")
                .and_then(|s| s.parse().ok())
                .or_else(|| {
                    matches!(kind, "checkbox" | "radio").then(|| self.attr("checked").is_some())
                });
            out.push(SemanticNode {
                surface: Surface::Web,
                kind: kind.to_owned(),
                label: label.to_owned(),
                text,
                test_id: test_id.to_owned(),
                placeholder: self.attr("placeholder").unwrap_or_default().to_owned(),
                value: self.attr("value").unwrap_or_default().to_owned(),
                secure: self
                    .attr("type")
                    .is_some_and(|v| v.eq_ignore_ascii_case("password"))
                    || matches!(
                        self.attr("autocomplete"),
                        Some("current-password" | "new-password" | "one-time-code")
                    ),
                disabled: self.attr("disabled").is_some()
                    || self.attr("aria-disabled") == Some("true"),
                focused: false,
                selected: self.attr("selected").is_some()
                    || self.attr("aria-selected") == Some("true"),
                checked,
                container: parent.map(str::to_owned),
                bounds: None,
            });
        }
        let parent = self
            .attr("data-testid")
            .or_else(|| self.attr("id"))
            .or(parent);
        for child in &self.children {
            child.collect(labels, parent, out);
        }
    }
}

pub fn nodes_from_dom(tree: &Value) -> Result<Vec<SemanticNode>, String> {
    let root: DomNode = serde_json::from_value(tree.get("root").unwrap_or(tree).clone())
        .map_err(|e| format!("invalid DOM snapshot: {e}"))?;
    let mut labels = BTreeMap::new();
    root.collect_labels(&mut labels)?;
    let mut nodes = Vec::new();
    root.collect(&labels, None, &mut nodes);
    Ok(nodes)
}
