//! The caller's bytes, copied into the module's memory.

use js_sys::{ArrayBuffer, Reflect, Uint8Array};
use wasm_bindgen::prelude::*;

use crate::errors::{allocation_failed, invalid, resource_limit};

/// The most bytes that one Rust allocation can hold in a 32-bit address space.
pub(crate) const MAX_INPUT_BYTES: f64 = i32::MAX as f64;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = Uint8Array)]
    type ByteView;

    /// `new Uint8Array(buffer, offset, length)`, with numbers that have not
    /// been narrowed to 32 bits.
    #[wasm_bindgen(constructor, js_class = "Uint8Array", catch)]
    fn new(buffer: &JsValue, offset: f64, length: f64) -> Result<ByteView, JsValue>;

    #[wasm_bindgen(js_name = DataView)]
    type BufferProbe;

    /// `new DataView(buffer)`, which takes a buffer of any realm and throws on
    /// everything else.
    #[wasm_bindgen(constructor, js_class = "DataView", catch)]
    fn new(buffer: &JsValue) -> Result<BufferProbe, JsValue>;
}

/// Copy the bytes of a typed array, a `DataView`, an `ArrayBuffer` or a
/// `SharedArrayBuffer`, which a refusal calls `name`.
pub(crate) fn copy(name: &str, data: &JsValue) -> Result<Vec<u8>, JsValue> {
    let refused = || {
        invalid(&format!(
            "{name} must be a typed array, a DataView, an ArrayBuffer or a SharedArrayBuffer \
             that is not detached",
        ))
    };
    let number = |property: &str| -> Result<f64, JsValue> {
        Reflect::get(data, &JsValue::from_str(property))?
            .as_f64()
            .ok_or_else(refused)
    };
    let (buffer, offset) = if ArrayBuffer::is_view(data) {
        (
            Reflect::get(data, &JsValue::from_str("buffer"))?,
            number("byteOffset")?,
        )
    } else if BufferProbe::new(data).is_ok() {
        (data.clone(), 0.0)
    } else {
        return Err(refused());
    };
    let length = number("byteLength")?;
    if length > MAX_INPUT_BYTES {
        return Err(resource_limit(&format!(
            "{name} has {length} bytes and a WebAssembly module can hold {MAX_INPUT_BYTES}"
        )));
    }
    let view: Uint8Array = ByteView::new(&buffer, offset, length)
        .map_err(|_| refused())?
        .unchecked_into();
    let mut bytes = Vec::new();
    // The view's own length, now known to fit, sizes the copy.
    let length = view.length() as usize;
    bytes
        .try_reserve_exact(length)
        .map_err(|_| allocation_failed("the module has no memory for a copy of the input"))?;
    bytes.resize(length, 0);
    view.copy_to(&mut bytes);
    Ok(bytes)
}
