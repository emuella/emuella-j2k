#![no_main]

use emuella_j2k_ht::{
    HtSetDecodeRequest, HtSetForm, HtSetScratch, audit_ht_cleanup, decode_ht_set_as,
};
use libfuzzer_sys::fuzz_target;

const MAX_SIDE: u16 = 64;

// One HT set through the set decoder, which tries the native cleanup kernel
// with the process's prepared MagSgn backend first and the project-authored
// pass where the kernel's result is not accepted. Seven header bytes choose
// the code-block shape, the coding passes, `S_blk` (including the values of
// 18 or more that fall back), the magnitude bit-planes, the vertically
// causal flag, the output form and the split of the remaining bytes into the
// cleanup and refinement segments. The audit decodes the set again with the
// project-authored pass alone: the two must agree on every sample, the peak
// and any refusal.
fuzz_target!(|data: &[u8]| {
    let Some((header, segments)) = data.split_first_chunk::<7>() else {
        return;
    };
    let [width, height, passes, skipped, planes, flags, split] = *header;
    let width = 1 + u16::from(width) % MAX_SIDE;
    let height = 1 + u16::from(height) % MAX_SIDE;
    let split = (usize::from(split) * segments.len() / 255).min(segments.len());
    let (cleanup, refinement) = segments.split_at(split);
    let request = HtSetDecodeRequest {
        width,
        height,
        cleanup,
        refinement,
        coding_passes: u16::from(passes % 5),
        skipped_bitplanes: skipped % 32,
        magnitude_bitplanes: planes % 40,
        vertically_causal: flags & 1 != 0,
    };
    let form = HtSetForm {
        halved: flags & 2 != 0,
        peak: flags & 4 != 0,
    };
    let mut output = vec![0; usize::from(width) * usize::from(height)];
    let (_, audit) = audit_ht_cleanup(|| {
        decode_ht_set_as(&request, &mut output, &mut HtSetScratch::new(), form)
    });
    assert_eq!(audit.mismatches, 0, "{request:?} {form:?}");
});
