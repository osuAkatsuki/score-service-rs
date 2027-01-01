use serde::de::{Error, Unexpected};
use serde::{Deserialize, Deserializer};
use std::fmt::Display;

pub fn format_bool(value: bool) -> &'static str {
    match value {
        true => "True",
        false => "False",
    }
}

/// The osu! client sends booleans in query strings as `0` and `1`
pub fn deserialize_bool<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    let value = String::deserialize(deserializer)?;
    match value.as_str() {
        "1" | "true" | "True" => Ok(true),
        "0" | "false" | "False" => Ok(false),
        other => Err(D::Error::invalid_value(
            Unexpected::Str(other),
            &"a boolean",
        )),
    }
}

/// A total score as osu!'s formats hold it: 32-bit, so a higher one becomes the highest they can hold.
pub fn format_total_score(score: i64) -> i32 {
    score.clamp(i32::MIN.into(), i32::MAX.into()) as i32
}

/// Lists of the osu! client have one item per line
pub fn join_lines<T: Display>(items: &[T]) -> String {
    items
        .iter()
        .map(|item| item.to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Leaves out what separates the fields and lines of an answer to the client, which names can contain
pub fn without_separators(name: &str) -> String {
    name.replace(['|', '\r', '\n'], "")
}
