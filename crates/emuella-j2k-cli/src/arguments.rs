//! Command lines of the commands for people and scripts.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::PathBuf;
use std::str::FromStr;

/// One argument, in the order of the command line.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Argument {
    /// `--name`, or `--name=value`, whose value [`Arguments::value`] takes.
    Option(String),
    /// A path.
    Positional(PathBuf),
}

/// The arguments after a command's name.
///
/// An option's value is the next argument, or follows `=`. `--` ends the
/// options, and a lone `-` is a path.
pub(crate) struct Arguments {
    remaining: VecDeque<OsString>,
    /// The value that `=` attached to the option last returned.
    attached: Option<(String, String)>,
    options_ended: bool,
}

impl Arguments {
    pub(crate) fn new(arguments: Vec<OsString>) -> Self {
        Self {
            remaining: arguments.into(),
            attached: None,
            options_ended: false,
        }
    }

    pub(crate) fn next(&mut self) -> Result<Option<Argument>, String> {
        if let Some((name, _)) = &self.attached {
            return Err(format!("{name} takes no value"));
        }
        let Some(argument) = self.remaining.pop_front() else {
            return Ok(None);
        };
        if self.options_ended {
            return Ok(Some(Argument::Positional(argument.into())));
        }
        if argument == "--" {
            self.options_ended = true;
            return self.next();
        }
        let is_option = argument.as_encoded_bytes().starts_with(b"-") && argument != "-";
        if !is_option {
            return Ok(Some(Argument::Positional(argument.into())));
        }
        let option = argument
            .into_string()
            .map_err(|_| "options must be valid UTF-8".to_owned())?;
        Ok(Some(Argument::Option(match option.split_once('=') {
            Some((name, value)) => {
                self.attached = Some((name.to_owned(), value.to_owned()));
                name.to_owned()
            }
            None => option,
        })))
    }

    /// The value of the option `name`, which [`Self::next`] just returned.
    pub(crate) fn value(&mut self, name: &str) -> Result<String, String> {
        if let Some((_, value)) = self.attached.take() {
            return Ok(value);
        }
        self.remaining
            .pop_front()
            .ok_or_else(|| format!("{name} needs a value"))?
            .into_string()
            .map_err(|_| format!("the value of {name} must be valid UTF-8"))
    }

    /// As [`Self::value`], for a path, which need not be UTF-8 on its own.
    pub(crate) fn path(&mut self, name: &str) -> Result<PathBuf, String> {
        if let Some((_, value)) = self.attached.take() {
            return Ok(value.into());
        }
        let value = self.remaining.pop_front();
        value
            .map(PathBuf::from)
            .ok_or_else(|| format!("{name} needs a value"))
    }

    pub(crate) fn number<T: FromStr>(&mut self, name: &str) -> Result<T, String> {
        let value = self.value(name)?;
        number(&value, name)
    }

    /// Exactly `N` numbers separated by commas.
    pub(crate) fn numbers<const N: usize>(&mut self, name: &str) -> Result<[u32; N], String> {
        self.list(name)?
            .try_into()
            .map_err(|_| format!("{name} takes {N} numbers separated by commas"))
    }

    /// Numbers separated by commas.
    pub(crate) fn list<T: FromStr>(&mut self, name: &str) -> Result<Vec<T>, String> {
        let value = self.value(name)?;
        value.split(',').map(|item| number(item, name)).collect()
    }
}

/// Decimal digits alone, without the sign that Rust would accept.
pub(crate) fn number<T: FromStr>(value: &str, name: &str) -> Result<T, String> {
    if value.bytes().all(|byte| byte.is_ascii_digit())
        && let Ok(number) = value.parse()
    {
        return Ok(number);
    }
    Err(format!(
        "{name}: {value:?} is not a whole number in its range"
    ))
}

/// Store an option's value, once.
pub(crate) fn set<T>(slot: &mut Option<T>, name: &str, value: T) -> Result<(), String> {
    if slot.replace(value).is_some() {
        return Err(format!("{name} is given twice"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arguments(values: &[&str]) -> Arguments {
        Arguments::new(values.iter().map(OsString::from).collect())
    }

    #[test]
    fn options_paths_and_values_are_told_apart() {
        let mut line = arguments(&["a", "--n", "5", "--m=1,2", "-", "--", "--b"]);
        assert_eq!(line.next(), Ok(Some(Argument::Positional("a".into()))));
        assert_eq!(line.next(), Ok(Some(Argument::Option("--n".into()))));
        assert_eq!(line.number("--n"), Ok(5_u8));
        assert_eq!(line.next(), Ok(Some(Argument::Option("--m".into()))));
        assert_eq!(line.numbers("--m"), Ok([1, 2]));
        assert_eq!(line.next(), Ok(Some(Argument::Positional("-".into()))));
        assert_eq!(line.next(), Ok(Some(Argument::Positional("--b".into()))));
        assert_eq!(line.next(), Ok(None));
    }

    #[test]
    fn bad_values_name_their_option() {
        for value in ["", "-1", "+1", "256", "1 ", "0x1", "a"] {
            let error = arguments(&[value]).number::<u8>("--n").unwrap_err();
            assert!(error.starts_with("--n: "), "{error}");
        }
        assert_eq!(
            arguments(&["1,2,3"]).numbers::<4>("--region"),
            Err("--region takes 4 numbers separated by commas".to_owned())
        );
        assert_eq!(
            arguments(&[]).value("--n"),
            Err("--n needs a value".to_owned())
        );
        let mut flag = arguments(&["--force=yes", "a"]);
        assert_eq!(flag.next(), Ok(Some(Argument::Option("--force".into()))));
        assert_eq!(flag.next(), Err("--force takes no value".to_owned()));
        let mut slot = None;
        assert_eq!(set(&mut slot, "--n", 1), Ok(()));
        assert_eq!(
            set(&mut slot, "--n", 1),
            Err("--n is given twice".to_owned())
        );
    }
}
