//! A JSON writer for `info --json` (RFC 8259).

use std::fmt;

/// A JSON value. Object members keep their order.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Json {
    Null,
    Bool(bool),
    /// Any integer of 64 bits.
    Number(i128),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(&'static str, Json)>),
}

impl Json {
    pub(crate) fn string(value: impl Into<String>) -> Self {
        Self::String(value.into())
    }

    /// A count or an index.
    pub(crate) fn count(value: usize) -> Self {
        Self::Number(i128::try_from(value).unwrap_or(i128::MAX))
    }

    pub(crate) fn list<T>(items: impl IntoIterator<Item = T>, json: impl FnMut(T) -> Self) -> Self {
        Self::Array(items.into_iter().map(json).collect())
    }

    pub(crate) fn or_null<T>(value: Option<T>, json: impl FnOnce(T) -> Self) -> Self {
        value.map_or(Self::Null, json)
    }

    fn write(&self, out: &mut fmt::Formatter<'_>, indent: usize) -> fmt::Result {
        match self {
            Self::Null => out.write_str("null"),
            Self::Bool(value) => write!(out, "{value}"),
            Self::Number(value) => write!(out, "{value}"),
            Self::String(value) => write_string(out, value),
            Self::Array(values) => write_sequence(out, indent, ['[', ']'], values, |out, value| {
                value.write(out, indent + 2)
            }),
            Self::Object(members) => {
                write_sequence(out, indent, ['{', '}'], members, |out, (name, value)| {
                    write_string(out, name)?;
                    out.write_str(": ")?;
                    value.write(out, indent + 2)
                })
            }
        }
    }
}

macro_rules! json_from_integer {
    ($($integer:ty),*) => {
        $(impl From<$integer> for Json {
            fn from(value: $integer) -> Self {
                Self::Number(i128::from(value))
            }
        })*
    };
}
json_from_integer!(u8, i8, u16, i16, u32, i32, u64);

impl From<bool> for Json {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<&str> for Json {
    fn from(value: &str) -> Self {
        Self::string(value)
    }
}

impl fmt::Display for Json {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.write(out, 0)
    }
}

fn write_sequence<T>(
    out: &mut fmt::Formatter<'_>,
    indent: usize,
    [open, close]: [char; 2],
    items: &[T],
    mut item: impl FnMut(&mut fmt::Formatter<'_>, &T) -> fmt::Result,
) -> fmt::Result {
    write!(out, "{open}")?;
    for (index, value) in items.iter().enumerate() {
        out.write_str(if index == 0 { "\n" } else { ",\n" })?;
        write!(out, "{:width$}", "", width = indent + 2)?;
        item(out, value)?;
    }
    if !items.is_empty() {
        write!(out, "\n{:indent$}", "")?;
    }
    write!(out, "{close}")
}

/// Control characters are escaped, those beyond ASCII too, so that a file's
/// text cannot drive the terminal it is printed on.
fn write_string(out: &mut fmt::Formatter<'_>, value: &str) -> fmt::Result {
    out.write_str("\"")?;
    for character in value.chars() {
        match character {
            '"' => out.write_str("\\\"")?,
            '\\' => out.write_str("\\\\")?,
            '\n' => out.write_str("\\n")?,
            // Every control character is in the basic multilingual plane.
            _ if character.is_control() => write!(out, "\\u{:04x}", u32::from(character))?,
            _ => write!(out, "{character}")?,
        }
    }
    out.write_str("\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_written_with_their_nesting() {
        let value = Json::Object(vec![
            ("none", Json::Null),
            ("yes", true.into()),
            ("small", i8::MIN.into()),
            ("large", u64::MAX.into()),
            ("empty", Json::Array(Vec::new())),
            ("nothing", Json::Object(Vec::new())),
            (
                "list",
                Json::Array(vec![1_u8.into(), Json::Object(vec![("a", "b".into())])]),
            ),
        ]);
        assert_eq!(
            value.to_string(),
            "{\n  \"none\": null,\n  \"yes\": true,\n  \"small\": -128,\n  \"large\": 18446744073709551615,\n  \"empty\": [],\n  \"nothing\": {},\n  \"list\": [\n    1,\n    {\n      \"a\": \"b\"\n    }\n  ]\n}"
        );
    }

    #[test]
    fn strings_escape_quotes_backslashes_and_every_control_character() {
        assert_eq!(
            Json::string("a\"b\\c\nd\u{0}\u{1b}\u{7f}\u{9b}é\u{1f600}").to_string(),
            "\"a\\\"b\\\\c\\nd\\u0000\\u001b\\u007f\\u009bé\u{1f600}\""
        );
    }
}
