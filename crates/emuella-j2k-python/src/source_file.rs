//! Decoding for Python of a JP2 or JPH file that is read as requests need it.
//!
//! Every operation calls the facade's `SourceFileDecoder` over the reads of
//! [`crate::source`]. It adds no codec behaviour.

use emuella_j2k_core::{SourceFileDecoder as CodecDecoder, SourceFileLimits};
use pyo3::prelude::*;
use pyo3::types::PyDict;

use crate::encode::CancelFlag;
use crate::general::{
    DecodedImage, Request, description, metadata_dict, partial_options, rendered_options, request,
    shape_dict, undescribed,
};
use crate::metadata::box_limits;
use crate::source::{Source, index_limits};

/// Register the class on the module.
pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<SourceFileDecoder>()
}

/// A decoder over one JP2 or JPH file that it does not hold in memory.
///
/// `source` is a path, or a binary file object with `seek`, `tell` and `read`,
/// and is used as `SourceDecoder` uses its source. Opening reads the boxes that
/// describe the image and the headers of the codestream; each request then
/// reads the packets of the tiles that it needs. Requests take the arguments of
/// `Decoder` and answer as it does.
#[pyclass(frozen, module = "emuella_j2k")]
struct SourceFileDecoder {
    decoder: CodecDecoder<Source>,
    source: Source,
}

#[pymethods]
impl SourceFileDecoder {
    /// The limits bound what opening keeps: the number of the file's boxes, of
    /// those in its JP2 Header box and of its compatible brands together, the
    /// bytes of the boxes that are read, and the bytes and number of the
    /// codestream's marker segments and the number of its tile-parts.
    #[new]
    #[pyo3(signature = (source, *, max_boxes=None, max_bytes=None, max_header_bytes=None,
        max_markers=None, max_tile_parts=None))]
    fn new(
        py: Python<'_>,
        source: &Bound<'_, PyAny>,
        max_boxes: Option<usize>,
        max_bytes: Option<u64>,
        max_header_bytes: Option<usize>,
        max_markers: Option<usize>,
        max_tile_parts: Option<usize>,
    ) -> PyResult<Self> {
        let limits = SourceFileLimits::default()
            .with_boxes(box_limits(max_boxes, max_bytes))
            .with_codestream(index_limits(max_header_bytes, max_markers, max_tile_parts));
        let source = Source::open(source)?;
        let _request = source.request();
        let decoder = py
            .detach(|| CodecDecoder::open_with_limits(source.clone(), limits))
            .map_err(|error| source.error(py, error))?;
        Ok(Self { decoder, source })
    }

    /// What `Decoder.info` says of the file, as a new dictionary.
    #[getter]
    fn info<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        metadata_dict(py, self.decoder.metadata())
    }

    /// The whole-image rendered output shape, without reading the source.
    #[pyo3(signature = (*, any_icc_profile=None, icc_black_point_compensation=false))]
    fn rendered_shape<'py>(
        &self,
        py: Python<'py>,
        any_icc_profile: Option<&str>,
        icc_black_point_compensation: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        let options = rendered_options(any_icc_profile, icc_black_point_compensation)?;
        let shape = py
            .detach(|| self.decoder.rendered_shape(&options))
            .map_err(|error| self.source.error(py, error))?;
        shape_dict(py, &shape)
    }

    /// Describe the channels of `decode(mode="rendered", ...)` in output
    /// order without reading the source. See `Decoder.describe_rendered`.
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (*, region=None, tile=None, reduce=0, components=None,
        max_quality_layers=None, component_domain="image", max_threads=None,
        max_output_samples=None, any_icc_profile=None, icc_black_point_compensation=false))]
    fn describe_rendered<'py>(
        &self,
        py: Python<'py>,
        region: Option<(u32, u32, u32, u32)>,
        tile: Option<(u32, u32)>,
        reduce: u8,
        components: Option<Vec<u16>>,
        max_quality_layers: Option<u16>,
        component_domain: &str,
        max_threads: Option<usize>,
        max_output_samples: Option<u64>,
        any_icc_profile: Option<&str>,
        icc_black_point_compensation: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        let request = request(
            "rendered",
            partial_options(
                region,
                tile,
                reduce,
                components,
                max_quality_layers,
                component_domain,
                max_threads,
                max_output_samples,
            )?,
            rendered_options(any_icc_profile, icc_black_point_compensation)?,
        )?;
        let rendered = py
            .detach(|| match &request {
                Request::Rendered(options) => self.decoder.rendered_description(options),
                Request::RenderedPartial(options) => {
                    self.decoder.rendered_partial_description(options)
                }
                Request::Components(_) => unreachable!("rendered mode requested"),
            })
            .map_err(|error| self.source.error(py, error))?;
        description(py, &rendered.image, &rendered.channels)
    }

    /// Describe the image and components that a component-mode `decode` with
    /// the same arguments returns, without reading the source. A rendered
    /// request raises what `Decoder.describe` raises for it.
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (*, mode="components", region=None, tile=None, reduce=0, components=None,
        max_quality_layers=None, component_domain="image", max_threads=None,
        max_output_samples=None, any_icc_profile=None, icc_black_point_compensation=false))]
    fn describe<'py>(
        &self,
        py: Python<'py>,
        mode: &str,
        region: Option<(u32, u32, u32, u32)>,
        tile: Option<(u32, u32)>,
        reduce: u8,
        components: Option<Vec<u16>>,
        max_quality_layers: Option<u16>,
        component_domain: &str,
        max_threads: Option<usize>,
        max_output_samples: Option<u64>,
        any_icc_profile: Option<&str>,
        icc_black_point_compensation: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        let request = request(
            mode,
            partial_options(
                region,
                tile,
                reduce,
                components,
                max_quality_layers,
                component_domain,
                max_threads,
                max_output_samples,
            )?,
            rendered_options(any_icc_profile, icc_black_point_compensation)?,
        )?;
        let described = py.detach(|| match &request {
            Request::Components(options) => Ok(Some((
                self.decoder.partial_info(options)?,
                self.decoder.partial_component_info(options)?,
            ))),
            Request::Rendered(options) => self.decoder.rendered_shape(options).map(|_| None),
            Request::RenderedPartial(options) => {
                self.decoder.rendered_partial_info(options).map(|_| None)
            }
        });
        match described.map_err(|error| self.source.error(py, error))? {
            Some((image, components)) => description(py, &image, &components),
            None => Err(undescribed(py)),
        }
    }

    /// Decode one request into a `DecodedImage` whose planes are numpy arrays.
    /// `cancel` is a `CancelFlag`.
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (*, mode="components", region=None, tile=None, reduce=0, components=None,
        max_quality_layers=None, component_domain="image", max_threads=None,
        max_output_samples=None, any_icc_profile=None, icc_black_point_compensation=false,
        cancel=None))]
    fn decode(
        &self,
        py: Python<'_>,
        mode: &str,
        region: Option<(u32, u32, u32, u32)>,
        tile: Option<(u32, u32)>,
        reduce: u8,
        components: Option<Vec<u16>>,
        max_quality_layers: Option<u16>,
        component_domain: &str,
        max_threads: Option<usize>,
        max_output_samples: Option<u64>,
        any_icc_profile: Option<&str>,
        icc_black_point_compensation: bool,
        cancel: Option<Bound<'_, CancelFlag>>,
    ) -> PyResult<DecodedImage> {
        self.source.check_caller()?;
        let request = request(
            mode,
            partial_options(
                region,
                tile,
                reduce,
                components,
                max_quality_layers,
                component_domain,
                max_threads,
                max_output_samples,
            )?,
            rendered_options(any_icc_profile, icc_black_point_compensation)?,
        )?;
        let stop = cancel.as_ref().map(|cancel| &cancel.get().stop);
        let decoder = &self.decoder;
        let _request = self.source.request();
        let image = py
            .detach(|| match (&request, stop) {
                (Request::Components(options), None) => decoder.decode_partial(options),
                (Request::Components(options), Some(stop)) => {
                    decoder.decode_partial_with_stop(options, stop)
                }
                (Request::Rendered(options), None) => decoder.decode_rendered(options),
                (Request::Rendered(options), Some(stop)) => {
                    decoder.decode_rendered_with_stop(options, stop)
                }
                (Request::RenderedPartial(options), None) => {
                    decoder.decode_rendered_partial(options)
                }
                (Request::RenderedPartial(options), Some(stop)) => {
                    decoder.decode_rendered_partial_with_stop(options, stop)
                }
            })
            .map_err(|error| self.source.error(py, error))?;
        DecodedImage::new(py, image)
    }

    /// The bytes of plans and storage kept for later requests.
    #[getter]
    fn retained_bytes(&self, py: Python<'_>) -> u64 {
        py.detach(|| self.decoder.retained_bytes())
    }

    /// Release what is kept for later requests.
    fn release_retained(&self, py: Python<'_>) {
        py.detach(|| self.decoder.release_retained());
    }
}
