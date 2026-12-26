//! Rendered output of a part of an image: a region or a tile, at full or
//! reduced resolution, from every quality layer or the first few.
//!
//! A reduction by `d` levels takes a component's samples at reference-grid
//! coordinates that are multiples of its separation times `2^d` (ISO/IEC
//! 15444-1:2024 B.5, equations B-14 and B-15). Dividing the reference grid by
//! `2^d` therefore leaves every separation as it is, and the reduced image is
//! an image on that reduced grid, whose channels are held, converted and
//! described as those of a whole image are. A window at a resolution is so
//! the same window of the whole image at that resolution, sample for sample.

use super::*;

/// The reduced reference-grid positions that a request renders on one axis.
#[derive(Clone, Copy)]
struct Span {
    /// The image's extent on the reduced grid.
    image: (u32, u32),
    /// The rendered positions, a non-empty part of `image`.
    shown: (u32, u32),
}

impl Span {
    /// The projection of the full-resolution positions `shown` of an image at
    /// `image`, or `None` when it is empty.
    fn new(image: (u32, u32), shown: (u32, u32), discard_levels: u8) -> Option<Self> {
        let reduced = Self {
            image: project(image, discard_levels),
            shown: project(shown, discard_levels),
        };
        (reduced.shown.0 < reduced.shown.1).then_some(reduced)
    }

    /// The samples across the reduced image of a component of `separation`.
    fn axis(self, separation: u8) -> Result<Axis> {
        Axis::new(self.image.0, self.image.1, separation)
    }

    /// The component samples, by index, that the first and the last rendered
    /// position show.
    fn samples(self, axis: Axis) -> (usize, usize) {
        (
            axis.sample(self.shown.0 - self.image.0),
            axis.sample(self.shown.1 - 1 - self.image.0),
        )
    }

    /// The least part of the full-resolution image at `image` whose decode
    /// gives every sample that the rendered positions show on `axes`.
    fn decoded(
        self,
        image: (u32, u32),
        axes: impl Iterator<Item = Axis>,
        discard_levels: u8,
    ) -> (u32, u32) {
        let (mut low, mut high) = (u64::from(self.shown.0), u64::from(self.shown.1));
        for axis in axes {
            let (first, last) = self.samples(axis);
            low = low.min(axis.coordinate(first));
            high = high.max(axis.coordinate(last) + 1);
        }
        // `low` is at least the reduced image's start, so its multiple is at
        // least the image's. Only the reduced image's end can pass the
        // image's, which the decode's ceiling divisions take back to it.
        let scale = |coordinate: u64| {
            let scaled = coordinate << discard_levels.min(32);
            u32::try_from(scaled.min(u64::from(image.1))).unwrap_or(image.1)
        };
        (scale(low), scale(high))
    }

    /// The samples, by index from the first decoded one, that the rendered
    /// positions show of a component on `axis` when the full-resolution
    /// positions `decoded` are decoded, and the number of its decoded samples.
    fn held(self, axis: Axis, decoded: (u32, u32), discard_levels: u8) -> (Vec<usize>, usize) {
        let decoded = project(decoded, discard_levels);
        let index = |coordinate: u32| {
            coordinate.div_ceil(axis.separation) - axis.origin.div_ceil(axis.separation)
        };
        let first = index(decoded.0) as usize;
        let shown = (self.shown.0..self.shown.1)
            .map(|position| axis.sample(position - self.image.0) - first)
            .collect();
        (shown, index(decoded.1) as usize - first)
    }
}

/// The reduced-grid coordinates of the full-resolution `start..end` (equation
/// B-15).
fn project((start, end): (u32, u32), discard_levels: u8) -> (u32, u32) {
    let reduce = |coordinate: u32| {
        // The quotient is no greater than the coordinate.
        u64::from(coordinate).div_ceil(1 << discard_levels.min(32)) as u32
    };
    (reduce(start), reduce(end))
}

/// A resolved request to render a part of an image.
pub(crate) struct PartialPlan<'a> {
    plan: Plan<'a>,
    sources: Vec<u16>,
    discard_levels: u8,
    max_layers: Option<u16>,
    horizontal: Span,
    vertical: Span,
    /// The full-resolution area to decode, as reference-grid columns and rows.
    decoded: [(u32, u32); 2],
    /// Whether the request renders the whole image, so that its decode reads
    /// every tile and damage anywhere fails closed, as a whole decode's does.
    whole: bool,
    /// The rendered area, relative to the image at the request's resolution.
    area: Region,
    layout: ComponentLayout,
    limits: DecodeLimits,
}

impl<'a> PartialPlan<'a> {
    /// Resolve `options` for `input`, which `metadata` and `general` inspect,
    /// or return `None` when the general path does not render it.
    pub(crate) fn for_request(
        input: &'a [u8],
        metadata: &Metadata,
        options: &PartialDecodeOptions,
        general: GeneralPart1Inspection,
    ) -> Result<Option<Self>> {
        // A window of an image of any size is served: the bounds of the
        // request are those of the window.
        resolve(input, metadata, any_icc(options), general, |_, _| Ok(true))?
            .map(|plan| Self::new(plan, options))
            .transpose()
    }

    /// Resolve `options` for a JP2 or JPH file whose boxes are `file` and whose
    /// codestream is read from `source`.
    pub(crate) fn for_file<S: codestream::source::CodestreamSource>(
        file: &'a [u8],
        container: &container::Container,
        source: &'a codestream::GeneralPart1Source<S>,
        options: &PartialDecodeOptions,
    ) -> Result<Self> {
        Self::new(
            resolve_file(file, container, source, any_icc(options))?,
            options,
        )
    }

    fn new(plan: Plan<'a>, options: &PartialDecodeOptions) -> Result<Self> {
        let region = rendered_region(&plan.parsed, options)?;
        let discard_levels = match options.resolution {
            ResolutionLevel::Full => 0,
            ResolutionLevel::Reduced { discard_levels } => discard_levels,
        };
        let siz = &plan.parsed.siz;
        let image_x = (siz.image_origin_x, siz.reference_grid_width);
        let image_y = (siz.image_origin_y, siz.reference_grid_height);
        // The region lies in the image, whose extent these cannot pass.
        let region_x = (image_x.0 + region.x, image_x.0 + region.x + region.width);
        let region_y = (image_y.0 + region.y, image_y.0 + region.y + region.height);
        let sources = reconstructed_sources(&plan.outputs);
        let spans = Span::new(image_x, region_x, discard_levels).zip(Span::new(
            image_y,
            region_y,
            discard_levels,
        ));
        let decoded = match spans {
            Some((horizontal, vertical)) => {
                let axes = sources
                    .iter()
                    .map(|source| axes(&plan.parsed, *source, horizontal, vertical))
                    .collect::<Result<Vec<_>>>()?;
                for axes in &axes {
                    refuse_empty(*axes)?;
                }
                [
                    horizontal.decoded(image_x, axes.iter().map(|axes| axes.0), discard_levels),
                    vertical.decoded(image_y, axes.iter().map(|axes| axes.1), discard_levels),
                ]
            }
            // The component plan refuses this reduction or this region.
            None => [region_x, region_y],
        };
        let whole = region.width == plan.parsed.image_width()
            && region.height == plan.parsed.image_height();
        let components = plan_admitted_general_part1_partial(
            plan.codestream,
            Cow::Borrowed(&plan.parsed),
            Cow::Borrowed(&plan.admission),
            sources.clone(),
            Region {
                x: decoded[0].0 - image_x.0,
                y: decoded[1].0 - image_y.0,
                width: decoded[0].1 - decoded[0].0,
                height: decoded[1].1 - decoded[1].0,
            },
            &PartialDecodeOptions::default()
                .with_tile(options.tile)
                .with_resolution(options.resolution)
                .with_max_quality_layers(options.max_quality_layers),
        )?;
        let Some((horizontal, vertical)) = spans else {
            return Err(J2kError::InternalInvariant {
                message: "a rendered window without a sample was planned".into(),
            });
        };
        let area = Region {
            x: horizontal.shown.0 - horizontal.image.0,
            y: vertical.shown.0 - vertical.image.0,
            width: horizontal.shown.1 - horizontal.shown.0,
            height: vertical.shown.1 - vertical.shown.0,
        };
        plan.check_area(
            area.width,
            area.height,
            options.target_layout,
            &options.limits,
        )?;
        components.check_bounds()?;
        Ok(Self {
            plan,
            sources,
            discard_levels,
            max_layers: options.max_quality_layers,
            horizontal,
            vertical,
            decoded,
            whole,
            area,
            layout: options.target_layout,
            limits: options.limits,
        })
    }

    /// The description of the rendered image.
    pub(crate) fn info(&self) -> Result<ImageInfo> {
        self.plan
            .area_shape(self.area.width, self.area.height, self.layout)
            .image_info()
    }

    pub(crate) fn description(&self) -> Result<RenderedDescription> {
        self.plan.area_description(self.area, self.layout)
    }

    /// Whether the rendered channels differ in sample format, which
    /// caller-owned targets cannot describe.
    pub(crate) fn has_mixed_formats(&self) -> bool {
        self.plan.has_mixed_formats()
    }

    pub(crate) fn decode(&self, stop: Option<&AtomicBool>) -> Result<Image> {
        self.decode_with_work(stop).map(|(image, _)| image)
    }

    /// [`Self::decode`], with the work of its codestream decode.
    pub(crate) fn decode_with_work(
        &self,
        stop: Option<&AtomicBool>,
    ) -> Result<(Image, codestream::GeneralPart1Work)> {
        let Plan {
            codestream,
            parsed,
            admission,
            ..
        } = &self.plan;
        self.render(stop, |request, control| {
            codestream::decode_general_part1_controlled_with_work(
                codestream, parsed, admission, request, control,
            )
        })
    }

    /// The rendered image, whose components `decode` reconstructs, with the
    /// work of that.
    pub(crate) fn render(
        &self,
        stop: Option<&AtomicBool>,
        decode: impl FnOnce(
            codestream::GeneralPart1Request<'_>,
            codestream::GeneralPart1Control<'_>,
        ) -> codestream::Result<
            Option<(codestream::DecodedImage, codestream::GeneralPart1Work)>,
        >,
    ) -> Result<(Image, codestream::GeneralPart1Work)> {
        let [columns, rows] = self.decoded;
        let region = (!self.whole)
            .then(|| {
                codestream::geometry::ReferenceGridRect::new(columns.0, rows.0, columns.1, rows.1)
            })
            .transpose()
            .map_err(map_codestream_error)?;
        let request = codestream::GeneralPart1Request {
            components: Some(&self.sources),
            max_layers: self.max_layers,
            discard_levels: self.discard_levels,
            region,
            ..codestream::GeneralPart1Request::default()
        };
        let (decoded, work) = decode(request, general_part1_control(&self.limits, stop))
            .map_err(map_codestream_error)?
            .ok_or(J2kError::Cancelled)?;
        let image = self.plan.present(
            decoded,
            |source| {
                let axes = axes(&self.plan.parsed, source, self.horizontal, self.vertical)?;
                let (columns, width) = self.horizontal.held(axes.0, columns, self.discard_levels);
                let (rows, height) = self.vertical.held(axes.1, rows, self.discard_levels);
                Ok(Held {
                    decoded: (width, height),
                    columns,
                    rows,
                })
            },
            self.area,
            self.layout,
            &self.limits,
            stop,
        )?;
        Ok((image, work))
    }
}

/// The ICC conversion that `options` ask for.
fn any_icc(options: &PartialDecodeOptions) -> Option<icc::Request> {
    options.any_icc_profile.map(|intent| icc::Request {
        intent,
        black_point_compensation: options.icc_black_point_compensation,
    })
}

/// The sample grids of component `source` across the reduced image.
fn axes(
    parsed: &codestream::Codestream,
    source: u16,
    horizontal: Span,
    vertical: Span,
) -> Result<(Axis, Axis)> {
    let component = parsed
        .siz
        .components
        .get(usize::from(source))
        .ok_or_else(sample_size_overflow)?;
    Ok((
        horizontal.axis(component.horizontal_separation)?,
        vertical.axis(component.vertical_separation)?,
    ))
}

/// The full-resolution image-relative area that `options` asks for.
fn rendered_region(
    parsed: &codestream::Codestream,
    options: &PartialDecodeOptions,
) -> Result<Region> {
    let invalid = |parameter, message| J2kError::InvalidParameter { parameter, message };
    let (width, height) = (parsed.image_width(), parsed.image_height());
    match (options.region, options.tile) {
        (Some(_), Some(_)) => Err(invalid("region", "region and tile are mutually exclusive")),
        (Some(region), None) if region.width == 0 || region.height == 0 => Err(invalid(
            "region",
            "rendered partial region dimensions must be greater than zero",
        )),
        (Some(region), None) => {
            let inside = |start: u32, length: u32, image: u32| {
                start.checked_add(length).is_some_and(|end| end <= image)
            };
            if inside(region.x, region.width, width) && inside(region.y, region.height, height) {
                Ok(region)
            } else {
                Err(invalid(
                    "region",
                    "rendered partial region must fit inside the image bounds",
                ))
            }
        }
        (None, Some(tile)) => direct_part1_tile_region(&parsed.siz, tile),
        (None, None) => Ok(Region {
            x: 0,
            y: 0,
            width,
            height,
        }),
    }
}
