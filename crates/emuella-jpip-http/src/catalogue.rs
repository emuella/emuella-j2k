//! The images that a server has.

use emuella_j2k::{
    CodestreamSource, DataBin, DataBinIndex, J2kError, SourceError, SourceFileLimits,
};
use std::{collections::BTreeMap, fmt};

/// The images that a server offers, each under a name.
///
/// A client gives a name, either as the `target` of its request or as the path
/// of the URL without its first `/`. It is looked up here and nowhere else.
#[derive(Default)]
pub struct Catalogue {
    pub(crate) targets: Vec<Target>,
    names: BTreeMap<String, usize>,
    ids: BTreeMap<String, usize>,
}

impl Catalogue {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Offer the raw codestream, or the JP2 or JPH file, that `source` holds.
    ///
    /// `id` is what clients know these very bytes by (C.2.4). It must change
    /// whenever they do, or a client joins parts of different images, so make
    /// it from the contents, or from what changes with them. `source` must not
    /// change while the server runs.
    ///
    /// # Errors
    /// See [`CatalogueError`]. The catalogue is then as before.
    pub fn add(
        &mut self,
        name: &str,
        id: &str,
        source: impl CodestreamSource + 'static,
    ) -> Result<(), CatalogueError> {
        self.add_with_limits(name, id, source, SourceFileLimits::default())
    }

    /// As [`Self::add`], keeping no more of the image's headers than `limits`
    /// allow.
    ///
    /// # Errors
    /// As for [`Self::add`].
    pub fn add_with_limits(
        &mut self,
        name: &str,
        id: &str,
        source: impl CodestreamSource + 'static,
        limits: SourceFileLimits,
    ) -> Result<(), CatalogueError> {
        if name.is_empty() || name.starts_with('/') || name.chars().any(char::is_control) {
            return Err(CatalogueError::Name);
        }
        // What the text has for an identifier: a token that a header can hold.
        // 0 is what a client says that knows none.
        let fits = |byte: u8| byte.is_ascii_alphanumeric() || b"-._".contains(&byte);
        if id.is_empty() || id.len() > 255 || id == "0" || !id.bytes().all(fits) {
            return Err(CatalogueError::Id);
        }
        if self.names.contains_key(name) || self.ids.contains_key(id) {
            return Err(CatalogueError::Taken);
        }
        let target = Target::open(id, Source(Box::new(source)), limits)?;
        self.names.insert(name.into(), self.targets.len());
        self.ids.insert(id.into(), self.targets.len());
        self.targets.push(target);
        Ok(())
    }

    /// The number of images.
    #[must_use]
    pub fn len(&self) -> usize {
        self.targets.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.targets.is_empty()
    }

    pub(crate) fn by_name(&self, name: &str) -> Option<usize> {
        self.names.get(name).copied()
    }

    pub(crate) fn by_id(&self, id: &str) -> Option<usize> {
        self.ids.get(id).copied()
    }
}

/// Why an image cannot be offered.
#[derive(Debug)]
#[non_exhaustive]
pub enum CatalogueError {
    /// The name is empty, starts with `/` or has a control character.
    Name,
    /// The identifier is empty, `0`, longer than 255 characters, or has one
    /// other than letters, digits, `-`, `.` and `_` of ASCII.
    Id,
    /// Another image has the name or the identifier.
    Taken,
    /// The image cannot be served.
    Image(J2kError),
}

impl From<J2kError> for CatalogueError {
    fn from(error: J2kError) -> Self {
        Self::Image(error)
    }
}

impl fmt::Display for CatalogueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Name => f.write_str("unusable name for a JPIP target"),
            Self::Id => f.write_str("unusable identifier for a JPIP target"),
            Self::Taken => f.write_str("name or identifier of another JPIP target"),
            Self::Image(error) => write!(f, "JPIP target: {error}"),
        }
    }
}

impl std::error::Error for CatalogueError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Image(error) => Some(error),
            _ => None,
        }
    }
}

pub(crate) struct Source(Box<dyn CodestreamSource>);

impl CodestreamSource for Source {
    fn len(&self) -> Result<u64, SourceError> {
        self.0.len()
    }
    fn read_exact_at(&self, offset: u64, destination: &mut [u8]) -> Result<(), SourceError> {
        self.0.read_exact_at(offset, destination)
    }
}

pub(crate) struct Target {
    pub id: String,
    pub index: DataBinIndex<Source>,
    pub tiles_across: u64,
    pub tile_count: u64,
    /// Where each tile-part of each tile ends in the data-bin of the tile.
    part_ends: Vec<Vec<u64>>,
}

impl Target {
    fn open(id: &str, source: Source, limits: SourceFileLimits) -> Result<Self, J2kError> {
        let index = DataBinIndex::open_with_limits(source, limits)?;
        // The server relies on this later.
        index.tiles()?;
        let [across, down] = index.tile_grid().map(u64::from);
        let part_ends = (0..across * down)
            .map(|tile| part_ends(&index, DataBin::Tile(tile as u32)))
            .collect();
        Ok(Self {
            id: id.into(),
            index,
            tiles_across: across,
            tile_count: across * down,
            part_ends,
        })
    }

    pub fn tile_parts(&self, tile: u64) -> Option<u64> {
        let ends = self.part_ends.get(usize::try_from(tile).ok()?)?;
        (!ends.is_empty()).then_some(ends.len() as u64)
    }

    pub fn tile_part(&self, tile: u64, part: u64) -> Option<[u64; 2]> {
        let ends = self.part_ends.get(usize::try_from(tile).ok()?)?;
        let part = usize::try_from(part).ok()?;
        let end = *ends.get(part)?;
        Some([part.checked_sub(1).map_or(0, |before| ends[before]), end])
    }
}

/// From the last back, as each boundary is asked for by a place after it.
fn part_ends(index: &DataBinIndex<Source>, tile: DataBin) -> Vec<u64> {
    let mut ends = Vec::new();
    let mut end = index.length(tile).unwrap_or(0);
    while end > 0 {
        ends.push(end);
        end = index.boundary(tile, end - 1).unwrap_or(0);
    }
    ends.reverse();
    ends
}
