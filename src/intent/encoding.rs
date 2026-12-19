//! Canonical model values, without the line separator.
use super::{Failure, Result};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{
    Value,
    ser::{CharEscape, Formatter},
};
use std::io::{self, Write};

pub(super) const MAX: usize = 1_048_576;
pub(super) fn digest(bytes: &[u8]) -> String {
    format!("sha256:{}", crate::history::sha256(bytes))
}
pub(super) fn valid_hash(s: &str, prefix: &str) -> bool {
    s.strip_prefix(prefix)
        .is_some_and(crate::entries::is_sha256_hex)
}

struct Escapes;
impl Formatter for Escapes {
    fn write_char_escape<W: ?Sized + Write>(&mut self, w: &mut W, c: CharEscape) -> io::Result<()> {
        match c {
            CharEscape::Backspace => w.write_all(br"\u0008"),
            CharEscape::FormFeed => w.write_all(br"\u000c"),
            _ => serde_json::ser::CompactFormatter.write_char_escape(w, c),
        }
    }
}
fn bounded(v: &Value, depth: usize) -> bool {
    match v {
        Value::Null => false,
        Value::Number(n) => !n.is_f64(),
        Value::Object(m) => depth < 64 && m.values().all(|v| bounded(v, depth + 1)),
        Value::Array(a) => depth < 64 && a.iter().all(|v| bounded(v, depth + 1)),
        _ => true,
    }
}
pub(super) fn parse<T: DeserializeOwned + Serialize>(raw: &[u8]) -> Result<T> {
    let input = std::str::from_utf8(raw).map_err(|_| Failure::Input)?;
    crate::entries::validate_no_duplicate_json_keys(input).map_err(|_| Failure::Input)?;
    let v: Value = serde_json::from_str(input).map_err(|_| Failure::Input)?;
    if let Some(sources) = v.get("sources").and_then(Value::as_array) {
        for s in sources.iter().filter(|s| s.is_object()) {
            if !s["speaker"].is_string() || !s["marks_pastes"].is_string() {
                return Err(Failure::Source);
            }
        }
    }
    if !bounded(&v, 0) {
        return Err(Failure::Input);
    }
    // Serde accepts a positional array for a named struct. Require the exact
    // named shape at every level, including selections and nested sources.
    let parsed = T::deserialize(&v).map_err(|_| Failure::Input)?;
    if serde_json::to_value(&parsed).map_err(|_| Failure::Input)? != v {
        return Err(Failure::Input);
    }
    Ok(parsed)
}
pub(super) fn canonical(v: &Value) -> Result<Vec<u8>> {
    if !bounded(v, 0) {
        return Err(Failure::Input);
    }
    // Sort explicitly even when another dependency enables serde_json's preserve_order.
    let mut sorted = v.clone();
    sorted.sort_all_objects();
    let mut out = Vec::new();
    sorted
        .serialize(&mut serde_json::Serializer::with_formatter(
            &mut out, Escapes,
        ))
        .map_err(|_| Failure::Input)?;
    if out.len() > MAX {
        return Err(Failure::Input);
    }
    Ok(out)
}
