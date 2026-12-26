//! Application-facing migration checks. Use only the facade and images made here.
use emuella_j2k::{
    ColorModel, ComponentLayout, ComponentSelection, DecodeLimits, DecodeMode, DecodeOptions,
    EncodeOptions, Htj2kDecodeWorkspace, Htj2kEncodeOptions, ImageData, ImageInfo, ImageView,
    ImageViewMut, J2kError, OutputFormat, Part1ComponentDecodeRequest, Part1DecodeWorkspace,
    Part1SourceIndex, PartialDecodeOptions, Region, Result, SampleFormat, SliceSource,
    SourceDecoder, SourceFileDecoder, TileRegionRequest, UnsupportedFeature, decode,
    decode_htj2k_with_workspace, decode_into, decode_into_with_workspace, decode_partial,
    decode_partial_into, decode_partial_into_with_workspace, decode_rendered_partial,
    decode_rendered_partial_into, encode, encode_htj2k, prepare_part1_decode,
    prepare_part1_decode_from_source,
};
use std::sync::atomic::AtomicBool;

#[test]
fn ht_workspace_can_decline_or_refuse_what_decode_serves() -> Result<()> {
    let info = ImageInfo::new(
        16,
        16,
        1,
        SampleFormat::U16_LE,
        ColorModel::Grayscale,
        ComponentLayout::Interleaved,
    )?;
    let samples: Vec<_> = (0..256_u16).flat_map(|n| (n * 251).to_le_bytes()).collect();
    let view = ImageView::Interleaved {
        info: &info,
        samples: &samples,
        stride_bytes: 32,
    };
    let ht = encode_htj2k(view, &Htj2kEncodeOptions::default())?;
    let classic = encode(
        view,
        &EncodeOptions::default().with_format(OutputFormat::J2kCodestream),
    )?;
    let native = DecodeOptions::default().with_mode(DecodeMode::Components);
    let mut workspace = Htj2kDecodeWorkspace::new();
    let image = decode(&ht, &native)?;
    assert_eq!(
        decode_htj2k_with_workspace(&ht, &native, &mut workspace)?,
        Some(image.clone())
    );
    assert_eq!(decode(&classic, &native)?, image);
    assert_eq!(
        decode_htj2k_with_workspace(&classic, &native, &mut workspace)?,
        None
    );

    // A rendered request above eight bits succeeds with ordinary decode.
    let rendered = DecodeOptions::default();
    assert_eq!(decode(&ht, &rendered)?.data, image.data);
    assert!(matches!(
        decode_htj2k_with_workspace(&ht, &rendered, &mut workspace),
        Err(J2kError::Unsupported {
            feature: UnsupportedFeature::ColorModel,
            ..
        })
    ));
    let invalid = native
        .clone()
        .with_requested_components(ComponentSelection::Indices(vec![1]));
    assert!(matches!(
        decode(&ht, &invalid),
        Err(J2kError::InvalidParameter { .. })
    ));
    assert!(matches!(
        decode_htj2k_with_workspace(&ht, &invalid, &mut workspace),
        Err(J2kError::Unsupported {
            feature: UnsupportedFeature::ComponentLayout,
            ..
        })
    ));
    assert_eq!(
        decode_htj2k_with_workspace(&[], &native, &mut workspace),
        Err(J2kError::TruncatedInput {
            needed: 1,
            remaining: 0
        })
    );
    assert!(matches!(
        decode(&[], &native),
        Err(J2kError::TruncatedInput { .. })
    ));
    let limited = native
        .clone()
        .with_limits(DecodeLimits::default().with_max_output_samples(255));
    assert!(matches!(
        decode_htj2k_with_workspace(&ht, &limited, &mut workspace),
        Err(J2kError::LimitExceeded {
            requested: 256,
            maximum: 255,
            ..
        })
    ));
    assert_eq!(
        (workspace.coefficient_len(), workspace.scratch_len()),
        (0, 0)
    );
    assert_eq!(
        decode_htj2k_with_workspace(&ht, &native, &mut workspace)?,
        Some(image)
    );

    // The index requires classic Part 1 inspection. An open decoder and
    // one-shot preparation both admit this raw HT codestream.
    let source = SliceSource::new(&ht);
    let partial = PartialDecodeOptions::default();
    let direct = prepare_part1_decode_from_source(
        &source,
        Part1ComponentDecodeRequest {
            component_indices: &[0],
            region: TileRegionRequest {
                x: 0,
                y: 0,
                width: 16,
                height: 16,
            },
            discard_levels: 0,
            max_layers: None,
        },
    )?;
    let decoder = SourceDecoder::open(&source)?;
    assert_eq!(direct.component_info(), decoder.component_info(&partial)?);
    assert_eq!(decoder.decode(&partial)?, decode_partial(&ht, &partial)?);
    assert!(matches!(
        Part1SourceIndex::new(&source),
        Err(J2kError::Unsupported {
            feature: UnsupportedFeature::EntropyCoder,
            ..
        })
    ));
    Ok(())
}

fn check_padded_rows(
    info: &ImageInfo,
    expected: &[u8],
    write: impl FnOnce(&mut ImageViewMut<'_>) -> Result<()>,
) -> Result<()> {
    let width = info.width as usize;
    let stride = width + 3;
    let mut output = vec![0xa5; stride * info.height as usize];
    write(&mut ImageViewMut::Interleaved {
        info,
        samples: &mut output,
        stride_bytes: stride,
    })?;
    assert_eq!(expected.len(), width * info.height as usize);
    for (padded, row) in output
        .chunks_exact(stride)
        .zip(expected.chunks_exact(width))
    {
        assert_eq!(&padded[..width], row);
        assert_eq!(&padded[width..], &[0xa5; 3]);
    }
    Ok(())
}

#[test]
fn use_the_target_layout_for_full_and_partial_memory_writes() -> Result<()> {
    let info = ImageInfo::new(
        32,
        32,
        1,
        SampleFormat::U8,
        ColorModel::Grayscale,
        ComponentLayout::Interleaved,
    )?;
    let samples: Vec<_> = (0..1024).map(|i| (i * 17) as u8).collect();
    let bytes = encode(
        ImageView::Interleaved {
            info: &info,
            samples: &samples,
            stride_bytes: 32,
        },
        &EncodeOptions::default().with_decomposition_levels(2),
    )?;
    let file = SourceFileDecoder::open(SliceSource::new(&bytes))?;
    let mut workspace = Part1DecodeWorkspace::new();
    for mode in [DecodeMode::Rendered, DecodeMode::Components] {
        let options = DecodeOptions::default().with_mode(mode);
        let interleaved = options
            .clone()
            .with_target_layout(ComponentLayout::Interleaved);
        let owned = decode(&bytes, &interleaved)?;
        assert_eq!(owned.data, ImageData::Interleaved(samples.clone()));
        check_padded_rows(&owned.info, &samples, |target| {
            decode_into(&bytes, target, &options)
        })?;
        check_padded_rows(&owned.info, &samples, |target| {
            decode_into_with_workspace(&bytes, target, &options, &mut workspace)
        })?;
        if mode == DecodeMode::Rendered {
            assert_eq!(workspace.retained_heap_bytes(), 0);
            assert_eq!(file.decode_rendered(&interleaved)?, owned);
        } else {
            assert!(workspace.retained_heap_bytes() > 0);
        }
    }

    let part = PartialDecodeOptions::default().with_region(Some(Region {
        x: 3,
        y: 5,
        width: 9,
        height: 7,
    }));
    let interleaved = part
        .clone()
        .with_target_layout(ComponentLayout::Interleaved);
    let native = decode_partial(&bytes, &interleaved)?;
    let rendered = decode_rendered_partial(&bytes, &interleaved)?;
    assert_eq!(native.component_info[0].source_component, Some(0));
    assert_eq!(rendered.component_info[0].source_component, None);
    assert_eq!(file.decode_partial(&interleaved)?, native);
    assert_eq!(file.decode_rendered_partial(&interleaved)?, rendered);
    let expected: Vec<_> = samples
        .as_chunks::<32>()
        .0
        .iter()
        .skip(5)
        .take(7)
        .flat_map(|row| row[3..12].iter().copied())
        .collect();
    check_padded_rows(&native.info, &expected, |target| {
        decode_partial_into(&bytes, target, &part)
    })?;
    check_padded_rows(&native.info, &expected, |target| {
        decode_partial_into_with_workspace(&bytes, target, &part, &mut workspace)
    })?;
    check_padded_rows(&rendered.info, &expected, |target| {
        decode_rendered_partial_into(&bytes, target, &part)
    })?;
    assert!(matches!(
        prepare_part1_decode(&bytes, &interleaved),
        Err(J2kError::Unsupported {
            feature: UnsupportedFeature::ComponentLayout,
            ..
        })
    ));

    let stop = AtomicBool::new(true);
    assert_eq!(
        file.decode_partial_with_stop(&part, &stop),
        Err(J2kError::Cancelled)
    );
    assert_eq!(
        file.decode_rendered_partial_with_stop(&part, &stop),
        Err(J2kError::Cancelled)
    );
    let limited = part.with_limits(DecodeLimits::default().with_max_output_samples(62));
    let mut output = [0xa5; 12 * 7];
    let mut target = ImageViewMut::Interleaved {
        info: &rendered.info,
        samples: &mut output,
        stride_bytes: 12,
    };
    assert!(matches!(
        decode_rendered_partial_into(&bytes, &mut target, &limited),
        Err(J2kError::LimitExceeded { .. })
    ));
    assert_eq!(output, [0xa5; 12 * 7]);
    Ok(())
}
