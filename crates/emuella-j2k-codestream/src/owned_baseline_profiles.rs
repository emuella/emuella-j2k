//! Test support: the profiles that [`is_owned_baseline_profile`] admits, by
//! name.
//!
//! The owned baseline route admits a codestream when any one of these
//! profiles does. Parity tests of that route against the general path use
//! the names to show that every profile is reached; the union of the
//! profiles is checked against the route's own admission so that the list
//! cannot drift from it unnoticed.

use super::*;

/// Every profile of the owned baseline route, in its admission order.
pub const OWNED_BASELINE_PROFILES: [&str; 17] = [
    "no-decomposition",
    "grey-u8-one-decomposition",
    "rgb-u8-one-decomposition",
    "u8-two-decomposition",
    "grey-u16-one-decomposition",
    "rgb-u16-one-decomposition",
    "grey-u16-two-decomposition",
    "grey-u8-two-decomposition-multitile",
    "rgb-u8-two-decomposition-multitile",
    "grey-u16-two-decomposition-multitile",
    "rgb-u16-two-decomposition",
    "rgb-u16-two-decomposition-multitile",
    "native-subsampled-component",
    "native-component-multitile",
    "irreversible97-default-precinct",
    "selective-irreversible97-component",
    "reversible53-default-precinct",
];

/// The names of the profiles of [`OWNED_BASELINE_PROFILES`] that admit
/// `input`, in admission order; empty when the route does not admit it.
pub fn owned_baseline_profiles(input: &[u8]) -> Vec<&'static str> {
    let Ok(codestream) = parse(input) else {
        return Vec::new();
    };
    let admitted = [
        is_supported_no_decomposition_encode_compatible_profile(&codestream),
        is_supported_one_decomposition_encode_compatible_profile(&codestream),
        is_supported_rgb_u8_one_decomposition_encode_compatible_profile(&codestream),
        is_supported_u8_two_decomposition_encode_compatible_profile(&codestream),
        is_supported_grayscale_u16_one_decomposition_encode_compatible_profile(&codestream),
        is_supported_rgb_u16_one_decomposition_encode_compatible_profile(&codestream),
        is_supported_grayscale_u16_two_decomposition_encode_compatible_profile(&codestream),
        is_supported_grayscale_u8_two_decomposition_multitile_encode_compatible_profile(
            &codestream,
        ),
        is_supported_rgb_u8_two_decomposition_multitile_encode_compatible_profile(&codestream),
        is_supported_grayscale_u16_two_decomposition_multitile_encode_compatible_profile(
            &codestream,
        ),
        is_supported_rgb_u16_two_decomposition_encode_compatible_profile(&codestream),
        is_supported_rgb_u16_two_decomposition_multitile_encode_compatible_profile(&codestream),
        is_supported_part1_native_subsampled_component_profile(&codestream),
        is_supported_native_component_multitile_profile(&codestream),
        validate_supported_part1_irreversible97_default_precinct(input, &codestream).is_ok(),
        is_supported_part1_selective_irreversible97_component_profile(input, &codestream),
        is_supported_part1_reversible53_default_precinct_profile(&codestream),
    ];
    OWNED_BASELINE_PROFILES
        .into_iter()
        .zip(admitted)
        .filter_map(|(name, admitted)| admitted.then_some(name))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The union of the named profiles is the route's admission, on inputs
    /// it admits and on inputs it does not.
    #[test]
    fn named_profiles_union_to_the_route_admission() {
        let samples = (0..32 * 24_u32)
            .map(|index| ((index * 37 + index / 32 * 11) % 251) as u8)
            .collect::<Vec<_>>();
        let grey = |levels: u8| {
            let input = GrayscaleU8Encode {
                width: 32,
                height: 24,
                samples: &samples,
                stride_bytes: 32,
            };
            match levels {
                0 => encode_grayscale_u8_no_decomp(input),
                1 => encode_grayscale_u8_one_decomp(input),
                _ => encode_grayscale_u8_two_decomp(input),
            }
            .unwrap()
        };
        let mut inputs = vec![grey(0), grey(1), grey(2)];
        // Damaged forms: a cut main header and a cut marker.
        inputs.push(grey(2)[..40].to_vec());
        inputs.push(vec![0xff, 0x4f, 0xff]);
        for input in inputs {
            assert_eq!(
                !owned_baseline_profiles(&input).is_empty(),
                is_owned_baseline_profile(&input)
            );
        }
    }
}
