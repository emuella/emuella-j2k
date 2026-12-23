//! Packet headers of ISO/IEC 15444-1:2024 B.10 (PDF pages 90 to 95): the
//! stuffed bit stream, tag trees, and the codes for inclusion, zero
//! bit-planes, coding passes and lengths.

use alloc::vec::Vec;

use super::{GeneralEncodeError, Result, reserve};

/// One coded code-block of a packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CodedBlock {
    /// Where the block's bytes start in the coded data.
    pub(super) offset: usize,
    pub(super) length: u32,
    /// Coding passes; zero leaves the block out of the packet.
    pub(super) passes: u8,
    /// Leading all-zero magnitude bit-planes.
    pub(super) zero_planes: u8,
}

/// The code-blocks of one sub-band in one precinct, in raster order.
pub(super) struct PrecinctBand<'a> {
    pub(super) columns: usize,
    pub(super) blocks: &'a [CodedBlock],
}

/// Write one packet header (B.10.8) for a precinct's bands, in a codestream
/// of one quality layer.
pub(super) fn write_packet_header(output: &mut Vec<u8>, bands: &[PrecinctBand<'_>]) -> Result<()> {
    let mut bits = BitWriter::new(output);
    let included = |block: &CodedBlock| block.passes > 0;
    if !bands.iter().any(|band| band.blocks.iter().any(included)) {
        // B.10.3: a packet that contributes nothing is one zero bit.
        bits.put(0, 1);
        bits.finish();
        return Ok(());
    }
    bits.put(1, 1);
    for band in bands.iter().filter(|band| !band.blocks.is_empty()) {
        let mut inclusion = TagTree::new(
            band.columns,
            band.blocks.iter().map(|block| u32::from(!included(block))),
        )?;
        let mut zero_planes = TagTree::new(
            band.columns,
            band.blocks.iter().map(|block| u32::from(block.zero_planes)),
        )?;
        for (index, block) in band.blocks.iter().enumerate() {
            // B.10.4: which layer first includes the block, told only as far
            // as this layer, the first.
            inclusion.tell(index, 1, &mut bits);
            if !included(block) {
                continue;
            }
            // B.10.5: the zero bit-planes, in full.
            zero_planes.tell(index, u32::from(block.zero_planes) + 1, &mut bits);
            put_pass_count(&mut bits, block.passes)?;
            put_length(&mut bits, block.length, block.passes);
        }
    }
    bits.finish();
    Ok(())
}

/// Write a number of coding passes in the code of Table B.4 (PDF page 92).
fn put_pass_count(bits: &mut BitWriter<'_>, passes: u8) -> Result<()> {
    let passes = u32::from(passes);
    match passes {
        1 => bits.put(0, 1),
        2 => bits.put(0b10, 2),
        // Each longer range starts with a run of ones that the shorter
        // range's field cannot hold.
        3..=5 => bits.put(0b1100 + (passes - 3), 4),
        6..=36 => bits.put((0b1111 << 5) + (passes - 6), 9),
        37..=164 => bits.put((0b1_1111_1111 << 7) + (passes - 37), 16),
        _ => {
            return Err(GeneralEncodeError::Internal {
                message: "a code-block has an uncodable number of coding passes",
            });
        }
    }
    Ok(())
}

/// Write the length of a block's only codeword segment (B.10.7.1, PDF page
/// 93), raising the length indicator from its initial 3 as far as needed.
fn put_length(bits: &mut BitWriter<'_>, length: u32, passes: u8) {
    let from_passes = passes.max(1).ilog2();
    let needed = u32::BITS - length.leading_zeros();
    let indicator = needed.saturating_sub(from_passes).max(3);
    for _ in 3..indicator {
        bits.put(1, 1);
    }
    bits.put(0, 1);
    bits.put(length, indicator + from_passes);
}

/// The bit packing of B.10.1 (PDF page 91): most significant bit first, with
/// a zero bit stuffed after every byte of `0xFF`.
struct BitWriter<'a> {
    output: &'a mut Vec<u8>,
    byte: u8,
    /// Bits still free in `byte`.
    free: u8,
}

impl<'a> BitWriter<'a> {
    fn new(output: &'a mut Vec<u8>) -> Self {
        Self {
            output,
            byte: 0,
            free: 8,
        }
    }

    /// Write the `count` least significant bits of `value`.
    fn put(&mut self, value: u32, count: u32) {
        for shift in (0..count).rev() {
            self.free -= 1;
            self.byte |= u8::from((value >> shift) & 1 == 1) << self.free;
            if self.free == 0 {
                self.flush();
            }
        }
    }

    fn flush(&mut self) {
        self.output.push(self.byte);
        self.free = if self.byte == 0xff { 7 } else { 8 };
        self.byte = 0;
    }

    /// Pad to a byte boundary. A header that would end in `0xFF` gains the
    /// byte that its stuffed bit starts.
    fn finish(mut self) {
        if self.free < 8 {
            self.flush();
        }
        if self.free < 8 {
            self.flush();
        }
    }
}

/// One tag-tree node, with what the bits written so far have said of it.
#[derive(Clone, Copy)]
struct TagNode {
    value: u32,
    /// The reader knows that the value is at least this.
    floor: u32,
    /// The reader knows the value itself.
    settled: bool,
}

/// A tag tree (B.10.2, PDF pages 91 and 92) over a raster of leaf values.
/// Each node holds the least value of the up to four nodes under it.
struct TagTree {
    nodes: Vec<TagNode>,
    /// Column count and first node of each level, leaves first.
    levels: Vec<(usize, usize)>,
}

impl TagTree {
    fn new(columns: usize, leaves: impl ExactSizeIterator<Item = u32>) -> Result<Self> {
        let (mut width, mut height) = (columns, leaves.len() / columns.max(1));
        let mut nodes = Vec::new();
        let mut levels = Vec::new();
        // Halving levels hold fewer nodes in total than the leaves, plus one
        // for each level that has reached a single row or column.
        reserve(
            &mut nodes,
            leaves
                .len()
                .checked_mul(2)
                .and_then(|nodes| nodes.checked_add(64))
                .ok_or(GeneralEncodeError::SizeOverflow)?,
        )?;
        nodes.extend(leaves.map(|value| TagNode {
            value,
            floor: 0,
            settled: false,
        }));
        levels.push((width, 0));
        let mut start = 0;
        while width > 1 || height > 1 {
            let (parents_wide, parents_high) = (width.div_ceil(2), height.div_ceil(2));
            let next = nodes.len();
            for y in 0..parents_high {
                for x in 0..parents_wide {
                    let mut value = u32::MAX;
                    for row in 2 * y..height.min(2 * y + 2) {
                        for column in 2 * x..width.min(2 * x + 2) {
                            value = value.min(nodes[start + row * width + column].value);
                        }
                    }
                    nodes.push(TagNode {
                        value,
                        floor: 0,
                        settled: false,
                    });
                }
            }
            (width, height, start) = (parents_wide, parents_high, next);
            levels.push((width, start));
        }
        Ok(Self { nodes, levels })
    }

    /// Write what a reader still needs to know whether the leaf's value is
    /// below `threshold`, and its value if so. A node is told only as far as
    /// the reader cannot infer it from the node above, whose value it is not
    /// below.
    fn tell(&mut self, leaf: usize, threshold: u32, bits: &mut BitWriter<'_>) {
        let columns = self.levels[0].0;
        let (x, y) = (leaf % columns, leaf / columns);
        let mut inherited = 0;
        for level in (0..self.levels.len()).rev() {
            let (width, start) = self.levels[level];
            let node = &mut self.nodes[start + (y >> level) * width + (x >> level)];
            let known = node.floor.max(inherited);
            let told = node.value.min(threshold).max(known);
            if !node.settled {
                for _ in known..told {
                    bits.put(0, 1);
                }
                if node.value < threshold {
                    bits.put(1, 1);
                    node.settled = true;
                }
            }
            node.floor = told;
            inherited = told;
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::string::String;
    use alloc::vec;

    use super::*;

    /// The bits `write` puts, checked to be free of stuffing.
    fn bits_of(write: impl FnOnce(&mut BitWriter<'_>)) -> String {
        let mut output = Vec::new();
        let mut writer = BitWriter::new(&mut output);
        write(&mut writer);
        let trailing = usize::from(writer.free) % 8;
        writer.finish();
        assert!(!output.contains(&0xff));
        let mut bits: String = output
            .iter()
            .map(|byte| alloc::format!("{byte:08b}"))
            .collect();
        bits.truncate(bits.len() - trailing);
        bits
    }

    fn block(length: u32, passes: u8, zero_planes: u8) -> CodedBlock {
        CodedBlock {
            offset: 0,
            length,
            passes,
            zero_planes,
        }
    }

    fn header(bands: &[(usize, &[CodedBlock])]) -> Vec<u8> {
        let bands: Vec<_> = bands
            .iter()
            .map(|&(columns, blocks)| PrecinctBand { columns, blocks })
            .collect();
        let mut output = Vec::new();
        write_packet_header(&mut output, &bands).unwrap();
        output
    }

    /// Worked by hand from B.10.2 on leaves 2, 4, 3 over 3, 2, 5. The nodes
    /// above are 2 and 3 (columns 0 to 1, and column 2), and the root is 2.
    ///
    /// Leaf (0,0): root `001`, node 2 above it adds `1`, the leaf adds `1`.
    /// Leaf (1,0): only the leaf is new, two above its parent: `001`.
    /// Leaf (2,0): node 3 is one above the root, `01`, and the leaf `1`.
    /// Leaf (0,1): one above its parent, `01`. Leaf (1,1): `1`.
    /// Leaf (2,1): two above node 3, `001`.
    #[test]
    fn tag_tree_tells_each_node_once() {
        let leaves = [2, 4, 3, 3, 2, 5];
        let mut tree = TagTree::new(3, leaves.into_iter()).unwrap();
        let mut told = Vec::new();
        for (leaf, value) in leaves.into_iter().enumerate() {
            told.push(bits_of(|bits| tree.tell(leaf, value + 1, bits)));
        }
        assert_eq!(told, ["00111", "001", "011", "01", "1", "001"]);
    }

    /// The same root value is not repeated when the threshold rises, as it
    /// does from layer to layer: value 2 is `0`, `0`, then `1`.
    #[test]
    fn tag_tree_threshold_stops_and_resumes() {
        let mut tree = TagTree::new(2, [2, 3].into_iter()).unwrap();
        assert_eq!(bits_of(|bits| tree.tell(0, 1, bits)), "0");
        assert_eq!(bits_of(|bits| tree.tell(1, 1, bits)), "");
        assert_eq!(bits_of(|bits| tree.tell(0, 2, bits)), "0");
        assert_eq!(bits_of(|bits| tree.tell(0, 3, bits)), "11");
        assert_eq!(bits_of(|bits| tree.tell(1, 3, bits)), "0");
        assert_eq!(bits_of(|bits| tree.tell(1, 4, bits)), "1");
    }

    /// The first and last count of each range of Table B.4.
    #[test]
    fn pass_counts_use_the_ranges_of_table_b_4() {
        for (passes, expected) in [
            (1, "0"),
            (2, "10"),
            (3, "1100"),
            (5, "1110"),
            (6, "111100000"),
            (36, "111111110"),
            (37, "1111111110000000"),
        ] {
            let mut output = Vec::new();
            let mut writer = BitWriter::new(&mut output);
            // A leading zero keeps the longest run of ones off a byte edge.
            writer.put(0, 1);
            put_pass_count(&mut writer, passes).unwrap();
            writer.finish();
            let bits: String = output
                .iter()
                .map(|byte| alloc::format!("{byte:08b}"))
                .collect();
            assert!(
                bits[1..].starts_with(expected),
                "{passes} passes gave {bits}"
            );
        }
        let mut output = Vec::new();
        let mut writer = BitWriter::new(&mut output);
        assert!(put_pass_count(&mut writer, 0).is_err());
        assert!(put_pass_count(&mut writer, 165).is_err());
        assert!(put_pass_count(&mut writer, 164).is_ok());
    }

    /// Three bits plus the logarithm of the passes hold a short length; a
    /// longer one first raises the indicator, one bit for each step.
    #[test]
    fn lengths_raise_the_indicator_only_as_needed() {
        assert_eq!(bits_of(|bits| put_length(bits, 7, 1)), "0111");
        assert_eq!(bits_of(|bits| put_length(bits, 8, 1)), "101000");
        assert_eq!(bits_of(|bits| put_length(bits, 5, 4)), "000101");
        assert_eq!(bits_of(|bits| put_length(bits, 70, 7)), "1101000110");
    }

    #[test]
    fn stuffing_follows_every_ff_and_a_header_never_ends_in_one() {
        let mut output = Vec::new();
        let mut writer = BitWriter::new(&mut output);
        writer.put(0x1_ffff, 17);
        writer.finish();
        assert_eq!(output, [0xff, 0x7f, 0b1100_0000]);
        output.clear();
        let mut writer = BitWriter::new(&mut output);
        writer.put(0xff, 8);
        writer.finish();
        assert_eq!(output, [0xff, 0x00]);
    }

    #[test]
    fn a_packet_without_contributions_is_one_zero_bit() {
        let nothing = block(0, 0, 9);
        assert_eq!(header(&[]), [0x00]);
        assert_eq!(header(&[(1, &[nothing]), (0, &[])]), [0x00]);
    }

    /// Two code-blocks side by side, the second empty, then a band without
    /// blocks and a band of one block. By hand:
    ///
    /// - `1` the packet is not empty.
    /// - Block 0: inclusion root `1`, leaf `1`; zero bit-planes 2, root
    ///   `001`, leaf `1`; four passes `1101`; length 5 in 3 + 2 bits `0`
    ///   `00101`.
    /// - Block 1: inclusion leaf `0`.
    /// - Second band: inclusion `1`; no zero bit-planes `1`; one pass `0`;
    ///   length 9 in four bits, `10` `1001`.
    #[test]
    fn packet_header_matches_a_worked_example() {
        let first = [block(5, 4, 2), block(0, 0, 9)];
        let second = [block(9, 1, 0)];
        let expected = concat!(
            "1", "11", "0011", "1101", "000101", "0", // 18 bits
            "110", "101001",
        );
        let mut padded = String::from(expected);
        while !padded.len().is_multiple_of(8) {
            padded.push('0');
        }
        let bytes: Vec<u8> = (0..padded.len() / 8)
            .map(|index| u8::from_str_radix(&padded[8 * index..8 * index + 8], 2).unwrap())
            .collect();
        assert_eq!(header(&[(2, &first), (0, &[]), (1, &second)]), bytes);
        assert!(!bytes.contains(&0xff));
        assert_eq!(
            bytes,
            vec![0b1110_0111, 0b1010_0010, 0b1011_0101, 0b0010_0000]
        );
    }
}
