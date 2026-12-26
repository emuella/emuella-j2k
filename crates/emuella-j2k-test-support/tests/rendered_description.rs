//! The synthetic container requests shared with C and Python, checked
//! against the facade's samples before using them as reference answers.
use emuella_j2k::*;
use std::sync::atomic::{AtomicUsize, Ordering};

#[allow(dead_code)]
mod shared {
    include!("../../emuella-j2k-capi/tests/native/container_fixtures.rs");
}
use shared::{CONTAINER_CASES, container_fixtures};

struct Counted<'a> {
    bytes: SliceSource<'a>,
    reads: AtomicUsize,
}

impl CodestreamSource for Counted<'_> {
    fn len(&self) -> std::result::Result<u64, SourceError> {
        self.bytes.len()
    }

    fn read_exact_at(
        &self,
        offset: u64,
        output: &mut [u8],
    ) -> std::result::Result<(), SourceError> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        self.bytes.read_exact_at(offset, output)
    }
}

fn open(input: &[u8]) -> SourceFileDecoder<Counted<'_>> {
    SourceFileDecoder::open(Counted {
        bytes: SliceSource::new(input),
        reads: AtomicUsize::new(0),
    })
    .unwrap()
}

fn check(description: &RenderedDescription, image: &Image) {
    assert_eq!(description.image, image.info);
    assert_eq!(description.channels, image.component_info);
    assert!(
        description
            .channels
            .iter()
            .all(|c| c.source_component.is_none())
    );
}

#[test]
fn channel_order_and_opacity_survive_full_and_regional_discovery() {
    let fixtures = container_fixtures();
    for (name, model) in [
        ("container-alpha", ColorModel::Rgba),
        ("container-premultiplied", ColorModel::RgbaPremultiplied),
    ] {
        let file = fixtures.iter().find(|file| file.name == name).unwrap();
        let decoder = open(&file.bytes);
        let full = DecodeOptions::default();
        let window = CONTAINER_CASES[5].partial_options();
        let reads = decoder.source().reads.load(Ordering::Relaxed);
        let whole = decode_rendered_description(&file.bytes, &full).unwrap();
        let part = decode_rendered_partial_description(&file.bytes, &window).unwrap();
        assert_eq!(decoder.rendered_description(&full).unwrap(), whole);
        assert_eq!(decoder.rendered_partial_description(&window).unwrap(), part);
        assert_eq!(decoder.source().reads.load(Ordering::Relaxed), reads);
        for description in [&whole, &part] {
            assert_eq!(description.image.color_model, model);
            assert_eq!(
                description
                    .channels
                    .iter()
                    .map(|channel| channel.sample_format.bits_per_sample)
                    .collect::<Vec<_>>(),
                [8, 8, 8, 12]
            );
        }
        let image = decode(&file.bytes, &full).unwrap();
        let crop = decode_rendered_partial(&file.bytes, &window).unwrap();
        check(&whole, &image);
        check(&part, &crop);
        assert_eq!(decoder.decode_rendered(&full).unwrap(), image);
        assert_eq!(decoder.decode_rendered_partial(&window).unwrap(), crop);
        assert!(decoder.source().reads.load(Ordering::Relaxed) > reads);

        // The file stores opacity first, followed by B, G, R.
        let native = decode_partial(&file.bytes, &window).unwrap();
        let (ImageData::Planes(native), ImageData::Planes(rendered)) = (native.data, crop.data)
        else {
            panic!("expected planar RGBA");
        };
        assert!(rendered.iter().eq(native.iter().rev()));
    }
}

#[test]
fn sycc_crops_between_chroma_samples_at_both_resolutions() {
    let file = container_fixtures()
        .into_iter()
        .find(|file| file.name == "container-sycc")
        .unwrap();
    let decoder = open(&file.bytes);
    for (index, x, y, width, height) in [(5, 1, 2, 9, 4), (7, 1, 1, 4, 2)] {
        let case = &CONTAINER_CASES[index];
        let options = case.partial_options();
        let reads = decoder.source().reads.load(Ordering::Relaxed);
        let description = decoder.rendered_partial_description(&options).unwrap();
        assert_eq!(decoder.source().reads.load(Ordering::Relaxed), reads);
        assert_eq!(
            description,
            decode_rendered_partial_description(&file.bytes, &options).unwrap()
        );
        let region = case.facade(&file.bytes).unwrap();
        check(&description, &region);
        let whole =
            decode_rendered_partial(&file.bytes, &options.clone().with_region(None)).unwrap();
        assert_eq!(region, decoder.decode_rendered_partial(&options).unwrap());
        assert_eq!(region.info.color_model, ColorModel::Rgb);
        assert_eq!(region.info.sample_format, SampleFormat::U8);
        assert_eq!(region.info.components, 3);
        assert_eq!((region.info.width, region.info.height), (width, height));
        for channel in &region.component_info {
            assert_eq!((channel.x_origin, channel.y_origin), (x, y));
            assert_eq!(
                (channel.horizontal_separation, channel.vertical_separation),
                (1, 1)
            );
        }
        let (ImageData::Planes(crop), ImageData::Planes(planes)) = (&region.data, &whole.data)
        else {
            panic!("expected planar RGB");
        };
        for (part, plane) in crop.iter().zip(planes) {
            let expected = plane
                .chunks_exact(whole.info.width as usize)
                .skip(y as usize)
                .take(height as usize)
                .flat_map(|row| &row[x as usize..(x + width) as usize])
                .copied()
                .collect::<Vec<_>>();
            assert_eq!(*part, expected);
        }
    }
}
