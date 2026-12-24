//! Reading the caller's option objects, checked before anything is narrowed.
//!
//! An option that is `undefined` or `null` is absent. A name that this package
//! does not know is refused, since a misspelt option would otherwise be
//! ignored. A refusal names the option by its path, such as `region.width`.

use std::collections::TryReserveError;
use std::fmt::Display;

use js_sys::{Array, JsString, Number, Reflect};
use wasm_bindgen::prelude::*;

use crate::errors::{allocation_failed, invalid, invalid_quoting};

// These run the caller's code when they are given a proxy, so they must catch:
// an exception that crosses Rust frames leaves a decoder borrowed for ever.
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = Object, js_name = keys, catch)]
    fn own_names(object: &JsValue) -> Result<Array, JsValue>;

    #[wasm_bindgen(js_namespace = Array, js_name = isArray, catch)]
    fn is_array(value: &JsValue) -> Result<bool, JsValue>;
}

/// The path of a call's own options, which a refusal leaves out.
pub(crate) const OPTIONS: &str = "options";

/// The options of one object, or none.
pub(crate) struct Fields {
    path: String,
    object: Option<JsValue>,
}

impl Fields {
    pub(crate) fn read(path: &str, value: &JsValue, known: &[&[&str]]) -> Result<Self, JsValue> {
        let path = path.to_owned();
        if value.is_undefined() || value.is_null() {
            return Ok(Self { path, object: None });
        }
        if !value.is_object() || is_array(value)? {
            return Err(invalid(&format!("{path} must be an object")));
        }
        let keys = own_names(value)?;
        for index in 0..keys.length() {
            let key = keys.get(index);
            if !known
                .iter()
                .copied()
                .flatten()
                .any(|name| key == JsValue::from_str(name))
            {
                return Err(invalid_quoting(
                    &format!("{path} has an unknown name: "),
                    key.unchecked_ref::<JsString>(),
                ));
            }
        }
        Ok(Self {
            path,
            object: Some(value.clone()),
        })
    }

    /// Read an object that the caller must give.
    pub(crate) fn read_required(
        path: &str,
        value: &JsValue,
        known: &[&[&str]],
    ) -> Result<Self, JsValue> {
        let fields = Self::read(path, value, known)?;
        if fields.object.is_none() {
            return Err(invalid(&format!("{path} must be an object")));
        }
        Ok(fields)
    }

    /// The path of the option `name`.
    pub(crate) fn path(&self, name: &str) -> String {
        if self.path == OPTIONS {
            name.to_owned()
        } else {
            format!("{}.{name}", self.path)
        }
    }

    pub(crate) fn get(&self, name: &str) -> Result<Option<JsValue>, JsValue> {
        let Some(object) = &self.object else {
            return Ok(None);
        };
        let value = Reflect::get(object, &JsValue::from_str(name))?;
        Ok((!value.is_undefined() && !value.is_null()).then_some(value))
    }

    pub(crate) fn get_required(&self, name: &str) -> Result<JsValue, JsValue> {
        self.get(name)?
            .ok_or_else(|| invalid(&format!("{} is missing", self.path(name))))
    }

    pub(crate) fn object(&self, name: &str, known: &[&str]) -> Result<Option<Self>, JsValue> {
        self.get(name)?
            .map(|value| Self::read(&self.path(name), &value, &[known]))
            .transpose()
    }

    pub(crate) fn integer<T: TryFrom<u64>>(&self, name: &str) -> Result<Option<T>, JsValue> {
        self.get(name)?
            .map(|value| narrow(self.path(name), &value))
            .transpose()
    }

    /// An integer, or `None` for a `null`, which is an answer here. The option
    /// is absent only where it is `undefined`, and `default` then stands.
    pub(crate) fn integer_or_none<T: TryFrom<u64>>(
        &self,
        name: &str,
        default: Option<T>,
    ) -> Result<Option<T>, JsValue> {
        let Some(object) = &self.object else {
            return Ok(default);
        };
        let value = Reflect::get(object, &JsValue::from_str(name))?;
        if value.is_undefined() {
            Ok(default)
        } else if value.is_null() {
            Ok(None)
        } else {
            narrow(self.path(name), &value).map(Some)
        }
    }

    pub(crate) fn required<T: TryFrom<u64>>(&self, name: &str) -> Result<T, JsValue> {
        narrow(self.path(name), &self.get_required(name)?)
    }

    /// An integer with a sign.
    pub(crate) fn signed<T: TryFrom<i64>>(&self, name: &str) -> Result<Option<T>, JsValue> {
        self.get(name)?
            .map(|value| narrow_signed(self.path(name), &value))
            .transpose()
    }

    pub(crate) fn flag(&self, name: &str) -> Result<bool, JsValue> {
        self.flag_or(name, false)
    }

    pub(crate) fn flag_or(&self, name: &str, default: bool) -> Result<bool, JsValue> {
        self.get(name)?.map_or(Ok(default), |value| {
            value
                .as_bool()
                .ok_or_else(|| invalid(&format!("{} must be a boolean", self.path(name))))
        })
    }

    /// Two integers of an object, such as a width and a height.
    pub(crate) fn pair<T: TryFrom<u64>>(
        &self,
        name: &str,
        [first, second]: [&str; 2],
    ) -> Result<Option<(T, T)>, JsValue> {
        self.object(name, &[first, second])?
            .map(|pair| Ok((pair.required(first)?, pair.required(second)?)))
            .transpose()
    }

    pub(crate) fn choice<T: Clone>(
        &self,
        name: &str,
        choices: &[(&str, T)],
        default: T,
    ) -> Result<T, JsValue> {
        self.get(name)?.map_or(Ok(default), |value| {
            choose(self.path(name), &value, choices)
        })
    }

    pub(crate) fn required_choice<T: Clone>(
        &self,
        name: &str,
        choices: &[(&str, T)],
    ) -> Result<T, JsValue> {
        choose(self.path(name), &self.get_required(name)?, choices)
    }

    /// The items of an array, each read with its path.
    pub(crate) fn list<T>(
        &self,
        name: &str,
        most: u32,
        read: impl FnMut(&dyn Display, &JsValue) -> Result<T, JsValue>,
    ) -> Result<Option<Vec<T>>, JsValue> {
        self.get(name)?
            .map(|value| list(&self.path(name), &value, most, read))
            .transpose()
    }
}

/// The items of an array of at most `most`, each read with its path.
pub(crate) fn list<T>(
    path: &dyn Display,
    value: &JsValue,
    most: u32,
    mut read: impl FnMut(&dyn Display, &JsValue) -> Result<T, JsValue>,
) -> Result<Vec<T>, JsValue> {
    if !is_array(value)? {
        return Err(invalid(&format!("{path} must be an array")));
    }
    let length: u32 = narrow(
        format_args!("{path}.length"),
        &Reflect::get(value, &JsValue::from_str("length"))?,
    )?;
    if length > most {
        return Err(invalid(&format!("{path} must have at most {most} entries")));
    }
    // Room is made as items are read: a proxy can say any length.
    let mut items = Vec::new();
    for index in 0..length {
        let item = Reflect::get_u32(value, index)?;
        let item = read(&format_args!("{path}[{index}]"), &item)?;
        items.try_reserve(1).map_err(no_memory)?;
        items.push(item);
    }
    Ok(items)
}

pub(crate) fn is_list(value: &JsValue) -> Result<bool, JsValue> {
    is_array(value)
}

/// Make room for `count` items of the caller's, or refuse.
pub(crate) fn reserve<T>(items: &mut Vec<T>, count: usize) -> Result<(), JsValue> {
    items.try_reserve_exact(count).map_err(no_memory)
}

/// The `items` in a list of their own, or a refusal when there is no room for it.
pub(crate) fn listed<T>(
    items: impl ExactSizeIterator<Item = Result<T, JsValue>>,
) -> Result<Vec<T>, JsValue> {
    let mut list = Vec::new();
    reserve(&mut list, items.len())?;
    for item in items {
        list.push(item?);
    }
    Ok(list)
}

fn no_memory(_: TryReserveError) -> JsValue {
    allocation_failed("the module has no memory for a copy of the options")
}

/// Match a string without copying it into the module's memory.
pub(crate) fn choose<T: Clone>(
    path: impl Display,
    value: &JsValue,
    choices: &[(&str, T)],
) -> Result<T, JsValue> {
    choices
        .iter()
        .find(|(choice, _)| *value == JsValue::from_str(choice))
        .map(|(_, chosen)| chosen.clone())
        .ok_or_else(|| {
            let names: Vec<_> = choices
                .iter()
                .map(|(choice, _)| format!("'{choice}'"))
                .collect();
            invalid(&format!("{path} must be one of {}", names.join(", ")))
        })
}

/// Take a number or a `BigInt` that holds exactly a non-negative integer of
/// type `T`. Nothing is rounded, wrapped or cut.
pub(crate) fn narrow<T: TryFrom<u64>>(path: impl Display, value: &JsValue) -> Result<T, JsValue> {
    let refused = || {
        let bits = 8 * size_of::<T>();
        invalid(&format!(
            "{path} must be an integer from 0 to 2^{bits} - 1, as a safe integer number or a BigInt"
        ))
    };
    let integer = if value.is_bigint() {
        u64::try_from(value.clone()).map_err(|_| refused())?
    } else {
        safe_integer(value)
            .and_then(|number| u64::try_from(number).ok())
            .ok_or_else(refused)?
    };
    T::try_from(integer).map_err(|_| refused())
}

/// The same for a type `T` with a sign.
pub(crate) fn narrow_signed<T: TryFrom<i64>>(
    path: impl Display,
    value: &JsValue,
) -> Result<T, JsValue> {
    let refused = || {
        let bits = 8 * size_of::<T>() - 1;
        invalid(&format!(
            "{path} must be an integer from -2^{bits} to 2^{bits} - 1, as a safe integer number \
             or a BigInt"
        ))
    };
    let integer = if value.is_bigint() {
        i64::try_from(value.clone()).map_err(|_| refused())?
    } else {
        safe_integer(value).ok_or_else(refused)?
    };
    T::try_from(integer).map_err(|_| refused())
}

/// Take a number, a fraction or not. One without an end, or none at all, is for
/// the facade to refuse by the parameter's name.
pub(crate) fn real(path: impl Display, value: &JsValue) -> Result<f64, JsValue> {
    value
        .as_f64()
        .ok_or_else(|| invalid(&format!("{path} must be a number")))
}

fn safe_integer(value: &JsValue) -> Option<i64> {
    // A safe integer lies within 2^53 of zero, so the conversion is exact.
    Number::is_safe_integer(value)
        .then(|| value.as_f64().map(|number| number as i64))
        .flatten()
}
