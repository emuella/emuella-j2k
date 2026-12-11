//! The general path's HT cleanup passes through the native cleanup kernel
//! give the coefficients and refusals of the project-authored cleanup pass
//! in `emuella-j2k-ht`'s `code_block.rs`.
//!
//! The HT set decoder audits a decode on request: it decodes each set a
//! second time with the project-authored pass alone and counts the sets
//! whose output or refusal differs. Full decodes on the calling thread here
//! reach every set of each input, so every HT route-parity fixture and every
//! local Part 4 HTJ2K input is decoded through the general path under that
//! audit.

use super::ht_route_parity_tests::{fixtures, general_answer, probe_paths};
use super::prepared_family_parity_tests::{json_string, sha256_hex};
use super::*;
use codestream::ht::{HtCleanupAudit, audit_ht_cleanup};

/// A full decode of `input` through the general path on the calling thread,
/// audited: whether it decoded, and the audit.
fn audited_general_decode(input: &[u8]) -> (bool, HtCleanupAudit) {
    let options = DecodeOptions::default()
        .with_mode(DecodeMode::Components)
        .with_target_layout(ComponentLayout::Planar)
        .with_limits(DecodeLimits::default().with_max_threads(1));
    let (decoded, audit) = audit_ht_cleanup(|| general_answer(input, &options));
    (decoded.is_ok(), audit)
}

#[test]
fn general_path_ht_cleanup_is_identical_on_every_ht_fixture() {
    let mut total = HtCleanupAudit::default();
    for (name, input, _) in fixtures() {
        let (decoded, audit) = audited_general_decode(&input);
        assert!(decoded, "{name}");
        assert!(audit.sets > 0, "{name}");
        assert_eq!(audit.mismatches, 0, "{name}: {audit:?}");
        total.sets += audit.sets;
        total.native += audit.native;
        total.project_authored += audit.project_authored;
    }
    assert_eq!(total.native + total.project_authored, total.sets);
    assert!(total.native * 10 >= total.sets * 9, "{total:?}");
}

/// The local, read-only identity probe over the Part 4 HTJ2K inputs under
/// the artefact root that `EMUELLA_HT_ROUTE_PROBE_ROOT` names: the profile 0
/// and 1 codestreams behind the DS0 and DS1 records, the JPH files, the
/// high-fidelity codestream behind the 1HF records and the HT Vegas
/// candidate. It reads each input into memory, writes nothing, and prints
/// one JSON line per input carrying only its identity, dimensions, the HT
/// sets decoded, how many of them the native kernel decoded, and the
/// verdict. It fails on any difference.
#[test]
#[ignore = "reads the local approved stores named by EMUELLA_HT_ROUTE_PROBE_ROOT"]
fn realistic_input_ht_cleanup_identity_probe() {
    let root = std::path::PathBuf::from(
        std::env::var_os("EMUELLA_HT_ROUTE_PROBE_ROOT")
            .expect("EMUELLA_HT_ROUTE_PROBE_ROOT names the artefact root"),
    );
    let mut differing = Vec::new();
    for path in probe_paths(&root) {
        let input = std::fs::read(root.join(&path)).unwrap();
        let image = inspect(&input, &InspectOptions::default())
            .unwrap()
            .image
            .unwrap();
        let (decoded, audit) = audited_general_decode(&input);
        let verdict = match (audit.mismatches, decoded) {
            (0, true) => "identical",
            (0, false) => "identical-refusal",
            _ => "differs",
        };
        if audit.mismatches != 0 || audit.sets == 0 {
            differing.push(path.clone());
        }
        println!(
            "{{\"path\":{},\"sha256\":\"{}\",\"width\":{},\"height\":{},\"components\":{},\"ht_sets\":{},\"native\":{},\"project_authored\":{},\"verdict\":\"{verdict}\"}}",
            json_string(&path),
            sha256_hex(&input),
            image.width,
            image.height,
            image.components,
            audit.sets,
            audit.native,
            audit.project_authored,
        );
    }
    assert!(differing.is_empty(), "{differing:?}");
}
