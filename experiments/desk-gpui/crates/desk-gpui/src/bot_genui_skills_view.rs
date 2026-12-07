use std::collections::HashMap;

use desk_protocol::GenUiField;

pub fn format_bot_a2ui_form_reply(
    title: &str,
    fields: &[GenUiField],
    values: &HashMap<String, String>,
) -> Result<(String, String), String> {
    let mut lines = Vec::new();
    let mut summary_parts = Vec::new();
    for field in fields {
        let label = {
            let trimmed = field.label.trim();
            if trimmed.is_empty() {
                field.id.as_str()
            } else {
                trimmed
            }
        };
        let raw = values
            .get(&field.id)
            .map(String::as_str)
            .unwrap_or(field.value.as_str())
            .trim();
        if field.required && raw.is_empty() {
            return Err(format!("필수 입력 항목을 입력해 주세요: {label}"));
        }
        if !raw.is_empty() {
            lines.push(format!("{label}: {raw}"));
            summary_parts.push(format!("{label}: {raw}"));
        }
    }
    if lines.is_empty() {
        return Err("입력된 항목이 없습니다.".to_string());
    }
    let summary = summary_parts.join(" · ");
    let trimmed_title = title.trim();
    let reply_text = if trimmed_title.is_empty() {
        lines.join("\n")
    } else {
        format!("{trimmed_title}\n{}", lines.join("\n"))
    };
    Ok((summary, reply_text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bot_a2ui_form_reply_validates_required_and_formats_lines() {
        let fields = vec![
            GenUiField {
                id: "target".to_string(),
                label: "대상".to_string(),
                value: String::new(),
                placeholder: String::new(),
                required: true,
                field_type: Some("text".to_string()),
                binding_path: None,
                checks: None,
                label_expr: None,
                placeholder_expr: None,
            },
            GenUiField {
                id: "note".to_string(),
                label: "비고".to_string(),
                value: String::new(),
                placeholder: String::new(),
                required: false,
                field_type: Some("text".to_string()),
                binding_path: None,
                checks: None,
                label_expr: None,
                placeholder_expr: None,
            },
        ];
        let mut values = HashMap::new();
        assert!(format_bot_a2ui_form_reply("배포 확인", &fields, &values).is_err());

        values.insert("target".to_string(), "staging".to_string());
        values.insert("note".to_string(), "ok".to_string());
        let (summary, reply) =
            format_bot_a2ui_form_reply("배포 확인", &fields, &values).expect("valid");
        assert_eq!(summary, "대상: staging · 비고: ok");
        assert_eq!(reply, "배포 확인\n대상: staging\n비고: ok");
    }
}
