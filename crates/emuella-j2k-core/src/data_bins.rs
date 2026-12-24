//! The JPIP data-bins (ISO/IEC 15444-9:2023 A.3) of a raw codestream or of a
//! JP2 or JPH file, read through positioned reads.
//!
//! It finds data-bins and what a view window or a request for boxes needs of
//! them, and makes a codestream or a file of the data-bins that a client
//! holds. It knows nothing of requests, sessions or messages, which are
//! `emuella-jpip`'s. `docs/jpip.md` gives the readings chosen.

mod metadata;
mod rebuild;
#[cfg(test)]
mod tests;

pub use codestream::{
    DataBin, DataBinAmount, DataBinForm, DataBinStep, DataBinWindow, HeldDataBin, PrecinctPlace,
    TileBins, WindowPlan,
};
pub use metadata::{DataBinBoxAmount, DataBinBoxes};
pub use rebuild::{
    DataBinRebuild, DataBinRebuildLimits, RebuiltImage, rebuild_codestream, rebuild_file,
};

use crate::*;
use alloc::vec::Vec;
use codestream::source::SubrangeSource;
use metadata::MetadataBins;
use source_file::codestream_error;

/// The data-bins of a raw, JP2 or JPH codestream that the general decoder
/// reads.
///
/// Opening keeps the headers of the codestream and the places of the file's
/// boxes. [`Self::tiles`] then finds the packets of a tile, or what a view
/// window needs, and the caller keeps what it wants to use again. No
/// packet body and no box is kept.
///
/// ```
/// use emuella_j2k_core::{
///     DataBin, DataBinIndex, DataBinWindow, GeneralEncodeComponent, GeneralEncodeImage,
///     GeneralEncodeOptions, SliceSource, encode_general,
/// };
///
/// let component = GeneralEncodeComponent::new(8, false, &[1, 2, 3, 4], 2);
/// let image = GeneralEncodeImage::new(2, 2, core::slice::from_ref(&component));
/// let codestream = encode_general(&image, &GeneralEncodeOptions::default())?;
///
/// let index = DataBinIndex::open(SliceSource::new(&codestream))?;
/// let tiles = index.tiles()?;
/// let plan = tiles.plan(&DataBinWindow::new(0, [0, 0], [2, 2]))?;
/// let mut sent = 0;
/// for step in plan.precinct_steps() {
///     if let DataBin::Precinct(precinct) = step.bin {
///         let tile = tiles.bins(0)?.expect("there is one tile");
///         let mut bytes = vec![0; tile.layer_end(precinct, 1).unwrap() as usize];
///         assert!(index.read_precinct(&tile, precinct, 0, &mut bytes)?);
///         sent += bytes.len();
///     }
/// }
/// assert!(sent > 0);
/// # Ok::<(), emuella_j2k_core::J2kError>(())
/// ```
pub struct DataBinIndex<S> {
    codestream: codestream::GeneralPart1Source<SubrangeSource<S>>,
    /// The codestream's offset and length in the source.
    place: (u64, u64),
    metadata: MetadataBins,
}

impl<S: CodestreamSource> DataBinIndex<S> {
    /// Open `source` with the default [`SourceFileLimits`].
    ///
    /// # Errors
    /// As for [`Self::open_with_limits`].
    pub fn open(source: S) -> Result<Self> {
        Self::open_with_limits(source, SourceFileLimits::default())
    }

    /// Open `source`, keeping no more of its headers than `limits` allow.
    /// [`FileMetadataLimits::max_boxes`] bounds the boxes inside others too.
    ///
    /// # Errors
    /// [`J2kError::Unsupported`] for a codestream that the general decoder
    /// does not read, and for a file that has more than one. Otherwise as for
    /// [`SourceDecoder::open_with_limits`] and
    /// [`SourceFileDecoder::open_with_limits`].
    pub fn open_with_limits(source: S, limits: SourceFileLimits) -> Result<Self> {
        let source_error =
            |error: codestream::source::SourceError| map_codestream_error(error.into());
        let length = source.len().map_err(source_error)?;
        let mut start = [0; 2];
        if length >= 2 {
            source.read_exact_at(0, &mut start).map_err(source_error)?;
        }
        if start == [0xff, 0x4f] {
            let place = (0, length);
            let range = SubrangeSource::new(source, 0, length).map_err(source_error)?;
            let codestream = codestream::GeneralPart1Source::open(range, limits.codestream)
                .map_err(|error| codestream_error(map_codestream_error(error), place))?;
            return Ok(Self {
                codestream,
                place,
                metadata: MetadataBins::default(),
            });
        }
        let (codestream, places) =
            SourceFileDecoder::open_with_limits(source, limits)?.into_codestream();
        let [place] = places[..] else {
            return Err(unsupported(
                UnsupportedFeature::ContainerBox,
                "data-bins are served of a file with one contiguous codestream",
            ));
        };
        let metadata =
            MetadataBins::open(codestream.source().inner(), length, limits.boxes.max_boxes)?;
        Ok(Self {
            codestream,
            place,
            metadata,
        })
    }

    /// The source this index reads.
    pub fn source(&self) -> &S {
        self.codestream.source().inner()
    }

    /// The first column and row of the image on the reference grid, and one
    /// past the last.
    #[must_use]
    pub fn image_area(&self) -> [[u64; 2]; 2] {
        let siz = &self.codestream.codestream().siz;
        [
            [siz.image_origin_x, siz.image_origin_y].map(u64::from),
            [siz.reference_grid_width, siz.reference_grid_height].map(u64::from),
        ]
    }

    /// The number of codestream components.
    #[must_use]
    pub fn component_count(&self) -> u16 {
        self.codestream.codestream().siz.component_count()
    }

    /// The number of tiles across and down. Tiles are numbered in raster order,
    /// and the number of a precinct's data-bin, divided by the number of tiles,
    /// leaves that of its tile (A.3.2.1).
    #[must_use]
    pub fn tile_grid(&self) -> [u32; 2] {
        let siz = &self.codestream.codestream().siz;
        [
            (siz.reference_grid_width - siz.tile_origin_x).div_ceil(siz.tile_width),
            (siz.reference_grid_height - siz.tile_origin_y).div_ceil(siz.tile_height),
        ]
    }

    /// The tiles, with the codestream's headers resolved for all of them.
    ///
    /// # Errors
    /// [`J2kError::InvalidInput`] or [`J2kError::Unsupported`] for packed
    /// packet headers that do not fit the tile-parts.
    pub fn tiles(&self) -> Result<DataBinTiles<'_>> {
        let tiles = self
            .codestream
            .tiles()
            .map_err(|error| self.source_place(error))?;
        Ok(DataBinTiles {
            tiles,
            place: self.place,
        })
    }

    /// The length of a data-bin. `None` for one that does not exist, and for a
    /// precinct, whose length [`TileBins::layer_end`] gives.
    ///
    /// Metadata-bin 0 always exists, and is empty for a raw codestream.
    #[must_use]
    pub fn length(&self, bin: DataBin) -> Option<u64> {
        if let DataBin::Metadata(number) = bin {
            return self.metadata.length(number);
        }
        let mut length = 0;
        self.codestream
            .bin_ranges(bin, |_, part| length += part)
            .then_some(length)
    }

    /// The last natural boundary at or before `position` in a data-bin (C.7.1):
    /// the end of a tile-part in a tile, the end of a box that is not inside
    /// another in a metadata-bin, and the start and the end of any. `None` as
    /// for [`Self::length`]. In a precinct it is the end of a layer.
    #[must_use]
    pub fn boundary(&self, bin: DataBin, position: u64) -> Option<u64> {
        if let DataBin::Metadata(number) = bin {
            return self.metadata.boundary(number, position);
        }
        let parts = matches!(bin, DataBin::Tile(_));
        let (mut end, mut last) = (0, 0);
        let found = self.codestream.bin_ranges(bin, |_, length| {
            end += length;
            if parts && end <= position {
                last = end;
            }
        });
        if end <= position {
            last = end;
        }
        found.then_some(last)
    }

    /// Read the bytes of a data-bin from `offset` on into `destination`.
    /// False, with nothing read, for a data-bin that does not exist or ends
    /// before that, and for a precinct, which [`Self::read_precinct`] reads.
    ///
    /// # Errors
    /// [`J2kError::Source`] for a read that fails.
    pub fn read(&self, bin: DataBin, offset: u64, destination: &mut [u8]) -> Result<bool> {
        let source_error =
            |error: codestream::source::SourceError| map_codestream_error(error.into());
        if self
            .length(bin)
            .is_none_or(|length| offset > length || length - offset < destination.len() as u64)
        {
            return Ok(false);
        }
        if let DataBin::Metadata(number) = bin {
            self.metadata
                .copy(self.source(), number, offset, destination)
                .map_err(source_error)?;
            return Ok(true);
        }
        let (mut before, mut filled) = (0_u64, 0_usize);
        let mut result = Ok(());
        self.codestream.bin_ranges(bin, |start, length| {
            // What is left of the bin holds what is left of `destination`.
            let skip = (offset + filled as u64).saturating_sub(before);
            before += length;
            if skip >= length || filled == destination.len() || result.is_err() {
                return;
            }
            let left = destination.len() - filled;
            let take = usize::try_from(length - skip).unwrap_or(left).min(left);
            result = self
                .source()
                .read_exact_at(
                    self.place.0 + start + skip,
                    &mut destination[filled..filled + take],
                )
                .map_err(source_error);
            filled += take;
        });
        result.map(|()| true)
    }

    /// Read the bytes of a precinct's data-bin from `offset` on into
    /// `destination`. False, with nothing read, when `tile` has no such
    /// precinct or it ends before that.
    ///
    /// # Errors
    /// [`J2kError::Source`] for a read that fails.
    pub fn read_precinct(
        &self,
        tile: &TileBins,
        precinct: u64,
        offset: u64,
        destination: &mut [u8],
    ) -> Result<bool> {
        self.codestream
            .read_precinct(tile, precinct, offset, destination)
            .map_err(|error| self.source_place(error))
    }

    /// The metadata-bins that every view window needs (C.5.1): the boxes with
    /// which a client makes a picture of the codestream. For a raw codestream
    /// it is metadata-bin 0, which is empty.
    #[must_use]
    pub fn window_boxes(&self) -> Vec<DataBinStep> {
        self.metadata.window_steps()
    }

    /// The metadata-bins that hold what `requests` ask for, each once, in
    /// ascending order (C.5.2). Those that only lead to a box, through its
    /// placeholder, are among them.
    ///
    /// The codestream's own box is answered by its placeholder, as its
    /// contents are in the other data-bins.
    #[must_use]
    pub fn box_steps(&self, requests: &[DataBinBoxes]) -> Vec<DataBinStep> {
        self.metadata.steps(requests)
    }

    fn source_place(&self, error: codestream::CodestreamError) -> J2kError {
        codestream_error(map_codestream_error(error), self.place)
    }
}

/// The tiles of a [`DataBinIndex`].
pub struct DataBinTiles<'a> {
    tiles: codestream::GeneralPart1Tiles<'a>,
    place: (u64, u64),
}

impl DataBinTiles<'_> {
    /// Find every packet of one tile, or `None` when there is no such tile.
    ///
    /// This parses the tile's packet headers with the checks of a decode, and
    /// reads the tile a little at a time. It costs time in proportion to the
    /// tile's packets and code-blocks, so a caller keeps the answer.
    ///
    /// # Errors
    /// [`J2kError::Source`] for a read that fails, and otherwise the error of a
    /// decode of the tile whose packets are damaged or not supported.
    pub fn bins(&self, tile: u32) -> Result<Option<TileBins>> {
        self.tiles.bins(tile).map_err(|error| self.error(error))
    }

    /// The data-bins that `window` needs, by the headers alone.
    ///
    /// A window outside the image needs none. The plan holds every code-block
    /// that a sample of the window depends on, to the reach of the inverse
    /// wavelet and component transforms. Where a tile-component has sub-bands
    /// or kernels of ISO/IEC 15444-2, it holds every precinct of the
    /// resolutions it needs.
    ///
    /// # Errors
    /// [`J2kError::Unsupported`] for a window of more than
    /// [`WindowPlan::MAX_RUNS`] resolutions of tile-components.
    pub fn plan(&self, window: &DataBinWindow) -> Result<WindowPlan> {
        self.tiles.plan(window).map_err(|error| self.error(error))
    }

    fn error(&self, error: codestream::CodestreamError) -> J2kError {
        codestream_error(map_codestream_error(error), self.place)
    }
}
