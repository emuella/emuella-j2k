//! Request options: a JavaScript object, checked before anything is narrowed.
//!
//! The names are the Python binding's in camel case, and the values and
//! defaults are the same. An option that is `undefined` or `null` is absent. A
//! name that this module does not know is refused, since a misspelt option
//! would otherwise be ignored. The facade checks bounds, indices and
//! combinations itself.

use emuella_j2k::{
    ComponentDomain, ComponentLayout, ComponentSelection, DecodeLimits, DecodeMode, DecodeOptions,
    IccRenderingIntent, PartialDecodeOptions, Region, ResolutionLevel, TileSelection,
};
use js_sys::{Array, JsString, Number, Reflect};
use wasm_bindgen::prelude::*;

use crate::errors::{invalid, invalid_quoting, resource_limit};

// These run the caller's code when they are given a proxy, so they must catch:
// an exception that crosses Rust frames leaves a decoder borrowed for ever.
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = Object, js_name = keys, catch)]
    fn own_names(object: &JsValue) -> Result<Array, JsValue>;

    #[wasm_bindgen(js_namespace = Array, js_name = isArray, catch)]
    fn is_array(value: &JsValue) -> Result<bool, JsValue>;
}

/// The default for `maxOutputSamples`. The facade's own default allows
/// intermediate storage that a 32-bit address space may not have.
pub(crate) const DEFAULT_MAX_OUTPUT_SAMPLES: u64 = 128 * 1024 * 1024;

/// The most components that a codestream can have.
const MAX_COMPONENTS: u32 = 16_384;

const ICC_NAMES: [&str; 2] = ["anyIccProfile", "iccBlackPointCompensation"];
const REQUEST_NAMES: [&str; 7] = [
    "region",
    "tile",
    "reduce",
    "components",
    "maxQualityLayers",
    "componentDomain",
    "maxOutputSamples",
];

/// A request, as the facade operation that answers it.
pub(crate) enum Request {
    Components(PartialDecodeOptions),
    Rendered(DecodeOptions),
    RenderedPartial(PartialDecodeOptions),
}

impl Request {
    /// Read the options of `describe` and `decode`.
    pub(crate) fn read(options: &JsValue) -> Result<Self, JsValue> {
        let fields = Fields::read("options", options, &[&["mode"], &REQUEST_NAMES, &ICC_NAMES])?;
        let mode = fields.choice("mode", &[("components", false), ("rendered", true)], false)?;
        let partial = partial(&fields)?;
        let icc = icc(&fields)?;
        if mode {
            rendered(partial, &icc)
        } else {
            Ok(Self::Components(partial))
        }
    }

    /// Read the options of `decodeRgba`, which always renders.
    pub(crate) fn read_rendered(options: &JsValue) -> Result<Self, JsValue> {
        let fields = Fields::read("options", options, &[&REQUEST_NAMES, &ICC_NAMES])?;
        rendered(partial(&fields)?, &icc(&fields)?)
    }
}

/// Read the options of `renderedShape`.
pub(crate) fn shape_options(options: &JsValue) -> Result<DecodeOptions, JsValue> {
    icc(&Fields::read("options", options, &[&ICC_NAMES])?)
}

/// Choose the facade's rendering for the whole image or for a part of it.
fn rendered(partial: PartialDecodeOptions, icc: &DecodeOptions) -> Result<Request, JsValue> {
    let whole = partial.region.is_none()
        && partial.tile.is_none()
        && partial.resolution == ResolutionLevel::Full;
    if !whole {
        return Ok(Request::RenderedPartial(
            partial
                .with_any_icc_profile(icc.any_icc_profile)
                .with_icc_black_point_compensation(icc.icc_black_point_compensation),
        ));
    }
    if partial.component_domain != ComponentDomain::Image {
        return Err(invalid(
            "a whole-image rendered request uses the image component domain",
        ));
    }
    Ok(Request::Rendered(
        icc.clone()
            .with_mode(DecodeMode::Rendered)
            .with_requested_components(partial.components)
            .with_max_quality_layers(partial.max_quality_layers)
            .with_target_layout(ComponentLayout::Planar)
            .with_limits(partial.limits),
    ))
}

fn partial(fields: &Fields<'_>) -> Result<PartialDecodeOptions, JsValue> {
    let region = fields.object("region", &["x", "y", "width", "height"])?;
    let region = region
        .map(|region| {
            Ok::<_, JsValue>(Region {
                x: region.required("x")?,
                y: region.required("y")?,
                width: region.required("width")?,
                height: region.required("height")?,
            })
        })
        .transpose()?;
    let tile = fields.object("tile", &["tileX", "tileY"])?;
    let tile = tile
        .map(|tile| {
            Ok::<_, JsValue>(TileSelection {
                tile_x: tile.required("tileX")?,
                tile_y: tile.required("tileY")?,
            })
        })
        .transpose()?;
    let reduce: u8 = fields.integer("reduce")?.unwrap_or(0);
    // One thread: a module of this package cannot start another.
    let limits = DecodeLimits::default()
        .with_max_threads(1)
        .with_max_output_samples(
            fields
                .integer("maxOutputSamples")?
                .unwrap_or(DEFAULT_MAX_OUTPUT_SAMPLES),
        );
    Ok(PartialDecodeOptions::default()
        .with_region(region)
        .with_tile(tile)
        .with_resolution(match reduce {
            0 => ResolutionLevel::Full,
            discard_levels => ResolutionLevel::Reduced { discard_levels },
        })
        .with_components(components(fields)?)
        .with_max_quality_layers(fields.integer("maxQualityLayers")?)
        .with_component_domain(fields.choice(
            "componentDomain",
            &[
                ("image", ComponentDomain::Image),
                ("codestream", ComponentDomain::Codestream),
            ],
            ComponentDomain::Image,
        )?)
        .with_limits(limits))
}

fn components(fields: &Fields<'_>) -> Result<ComponentSelection, JsValue> {
    let Some(value) = fields.get("components")? else {
        return Ok(ComponentSelection::All);
    };
    if !is_array(&value)? {
        return Err(invalid("components must be an array"));
    }
    let length: u32 = narrow(
        "components.length",
        &Reflect::get(&value, &JsValue::from_str("length"))?,
    )?;
    if length > MAX_COMPONENTS {
        return Err(invalid(&format!(
            "components must have at most {MAX_COMPONENTS} entries"
        )));
    }
    let mut indices = Vec::new();
    indices
        .try_reserve_exact(length as usize)
        .map_err(|_| resource_limit("the module has no memory for the component list"))?;
    for index in 0..length {
        indices.push(narrow("components[]", &Reflect::get_u32(&value, index)?)?);
    }
    Ok(ComponentSelection::Indices(indices))
}

fn icc(fields: &Fields<'_>) -> Result<DecodeOptions, JsValue> {
    let intent = fields.choice(
        "anyIccProfile",
        &[
            ("perceptual", Some(IccRenderingIntent::Perceptual)),
            (
                "media_relative_colorimetric",
                Some(IccRenderingIntent::MediaRelativeColorimetric),
            ),
            ("saturation", Some(IccRenderingIntent::Saturation)),
            (
                "icc_absolute_colorimetric",
                Some(IccRenderingIntent::IccAbsoluteColorimetric),
            ),
        ],
        None,
    )?;
    let compensation = match fields.get("iccBlackPointCompensation")? {
        None => false,
        Some(value) => value
            .as_bool()
            .ok_or_else(|| invalid("iccBlackPointCompensation must be a boolean"))?,
    };
    Ok(DecodeOptions::default()
        .with_any_icc_profile(intent)
        .with_icc_black_point_compensation(compensation))
}

/// The options of one object, or none.
struct Fields<'name> {
    path: &'name str,
    object: Option<JsValue>,
}

impl<'name> Fields<'name> {
    fn read(path: &'name str, value: &JsValue, known: &[&[&str]]) -> Result<Self, JsValue> {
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

    fn get(&self, name: &str) -> Result<Option<JsValue>, JsValue> {
        let Some(object) = &self.object else {
            return Ok(None);
        };
        let value = Reflect::get(object, &JsValue::from_str(name))?;
        Ok((!value.is_undefined() && !value.is_null()).then_some(value))
    }

    fn object(&self, name: &'name str, known: &[&str]) -> Result<Option<Fields<'name>>, JsValue> {
        self.get(name)?
            .map(|value| Fields::read(name, &value, &[known]))
            .transpose()
    }

    fn integer<T: TryFrom<u64>>(&self, name: &str) -> Result<Option<T>, JsValue> {
        self.get(name)?
            .map(|value| narrow(name, &value))
            .transpose()
    }

    fn required(&self, name: &str) -> Result<u32, JsValue> {
        let path = format!("{}.{name}", self.path);
        let value = self
            .get(name)?
            .ok_or_else(|| invalid(&format!("{path} is missing")))?;
        narrow(&path, &value)
    }

    /// Match a string without copying it into the module's memory.
    fn choice<T: Clone>(
        &self,
        name: &str,
        choices: &[(&str, T)],
        default: T,
    ) -> Result<T, JsValue> {
        let Some(value) = self.get(name)? else {
            return Ok(default);
        };
        choices
            .iter()
            .find(|(choice, _)| value == JsValue::from_str(choice))
            .map(|(_, chosen)| chosen.clone())
            .ok_or_else(|| {
                let names: Vec<_> = choices
                    .iter()
                    .map(|(choice, _)| format!("'{choice}'"))
                    .collect();
                invalid(&format!("{name} must be one of {}", names.join(", ")))
            })
    }
}

/// Take a number or a `BigInt` that holds exactly a non-negative integer of
/// type `T`. Nothing is rounded, wrapped or cut.
fn narrow<T: TryFrom<u64>>(name: &str, value: &JsValue) -> Result<T, JsValue> {
    let refused = || {
        let bits = 8 * size_of::<T>();
        invalid(&format!(
            "{name} must be an integer from 0 to 2^{bits} - 1, as a safe integer number or a BigInt"
        ))
    };
    let integer = if value.is_bigint() {
        u64::try_from(value.clone()).map_err(|_| refused())?
    } else if Number::is_safe_integer(value) {
        match value.as_f64() {
            // A safe integer is below 2^53, so the conversion is exact.
            Some(number) if number >= 0.0 => number as u64,
            _ => return Err(refused()),
        }
    } else {
        return Err(refused());
    };
    T::try_from(integer).map_err(|_| refused())
}
