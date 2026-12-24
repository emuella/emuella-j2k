//! Small images as a JPIP server has them, and how to spoil them.
#![allow(dead_code)]

use emuella_j2k::{
    DataBin, DataBinAmount, DataBinForm, DataBinIndex, DataBinStep, DataBinWindow, DecodeLimits,
    DecodeOptions, FileColor, FileFormat, FileMetadataLimits, FileWriteOptions,
    GeneralEncodeBlockCoder, GeneralEncodeComponent, GeneralEncodeControl, GeneralEncodeHtPasses,
    GeneralEncodeImage, GeneralEncodeLayers, GeneralEncodeMarkers, GeneralEncodeOptions,
    GeneralEncodePacketHeaders, GeneralEncodeTileParts, GeneralEncodeVolume, Image,
    Part1SourceIndexLimits, ProgressionOrder, Result, SliceSource, SourceFileLimits, TileBins,
    decode, encode_general_file, encode_general_with,
};
use emuella_jpip::{
    Amount, BinKey, Bins, Cache, CacheLimits, Layout, PrecinctPlace, Step, StreamKind,
};
use std::{ops::Range, sync::LazyLock};

pub const SIZE: [u32; 2] = [23, 17];
/// The name of a sample in a catalogue, and its identifier.
pub const NAME: &str = "a";
pub const ID: &str = "a.1";

/// The bytes of a fuzz input, taken one after another. Past the end all are 0.
pub struct Input<'a>(pub &'a [u8]);

impl<'a> Input<'a> {
    pub fn byte(&mut self) -> u8 {
        let Some((&byte, rest)) = self.0.split_first() else {
            return 0;
        };
        self.0 = rest;
        byte
    }

    pub fn short(&mut self) -> usize {
        usize::from(u16::from_be_bytes([self.byte(), self.byte()]))
    }

    pub fn one_of<'t, T>(&mut self, all: &'t [T]) -> &'t T {
        &all[usize::from(self.byte()) % all.len()]
    }

    /// At most this many of the bytes that are left.
    pub fn take(&mut self, most: usize) -> &'a [u8] {
        let (taken, rest) = self.0.split_at(most.min(self.0.len()));
        self.0 = rest;
        taken
    }

    /// Change a few places of `bytes`.
    pub fn spoil(&mut self, bytes: &mut Vec<u8>) {
        for _ in 0..self.byte() % 8 {
            let (what, at, value) = (self.byte(), self.short(), self.byte());
            let at = at % (bytes.len() + 1);
            match what % 6 {
                0 => bytes.truncate(at),
                1 => bytes.insert(at, value),
                2 => {
                    let end = (at + usize::from(value)).min(bytes.len());
                    bytes.drain(at..end);
                }
                3 => {
                    let end = (at + usize::from(value)).min(bytes.len());
                    let again = bytes[at..end].to_vec();
                    bytes.splice(at..at, again);
                }
                _ if at == bytes.len() => bytes.push(value),
                4 => bytes[at] = value,
                _ => bytes[at] ^= 1 << (value % 8),
            }
        }
    }

    /// An image: the bytes themselves, or a sample that they change.
    pub fn image(&mut self) -> Vec<u8> {
        let which = usize::from(self.byte() % 8);
        let Some(sample) = SAMPLES.get(which) else {
            return std::mem::take(&mut self.0).to_vec();
        };
        let mut image = sample.clone();
        self.spoil(&mut image);
        image
    }

    /// A window that need not lie in the image.
    pub fn window(&mut self) -> DataBinWindow {
        if self.byte().is_multiple_of(4) {
            return everything();
        }
        let start = [self.byte().into(), self.byte().into()];
        let size = [u64::from(self.byte()), self.byte().into()];
        let end = [start[0] + size[0], start[1] + size[1]];
        let components = self.byte();
        let layers = self.byte();
        DataBinWindow::new(self.byte() % 5, start, end)
            .with_components((components < 128).then(|| vec![(components % 8).into()]))
            .with_layers((layers < 128).then(|| (layers % 8).into()))
    }

    pub fn kind(&mut self) -> StreamKind {
        *self.one_of(&[StreamKind::Jpp, StreamKind::Jpt])
    }
}

pub fn everything() -> DataBinWindow {
    DataBinWindow::new(0, [0, 0], [u64::from(u32::MAX); 2])
}

/// Files and codestreams that between them have layers, tile-parts, packed
/// packet headers, a change of the progression, both block coders and boxes
/// within boxes.
pub static SAMPLES: LazyLock<Vec<Vec<u8>>> = LazyLock::new(|| {
    let [width, height] = SIZE;
    let planes = [3_u32, 5, 11].map(|step| {
        (0..height)
            .flat_map(|y| (0..width).map(move |x| (x * step + y * y / 7 + (x ^ y)) as u8))
            .collect::<Vec<_>>()
    });
    let colour = planes
        .each_ref()
        .map(|plane| GeneralEncodeComponent::new(8, false, plane, width as usize));
    let one = GeneralEncodeImage::new(width, height, &colour[..1]);
    let three = GeneralEncodeImage::new(width, height, &colour);
    let control = GeneralEncodeControl::default();
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(2)
        .with_code_block_exponents(3, 3)
        .with_precinct_exponents([(4, 4); 33]);
    let layers = GeneralEncodeLayers::Passes(&[4, 255]);

    let mut file = encode_general_file(
        &three,
        &options
            .with_component_transform(true)
            .with_tile_size(14, 11)
            .with_tile_parts(GeneralEncodeTileParts::ByResolution),
        &GeneralEncodeMarkers::default().with_quality_layers(layers),
        &control,
        &FileWriteOptions::new(FileFormat::Jp2, FileColor::Srgb),
    )
    .expect("a file");
    file.extend(a_box(
        b"asoc",
        &[a_box(b"xml ", b"<a/>"), a_box(b"uuid", &[5; 17])].concat(),
    ));
    file.extend(a_box(b"uuid", &[7; 20]));

    let volumes = [
        GeneralEncodeVolume::new(ProgressionOrder::Rpcl).with_resolutions(0, 2),
        GeneralEncodeVolume::new(ProgressionOrder::Lrcp),
    ];
    let packed = encode_general_with(
        &one,
        &options,
        &GeneralEncodeMarkers::default()
            .with_quality_layers(layers)
            .with_progression_volumes(&volumes)
            .with_start_of_packet(true)
            .with_end_of_packet_header(true)
            .with_packet_headers(GeneralEncodePacketHeaders::MainHeader),
        &control,
    )
    .expect("a codestream");

    let high_throughput = encode_general_file(
        &three,
        &options
            .with_tile_size(14, 11)
            .with_progression(ProgressionOrder::Cprl)
            .with_block_coder(GeneralEncodeBlockCoder::HighThroughput(
                GeneralEncodeHtPasses::default(),
            )),
        &GeneralEncodeMarkers::default()
            .with_packet_headers(GeneralEncodePacketHeaders::TilePartHeaders),
        &control,
        &FileWriteOptions::new(FileFormat::Jph, FileColor::Srgb),
    )
    .expect("a high-throughput file");
    vec![file, packed, high_throughput]
});

fn a_box(name: &[u8; 4], contents: &[u8]) -> Vec<u8> {
    let length = u32::try_from(contents.len() + 8).expect("a small box");
    [&length.to_be_bytes(), name, contents].concat()
}

/// What a decode of a spoilt sample may cost.
pub fn decode_a_little(image: &[u8]) -> Result<Image> {
    let mut limits = DecodeLimits::default().with_max_threads(1);
    limits.max_output_samples = 1 << 16;
    decode(image, &DecodeOptions::default().with_limits(limits))
}

pub fn codestream_limits() -> Part1SourceIndexLimits {
    Part1SourceIndexLimits::default()
        .with_header_bytes(1 << 16)
        .with_markers(512)
        .with_tile_parts(256)
}

/// The most precincts of an image that is looked at whole.
const MOST_PRECINCTS: u64 = 1 << 12;

/// An image as a server has it.
pub struct Served<'a> {
    pub index: DataBinIndex<SliceSource<'a>>,
    pub tiles: Vec<TileBins>,
}

impl<'a> Served<'a> {
    /// None for what is no image, or not a small one.
    pub fn new(image: &'a [u8]) -> Option<Self> {
        let limits = SourceFileLimits::default()
            .with_boxes(
                FileMetadataLimits::default()
                    .with_max_boxes(256)
                    .with_max_bytes(1 << 16),
            )
            .with_codestream(codestream_limits());
        let index = DataBinIndex::open_with_limits(SliceSource::new(image), limits).ok()?;
        let [across, down] = index.tile_grid();
        if across.checked_mul(down).is_none_or(|tiles| tiles > 64) {
            return None;
        }
        let all = index.tiles().ok()?;
        let mut tiles = Vec::new();
        for tile in 0..across * down {
            tiles.push(all.bins(tile).ok()??);
        }
        assert!(all.bins(across * down).is_ok_and(|tile| tile.is_none()));
        drop(all);
        Some(Self { index, tiles })
    }

    fn of_precinct(&self, precinct: u64) -> Option<&TileBins> {
        self.tiles.get(precinct as usize % self.tiles.len())
    }

    /// Every precinct, or None when they are many.
    pub fn precincts(&self) -> Option<Vec<u64>> {
        let mut found = Vec::new();
        for tile in &self.tiles {
            for component in 0..self.index.component_count() {
                for resolution in 0..33 {
                    let Some([across, down]) = tile.precinct_grid(component, resolution) else {
                        break;
                    };
                    let count = u64::from(across) * u64::from(down);
                    if found.len() as u64 + count > MOST_PRECINCTS {
                        return None;
                    }
                    for position in 0..count {
                        let place = emuella_j2k::PrecinctPlace {
                            tile: tile.tile(),
                            component,
                            resolution,
                            position: position as u32,
                        };
                        let precinct = tile.precinct(place).expect("a precinct in its grid");
                        assert_eq!(tile.place(precinct), Some(place));
                        found.push(precinct);
                    }
                }
            }
        }
        Some(found)
    }

    pub fn read(&self, key: BinKey, range: Range<u64>) -> Vec<u8> {
        let mut bytes = vec![0; (range.end - range.start) as usize];
        let found = match data_bin(key) {
            DataBin::Precinct(precinct) => {
                let tile = self.of_precinct(precinct).expect("a tile");
                self.index
                    .read_precinct(tile, precinct, range.start, &mut bytes)
            }
            bin => self.index.read(bin, range.start, &mut bytes),
        };
        assert!(found.expect("bytes that the index has found"), "{key:?}");
        bytes
    }

    pub fn whole(&self, key: BinKey) -> Vec<u8> {
        self.read(key, 0..self.length(key).expect("a bin of the image"))
    }

    /// None when the window needs more than a server would plan.
    pub fn plan(&self, kind: StreamKind, window: &DataBinWindow) -> Option<Vec<Step>> {
        let boxes = self.index.window_boxes();
        let plan = self.index.tiles().ok()?.plan(window).ok()?;
        let of_image: Vec<DataBinStep> = match kind {
            StreamKind::Jpp => plan.precinct_steps().take(1 << 14).collect(),
            StreamKind::Jpt => std::iter::once(DataBinStep {
                bin: DataBin::MainHeader,
                amount: DataBinAmount::Whole,
            })
            .chain(plan.tiles().iter().map(|&tile| DataBinStep {
                bin: DataBin::Tile(tile),
                amount: DataBinAmount::Bytes(self.tiles[tile as usize].window_end(window)),
            }))
            .collect(),
        };
        let steps = boxes.into_iter().chain(of_image).map(|step| Step {
            key: bin_key(step.bin),
            amount: match step.amount {
                DataBinAmount::Bytes(bytes) => Amount::Bytes(bytes),
                DataBinAmount::Layers(layers) => Amount::Layers(layers),
                _ => Amount::Whole,
            },
        });
        Some(steps.collect())
    }

    /// Every bin of one form of stream, or None when they are many.
    pub fn bins(&self, form: DataBinForm) -> Option<Vec<BinKey>> {
        let mut bins = vec![BinKey { class: 6, id: 0 }];
        let boxes = (0..).take_while(|&bin| self.index.length(DataBin::Metadata(bin)).is_some());
        bins.extend(boxes.take(1 << 10).map(|id| BinKey { class: 8, id }));
        let tiles = 0..self.tiles.len() as u64;
        match form {
            DataBinForm::Tiles => bins.extend(tiles.map(BinKey::tile)),
            _ => {
                bins.extend(tiles.map(|id| BinKey { class: 2, id }));
                let precincts = self.precincts()?;
                bins.extend(precincts.into_iter().map(|id| BinKey { class: 0, id }));
            }
        }
        Some(bins)
    }
}

pub fn bin_key(bin: DataBin) -> BinKey {
    let (class, id) = match bin {
        DataBin::Precinct(precinct) => (0, precinct),
        DataBin::TileHeader(tile) => (2, tile.into()),
        DataBin::Tile(tile) => (4, tile.into()),
        DataBin::MainHeader => (6, 0),
        DataBin::Metadata(number) => (8, number),
        _ => unreachable!(),
    };
    BinKey { class, id }
}

fn data_bin(key: BinKey) -> DataBin {
    match key.class {
        0 => DataBin::Precinct(key.id),
        2 => DataBin::TileHeader(key.id as u32),
        4 => DataBin::Tile(key.id as u32),
        6 => DataBin::MainHeader,
        _ => DataBin::Metadata(key.id),
    }
}

impl Layout for Served<'_> {
    fn place(&self, precinct: u64) -> Option<PrecinctPlace> {
        let place = self.of_precinct(precinct)?.place(precinct)?;
        Some(PrecinctPlace {
            tile: place.tile.into(),
            component: place.component.into(),
            resolution: place.resolution.into(),
            position: place.position.into(),
        })
    }
    fn precinct(&self, place: PrecinctPlace) -> Option<u64> {
        let tile = self.tiles.get(usize::try_from(place.tile).ok()?)?;
        tile.precinct(emuella_j2k::PrecinctPlace {
            tile: tile.tile(),
            component: place.component.try_into().ok()?,
            resolution: place.resolution.try_into().ok()?,
            position: place.position.try_into().ok()?,
        })
    }
    fn tiles_across(&self) -> u64 {
        self.index.tile_grid()[0].into()
    }
    fn precincts_across(&self, tile: u64, component: u64, resolution: u64) -> Option<u64> {
        let tile = self.tiles.get(usize::try_from(tile).ok()?)?;
        let [across, _] =
            tile.precinct_grid(component.try_into().ok()?, resolution.try_into().ok()?)?;
        Some(across.into())
    }
    fn layer_end(&self, precinct: u64, layers: u64) -> Option<u64> {
        self.of_precinct(precinct)?.layer_end(precinct, layers)
    }
    fn tile_parts(&self, tile: u64) -> Option<u64> {
        let tile = self.tiles.get(usize::try_from(tile).ok()?)?;
        Some(tile.tile_parts().into())
    }
    fn tile_part(&self, tile: u64, part: u64) -> Option<[u64; 2]> {
        let tile = self.tiles.get(usize::try_from(tile).ok()?)?;
        tile.tile_part(part.try_into().ok()?)
    }
}

impl Bins for Served<'_> {
    fn length(&self, key: BinKey) -> Option<u64> {
        match data_bin(key) {
            DataBin::Precinct(precinct) => self.layer_end(precinct, u64::MAX),
            bin => self.index.length(bin),
        }
    }
    fn boundary(&self, key: BinKey, position: u64) -> u64 {
        let boundary = match data_bin(key) {
            DataBin::Precinct(precinct) => {
                let tile = self.of_precinct(precinct).expect("a tile");
                let layers = tile.layers_complete(precinct, position);
                tile.layer_end(precinct, layers.expect("a precinct").into())
            }
            bin => self.index.boundary(bin, position),
        };
        let boundary = boundary.expect("a bin of the image");
        assert!(boundary <= position, "{key:?}");
        boundary
    }
    fn auxiliary(&self, key: BinKey, end: u64) -> u64 {
        match data_bin(key) {
            DataBin::Precinct(precinct) => {
                let tile = self.of_precinct(precinct).expect("a tile");
                let layers = tile.layers_complete(precinct, end);
                layers.expect("a precinct").into()
            }
            DataBin::Tile(tile) => self.tiles[tile as usize].levels_missing(end).into(),
            _ => 0,
        }
    }
}

pub fn empty_cache(kind: StreamKind) -> Cache {
    let limits = CacheLimits {
        bytes: 1 << 20,
        bins: 1 << 14,
        ranges_per_bin: 16,
        max_bin_length: 1 << 20,
    };
    let mut cache = Cache::for_stream(kind, limits);
    cache.bind_identity(ID).expect("an identity");
    cache
}

pub fn form(kind: StreamKind) -> DataBinForm {
    match kind {
        StreamKind::Jpp => DataBinForm::Precincts,
        StreamKind::Jpt => DataBinForm::Tiles,
    }
}
