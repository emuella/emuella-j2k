//! The metadata boxes of a file, each where its text lets it be.

use super::{JpxContents, WriteResult, boxed, put, refuse};
use crate::jpx::boxes_in_file::MAX_DEPTH;
use crate::jpx::{
    ASSOCIATION, BINARY_FILTER, GROUP, JpxEntity, JpxMetadata, JpxMetadataBox, JpxMetadataPlace,
    LABEL, NUMBER_LIST, PLAIN_METADATA,
};
use crate::{FourCc, boxes};
use alloc::collections::BTreeMap;
use alloc::vec::Vec;

const REGION_OF_INTEREST: FourCc = FourCc::new(*b"roid");
const SIGNATURE: FourCc = FourCc::new(*b"chck");
const REPRODUCTIONS: FourCc = FourCc::new(*b"drep");
/// Under either of the types that the text gives them.
const DECOMPOSED_XML: [FourCc; 2] = [FourCc::new(*b"dxml"), FourCc::new(*b"xmld")];
const XML_HEADER: [FourCc; 2] = [FourCc::new(*b"hxml"), FourCc::new(*b"xmlh")];

const PARAMETER: &str = "metadata";

/// Whether metadata of `place` states intellectual property rights in what the
/// place is about: that of the file and of its JP2 Header box is of all.
#[must_use]
pub fn codestream_rights(contents: &JpxContents<'_>, place: JpxMetadataPlace) -> bool {
    contents.metadata.iter().any(|one| {
        FourCc(one.box_type) == boxes::INTELLECTUAL_PROPERTY
            && (one.place == place
                || matches!(
                    one.place,
                    JpxMetadataPlace::File | JpxMetadataPlace::Jp2Header
                ))
    })
}

/// A place, for a map.
type Key = (u8, usize, usize);

fn key(place: JpxMetadataPlace) -> Option<Key> {
    Some(match place {
        JpxMetadataPlace::File => (0, 0, 0),
        JpxMetadataPlace::Jp2Header => (1, 0, 0),
        JpxMetadataPlace::CodestreamHeader(index) => (2, index, 0),
        JpxMetadataPlace::LayerHeader(index) => (3, index, 0),
        JpxMetadataPlace::LayerExtension(extension) => (4, extension, 0),
        JpxMetadataPlace::ExtensionCodestreamHeader { extension, header } => (5, extension, header),
        JpxMetadataPlace::ExtensionLayerHeader { extension, header } => (6, extension, header),
        JpxMetadataPlace::FragmentTable(_) | JpxMetadataPlace::MultipleCodestreams => return None,
    })
}

/// The metadata of a description, as a tree at each place.
pub(super) struct Metadata<'c> {
    boxes: &'c [JpxMetadataBox<'c>],
    /// The boxes in no other metadata box, by place.
    roots: BTreeMap<Key, Vec<usize>>,
    /// What each box has in it.
    children: Vec<Vec<usize>>,
}

impl<'c> Metadata<'c> {
    /// Check the metadata of `contents`, whose top level has `headers`
    /// Codestream Header boxes.
    pub(super) fn new(contents: &'c JpxContents<'_>, headers: usize) -> WriteResult<Self> {
        let boxes = &contents.metadata[..];
        let mut this = Self {
            boxes,
            roots: BTreeMap::new(),
            children: alloc::vec![Vec::new(); boxes.len()],
        };
        let mut depths = Vec::with_capacity(boxes.len());
        for (index, one) in boxes.iter().enumerate() {
            let Some(key) = key(one.place).filter(|_| exists(contents, headers, one.place)) else {
                return refuse(
                    PARAMETER,
                    "metadata is at a place that the file has, and not with fragments or in a \
                     group of codestreams",
                );
            };
            let Some(parent) = one.parent else {
                this.roots.entry(key).or_default().push(index);
                depths.push(0);
                continue;
            };
            let above = boxes[..index].get(parent).filter(|above| {
                above.place == one.place
                    && matches!(
                        above.contents,
                        JpxMetadata::Association | JpxMetadata::Group
                    )
            });
            if above.is_none() {
                return refuse(
                    PARAMETER,
                    "a metadata box is in an Association or Grouping box that comes before it in \
                     the list and is of the same place",
                );
            }
            if depths[parent] >= MAX_DEPTH {
                return refuse(PARAMETER, "metadata boxes are at most 32 deep");
            }
            depths.push(depths[parent] + 1);
            this.children[parent].push(index);
        }
        let numbers = Numbers::new(contents, headers)?;
        for index in 0..boxes.len() {
            this.check(index, &numbers)?;
        }
        let reproductions = |one: &&JpxMetadataBox<'_>| FourCc(one.box_type) == REPRODUCTIONS;
        if boxes.iter().filter(reproductions).count() > 1 {
            return refuse(
                PARAMETER,
                "a file has at most one Desired Reproductions box",
            );
        }
        Ok(this)
    }

    /// The box that `index` is in, Grouping boxes aside: what is in one is as
    /// if it were beside it (M.11.25, page 227).
    fn association(&self, index: usize) -> Option<usize> {
        let mut parent = self.boxes[index].parent;
        while let Some(above) = parent
            && self.boxes[above].contents == JpxMetadata::Group
        {
            parent = self.boxes[above].parent;
        }
        parent
    }

    /// Whether `index` is an Association box that begins with one of `kinds`.
    fn begins_with(&self, index: usize, kinds: &[FourCc]) -> bool {
        let first = self.children[index].first();
        self.boxes[index].contents == JpxMetadata::Association
            && first.is_some_and(|first| kinds.contains(&FourCc(self.boxes[*first].box_type)))
    }

    fn check(&self, index: usize, numbers: &Numbers<'_>) -> WriteResult<()> {
        let one = &self.boxes[index];
        let kind = FourCc(one.box_type);
        let association = self.association(index);
        let fits = match &one.contents {
            JpxMetadata::Association => kind == ASSOCIATION,
            JpxMetadata::Group => kind == GROUP,
            JpxMetadata::NumberList(_) => kind == NUMBER_LIST,
            JpxMetadata::Label(_) => kind == LABEL,
            JpxMetadata::Identified { .. } => kind == BINARY_FILTER || kind == boxes::UUID,
            JpxMetadata::Contents(_) => PLAIN_METADATA.contains(&kind),
        };
        if !fits {
            return refuse(
                PARAMETER,
                "the type of a metadata box is one of those that the text lists for its contents",
            );
        }
        let header = !matches!(
            one.place,
            JpxMetadataPlace::File
                | JpxMetadataPlace::Jp2Header
                | JpxMetadataPlace::LayerExtension(_)
        );
        if let JpxMetadata::NumberList(list) = &one.contents {
            // M.11.12 (page 214).
            if association.is_none() {
                return refuse(PARAMETER, "a Number List box is in an Association box");
            }
            if !list.iter().all(|entity| numbers.has(one.place, *entity)) {
                return refuse(
                    PARAMETER,
                    "a Number List box has the numbers of codestreams and layers of the file, \
                     and in an extension none that the text gives two meanings",
                );
            }
        }
        if kind == LABEL && association.is_none() && !header {
            // M.11.13 (page 215).
            return refuse(
                PARAMETER,
                "a Label box is in a codestream's or layer's header or in an Association box",
            );
        }
        if kind == REGION_OF_INTEREST
            && association.is_none()
            && !matches!(
                one.place,
                JpxMetadataPlace::File
                    | JpxMetadataPlace::Jp2Header
                    | JpxMetadataPlace::CodestreamHeader(_)
                    | JpxMetadataPlace::ExtensionCodestreamHeader { .. }
            )
        {
            // M.11.16 (page 217).
            return refuse(
                PARAMETER,
                "an ROI Description box is at the top level of the file, in its JP2 Header box, \
                 in a codestream's header or in an Association box",
            );
        }
        if kind == SIGNATURE {
            self.check_signature(index)?;
        }
        if DECOMPOSED_XML.contains(&kind) || XML_HEADER.contains(&kind) {
            // M.11.26 and M.11.27 (pages 227 and 228).
            let first = one
                .parent
                .filter(|parent| self.children[*parent].first() == Some(&index))
                .filter(|parent| self.boxes[*parent].contents == JpxMetadata::Association);
            let nested = |parent: usize| {
                let above = self.boxes[parent].parent;
                above.is_some_and(|above| {
                    self.begins_with(above, &DECOMPOSED_XML) || self.begins_with(above, &XML_HEADER)
                })
            };
            if !first.is_some_and(|parent| DECOMPOSED_XML.contains(&kind) || nested(parent)) {
                return refuse(
                    PARAMETER,
                    "a Decomposed XML box is the first of an Association box, and an XML Header \
                     box the first of one within that",
                );
            }
        }
        if self.begins_with(index, &DECOMPOSED_XML) || self.begins_with(index, &XML_HEADER) {
            let others = self.children[index].iter().skip(1);
            for &other in others {
                if FourCc(self.boxes[other].box_type) != boxes::XML
                    && !self.begins_with(other, &XML_HEADER)
                {
                    return refuse(
                        PARAMETER,
                        "beside a Decomposed XML or XML Header box there are only XML boxes, and \
                         Association boxes that begin with an XML Header box",
                    );
                }
            }
        }
        Ok(())
    }

    /// M.11.17 (pages 220 and 221): the type of signature is one that the text
    /// lists, and one of all bytes before it is in no other box.
    fn check_signature(&self, index: usize) -> WriteResult<()> {
        let one = &self.boxes[index];
        let JpxMetadata::Contents(contents) = &one.contents else {
            return Ok(());
        };
        match &contents[..] {
            [0..=5, 0, ..] if one.parent.is_none() && one.place == JpxMetadataPlace::File => Ok(()),
            [0..=5, 1, rest @ ..] if rest.len() >= 16 => Ok(()),
            _ => refuse(
                PARAMETER,
                "a Digital Signature box has a type and a source that the text lists, and one of \
                 all bytes before it is at the top level of the file",
            ),
        }
    }

    /// Write the boxes of `place` for which `wanted` takes whether they are
    /// labels.
    pub(super) fn write(
        &self,
        out: &mut Vec<u8>,
        place: JpxMetadataPlace,
        wanted: impl Fn(bool) -> bool,
    ) -> WriteResult<()> {
        let roots = key(place).and_then(|key| self.roots.get(&key));
        for &root in roots.into_iter().flatten() {
            if wanted(FourCc(self.boxes[root].box_type) == LABEL) {
                self.write_box(out, root)?;
            }
        }
        Ok(())
    }

    fn write_box(&self, out: &mut Vec<u8>, index: usize) -> WriteResult<()> {
        let one = &self.boxes[index];
        boxed(out, FourCc(one.box_type), |out| match &one.contents {
            JpxMetadata::Association | JpxMetadata::Group => self.children[index]
                .iter()
                .try_for_each(|child| self.write_box(out, *child)),
            JpxMetadata::NumberList(list) => list.iter().try_for_each(|entity| {
                // Table M.42 (page 214). `Numbers` admits 24 bits.
                let field = match *entity {
                    JpxEntity::RenderedResult => 0,
                    JpxEntity::Codestream(number) => 1 << 24 | number,
                    JpxEntity::Layer(number) => 2 << 24 | number,
                };
                put(out, &field.to_be_bytes())
            }),
            JpxMetadata::Label(text) => put(out, text.as_bytes()),
            JpxMetadata::Identified { id, data } => {
                put(out, id)?;
                put(out, data)
            }
            JpxMetadata::Contents(contents) => put(out, contents),
        })
    }
}

/// Whether the file has `place`.
fn exists(contents: &JpxContents<'_>, headers: usize, place: JpxMetadataPlace) -> bool {
    let extension = |index: usize| contents.extensions.get(index);
    match place {
        JpxMetadataPlace::File | JpxMetadataPlace::Jp2Header => true,
        JpxMetadataPlace::CodestreamHeader(index) => index < headers,
        JpxMetadataPlace::LayerHeader(index) => index < contents.layer_headers.len(),
        JpxMetadataPlace::LayerExtension(index) => extension(index).is_some(),
        JpxMetadataPlace::ExtensionCodestreamHeader {
            extension: index,
            header,
        } => extension(index).is_some_and(|one| header < one.codestream_headers.len()),
        JpxMetadataPlace::ExtensionLayerHeader {
            extension: index,
            header,
        } => extension(index).is_some_and(|one| header < one.layer_headers.len()),
        JpxMetadataPlace::FragmentTable(_) | JpxMetadataPlace::MultipleCodestreams => false,
    }
}

/// The codestreams and layers that a Number List box can name.
struct Numbers<'c> {
    contents: &'c JpxContents<'c>,
    codestreams: u64,
    layers: u64,
    /// Those that have a header at the top level of the file.
    top: (u64, u64),
    /// Of each extension, the numbers of its first codestream and layer.
    first: Vec<(u64, u64)>,
}

impl<'c> Numbers<'c> {
    fn new(contents: &'c JpxContents<'_>, headers: usize) -> WriteResult<Self> {
        let codestreams = super::all_codestreams(contents)?.len() as u64;
        // As the reader numbers them (M.5.1.1, page 164, and M.11.7, page 192).
        let extended = contents.extensions.iter();
        let mut all = contents
            .layer_headers
            .iter()
            .chain(extended.flat_map(|one| &one.layer_headers));
        let registered = all.any(|header| header.registration.is_some());
        let layers = if registered || !contents.extensions.is_empty() {
            contents.layer_headers.len() as u64
        } else {
            codestreams
        };
        let top = (headers as u64, layers);
        let mut first = Vec::new();
        let mut next = top;
        for one in &contents.extensions {
            first.push(next);
            let after = |first: u64, count: usize| {
                first.saturating_add(u64::from(one.repetitions).saturating_mul(count as u64))
            };
            next = (
                after(next.0, one.codestream_headers.len()),
                after(next.1, one.layer_headers.len()),
            );
        }
        Ok(Self {
            contents,
            codestreams,
            layers: next.1,
            top,
            first,
        })
    }

    /// Whether a box at `place` can name `entity`. In an extension, the numbers
    /// beyond those of the top level are of what it repeats, and have two
    /// meanings unless it is the first (page 224, `docs/jpx.md`).
    fn has(&self, place: JpxMetadataPlace, entity: JpxEntity) -> bool {
        let extension = match place {
            JpxMetadataPlace::LayerExtension(extension)
            | JpxMetadataPlace::ExtensionCodestreamHeader { extension, .. }
            | JpxMetadataPlace::ExtensionLayerHeader { extension, .. } => Some(extension),
            _ => None,
        };
        let (number, all, top, codestream) = match entity {
            JpxEntity::RenderedResult => return true,
            JpxEntity::Codestream(number) => (number, self.codestreams, self.top.0, true),
            JpxEntity::Layer(number) => (number, self.layers, self.top.1, false),
        };
        let number = u64::from(number);
        if number >= 1 << 24 {
            return false;
        }
        let Some(extension) = extension else {
            return number < all;
        };
        if number < top {
            return true;
        }
        let Some((one, first)) = self
            .contents
            .extensions
            .get(extension)
            .zip(self.first.get(extension))
        else {
            return false;
        };
        let (first, count) = match codestream {
            true => (first.0, one.codestream_headers.len()),
            false => (first.1, one.layer_headers.len()),
        };
        first == top && number < top.saturating_add(count as u64)
    }
}
