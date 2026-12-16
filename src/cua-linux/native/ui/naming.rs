//! Localized names owned by the Rust UI crate.
use serde_json::Value;
use std::sync::OnceLock;

fn labels() -> &'static Value {
    static LABELS: OnceLock<Value> = OnceLock::new();
    LABELS.get_or_init(|| serde_json::from_str(include_str!("labels.json")).unwrap_or(Value::Null))
}

fn message_locale() -> String {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|key| std::env::var(key).ok())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "en".into())
}

pub fn world_label(virtual_world: bool, visual: bool) -> String {
    let locale = message_locale();
    let locale = locale.split('.').next().unwrap_or("en");
    let locale = locale.split('@').next().unwrap_or(locale).replace('-', "_");
    let language = locale.split('_').next().unwrap_or("en").to_lowercase();
    let table = &labels()[&language];
    let table = if table.is_object() {
        table
    } else {
        &labels()["en"]
    };
    let key = match (virtual_world, visual) {
        (true, false) => "virtual",
        (false, false) => "real",
        (true, true) => "virtualVisual",
        (false, true) => "realVisual",
    };
    table[key].as_str().unwrap_or_default().to_owned()
}

pub fn world_name(name: Option<&str>, world: &str) -> String {
    let name = name.unwrap_or_default().trim();
    if name.is_ascii() {
        format!("{name} ({world})")
    } else {
        format!("{name}（{world}）")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_respect_script_and_translation_locale() {
        let _guard = crate::ui::ENV_LOCK.lock().unwrap();
        let saved: Vec<_> = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .map(|key| (*key, std::env::var_os(key)))
            .collect();
        for (key, _) in &saved {
            std::env::remove_var(key);
        }
        assert_eq!(world_name(Some("KWrite"), "虚拟屏"), "KWrite (虚拟屏)");
        assert_eq!(world_name(Some("微信"), "虚拟屏"), "微信（虚拟屏）");
        std::env::set_var("LANG", "zh_CN.UTF-8");
        assert_eq!(world_label(true, false), "虚拟屏");
        assert_eq!(world_label(true, true), "虚拟屏·视觉");
        std::env::set_var("LC_MESSAGES", "en_GB.UTF-8");
        assert_eq!(world_label(true, false), "Virtual Screen");
        assert_eq!(world_label(true, true), "Virtual Screen · Visual");
        std::env::set_var("LC_ALL", "zh-Hans");
        assert_eq!(world_label(false, false), "当前桌面");
        std::env::set_var("LC_ALL", "fr_FR.UTF-8");
        assert_eq!(world_label(false, false), "Current Desktop");
        for (key, value) in saved {
            match value {
                Some(value) => std::env::set_var(key, value),
                None => std::env::remove_var(key),
            }
        }
    }
}
