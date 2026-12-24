//! The file of `--part2`: settings by name, each with its values.

use super::{
    Array, Collection, Decomposition, Extensions, Kernel, Offsets, Own, PointTransform, SPLITS,
    Table, all, bypass_start, decimal, on_or_off, signed,
};
use crate::arguments::{number, set};
use crate::encode::values::choice;
use emuella_j2k_core::{GeneralEncodeGamma, GeneralEncodeSplit};
use std::iter::Peekable;

/// The extensions that `text` asks for.
pub(super) fn read(text: &str) -> Result<Extensions, String> {
    let mut words = Words::new(text);
    let extensions = settings(&mut words);
    extensions.map_err(|error| match words.line {
        0 => error,
        line => format!("line {line}: {error}"),
    })
}

fn settings(words: &mut Words<'_>) -> Result<Extensions, String> {
    let mut extensions = Extensions::default();
    let mut component = None;
    while let Some(name) = words.next() {
        match name {
            "component" => {
                let value = number(words.value(name)?, name)?;
                if extensions.components.contains_key(&value) {
                    return Err(format!("{name} {value} is given twice"));
                }
                extensions.components.insert(value, Own::default());
                component = Some(value);
            }
            "bypass-start" => {
                let value = bypass_start(words.value(name)?, name)?;
                set(&mut extensions.bypass_start, name, value)?;
            }
            "dc-offsets" => {
                let kind = words.value(name)?;
                let value = words.values(name, |values| Offsets::new(kind, values, name))?;
                set(&mut extensions.dc_offsets, name, value)?;
            }
            "point-transform" => {
                let value = point_transform(words, name)?;
                set(&mut extensions.of(component).point_transform, name, value)?;
            }
            "deadzone" => {
                let value = words.values(name, |values| all(values, |item| signed(item, name)))?;
                set(&mut extensions.of(component).deadzone, name, value)?;
            }
            "trellis" => {
                let value = on_or_off(words.value(name)?, name)?;
                set(&mut extensions.of(component).trellis, name, value)?;
            }
            "splits" => {
                let value = decomposition(words, name)?;
                set(&mut extensions.of(component).decomposition, name, value)?;
            }
            "kernel" => {
                let value = kernel(words, name)?;
                set(&mut extensions.of(component).kernel, name, value)?;
            }
            "stage" => {
                let mut collections = Vec::new();
                while words.take("collection") {
                    collections.push(collection(words)?);
                }
                if collections.is_empty() {
                    return Err("a stage needs a collection after it".to_owned());
                }
                extensions.stages.push(collections);
            }
            _ => {
                return Err(format!(
                    "{name:?} is not a setting, or not one that can stand here"
                ));
            }
        }
    }
    Ok(extensions)
}

/// `none`, `sign-magnitude`, `gamma` with its five numbers and the bits, or
/// `table` with settings of its own.
fn point_transform(words: &mut Words<'_>, name: &str) -> Result<PointTransform, String> {
    let kind = words.value(name)?;
    match kind {
        "none" => Ok(PointTransform::None),
        "sign-magnitude" => Ok(PointTransform::SignMagnitude),
        "gamma" => {
            let mut parameters = [0; 5];
            for parameter in &mut parameters {
                *parameter = number(words.value(kind)?, kind)?;
            }
            let bits = number(words.value(kind)?, kind)?;
            Ok(PointTransform::Gamma(GeneralEncodeGamma::new(
                parameters, bits,
            )))
        }
        "table" => table(words).map(PointTransform::Table),
        _ => Err(format!(
            "{name}: {kind:?} is not one of none, sign-magnitude, gamma, table"
        )),
    }
}

fn table(words: &mut Words<'_>) -> Result<Table, String> {
    let (mut precision, mut coded_bits, mut coded_signed) = (None, None, None);
    let (mut range, mut values) = (None, None);
    while let Some(name) =
        words.any_of(&["precision", "coded-bits", "coded-signed", "range", "values"])
    {
        match name {
            "precision" => set(&mut precision, name, number(words.value(name)?, name)?)?,
            "coded-bits" => set(&mut coded_bits, name, number(words.value(name)?, name)?)?,
            "coded-signed" => set(&mut coded_signed, name, ())?,
            "range" => {
                let first = number(words.value(name)?, name)?;
                let last = number(words.value(name)?, name)?;
                set(&mut range, name, (first, last))?;
            }
            _ => {
                let all = words.values(name, |values| all(values, |item| number(item, name)))?;
                set(&mut values, name, all)?;
            }
        }
    }
    let needs = |name| format!("a table needs {name} after it");
    Ok(Table {
        precision: precision.ok_or_else(|| needs("precision"))?,
        values: values.ok_or_else(|| needs("values"))?,
        coded_bits: coded_bits.ok_or_else(|| needs("coded-bits"))?,
        coded_signed: coded_signed.is_some(),
        range,
    })
}

/// The splits, and then `depths` and `structure`.
fn decomposition(words: &mut Words<'_>, name: &str) -> Result<Decomposition, String> {
    let splits = words.splits(name)?;
    let (mut depths, mut structure) = (None, None);
    while let Some(name) = words.any_of(&["depths", "structure"]) {
        if name == "depths" {
            let value = words.values(name, |values| all(values, |item| number(item, name)))?;
            set(&mut depths, name, value)?;
        } else {
            set(&mut structure, name, words.splits(name)?)?;
        }
    }
    Ok(Decomposition {
        splits,
        depths: depths.unwrap_or_default(),
        structure: structure.unwrap_or_default(),
    })
}

/// `none`, or `reversible` or `irreversible` with settings of its own.
fn kernel(words: &mut Words<'_>, name: &str) -> Result<Kernel, String> {
    let kind = words.value(name)?;
    let (mut starts_odd, mut scale) = (None, None);
    match kind {
        "none" => Ok(Kernel::None),
        "reversible" => {
            let mut steps = Vec::new();
            while let Some(name) = words.any_of(&["starts-odd", "step"]) {
                if name == "starts-odd" {
                    set(&mut starts_odd, name, ())?;
                    continue;
                }
                let exponent = number(words.value(name)?, name)?;
                let residue = signed(words.value(name)?, name)?;
                let coefficients =
                    words.values(name, |values| all(values, |item| signed(item, name)))?;
                steps.push((exponent, residue, coefficients));
            }
            Ok(Kernel::Reversible {
                starts_odd: starts_odd.is_some(),
                steps,
            })
        }
        "irreversible" => {
            let mut steps = Vec::new();
            while let Some(name) = words.any_of(&["starts-odd", "scale", "step"]) {
                match name {
                    "starts-odd" => set(&mut starts_odd, name, ())?,
                    "scale" => set(&mut scale, name, decimal(words.value(name)?, name)?)?,
                    _ => steps.push(
                        words.values(name, |values| all(values, |item| decimal(item, name)))?,
                    ),
                }
            }
            Ok(Kernel::Irreversible {
                starts_odd: starts_odd.is_some(),
                scale: scale.ok_or("an irreversible kernel needs scale after it")?,
                steps,
            })
        }
        _ => Err(format!(
            "{name}: {kind:?} is not one of none, reversible, irreversible"
        )),
    }
}

fn collection(words: &mut Words<'_>) -> Result<Collection, String> {
    let (mut inputs, mut outputs, mut array, mut offsets) = (None, None, None, None);
    while let Some(name) = words.any_of(&["inputs", "outputs", "array", "offsets"]) {
        if let "inputs" | "outputs" = name {
            let value = words.values(name, |values| all(values, |item| number(item, name)))?;
            let slot = match name {
                "inputs" => &mut inputs,
                _ => &mut outputs,
            };
            set(slot, name, value)?;
        } else {
            let kind = words.value(name)?;
            let value = words.values(name, |values| Array::new(kind, values, name))?;
            let slot = match name {
                "array" => &mut array,
                _ => &mut offsets,
            };
            set(slot, name, value)?;
        }
    }
    let needs = |name| format!("a collection needs {name} after it");
    Ok(Collection {
        inputs: inputs.ok_or_else(|| needs("inputs"))?,
        outputs: outputs.ok_or_else(|| needs("outputs"))?,
        array,
        offsets,
    })
}

/// The words of a text, which blanks, commas and ends of lines part. What
/// follows `#` on a line is a comment.
struct Words<'a> {
    rest: Peekable<Box<dyn Iterator<Item = (usize, &'a str)> + 'a>>,
    /// The line of the last word taken, from 1.
    line: usize,
}

impl<'a> Words<'a> {
    fn new(text: &'a str) -> Self {
        let words = text.lines().enumerate().flat_map(|(index, line)| {
            let line = line.split('#').next().unwrap_or_default();
            let words = line.split(|each: char| each.is_whitespace() || each == ',');
            let words = words.filter(|word| !word.is_empty());
            words.map(move |word| (index + 1, word))
        });
        let words: Box<dyn Iterator<Item = _> + 'a> = Box::new(words);
        Self {
            rest: words.peekable(),
            line: 0,
        }
    }

    fn next(&mut self) -> Option<&'a str> {
        let (line, word) = self.rest.next()?;
        self.line = line;
        Some(word)
    }

    fn next_if(&mut self, wanted: impl Fn(&str) -> bool) -> Option<&'a str> {
        let (line, word) = self.rest.next_if(|(_, word)| wanted(word))?;
        self.line = line;
        Some(word)
    }

    /// Whether the next word is `name`, which it then takes.
    fn take(&mut self, name: &str) -> bool {
        self.next_if(|word| word == name).is_some()
    }

    /// The next word, if it is one of `names`.
    fn any_of(&mut self, names: &[&'static str]) -> Option<&'static str> {
        let word = self.next_if(|word| names.contains(&word))?;
        names.iter().copied().find(|name| *name == word)
    }

    /// The one value of the setting `name`.
    fn value(&mut self, name: &str) -> Result<&'a str, String> {
        self.next().ok_or_else(|| format!("{name} needs a value"))
    }

    /// What `read` makes of the numbers that follow, of which there must be
    /// one: words that no setting's name can be.
    fn values<T>(
        &mut self,
        name: &str,
        read: impl FnOnce(&mut dyn Iterator<Item = &'a str>) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut count = 0;
        let mut values = std::iter::from_fn(|| {
            let begins = |word: &str| !word.starts_with(|first: char| first.is_ascii_alphabetic());
            let word = self.next_if(begins)?;
            count += 1;
            Some(word)
        });
        let value = read(&mut values)?;
        if count == 0 {
            return Err(format!("{name} needs a number"));
        }
        Ok(value)
    }

    fn splits(&mut self, name: &str) -> Result<Vec<GeneralEncodeSplit>, String> {
        let mut splits = Vec::new();
        while let Some(word) = self.next_if(|word| SPLITS.iter().any(|(name, _)| *name == word)) {
            splits.push(choice(word, name, &SPLITS)?);
        }
        if splits.is_empty() {
            return Err(format!("{name} needs none, both, horizontal or vertical"));
        }
        Ok(splits)
    }
}
