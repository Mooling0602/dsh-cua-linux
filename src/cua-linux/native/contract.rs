//! Versioned envelopes used by the Linux plugin layer to carry options through
//! the upstream rc.3 request schema without changing shared package files.
use serde_json::Value;

pub const SELECTOR_PREFIX: &str = "@linux-cua:getApp:1:";
pub const CONTROL_PREFIX: &str = "@linux-cua:control:1:";

pub fn decode_hex(value: &str) -> Option<Vec<u8>> {
    if !value.len().is_multiple_of(2) || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..value.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&value[index..index + 2], 16).ok())
        .collect()
}

fn envelope(value: &str, prefix: &str) -> Option<Value> {
    let payload = value.strip_prefix(prefix)?;
    serde_json::from_slice(&decode_hex(payload)?).ok()
}

pub fn get_app(value: &str) -> Option<Value> {
    envelope(value, SELECTOR_PREFIX)
}

pub fn control(value: &str) -> Option<Value> {
    envelope(value, CONTROL_PREFIX)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decodes_only_complete_versioned_hex_envelopes() {
        let payload = br#"{"selector":"demo","mode":"virtual","interaction":"visual"}"#;
        let encoded: String = payload.iter().map(|b| format!("{b:02x}")).collect();
        let path = format!("{SELECTOR_PREFIX}{encoded}");
        assert_eq!(get_app(&path).unwrap()["mode"], "virtual");
        assert!(get_app(&format!("xy{path}")).is_none());
        assert!(get_app(&format!("{SELECTOR_PREFIX}0")).is_none());
        assert!(get_app(&format!("{SELECTOR_PREFIX}zz")).is_none());
        assert!(control(&path).is_none());
    }
}
