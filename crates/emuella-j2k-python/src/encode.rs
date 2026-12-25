//! General encoding for Python: arrays to raw codestreams and to JP2 and JPH
//! files, and codestreams to files.
//!
//! Every operation calls the facade's `encode_general` family, so the bytes
//! are the ones those functions return, and nearly every refusal is theirs.
//! This module owns only the Python representation: the spelling of the
//! parameters, the layout of arrays and typed exceptions. It adds no codec
//! behaviour.

pub(crate) mod file;
pub(crate) mod parameters;
mod part2;
pub(crate) mod samples;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use emuella_j2k_core::J2kError as CodecError;
use emuella_j2k_core::{
    GeneralEncodeControl, GeneralEncodeImage, GeneralEncodeMarkers, GeneralEncodeOptions,
    GeneralEncodePart2, GeneralEncodeRequirements, GeneralEncodeTileProgression,
    encode_general_file, encode_general_with, general_encode_component_depths,
    general_encode_decorrelation, general_encode_requirements,
};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList};

use crate::dict::copied;
use crate::general::codec_error;
use file::FileOptions;
use parameters::{
    Coding, Comment, Layers, ProgressionVolume, Quantization, QuantizationArgument, packet_headers,
    profile, progression, tile_parts,
};
use part2::Part2;
use samples::{Component, Defaults, Picture};

/// Register the encoding classes and functions on the module.
pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<Encoder>()?;
    module.add_class::<Coding>()?;
    module.add_class::<Component>()?;
    module.add_class::<ProgressionVolume>()?;
    module.add_class::<CancelFlag>()?;
    module.add_class::<FileOptions>()?;
    module.add_class::<file::Palette>()?;
    part2::register(module)?;
    module.add_function(wrap_pyfunction!(parameters::derived_step_for_size, module)?)?;
    module.add_function(wrap_pyfunction!(file::wrap_codestream, module)?)?;
    Ok(())
}

/// A flag that another thread sets to stop encodes, decodes and fetches that
/// were given it.
#[pyclass(frozen, module = "emuella_j2k")]
#[derive(Default)]
pub(crate) struct CancelFlag {
    pub(crate) stop: Arc<AtomicBool>,
}

#[pymethods]
impl CancelFlag {
    #[new]
    fn new() -> Self {
        Self::default()
    }

    /// Stop the encodes and decodes that have this flag, now and from now on.
    /// Each raises `CancelledError` soon after.
    fn cancel(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// Whether `cancel` has been called.
    #[getter]
    fn cancelled(&self) -> bool {
        self.is_set()
    }
}

impl CancelFlag {
    pub(crate) fn is_set(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// How to encode images: the coding, the markers and layers of the codestream
/// and the limits on threads and storage. It holds no state between encodes,
/// so several threads may share one.
#[pyclass(frozen, module = "emuella_j2k")]
pub(crate) struct Encoder {
    options: GeneralEncodeOptions,
    quantization: Quantization,
    guard_bits: Option<u8>,
    /// The markers that borrow nothing.
    markers: GeneralEncodeMarkers<'static>,
    comments: Vec<Comment>,
    volumes: Vec<ProgressionVolume>,
    tile_volumes: Vec<(u16, Vec<ProgressionVolume>)>,
    layers: Layers,
    part2: Option<Py<Part2>>,
    /// The limits, without a stop flag.
    limits: GeneralEncodeControl<'static>,
}

impl Encoder {
    /// Call `code` with the facade's description of an image and of the way to
    /// encode it, without the interpreter lock. The components have the bytes
    /// of `copies`, or none where there are no copies.
    fn call<T: Send>(
        &self,
        py: Python<'_>,
        picture: &Picture<'_>,
        copies: Option<&[Bound<'_, PyBytes>]>,
        code: impl FnOnce(
            &GeneralEncodeImage<'_>,
            &GeneralEncodeOptions,
            &GeneralEncodeMarkers<'_>,
        ) -> Result<T, CodecError>
        + Send,
    ) -> PyResult<T> {
        let components = picture.components(
            copies,
            &Defaults {
                quantization: &self.quantization,
                guard_bits: self.guard_bits,
            },
        );
        let image = GeneralEncodeImage::new(picture.size.0, picture.size.1, &components.described)
            .with_origin(picture.origin.0, picture.origin.1);
        let volumes: Vec<_> = self.volumes.iter().map(|volume| volume.0).collect();
        let tile_volumes: Vec<(u16, Vec<_>)> = self
            .tile_volumes
            .iter()
            .map(|(tile, volumes)| (*tile, volumes.iter().map(|volume| volume.0).collect()))
            .collect();
        let tile_progressions: Vec<_> = tile_volumes
            .iter()
            .map(|(tile, volumes)| GeneralEncodeTileProgression::new(*tile, volumes))
            .collect();
        let comments: Vec<_> = self.comments.iter().map(Comment::describe).collect();
        let markers = self
            .markers
            .with_progression_volumes(&volumes)
            .with_tile_progressions(&tile_progressions)
            .with_comments(&comments)
            .with_quality_layers(self.layers.describe());
        let encode = |part2: GeneralEncodePart2<'_>| {
            let markers = markers.with_part2(part2);
            py.detach(|| {
                // An item may be wider than the facade's samples are, which it
                // then never sees whole.
                components.check_spare_bytes()?;
                code(&image, &self.options, &markers)
            })
        };
        match &self.part2 {
            Some(part2) => part2.get().with(encode),
            None => encode(GeneralEncodePart2::default()),
        }
        .map_err(|error| codec_error(py, error))
    }

    /// Check everything but the samples, before any of them is copied.
    fn requirements_of(
        &self,
        py: Python<'_>,
        picture: &Picture<'_>,
    ) -> PyResult<GeneralEncodeRequirements> {
        picture.check_shapes()?;
        self.call(py, picture, None, general_encode_requirements)
    }

    /// Refuse an image that cannot be encoded within the limits, before any of
    /// its samples is copied. The image is encoded whole, or as `two_fields`, of
    /// which the first has half of its lines and any odd one.
    pub(crate) fn check(
        &self,
        py: Python<'_>,
        picture: &Picture<'_>,
        two_fields: bool,
    ) -> PyResult<()> {
        picture.check_shapes()?;
        let needs = self.call(py, picture, None, |image, options, markers| {
            let mut image = *image;
            if two_fields {
                image.height = image.height.div_ceil(2);
            }
            general_encode_requirements(&image, options, markers)
        })?;
        if needs.working_bytes > self.limits.max_working_bytes {
            // The facade's own refusal.
            return Err(codec_error(
                py,
                CodecError::LimitExceeded {
                    limit: "max_working_bytes",
                    requested: needs.working_bytes,
                    maximum: self.limits.max_working_bytes,
                },
            ));
        }
        Ok(())
    }

    /// Encode an image with `code`, on a copy of its samples.
    fn coded<'py>(
        &self,
        py: Python<'py>,
        picture: &Picture<'py>,
        cancel: Option<&CancelFlag>,
        code: impl FnOnce(
            &GeneralEncodeImage<'_>,
            &GeneralEncodeOptions,
            &GeneralEncodeMarkers<'_>,
            &GeneralEncodeControl<'_>,
        ) -> Result<Vec<u8>, CodecError>
        + Send,
    ) -> PyResult<Bound<'py, PyBytes>> {
        self.check(py, picture, false)?;
        let bytes = self.on_copies(py, picture, cancel, code)?;
        copied(py, &bytes)
    }

    /// Call `code` with a copy of an image's samples, the way to encode it and
    /// the limits.
    pub(crate) fn on_copies<T: Send>(
        &self,
        py: Python<'_>,
        picture: &Picture<'_>,
        cancel: Option<&CancelFlag>,
        code: impl FnOnce(
            &GeneralEncodeImage<'_>,
            &GeneralEncodeOptions,
            &GeneralEncodeMarkers<'_>,
            &GeneralEncodeControl<'_>,
        ) -> Result<T, CodecError>
        + Send,
    ) -> PyResult<T> {
        let mut control = self.limits;
        if let Some(cancel) = cancel {
            control = control.with_stop(&cancel.stop);
        }
        let copies = picture.copies()?;
        self.call(py, picture, Some(&copies), |image, options, markers| {
            code(image, options, markers, &control)
        })
    }
}

#[pymethods]
impl Encoder {
    #[new]
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (*, coding=None, quantization=None, guard_bits=None, progression="LRCP",
        component_transform=false, tile_size=None, tile_origin=(0, 0), tile_parts="single",
        progression_volumes=Vec::new(), tile_progressions=Vec::new(), start_of_packet=false,
        end_of_packet_header=false, tile_part_lengths=false, packet_lengths=false,
        packet_headers="bit_stream", comments=Vec::new(), layers=None, profile=None,
        part2=None, max_threads=None, max_working_bytes=None, max_output_bytes=None))]
    fn new(
        coding: Option<Coding>,
        quantization: Option<QuantizationArgument>,
        guard_bits: Option<u8>,
        progression: &str,
        component_transform: bool,
        tile_size: Option<(u32, u32)>,
        tile_origin: (u32, u32),
        tile_parts: &str,
        progression_volumes: Vec<ProgressionVolume>,
        tile_progressions: Vec<(u16, Vec<ProgressionVolume>)>,
        start_of_packet: bool,
        end_of_packet_header: bool,
        tile_part_lengths: bool,
        packet_lengths: bool,
        packet_headers: &str,
        comments: Vec<Bound<'_, PyAny>>,
        layers: Option<(String, Vec<Option<u64>>)>,
        profile: Option<(String, (u32, u32))>,
        part2: Option<Py<Part2>>,
        max_threads: Option<usize>,
        max_working_bytes: Option<u64>,
        max_output_bytes: Option<u64>,
    ) -> PyResult<Self> {
        let coding = coding.unwrap_or_default().0;
        let (block_width, block_height) = coding.code_block_exponents;
        let mut options = GeneralEncodeOptions::default()
            .with_decomposition_levels(coding.decomposition_levels)
            .with_code_block_exponents(block_width, block_height)
            .with_code_block_style(coding.code_block_style)
            .with_block_coder(coding.block_coder)
            .with_precinct_exponents(coding.precinct_exponents)
            .with_progression(self::progression(progression)?)
            .with_component_transform(component_transform)
            .with_tile_origin(tile_origin.0, tile_origin.1)
            .with_tile_parts(self::tile_parts(tile_parts)?);
        if let Some((width, height)) = tile_size {
            options = options.with_tile_size(width, height);
        }
        if let Some(profile) = profile {
            options = options.with_profile(self::profile(profile)?);
        }
        let markers = GeneralEncodeMarkers::default()
            .with_start_of_packet(start_of_packet)
            .with_end_of_packet_header(end_of_packet_header)
            .with_tile_part_lengths(tile_part_lengths)
            .with_packet_lengths(packet_lengths)
            .with_packet_headers(self::packet_headers(packet_headers)?);
        let mut limits = GeneralEncodeControl::default();
        if let Some(threads) = max_threads {
            limits = limits.with_max_threads(threads);
        }
        if let Some(bytes) = max_working_bytes {
            limits = limits.with_max_working_bytes(bytes);
        }
        if let Some(bytes) = max_output_bytes {
            limits = limits.with_max_output_bytes(bytes);
        }
        Ok(Self {
            options,
            quantization: quantization
                .map(Quantization::new)
                .transpose()?
                .unwrap_or(Quantization::Reversible),
            guard_bits,
            markers,
            comments: comments
                .iter()
                .map(Comment::new)
                .collect::<PyResult<Vec<_>>>()?,
            volumes: progression_volumes,
            tile_volumes: tile_progressions,
            layers: Layers::new(layers)?,
            part2,
            limits,
        })
    }

    /// The most bytes that the profile lets the codestream of an image have,
    /// or `None` without a limit.
    #[getter]
    fn max_frame_bytes(&self) -> Option<u64> {
        self.options.profile.max_frame_bytes()
    }

    /// The most bytes that the profile lets one component have, for 4K at up
    /// to 2K, or `None` without a limit.
    #[getter]
    fn max_component_bytes(&self) -> Option<u64> {
        self.options.profile.max_component_bytes()
    }

    /// Encode an image as a raw codestream.
    ///
    /// `image` is one array of shape `(height, width)`, `(height, width,
    /// components)` or, with `layout="CHW"`, `(components, height, width)`, or
    /// a list or tuple with a two-dimensional array or `Component` for each
    /// component.
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (image, *, layout="HWC", precision=None, size=None, origin=(0, 0),
        cancel=None))]
    fn encode<'py>(
        &self,
        py: Python<'py>,
        image: &Bound<'py, PyAny>,
        layout: &str,
        precision: Option<u8>,
        size: Option<(u32, u32)>,
        origin: (u32, u32),
        cancel: Option<Bound<'py, CancelFlag>>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let picture = Picture::new(image, layout, precision, size, origin)?;
        self.coded(
            py,
            &picture,
            cancel.as_ref().map(Bound::get),
            encode_general_with,
        )
    }

    /// Encode an image, given as `encode` takes it, in a JP2 or JPH file.
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (image, file, *, layout="HWC", precision=None, size=None, origin=(0, 0),
        cancel=None))]
    fn encode_file<'py>(
        &self,
        py: Python<'py>,
        image: &Bound<'py, PyAny>,
        file: &Bound<'py, FileOptions>,
        layout: &str,
        precision: Option<u8>,
        size: Option<(u32, u32)>,
        origin: (u32, u32),
        cancel: Option<Bound<'py, CancelFlag>>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let picture = Picture::new(image, layout, precision, size, origin)?;
        let file = file.get();
        self.coded(
            py,
            &picture,
            cancel.as_ref().map(Bound::get),
            |image, options, markers, control| {
                file.with(|file| encode_general_file(image, options, markers, control, file))
            },
        )
    }

    /// What an image needs to be encoded, with every check that comes before
    /// its samples: a dictionary of `component_samples`, `code_blocks` and
    /// `working_bytes`. No sample is read.
    #[pyo3(signature = (image, *, layout="HWC", precision=None, size=None, origin=(0, 0)))]
    fn requirements<'py>(
        &self,
        py: Python<'py>,
        image: &Bound<'py, PyAny>,
        layout: &str,
        precision: Option<u8>,
        size: Option<(u32, u32)>,
        origin: (u32, u32),
    ) -> PyResult<Bound<'py, PyDict>> {
        let picture = Picture::new(image, layout, precision, size, origin)?;
        let requirements = self.requirements_of(py, &picture)?;
        let dict = PyDict::new(py);
        dict.set_item("component_samples", requirements.component_samples)?;
        dict.set_item("code_blocks", requirements.code_blocks)?;
        dict.set_item("working_bytes", requirements.working_bytes)?;
        Ok(dict)
    }

    /// The bits of each component that the codestream of an image has, under the
    /// encoder's `part2`. The steps of a quantisation are relative to them. No
    /// sample is read.
    #[pyo3(signature = (image, *, layout="HWC", precision=None, size=None, origin=(0, 0)))]
    fn component_depths<'py>(
        &self,
        py: Python<'py>,
        image: &Bound<'py, PyAny>,
        layout: &str,
        precision: Option<u8>,
        size: Option<(u32, u32)>,
        origin: (u32, u32),
    ) -> PyResult<Bound<'py, PyList>> {
        let picture = Picture::new(image, layout, precision, size, origin)?;
        picture.check_shapes()?;
        let depths = self.call(py, &picture, None, |image, _, markers| {
            general_encode_component_depths(image, &markers.part2)
        })?;
        PyList::new(py, depths)
    }

    /// Derive the arrays that make `components` of an image, up to 256 numbers
    /// of them, from the `kept` components without correlation that vary most: a
    /// dictionary of the `array` and `offsets` of a `ComponentCollection`, and
    /// of the `variances` of the decorrelated components, those left out too.
    /// The samples count as a point transform of the encoder's `part2` makes
    /// them. Nothing else of that has any effect.
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (image, components, kept, *, layout="HWC", precision=None, size=None,
        origin=(0, 0), cancel=None))]
    fn decorrelation<'py>(
        &self,
        py: Python<'py>,
        image: &Bound<'py, PyAny>,
        components: &Bound<'py, PyAny>,
        kept: usize,
        layout: &str,
        precision: Option<u8>,
        size: Option<(u32, u32)>,
        origin: (u32, u32),
        cancel: Option<Bound<'py, CancelFlag>>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let components = part2::indices(components)?;
        let picture = Picture::new(image, layout, precision, size, origin)?;
        picture.check_shapes()?;
        let cancel = cancel.as_ref().map(Bound::get);
        let found = self.on_copies(py, &picture, cancel, |image, _, markers, control| {
            general_encode_decorrelation(image, &markers.part2, &components, kept, control)
        })?;
        part2::decorrelation(py, &found, components.len())
    }
}
