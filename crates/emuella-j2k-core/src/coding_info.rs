//! What a codestream's main header and a file's colour specification say
//! beyond [`Metadata`].

use crate::*;

/// The coding parameters that a codestream's main header gives.
///
/// A tile's first tile-part header may override any of them for that tile
/// (ISO/IEC 15444-1:2024 A.6), which this description does not follow.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct CodingInfo {
    /// Quality layers.
    pub layers: u16,
    /// Order of the packets.
    pub progression_order: ProgressionOrder,
    /// Whether the first three components pass through a component transform.
    pub component_transform: bool,
    /// The components, in codestream order.
    pub components: Vec<ComponentCodingInfo>,
}

/// One component of [`CodingInfo`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ComponentCodingInfo {
    /// The component's own sample grid at full resolution, and its samples.
    pub component: ComponentInfo,
    /// Wavelet decomposition levels: the most that a reduced decode discards.
    pub decomposition_levels: u8,
    /// Wavelet transform.
    pub transform: WaveletTransform,
    /// Nominal width of a code-block, in samples.
    pub code_block_width: u32,
    /// Nominal height of a code-block, in samples.
    pub code_block_height: u32,
}

/// The colour specification of a JP2 or JPH file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FileColorInfo {
    /// Greyscale with the sRGB non-linearity.
    Grayscale,
    /// Red, green and blue of sRGB.
    Srgb,
    /// Y, Cb and Cr of sYCC.
    Sycc,
    /// Another enumerated colour space, by its number.
    OtherEnumerated(u32),
    /// A restricted ICC profile, whose bytes [`read_file_icc_profiles`] gives.
    RestrictedIccProfile,
    /// Any ICC profile, whose bytes [`read_file_icc_profiles`] gives.
    AnyIccProfile,
    /// Another colour specification method, by its number.
    /// [`inspect_color_code_points`] gives what method 5 holds.
    OtherMethod(u8),
}

/// Describe the coding of a raw codestream, or of the first codestream of a
/// JP2 or JPH file.
///
/// Only headers are read, so a codestream that no decode serves is described
/// too. Returns `None` when a file has no codestream, and for a codestream that
/// uses an ISO/IEC 15444-2 extension, whose components [`inspect`] describes in
/// [`CodestreamInfo::part2`].
///
/// ```
/// use emuella_j2k_core::{
///     GeneralEncodeComponent, GeneralEncodeImage, GeneralEncodeOptions, encode_general,
///     inspect_coding,
/// };
///
/// let component = GeneralEncodeComponent::new(8, false, &[1, 2, 3, 4], 2);
/// let image = GeneralEncodeImage::new(2, 2, core::slice::from_ref(&component));
/// let codestream = encode_general(&image, &GeneralEncodeOptions::default())?;
/// let coding = inspect_coding(&codestream)?.expect("a Part 1 codestream");
/// assert_eq!(coding.layers, 1);
/// assert_eq!(coding.components[0].component.width, 2);
/// # Ok::<(), emuella_j2k_core::J2kError>(())
/// ```
///
/// # Errors
/// Those of [`inspect`].
pub fn inspect_coding(input: &[u8]) -> Result<Option<CodingInfo>> {
    let metadata = inspect(input, &InspectOptions::default())?;
    let Some(bytes) = primary_codestream_bytes(input, &metadata)? else {
        return Ok(None);
    };
    if part2_inspection::describes(&metadata) {
        return Ok(None);
    }
    let parsed = codestream::parse(bytes).map_err(map_codestream_error)?;
    let Some(styles) = parsed.effective_coding_styles() else {
        return Ok(None);
    };
    let Some(default) = styles.first().copied() else {
        return Ok(None);
    };
    let components = component_grids(&parsed.siz)?
        .into_iter()
        .zip(styles)
        .map(|(component, style)| ComponentCodingInfo {
            component,
            decomposition_levels: style.decomposition_levels,
            transform: transform_from_codestream(style.transform),
            code_block_width: 1 << style.code_block_width_exponent,
            code_block_height: 1 << style.code_block_height_exponent,
        })
        .collect();
    Ok(Some(CodingInfo {
        layers: default.layers,
        progression_order: default.progression_order,
        component_transform: default.multiple_component_transform,
        components,
    }))
}

/// Every component's grid, one without samples included (ISO/IEC 15444-1:2024
/// B.2).
fn component_grids(siz: &codestream::SizMarker) -> Result<Vec<ComponentInfo>> {
    let image = siz.image_reference_rect().map_err(map_codestream_error)?;
    let (x1, y1) = (image.x0() + image.width(), image.y0() + image.height());
    siz.components
        .iter()
        .zip(0..)
        .map(|(component, index)| {
            let across = u32::from(component.horizontal_separation);
            let down = u32::from(component.vertical_separation);
            let (x_origin, y_origin) = (image.x0().div_ceil(across), image.y0().div_ceil(down));
            let byte_order = (component.bits_per_sample > 8).then_some(SampleEndian::Little);
            Ok(ComponentInfo {
                source_component: Some(index),
                width: x1.div_ceil(across) - x_origin,
                height: y1.div_ceil(down) - y_origin,
                x_origin,
                y_origin,
                horizontal_separation: component.horizontal_separation,
                vertical_separation: component.vertical_separation,
                sample_format: SampleFormat::with_byte_order(
                    component.bits_per_sample,
                    component.signed,
                    byte_order,
                )?,
            })
        })
        .collect()
}

/// Read the first colour specification of a JP2 or JPH file.
///
/// Returns `None` for a raw codestream and for a file without one.
///
/// ```
/// use emuella_j2k_core::{
///     FileColor, FileColorInfo, FileFormat, FileWriteOptions, GeneralEncodeComponent,
///     GeneralEncodeControl, GeneralEncodeImage, GeneralEncodeMarkers, GeneralEncodeOptions,
///     encode_general_file, inspect_file_color,
/// };
///
/// let component = GeneralEncodeComponent::new(8, false, &[1, 2, 3, 4], 2);
/// let image = GeneralEncodeImage::new(2, 2, core::slice::from_ref(&component));
/// let file = encode_general_file(
///     &image,
///     &GeneralEncodeOptions::default(),
///     &GeneralEncodeMarkers::default(),
///     &GeneralEncodeControl::default(),
///     &FileWriteOptions::new(FileFormat::Jp2, FileColor::Grayscale),
/// )?;
/// assert_eq!(inspect_file_color(&file)?, Some(FileColorInfo::Grayscale));
/// # Ok::<(), emuella_j2k_core::J2kError>(())
/// ```
///
/// # Errors
/// Those of [`inspect`] for the input's boxes.
pub fn inspect_file_color(input: &[u8]) -> Result<Option<FileColorInfo>> {
    use container::{ColorSpecificationMethod as Method, EnumeratedColorSpace as Space};
    if input.starts_with(&[0xff, 0x4f]) {
        return Ok(None);
    }
    let container = container::parse(input).map_err(map_container_error)?;
    Ok(container
        .color_specification
        .and_then(|color| match color.method {
            Method::Enumerated => color.enumerated_color_space.map(|space| match space {
                Space::Greyscale => FileColorInfo::Grayscale,
                Space::SRgb => FileColorInfo::Srgb,
                Space::SYcc => FileColorInfo::Sycc,
                Space::Unknown(number) => FileColorInfo::OtherEnumerated(number),
            }),
            Method::RestrictedIccProfile => Some(FileColorInfo::RestrictedIccProfile),
            Method::AnyIccProfile => Some(FileColorInfo::AnyIccProfile),
            Method::Vendor(number) => Some(FileColorInfo::OtherMethod(number)),
        }))
}

/// The code points of the first colour specification box of a JP2 or JPH file,
/// when its method is the parameterised one that [`FileColorInfo::OtherMethod`]
/// describes as 5, or `None` for any other and for a raw codestream.
///
/// ```
/// use emuella_j2k_core::{
///     ColorCodePoints, FileColor, FileFormat, FileWriteOptions, GeneralEncodeBlockCoder,
///     GeneralEncodeComponent, GeneralEncodeControl, GeneralEncodeHtPasses, GeneralEncodeImage,
///     GeneralEncodeMarkers, GeneralEncodeOptions, encode_general_file, inspect_color_code_points,
/// };
///
/// // BT.709 colour in luma and chroma of the narrow range.
/// let points = ColorCodePoints::new(1, 1, 1, false);
/// let samples = [128_u8; 64];
/// let components = [GeneralEncodeComponent::new(8, false, &samples, 8); 3];
/// let file = encode_general_file(
///     &GeneralEncodeImage::new(8, 8, &components),
///     &GeneralEncodeOptions::default().with_block_coder(
///         GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::default()),
///     ),
///     &GeneralEncodeMarkers::default(),
///     &GeneralEncodeControl::default(),
///     &FileWriteOptions::new(FileFormat::Jph, FileColor::CodePoints(points)),
/// )?;
/// assert_eq!(inspect_color_code_points(&file)?, Some(points));
/// # Ok::<(), emuella_j2k_core::J2kError>(())
/// ```
///
/// # Errors
/// Those of [`inspect`] for the input's boxes, and
/// [`J2kError::InvalidInput`] for a box of that method without its seven bytes.
pub fn inspect_color_code_points(input: &[u8]) -> Result<Option<ColorCodePoints>> {
    use container::ColorSpecificationMethod::Vendor;
    if input.starts_with(&[0xff, 0x4f]) {
        return Ok(None);
    }
    let container = container::parse(input).map_err(map_container_error)?;
    let method = container.color_specification.map(|color| color.method);
    if method != Some(Vendor(general_presentation::PARAMETERISED)) {
        return Ok(None);
    }
    let fields = general_presentation::color_contents(input, &container)?;
    ColorCodePoints::read(fields).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLES: [u8; 64] = [7; 64];

    fn components() -> [GeneralEncodeComponent<'static>; 2] {
        [
            GeneralEncodeComponent::new(8, false, &SAMPLES, 8),
            GeneralEncodeComponent::new(5, true, &SAMPLES, 8).with_separation(2, 1),
        ]
    }

    fn file(format: FileFormat, color: FileColor<'_>) -> Vec<u8> {
        let block_coder = if format == FileFormat::Jph {
            GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::default())
        } else {
            GeneralEncodeBlockCoder::default()
        };
        let component = GeneralEncodeComponent::new(8, false, &SAMPLES, 8);
        let components = vec![component; if color == FileColor::Grayscale { 1 } else { 3 }];
        encode_general_file(
            &GeneralEncodeImage::new(8, 8, &components),
            &GeneralEncodeOptions::default().with_block_coder(block_coder),
            &GeneralEncodeMarkers::default(),
            &GeneralEncodeControl::default(),
            &FileWriteOptions::new(format, color),
        )
        .unwrap()
    }

    #[test]
    fn each_component_has_the_coding_of_its_own() {
        let options = GeneralEncodeOptions::default()
            .with_decomposition_levels(2)
            .with_code_block_exponents(5, 4)
            .with_progression(ProgressionOrder::Rpcl);
        let own = options
            .coding()
            .with_decomposition_levels(1)
            .with_code_block_exponents(3, 6);
        let [first, second] = components();
        let components = [first, second.with_coding(&own)];
        let image = GeneralEncodeImage::new(8, 8, &components).with_origin(1, 0);
        let codestream = encode_general_with(
            &image,
            &options,
            &GeneralEncodeMarkers::default()
                .with_quality_layers(GeneralEncodeLayers::Passes(&[1, 3, 255])),
            &GeneralEncodeControl::default(),
        )
        .unwrap();
        let coding = inspect_coding(&codestream).unwrap().unwrap();
        assert_eq!(
            (coding.layers, coding.progression_order),
            (3, ProgressionOrder::Rpcl)
        );
        assert!(!coding.component_transform);
        let described = coding
            .components
            .iter()
            .map(|component| {
                let grid = &component.component;
                (
                    (grid.width, grid.height, grid.x_origin),
                    (grid.horizontal_separation, grid.vertical_separation),
                    (
                        grid.sample_format.bits_per_sample,
                        grid.sample_format.signed,
                    ),
                    component.decomposition_levels,
                    component.transform,
                    (component.code_block_width, component.code_block_height),
                )
            })
            .collect::<Vec<_>>();
        let transform = WaveletTransform::Reversible53;
        assert_eq!(
            described,
            [
                ((8, 8, 1), (1, 1), (8, false), 2, transform, (32, 16)),
                ((4, 8, 1), (2, 1), (5, true), 1, transform, (8, 64)),
            ]
        );
    }

    #[test]
    fn a_component_without_samples_is_described() {
        let component = GeneralEncodeComponent::new(8, false, &SAMPLES, 8);
        let image = GeneralEncodeImage::new(8, 8, core::slice::from_ref(&component));
        let mut codestream = encode_general(&image, &GeneralEncodeOptions::default()).unwrap();
        // The image starts at column 1, and samples are 200 columns apart.
        codestream[19] = 1;
        codestream[43] = 200;
        let coding = inspect_coding(&codestream).unwrap().unwrap();
        let grid = &coding.components[0].component;
        assert_eq!((grid.x_origin, grid.width), (1, 0));
        assert_eq!((grid.y_origin, grid.height), (0, 8));
        assert_eq!(grid.horizontal_separation, 200);
    }

    #[test]
    fn a_file_is_described_by_its_codestream_and_colour() {
        for format in [FileFormat::Jp2, FileFormat::Jph] {
            for (color, described) in [
                (FileColor::Grayscale, FileColorInfo::Grayscale),
                (FileColor::Srgb, FileColorInfo::Srgb),
                (FileColor::Sycc, FileColorInfo::Sycc),
            ] {
                let file = file(format, color);
                assert_eq!(inspect_file_color(&file).unwrap(), Some(described));
                let coding = inspect_coding(&file).unwrap().unwrap();
                assert_eq!(
                    coding.components.len(),
                    if color == FileColor::Grayscale { 1 } else { 3 }
                );
            }
        }
        let codestream = encode_general(
            &GeneralEncodeImage::new(8, 8, &components()),
            &GeneralEncodeOptions::default(),
        )
        .unwrap();
        assert_eq!(inspect_file_color(&codestream).unwrap(), None);
    }

    #[test]
    fn other_colour_specifications_are_told_by_their_number() {
        let mut file = file(FileFormat::Jp2, FileColor::Srgb);
        let colr = file.windows(4).position(|kind| kind == b"colr").unwrap() + 4;
        assert_eq!(file[colr..colr + 7], [1, 0, 0, 0, 0, 0, 16]);
        file[colr + 6] = 12;
        assert_eq!(
            inspect_file_color(&file).unwrap(),
            Some(FileColorInfo::OtherEnumerated(12))
        );
        file[colr] = 200;
        assert_eq!(
            inspect_file_color(&file).unwrap(),
            Some(FileColorInfo::OtherMethod(200))
        );
    }

    #[test]
    fn damaged_input_is_refused_or_described_but_never_a_panic() {
        let file = file(FileFormat::Jph, FileColor::Srgb);
        for length in 0..file.len() {
            let _ = inspect_file_color(&file[..length]);
            if length < 100 {
                assert!(inspect_coding(&file[..length]).is_err(), "{length} bytes");
            }
            let _ = inspect_coding(&file[..length]);
        }
        for at in 0..file.len() {
            for value in [0, 1, 0x7f, 0xff] {
                let mut damaged = file.clone();
                damaged[at] = value;
                let _ = inspect_file_color(&damaged);
                let _ = inspect_coding(&damaged);
            }
        }
        assert!(inspect_coding(&[]).is_err());
        assert!(inspect_file_color(&[]).is_err());
    }
}
