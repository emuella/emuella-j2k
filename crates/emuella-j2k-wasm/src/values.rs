//! Values that the descriptions of JP2, JPH and JPX files have in common.

use std::fmt::Display;

use emuella_j2k::GridResolution;
use js_sys::JsString;
use wasm_bindgen::prelude::*;

use crate::errors::{allocation_failed, invalid};
use crate::fields::{Fields, narrow_signed, reserve};
use crate::input;

pub(crate) fn bytes(fields: &Fields, name: &str) -> Result<Vec<u8>, JsValue> {
    input::copy(&fields.path(name), &fields.get_required(name)?)
}

/// A precision and a sign.
pub(crate) fn format(path: &dyn Display, value: &JsValue) -> Result<(u8, bool), JsValue> {
    let format = Fields::read_required(&path.to_string(), value, &[&["precision", "signed"]])?;
    Ok((format.required("precision")?, format.flag("signed")?))
}

pub(crate) fn uuid(path: &str, value: &JsValue) -> Result<[u8; 16], JsValue> {
    input::copy(path, value)?
        .as_slice()
        .try_into()
        .map_err(|_| invalid(&format!("{path} must have 16 bytes")))
}

/// A string as UTF-8, whose storage may be refused.
pub(crate) fn text(fields: &Fields, name: &str) -> Result<String, JsValue> {
    let value = fields.get_required(name)?;
    let path = fields.path(name);
    if !value.is_string() {
        return Err(invalid(&format!("{path} must be a string")));
    }
    let value = value.unchecked_ref::<JsString>();
    let mut units = Vec::new();
    reserve(&mut units, value.length() as usize)?;
    units.extend((0..value.length()).map(|index| value.char_code_at(index) as u16));
    let mut text = String::new();
    // A UTF-16 code unit takes at most three bytes of UTF-8.
    text.try_reserve_exact(units.len().saturating_mul(3))
        .map_err(|_| allocation_failed("the module has no memory for a copy of the options"))?;
    for character in char::decode_utf16(units) {
        text.push(character.map_err(|_| invalid(&format!("{path} has half of a surrogate pair")))?);
    }
    Ok(text)
}

/// Read a grid resolution, as `Decoder.info` gives it.
pub(crate) fn resolution(fields: &Fields, name: &str) -> Result<Option<GridResolution>, JsValue> {
    let Some(grid) = fields.object(
        name,
        &[
            "verticalNumerator",
            "verticalDenominator",
            "verticalExponent",
            "horizontalNumerator",
            "horizontalDenominator",
            "horizontalExponent",
        ],
    )?
    else {
        return Ok(None);
    };
    let exponent = |name: &str| narrow_signed(grid.path(name), &grid.get_required(name)?);
    Ok(Some(GridResolution::new(
        (
            grid.required("verticalNumerator")?,
            grid.required("verticalDenominator")?,
            exponent("verticalExponent")?,
        ),
        (
            grid.required("horizontalNumerator")?,
            grid.required("horizontalDenominator")?,
            exponent("horizontalExponent")?,
        ),
    )))
}
