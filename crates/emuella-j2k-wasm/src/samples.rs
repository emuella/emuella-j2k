//! Sample conversion: stored bytes to numbers, and rendered channels to 8-bit
//! RGBA. Nothing here touches JavaScript, so native tests cover it.

use emuella_j2k::{ComponentInfo, SampleEndian, SampleFormat};

/// How to read one plane's stored samples.
#[derive(Clone, Copy)]
pub(crate) struct Reader {
    size: usize,
    big: bool,
    signed: bool,
}

impl Reader {
    /// A reader for `format`, or `None` for a width outside 1 to 4 bytes or
    /// for several bytes without an order.
    pub(crate) fn new(format: SampleFormat) -> Option<Self> {
        let size = format.bytes_per_sample();
        let big = match (size, format.byte_order) {
            (1, _) | (2..=4, Some(SampleEndian::Little)) => false,
            (2..=4, Some(SampleEndian::Big)) => true,
            _ => return None,
        };
        Some(Self {
            size,
            big,
            signed: format.signed,
        })
    }

    /// Whether the stored bytes are already those of a 1-, 2- or 4-byte
    /// little-endian number.
    pub(crate) fn is_native(self) -> bool {
        !self.big && self.size != 3
    }

    /// The sample's bits, extended to 32 as its sign says.
    fn bits(self, sample: &[u8]) -> u32 {
        let fold = |value: u32, &byte: &u8| (value << 8) | u32::from(byte);
        let value = if self.big {
            sample.iter().fold(0, fold)
        } else {
            sample.iter().rev().fold(0, fold)
        };
        if self.signed {
            let shift = 32 - 8 * self.size as u32;
            (((value << shift) as i32) >> shift) as u32
        } else {
            value
        }
    }

    pub(crate) fn iter(self, plane: &[u8]) -> impl Iterator<Item = u32> + '_ {
        plane
            .chunks_exact(self.size)
            .map(move |sample| self.bits(sample))
    }
}

/// The bytes that a plane of `info` must have.
pub(crate) fn plane_len(info: &ComponentInfo) -> Option<usize> {
    usize::try_from(info.width)
        .ok()?
        .checked_mul(usize::try_from(info.height).ok()?)?
        .checked_mul(info.sample_format.bytes_per_sample())
}

/// The largest value of an unsigned sample of `precision` bits, up to 32.
pub(crate) fn maximum(precision: u8) -> u32 {
    u32::MAX >> (32 - u32::from(precision.clamp(1, 32)))
}

/// The nearest of 256 levels to `value` out of `maximum`, halves upwards.
pub(crate) fn to_8_bits(value: u32, maximum: u32) -> u8 {
    if maximum == 255 {
        return value.min(255) as u8;
    }
    let maximum = u64::from(maximum);
    let level = (u64::from(value).min(maximum) * 255 + maximum / 2) / maximum;
    level as u8
}

/// The 8-bit colour that was multiplied by an opacity to give `value`. The
/// colour is no lighter than full, and it is zero where the opacity is.
pub(crate) fn unpremultiplied(value: u32, maximum: u32, alpha: u32, alpha_maximum: u32) -> u8 {
    let whole = u128::from(maximum) * u128::from(alpha);
    if whole == 0 {
        return 0;
    }
    let part = (u128::from(value) * u128::from(alpha_maximum)).min(whole);
    let level = (part * 255 + whole / 2) / whole;
    level as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(size: usize, big: bool, signed: bool, bytes: &[u8]) -> Vec<u32> {
        Reader { size, big, signed }.iter(bytes).collect()
    }

    #[test]
    fn stored_samples_keep_their_order_and_sign() {
        assert_eq!(read(1, false, false, &[0, 200]), [0, 200]);
        assert_eq!(read(1, false, true, &[0xfe]), [-2_i32 as u32]);
        assert_eq!(read(2, false, false, &[1, 2]), [0x0201]);
        assert_eq!(read(2, true, true, &[0xff, 0xfd]), [-3_i32 as u32]);
        assert_eq!(read(3, false, false, &[1, 2, 0x83]), [0x0083_0201]);
        assert_eq!(read(3, false, true, &[0, 0, 0x80]), [-8_388_608_i32 as u32]);
        assert_eq!(read(3, true, true, &[0x7f, 0xff, 0xff]), [8_388_607]);
        assert_eq!(read(4, false, true, &[0, 0, 0, 0x80]), [i32::MIN as u32]);
        assert_eq!(read(4, true, false, &[0xff; 4]), [u32::MAX]);
    }

    #[test]
    fn every_level_of_a_precision_scales_to_the_nearest_of_256() {
        assert_eq!([maximum(1), maximum(12)], [1, 4095]);
        assert_eq!(maximum(32), u32::MAX);
        for precision in 1..=16 {
            let maximum = maximum(precision);
            for value in 0..=maximum {
                let level = u64::from(to_8_bits(value, maximum));
                // |level / 255 - value / maximum| is at most half a level.
                let difference = (level * u64::from(maximum)).abs_diff(u64::from(value) * 255);
                assert!(2 * difference <= u64::from(maximum), "{value}/{maximum}");
            }
        }
        assert_eq!(to_8_bits(u32::MAX, u32::MAX), 255);
        assert_eq!(to_8_bits(0, u32::MAX), 0);
        assert_eq!(to_8_bits(u32::MAX / 2 + 1, u32::MAX), 128);
        assert_eq!(to_8_bits(9, 7), 255);
    }

    #[test]
    fn colour_is_divided_by_its_opacity() {
        assert_eq!(unpremultiplied(64, 255, 128, 255), 128);
        assert_eq!(unpremultiplied(7, 255, 0, 255), 0);
        assert_eq!(unpremultiplied(200, 255, 100, 255), 255);
        assert_eq!(unpremultiplied(255, 255, 255, 255), 255);
        // A 4-bit colour of 5/15 under a 1-bit and a 16-bit opacity.
        assert_eq!(unpremultiplied(5, 15, 1, 1), 85);
        assert_eq!(unpremultiplied(5, 15, 43_690, 65_535), 128);
        assert_eq!(unpremultiplied(u32::MAX, u32::MAX, u32::MAX, u32::MAX), 255);
    }
}
