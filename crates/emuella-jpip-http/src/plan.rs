//! From a request to the parts of the data-bins that answer it, in the order in
//! which they go out.

use crate::{catalogue::Target, view::bin_key};
use emuella_j2k::{
    DataBinAmount, DataBinBoxAmount, DataBinBoxes, DataBinStep, DataBinWindow, TileBins, WindowPlan,
};
use emuella_jpip::{
    Amount, BinKey, BoxLimit, ImageArea, IndexRange, MetadataRequest, Query, Step, StreamKind,
    Window,
};
use std::{iter::Peekable, sync::Arc};

/// The kinds of box that one request may ask for.
const MOST_BOX_TYPES: usize = 64;

/// What a request wants.
pub(crate) struct Wanted {
    /// None without a frame size, and when metadata alone is wanted.
    pub window: Option<Window>,
    /// The same for the codec, and empty where that has none.
    pub region: DataBinWindow,
    /// The components to serve, when the request names some that are not there.
    pub fewer_components: Option<Vec<IndexRange>>,
    /// Metadata to go before the image, and after it.
    boxes: [Vec<Step>; 2],
    metadata_only: bool,
}

impl Wanted {
    /// None when the request asks for more kinds of box than the server looks
    /// for.
    pub fn new(target: &Target, query: &Query) -> Option<Self> {
        let window = Window::for_query(area(target), query);
        let (start, end) = window.map_or(([0; 2], [0; 2]), |window| window.on_grid());
        let reduce = window.map_or(0, |window| window.reduce);
        let (components, fewer_components) = components(target, query);
        let layers = query.layers.map(|most| most.try_into().unwrap_or(u16::MAX));
        let region = DataBinWindow::new(reduce.try_into().unwrap_or(u8::MAX), start, end)
            .with_components(components)
            .with_layers(layers);
        let request = query.metareq.as_ref();
        let kinds = request.map_or(0, |request| {
            request.groups.iter().map(|group| group.boxes.len()).sum()
        });
        (kinds <= MOST_BOX_TYPES).then(|| Self {
            window,
            region,
            fewer_components,
            boxes: [true, false].map(|first| {
                request.map_or_else(Vec::new, |request| boxes(target, request, first))
            }),
            metadata_only: request.is_some_and(|request| request.only),
        })
    }

    /// Everything to go through, with the image as `plan` has it.
    pub fn items<'a>(
        &'a self,
        target: &Target,
        plan: &'a WindowPlan,
        kind: StreamKind,
    ) -> Box<dyn Iterator<Item = Item> + 'a> {
        let [before, after] = [0, 1].map(|at| self.boxes[at].iter().copied().map(Item::Step));
        if self.metadata_only {
            return Box::new(before.chain(after));
        }
        let implied = steps(target.index.window_boxes().into_iter());
        let image: Box<dyn Iterator<Item = Item>> = match kind {
            StreamKind::Jpp => Box::new(steps(plan.precinct_steps())),
            StreamKind::Jpt => {
                let header = Step {
                    key: BinKey { class: 6, id: 0 },
                    amount: Amount::Whole,
                };
                let tiles = plan.tiles().iter().map(|&tile| Item::Tile(tile));
                Box::new(std::iter::once(Item::Step(header)).chain(tiles))
            }
        };
        Box::new(before.chain(implied).chain(image).chain(after))
    }
}

fn area(target: &Target) -> ImageArea {
    // The edges of an image are of 32 bits (15444-1 B.2).
    let [start, end] = target
        .index
        .image_area()
        .map(|corner| corner.map(|edge| edge.try_into().unwrap_or(u32::MAX)));
    ImageArea { start, end }
}

/// The components that a request names, unless it wants all of them, and what
/// to say when it names one that is not there.
fn components(target: &Target, query: &Query) -> (Option<Vec<u16>>, Option<Vec<IndexRange>>) {
    let Some(asked) = &query.comps else {
        return (None, None);
    };
    let count = u64::from(target.index.component_count());
    let mut asked = asked.clone();
    asked.sort_unstable_by_key(|range| range.first);
    let mut runs: Vec<[u64; 2]> = Vec::new();
    for range in &asked {
        // One past the last.
        let end = range
            .last
            .map_or(count, |last| last.saturating_add(1).min(count));
        match runs.last_mut() {
            Some(run) if range.first <= run[1] => run[1] = run[1].max(end),
            _ if range.first < end => runs.push([range.first, end]),
            _ => {}
        }
    }
    let beyond = |range: &IndexRange| range.first.max(range.last.unwrap_or(0)) >= count;
    let served = (!runs.is_empty() && asked.iter().any(beyond)).then(|| {
        let range = |run: &[u64; 2]| IndexRange {
            first: run[0],
            last: Some(run[1] - 1),
        };
        runs.iter().map(range).collect()
    });
    if runs == [[0, count]] {
        return (None, served);
    }
    let all = runs.iter().flat_map(|run| run[0]..run[1]);
    (
        Some(all.map(|component| component as u16).collect()),
        served,
    )
}

fn boxes(target: &Target, request: &MetadataRequest, first: bool) -> Vec<Step> {
    let mut wanted = Vec::new();
    for group in &request.groups {
        let boxes = group.boxes.iter().filter(|wanted| wanted.first == first);
        wanted.extend(boxes.map(|wanted| {
            DataBinBoxes::new(wanted.box_type)
                .with_bin(group.root.unwrap_or(0))
                .with_depth(group.depth)
                .with_amount(match wanted.limit {
                    BoxLimit::Whole => DataBinBoxAmount::Whole,
                    BoxLimit::Bytes(bytes) => DataBinBoxAmount::Bytes(bytes),
                    BoxLimit::Skeleton => DataBinBoxAmount::Headers,
                })
        }));
    }
    if wanted.is_empty() {
        return Vec::new();
    }
    let steps = target.index.box_steps(&wanted).into_iter();
    steps.filter_map(step).collect()
}

fn step(step: DataBinStep) -> Option<Step> {
    Some(Step {
        key: bin_key(step.bin)?,
        amount: match step.amount {
            DataBinAmount::Whole => Amount::Whole,
            DataBinAmount::Bytes(bytes) => Amount::Bytes(bytes),
            DataBinAmount::Layers(layers) => Amount::Layers(layers),
            _ => return None,
        },
    })
}

fn steps(all: impl Iterator<Item = DataBinStep>) -> impl Iterator<Item = Item> {
    all.filter_map(step).map(Item::Step)
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Item {
    Step(Step),
    /// As much of a tile as the window needs, which only its packets tell.
    Tile(u32),
}

/// A plan that is worked through a part at a time. What needs the packets of a
/// tile comes only while that tile is at hand.
pub(crate) struct Parts<'a> {
    target: &'a Target,
    region: &'a DataBinWindow,
    items: Peekable<Box<dyn Iterator<Item = Item> + 'a>>,
    tile: Option<u32>,
    bins: Option<Arc<TileBins>>,
    /// How much of the tile the window needs, when that is the next step.
    end: Option<u64>,
    left: usize,
}

impl<'a> Parts<'a> {
    /// The most steps of a part. The model of a session is in the hands of one
    /// request while it goes through a part.
    const STEPS: usize = 256;

    pub fn new(
        target: &'a Target,
        region: &'a DataBinWindow,
        items: Box<dyn Iterator<Item = Item> + 'a>,
    ) -> Self {
        Self {
            target,
            region,
            items: items.peekable(),
            tile: None,
            bins: None,
            end: None,
            left: 0,
        }
    }

    /// The tile that the next step needs. None when there are no more steps.
    pub fn needs(&mut self) -> Option<Option<u32>> {
        let item = *self.items.peek()?;
        Some(self.tile_of(item))
    }

    /// The tile of the part so far.
    pub fn tile(&self) -> Option<u32> {
        self.tile
    }

    /// Give the next part, with the packets of `tile`. What takes long to find
    /// is found here, before others have to wait for the model of a session.
    pub fn go_on(&mut self, tile: Option<u32>, bins: Option<Arc<TileBins>>) {
        self.end = match (self.items.peek(), &bins) {
            // The next item may be another tile already.
            (Some(Item::Tile(next)), Some(bins)) if Some(*next) == tile => {
                Some(bins.window_end(self.region))
            }
            _ => None,
        };
        (self.tile, self.bins) = (tile, bins);
        self.left = Self::STEPS;
    }

    /// Let go of the packets.
    pub fn pause(&mut self) {
        self.bins = None;
    }

    fn tile_of(&self, item: Item) -> Option<u32> {
        match item {
            Item::Step(step) => (step.key.class == 0).then(|| self.target.tile_of(step.key.id)),
            Item::Tile(tile) => Some(tile),
        }
    }
}

impl Iterator for Parts<'_> {
    type Item = Step;

    fn next(&mut self) -> Option<Step> {
        while self.left > 0 {
            let item = *self.items.peek()?;
            let tile = self.tile_of(item);
            if tile.is_some() && tile != self.tile {
                return None;
            }
            self.items.next();
            self.left -= 1;
            // A codestream may be without some of its tiles.
            let step = match (item, &self.bins) {
                (Item::Step(step), _) if tile.is_none() => {
                    self.target.length(step.key).map(|_| step)
                }
                (Item::Step(step), Some(_)) => Some(step),
                (Item::Tile(tile), Some(bins)) => Some(Step {
                    key: BinKey::tile(tile.into()),
                    amount: Amount::Bytes(
                        self.end
                            .take()
                            .unwrap_or_else(|| bins.window_end(self.region)),
                    ),
                }),
                (_, None) => None,
            };
            if step.is_some() {
                return step;
            }
        }
        None
    }
}
