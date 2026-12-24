//! A JP2 file goes through JPIP messages from a server's data-bins to a
//! client's cache, and the client decodes what it holds after every response.
//! `emuella-jpip` and the codec do not know each other, so this joins them as
//! an application does.

use emuella_j2k::{
    ComponentLayout, DataBin, DataBinAmount, DataBinForm, DataBinIndex, DataBinRebuild,
    DataBinRebuildLimits, DataBinStep, DataBinWindow, FileColor, FileFormat, FileWriteOptions,
    GeneralEncodeComponent, GeneralEncodeControl, GeneralEncodeImage, GeneralEncodeLayers,
    GeneralEncodeMarkers, GeneralEncodeOptions, GeneralEncodeTileParts, HeldDataBin, Image,
    ImageData, PartialDecodeOptions, Region, SliceSource, TileBins, decode_partial,
    encode_general_file, rebuild_file,
};
use emuella_jpip::{
    Amount, BinKey, Bins, Cache, CacheLimits, Decoder, EndReason, Event, Layout, Next,
    PrecinctPlace, Responder, ResponseLimits, ServerModel, Step, StreamKind, encode_end,
};

const WIDTH: u32 = 75;
const HEIGHT: u32 = 52;
const TILES_ACROSS: u64 = 2;

/// Three components in four tiles, with three layers.
fn file() -> Vec<u8> {
    let planes = [3_u32, 5, 11].map(|step| {
        (0..HEIGHT)
            .flat_map(|y| (0..WIDTH).map(move |x| (x * step + y * y / 7 + (x ^ y)) as u8))
            .collect::<Vec<_>>()
    });
    let components = planes
        .each_ref()
        .map(|plane| GeneralEncodeComponent::new(8, false, plane, WIDTH as usize));
    encode_general_file(
        &GeneralEncodeImage::new(WIDTH, HEIGHT, &components),
        &GeneralEncodeOptions::default()
            .with_decomposition_levels(2)
            .with_code_block_exponents(3, 3)
            .with_precinct_exponents([(4, 4); 33])
            .with_component_transform(true)
            .with_tile_size(40, 30)
            .with_tile_parts(GeneralEncodeTileParts::ByResolution),
        &GeneralEncodeMarkers::default()
            .with_quality_layers(GeneralEncodeLayers::Passes(&[4, 11, 255])),
        &GeneralEncodeControl::default(),
        &FileWriteOptions::new(FileFormat::Jp2, FileColor::Srgb),
    )
    .unwrap()
}

/// The file as a server has it.
struct Served<'a> {
    index: DataBinIndex<SliceSource<'a>>,
    tiles: Vec<TileBins>,
}

impl<'a> Served<'a> {
    fn new(file: &'a [u8]) -> Self {
        let index = DataBinIndex::open(SliceSource::new(file)).unwrap();
        let tiles = index.tiles().unwrap();
        let tiles = (0..).map_while(|tile| tiles.bins(tile).unwrap()).collect();
        Self { index, tiles }
    }

    fn of_precinct(&self, precinct: u64) -> Option<&TileBins> {
        self.tiles.get(precinct as usize % self.tiles.len())
    }

    fn read(&self, key: BinKey, range: std::ops::Range<u64>) -> Vec<u8> {
        let mut bytes = vec![0; (range.end - range.start) as usize];
        let found = match data_bin(key) {
            DataBin::Precinct(precinct) => {
                let tile = self.of_precinct(precinct).unwrap();
                self.index
                    .read_precinct(tile, precinct, range.start, &mut bytes)
            }
            bin => self.index.read(bin, range.start, &mut bytes),
        };
        assert!(found.unwrap());
        bytes
    }

    fn plan(&self, kind: StreamKind, window: &DataBinWindow) -> Vec<Step> {
        let boxes = self.index.window_boxes();
        let plan = self.index.tiles().unwrap().plan(window).unwrap();
        let of_image: Vec<DataBinStep> = match kind {
            StreamKind::Jpp => plan.precinct_steps().collect(),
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
        let steps = boxes.into_iter().chain(of_image);
        steps
            .map(|step| Step {
                key: bin_key(step.bin),
                amount: match step.amount {
                    DataBinAmount::Bytes(bytes) => Amount::Bytes(bytes),
                    DataBinAmount::Layers(layers) => Amount::Layers(layers),
                    _ => Amount::Whole,
                },
            })
            .collect()
    }
}

fn bin_key(bin: DataBin) -> BinKey {
    let (class, id) = match bin {
        DataBin::Precinct(precinct) => (0, precinct),
        DataBin::TileHeader(tile) => (2, tile.into()),
        DataBin::Tile(tile) => return BinKey::tile(tile.into()),
        DataBin::MainHeader => (6, 0),
        DataBin::Metadata(number) => (8, number),
        _ => unreachable!(),
    };
    BinKey::new(class, id).unwrap()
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
        TILES_ACROSS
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
        match data_bin(key) {
            DataBin::Precinct(precinct) => {
                let tile = self.of_precinct(precinct).unwrap();
                let layers = tile.layers_complete(precinct, position).unwrap();
                tile.layer_end(precinct, layers.into()).unwrap()
            }
            bin => self.index.boundary(bin, position).unwrap(),
        }
    }
    fn auxiliary(&self, key: BinKey, end: u64) -> u64 {
        match data_bin(key) {
            DataBin::Precinct(precinct) => {
                let tile = self.of_precinct(precinct).unwrap();
                tile.layers_complete(precinct, end).unwrap().into()
            }
            DataBin::Tile(tile) => self.tiles[tile as usize].levels_missing(end).into(),
            _ => 0,
        }
    }
}

fn empty_cache(kind: StreamKind) -> Cache {
    let mut cache = Cache::for_stream(
        kind,
        CacheLimits {
            bytes: 1 << 20,
            bins: 4096,
            ranges_per_bin: 16,
            max_bin_length: 1 << 20,
        },
    );
    cache.bind_identity("picture").unwrap();
    cache
}

/// One response of at most `len` bytes, put in the client's cache.
fn respond(
    served: &Served<'_>,
    plan: &[Step],
    len: Option<u64>,
    model: &mut ServerModel,
    cache: &mut Cache,
    kind: StreamKind,
) -> EndReason {
    let limits = ResponseLimits {
        message_bytes: 100,
        len,
        ..ResponseLimits::default()
    };
    let mut responder = Responder::new(plan.iter().copied(), limits, EndReason::WindowDone);
    let mut decoder = Decoder::for_stream(kind, 1 << 16);
    let mut take = |bytes: &[u8]| {
        decoder
            .push(bytes, |event| match event {
                Event::Data(message) => cache.insert(message),
                Event::End { .. } => Ok(()),
            })
            .unwrap();
    };
    loop {
        match responder.next(served, model).unwrap() {
            Next::Message(piece) => {
                take(&piece.header);
                take(&served.read(piece.key, piece.start..piece.end));
            }
            Next::End(reason) => {
                take(&encode_end(reason.code()));
                return reason;
            }
        }
    }
}

fn rebuild(cache: &Cache, kind: StreamKind) -> DataBinRebuild {
    let form = match kind {
        StreamKind::Jpp => DataBinForm::Precincts,
        StreamKind::Jpt => DataBinForm::Tiles,
    };
    let held = |bin| {
        let (bytes, complete) = cache.held(bin_key(bin))?;
        Some(HeldDataBin::new(bytes, complete))
    };
    rebuild_file(&held, form, &DataBinRebuildLimits::default()).unwrap()
}

fn decode(file: &[u8], options: &PartialDecodeOptions) -> Image {
    let options = options.clone().with_target_layout(ComponentLayout::Planar);
    decode_partial(file, &options).unwrap()
}

fn squared_error(one: &Image, other: &Image) -> u64 {
    let (ImageData::Planes(one), ImageData::Planes(other)) = (&one.data, &other.data) else {
        panic!("the planes were asked for");
    };
    let samples = one.iter().flatten().zip(other.iter().flatten());
    samples
        .map(|(one, other)| u64::from(one.abs_diff(*other)).pow(2))
        .sum()
}

/// The whole image, a little at a time: whatever has come gives a picture, and
/// all of it gives the original samples.
#[test]
fn a_picture_gets_better_until_it_is_the_original() {
    let file = file();
    let served = Served::new(&file);
    let everything = PartialDecodeOptions::default();
    let original = decode(&file, &everything);
    let window = DataBinWindow::new(0, [0, 0], [WIDTH.into(), HEIGHT.into()]);
    for kind in [StreamKind::Jpp, StreamKind::Jpt] {
        let plan = served.plan(kind, &window);
        let (mut model, mut cache) = (ServerModel::new(4096), empty_cache(kind));
        let (mut pictures, mut packets, mut errors) = (0, 0, Vec::new());
        loop {
            let reason = respond(&served, &plan, Some(700), &mut model, &mut cache, kind);
            match rebuild(&cache, kind) {
                // No picture is taken back.
                DataBinRebuild::Waiting(_) => assert_eq!(pictures, 0),
                DataBinRebuild::Rebuilt(image) => {
                    assert!(image.packets >= packets, "{kind:?}");
                    (pictures, packets) = (pictures + 1, image.packets);
                    let picture = decode(&image.bytes, &everything);
                    errors.push(squared_error(&picture, &original));
                    if reason == EndReason::WindowDone {
                        assert!(image.is_complete(), "{kind:?}");
                        assert_eq!(picture, original, "{kind:?}");
                    }
                }
                _ => unreachable!(),
            }
            if reason == EndReason::WindowDone {
                break;
            }
        }
        assert!(pictures > 5, "{kind:?}: {pictures}");
        // Not each step alone is nearer to the original, but the steps are.
        let quarter = &errors[errors.len() / 4];
        assert!(errors[0] > *quarter && *quarter > 0, "{kind:?}: {errors:?}");
        assert_eq!(errors.last(), Some(&0));
    }
}

/// A client that asked for one region has that region of the original.
#[test]
fn a_window_is_that_of_the_original() {
    let file = file();
    let served = Served::new(&file);
    let window = DataBinWindow::new(0, [33, 4], [58, 21]);
    let region = Region {
        x: 33,
        y: 4,
        width: 25,
        height: 17,
    };
    let options = PartialDecodeOptions::default().with_region(Some(region));
    for kind in [StreamKind::Jpp, StreamKind::Jpt] {
        let plan = served.plan(kind, &window);
        let (mut model, mut cache) = (ServerModel::new(4096), empty_cache(kind));
        let reason = respond(&served, &plan, None, &mut model, &mut cache, kind);
        assert_eq!(reason, EndReason::WindowDone);
        let DataBinRebuild::Rebuilt(image) = rebuild(&cache, kind) else {
            panic!("the headers are part of every window");
        };
        // Two of the four tiles are not in the window.
        assert!(!image.is_complete());
        assert!(image.absent_packets > 0);
        assert_eq!(decode(&image.bytes, &options), decode(&file, &options));
    }
}
