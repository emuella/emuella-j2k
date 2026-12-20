//! Additive caller-owned magnitude storage for the direct cleanup path.
use super::*;
mod sealed {
    pub trait Sealed {}
    impl Sealed for u16 {}
    impl Sealed for u32 {}
}
/// Explicit magnitude/sign storage supported by direct cleanup decoding.
/// Existing `u16` callers retain their checked 16-bit boundary. `u32` storage
/// admits up to 18 explicit bits for the existing 17-bit transformed-magnitude
/// profile. Implementations are sealed to preserve these admission bounds.
pub trait HtCleanupMagnitude: sealed::Sealed + Copy + Default + Into<u32> {
    const MAX_BITS: u16;
    fn from_u32(value: u32) -> Result<Self, HtLayoutError>;
}
impl HtCleanupMagnitude for u16 {
    const MAX_BITS: u16 = 16;
    fn from_u32(value: u32) -> Result<Self, HtLayoutError> {
        Self::try_from(value).map_err(|_| HtLayoutError::SizeOverflow)
    }
}
impl HtCleanupMagnitude for u32 {
    const MAX_BITS: u16 = 18;
    fn from_u32(value: u32) -> Result<Self, HtLayoutError> {
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wide_reads_preserve_high_bits_and_legacy_width_checks() {
        let block = HtBlockLayout::new(HtCodeBlockDimensions::new(1, 1).unwrap());
        let position = block.coefficient_position(0, 0).unwrap();
        for bits in [17, 18] {
            for bytes in [[0x54, 0x76, 0x03], [0x55, 0x76, 0x03]] {
                let plan = HtVlcQuadCoefficientDecodePlan {
                    position,
                    significant: true,
                    magnitude_sign_bits: bits,
                    embedded_magnitude_bit: false,
                    magnitude_exponent_reduction: false,
                };
                let mut legacy = HtForwardBitCursor::new(&bytes);
                assert!(
                    read_required_vlc_cleanup_coefficient_from_segment_magnitude_sign::<u16>(
                        &mut legacy,
                        plan
                    )
                    .is_err()
                );
                assert_eq!(legacy.consumed_bits(), 0);
                let mut wide = HtForwardBitCursor::new(&bytes);
                let output =
                    read_required_vlc_cleanup_coefficient_from_segment_magnitude_sign::<u32>(
                        &mut wide, plan,
                    )
                    .unwrap();
                let packed =
                    u32::from(bytes[0]) | (u32::from(bytes[1]) << 8) | (u32::from(bytes[2]) << 16);
                assert_eq!(output.magnitude_sign_value, packed & ((1 << bits) - 1));
                assert!(output.magnitude_sign_value > u16::MAX as u32);
                assert_eq!(wide.consumed_bits(), bits as usize);
            }
        }
    }
}
