use serde_json::Value;

use crate::config::Config;

#[derive(Debug, Clone, Default)]
pub struct DeskMetadata {
    pub templates: Option<TemplatesMetadata>,
    pub inactivity: Option<InactivityMetadata>,
    pub pinned_opacity: Option<OpacityMetadata>,
}

#[derive(Debug, Clone, Default)]
pub struct TemplatesMetadata {
    pub locked: Option<bool>,
    pub default: Option<String>,
    pub available: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default)]
pub struct InactivityMetadata {
    pub timer: Option<u32>,
    pub message: Option<String>,
    pub timer_locked: Option<bool>,
    pub message_locked: Option<bool>,
    pub timer_status: Option<bool>,
    pub timer_status_locked: Option<bool>,
}

#[derive(Debug, Clone, Default)]
pub struct OpacityMetadata {
    pub value: Option<u8>,
    pub locked: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct InstalledTemplate {
    pub id: String,
    pub name: String,
}

/// `None` means the desk JSON had no metadata object. `Some` means metadata was present,
/// even if every field inside it was omitted.
pub fn metadata_from_desk_json(body: &str) -> Option<DeskMetadata> {
    let parsed: Value = serde_json::from_str(body).ok()?;
    let desk = parsed.get("desk").unwrap_or(&parsed);
    metadata_from_value(desk.get("metadata")?)
}

fn metadata_from_value(value: &Value) -> Option<DeskMetadata> {
    match value {
        Value::Null => None,
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return None;
            }
            let nested: Value = serde_json::from_str(trimmed).ok()?;
            metadata_from_value(&nested)
        }
        Value::Object(map) => Some(DeskMetadata {
            templates: map.get("templates").and_then(templates_from_value),
            inactivity: map.get("inactivity").and_then(inactivity_from_value),
            pinned_opacity: map.get("pinned_opacity").and_then(opacity_from_value),
        }),
        _ => None,
    }
}

fn templates_from_value(value: &Value) -> Option<TemplatesMetadata> {
    let map = value.as_object()?;
    Some(TemplatesMetadata {
        locked: map.get("locked").and_then(parse_flag),
        default: map.get("default").and_then(parse_string),
        available: map.get("available").and_then(parse_string_list),
    })
}

fn inactivity_from_value(value: &Value) -> Option<InactivityMetadata> {
    let map = value.as_object()?;
    Some(InactivityMetadata {
        timer: map.get("timer").and_then(parse_minutes),
        message: map.get("message").and_then(parse_string),
        timer_locked: map.get("timer_locked").and_then(parse_flag),
        message_locked: map.get("message_locked").and_then(parse_flag),
        timer_status: map.get("timer_status").and_then(parse_flag),
        timer_status_locked: map.get("timer_status_locked").and_then(parse_flag),
    })
}

fn opacity_from_value(value: &Value) -> Option<OpacityMetadata> {
    let map = value.as_object()?;
    Some(OpacityMetadata {
        value: map.get("value").and_then(parse_opacity),
        locked: map.get("locked").and_then(parse_flag),
    })
}

fn parse_flag(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(flag) => Some(*flag),
        Value::Number(number) => match number.as_i64() {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        },
        Value::String(text) => match text.trim() {
            "0" | "false" | "False" => Some(false),
            "1" | "true" | "True" => Some(true),
            _ => None,
        },
        _ => None,
    }
}

fn parse_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn parse_string_list(value: &Value) -> Option<Vec<String>> {
    match value {
        Value::Array(items) => Some(
            items
                .iter()
                .filter_map(parse_string)
                .map(|item| item.trim().to_string())
                .filter(|item| !item.is_empty())
                .collect(),
        ),
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                Some(Vec::new())
            } else {
                Some(vec![trimmed.to_string()])
            }
        }
        _ => None,
    }
}

fn parse_minutes(value: &Value) -> Option<u32> {
    let minutes = match value {
        Value::Number(number) => number.as_u64().or_else(|| {
            number
                .as_f64()
                .filter(|value| value.fract() == 0.0 && *value >= 0.0)
                .map(|value| value as u64)
        }),
        Value::String(text) => text.trim().parse::<u64>().ok(),
        _ => None,
    }?;
    if minutes == 0 || minutes > u32::MAX as u64 {
        None
    } else {
        Some(minutes as u32)
    }
}

fn parse_opacity(value: &Value) -> Option<u8> {
    let raw = match value {
        Value::Number(number) => number.as_i64().or_else(|| {
            number
                .as_f64()
                .filter(|value| value.fract() == 0.0)
                .map(|value| value as i64)
        }),
        Value::String(text) => text.trim().parse::<i64>().ok(),
        _ => None,
    }?;
    Some(clamp_opacity(raw))
}

pub fn clamp_opacity(value: i64) -> u8 {
    value.clamp(15, 100) as u8
}

pub fn resolve_template_name(requested: &str, installed: &[InstalledTemplate]) -> Option<String> {
    let requested = requested.trim();
    if requested.is_empty() {
        return None;
    }
    unique_match(installed, |template| {
        template.id.eq_ignore_ascii_case(requested) || template.name.eq_ignore_ascii_case(requested)
    })
    .or_else(|| {
        let key = normalize_template_key(requested);
        unique_match(installed, |template| {
            normalize_template_key(&template.id) == key
                || normalize_template_key(&template.name) == key
        })
    })
}

fn unique_match(
    installed: &[InstalledTemplate],
    predicate: impl Fn(&InstalledTemplate) -> bool,
) -> Option<String> {
    let mut found = None;
    for template in installed {
        if !predicate(template) {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(template.id.clone());
    }
    found
}

fn normalize_template_key(value: &str) -> String {
    let mut out = String::new();
    let mut pending_separator = false;
    for ch in value.trim().chars() {
        if ch == ' ' || ch == '-' || ch == '_' {
            pending_separator = !out.is_empty();
            continue;
        }
        if pending_separator {
            out.push('-');
            pending_separator = false;
        }
        for lower in ch.to_lowercase() {
            out.push(lower);
        }
    }
    out
}

pub fn apply_desk_metadata(
    config: &mut Config,
    metadata: Option<&DeskMetadata>,
    installed: &[InstalledTemplate],
    desk_changed: bool,
) {
    let Some(metadata) = metadata else {
        config.clear_setup_locks();
        if desk_changed {
            let installed_ids: Vec<String> = installed.iter().map(|template| template.id.clone()).collect();
        config.restore_setup_defaults(&installed_ids);
        }
        return;
    };

    if desk_changed {
        config.clear_setup_locks();
    }

    if let Some(templates) = metadata.templates.as_ref() {
        if let Some(locked) = templates.locked {
            config.templates_locked = locked;
        }
        if let Some(available) = templates.available.as_ref() {
            config.templates_available = resolve_available_templates(available, installed);
        }
        if let Some(default) = templates.default.as_ref() {
            if let Some(id) = resolve_template_name(default, installed) {
                config.active_template = id;
            }
        }
    }

    if let Some(inactivity) = metadata.inactivity.as_ref() {
        if let Some(timer) = inactivity.timer {
            config.inactivity_minutes = timer;
        }
        if let Some(message) = inactivity.message.as_ref() {
            config.inactivity_message = message.clone();
        }
        if let Some(status) = inactivity.timer_status {
            config.inactivity_enabled = status;
        }
        if let Some(locked) = inactivity.timer_locked {
            config.inactivity_timer_locked = locked;
        }
        if let Some(locked) = inactivity.message_locked {
            config.inactivity_message_locked = locked;
        }
        if let Some(locked) = inactivity.timer_status_locked {
            config.inactivity_enabled_locked = locked;
        }
    }

    if let Some(opacity) = metadata.pinned_opacity.as_ref() {
        if let Some(value) = opacity.value {
            config.unfocused_opacity = value;
        }
        if let Some(locked) = opacity.locked {
            config.pinned_opacity_locked = locked;
        }
    }

    config.normalize();
    if !installed
        .iter()
        .any(|template| template.id == config.active_template)
    {
        retain_allowed_template(config, installed);
    }
}

fn resolve_available_templates(available: &[String], installed: &[InstalledTemplate]) -> Vec<String> {
    if available.is_empty() {
        return Vec::new();
    }
    let mut resolved = Vec::new();
    for name in available {
        let id = resolve_template_name(name, installed).unwrap_or_else(|| name.trim().to_string());
        if id.is_empty() || resolved.iter().any(|existing| existing == &id) {
            continue;
        }
        resolved.push(id);
    }
    resolved
}

pub fn template_is_allowed(config: &Config, template_id: &str) -> bool {
    config.templates_available.is_empty()
        || config
            .templates_available
            .iter()
            .any(|allowed| allowed == template_id)
}

pub fn retain_allowed_template(config: &mut Config, installed: &[InstalledTemplate]) {
    if template_is_allowed(config, &config.active_template)
        && installed
            .iter()
            .any(|template| template.id == config.active_template)
    {
        return;
    }
    if let Some(first) = installed
        .iter()
        .find(|template| template_is_allowed(config, &template.id))
    {
        config.active_template = first.id.clone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn installed() -> Vec<InstalledTemplate> {
        vec![
            InstalledTemplate {
                id: "horizontal".into(),
                name: "Horizontal".into(),
            },
            InstalledTemplate {
                id: "vertical".into(),
                name: "Vertical".into(),
            },
            InstalledTemplate {
                id: "reference-desk".into(),
                name: "Reference Desk".into(),
            },
        ]
    }

    fn sample_config() -> Config {
        let mut config = Config::defaults("/tmp/stattracker-desk-setup".into());
        config.active_template = "vertical".into();
        config.unfocused_opacity = 40;
        config.inactivity_enabled = true;
        config.inactivity_minutes = 9;
        config.inactivity_message = "Local message".into();
        config
    }

    #[test]
    fn matches_capitalized_and_separated_template_names() {
        let templates = installed();
        assert_eq!(
            resolve_template_name("Horizontal", &templates).as_deref(),
            Some("horizontal")
        );
        assert_eq!(
            resolve_template_name("Reference Desk", &templates).as_deref(),
            Some("reference-desk")
        );
        assert_eq!(
            resolve_template_name("reference_desk", &templates).as_deref(),
            Some("reference-desk")
        );
        assert_eq!(resolve_template_name("missing", &templates), None);
    }

    #[test]
    fn absent_metadata_on_desk_change_restores_defaults() {
        let mut config = sample_config();
        config.templates_locked = true;
        config.templates_available = vec!["vertical".into()];
        apply_desk_metadata(&mut config, None, &installed(), true);
        assert_eq!(config.active_template, "horizontal");
        assert_eq!(config.unfocused_opacity, 55);
        assert!(!config.inactivity_enabled);
        assert_eq!(config.inactivity_minutes, 15);
        assert!(!config.templates_locked);
        assert!(config.templates_available.is_empty());
    }

    #[test]
    fn absent_metadata_on_same_desk_keeps_values_and_clears_locks() {
        let mut config = sample_config();
        config.templates_locked = true;
        config.pinned_opacity_locked = true;
        apply_desk_metadata(&mut config, None, &installed(), false);
        assert_eq!(config.active_template, "vertical");
        assert_eq!(config.unfocused_opacity, 40);
        assert!(config.inactivity_enabled);
        assert!(!config.templates_locked);
        assert!(!config.pinned_opacity_locked);
    }

    #[test]
    fn present_fields_overwrite_and_invalid_default_is_ignored() {
        let metadata = metadata_from_desk_json(
            r#"{
                "metadata": {
                    "templates": {
                        "locked": 1,
                        "default": "Missing Template",
                        "available": ["Horizontal", "Vertical"]
                    },
                    "inactivity": {
                        "timer": "20",
                        "message": "Please log questions.",
                        "timer_status": 0,
                        "timer_locked": 1
                    },
                    "pinned_opacity": { "value": 8, "locked": "1" }
                }
            }"#,
        )
        .expect("metadata");
        let mut config = sample_config();
        apply_desk_metadata(&mut config, Some(&metadata), &installed(), false);
        assert_eq!(config.active_template, "vertical");
        assert!(config.templates_locked);
        assert_eq!(
            config.templates_available,
            vec!["horizontal".to_string(), "vertical".to_string()]
        );
        assert_eq!(config.inactivity_minutes, 20);
        assert_eq!(config.inactivity_message, "Please log questions.");
        assert!(!config.inactivity_enabled);
        assert!(config.inactivity_timer_locked);
        assert_eq!(config.unfocused_opacity, 15);
        assert!(config.pinned_opacity_locked);
    }

    #[test]
    fn empty_available_list_means_no_restriction() {
        let metadata = metadata_from_desk_json(
            r#"{ "desk": { "metadata": { "templates": { "available": [] } } } }"#,
        )
        .expect("metadata");
        let mut config = sample_config();
        config.templates_available = vec!["vertical".into()];
        apply_desk_metadata(&mut config, Some(&metadata), &installed(), false);
        assert!(config.templates_available.is_empty());
        assert!(template_is_allowed(&config, "horizontal"));
    }

    #[test]
    fn metadata_can_arrive_as_a_json_string() {
        let metadata = metadata_from_desk_json(
            r#"{ "metadata": "{\"pinned_opacity\":{\"value\":70,\"locked\":1}}" }"#,
        )
        .expect("metadata");
        let mut config = sample_config();
        apply_desk_metadata(&mut config, Some(&metadata), &installed(), false);
        assert_eq!(config.unfocused_opacity, 70);
        assert!(config.pinned_opacity_locked);
    }

    #[test]
    fn omitted_fields_leave_same_desk_values_alone() {
        let metadata = metadata_from_desk_json(r#"{ "metadata": { "templates": { "locked": 0 } } }"#)
            .expect("metadata");
        let mut config = sample_config();
        config.templates_locked = true;
        apply_desk_metadata(&mut config, Some(&metadata), &installed(), false);
        assert!(!config.templates_locked);
        assert_eq!(config.active_template, "vertical");
        assert_eq!(config.unfocused_opacity, 40);
    }
}
