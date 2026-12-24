//! Synthetic ICC profiles, from the tags that a caller gives.

pub fn s15_fixed16(value: f64) -> [u8; 4] {
    ((value * 65536.0).round() as i32).to_be_bytes()
}

/// The element of a tag (ICC.1:2010 7.3).
pub fn element(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [&kind[..], &[0; 4], body].concat()
}

/// The PCS illuminant, D50, as an XYZNumber.
pub fn illuminant() -> Vec<u8> {
    [0.9642, 1.0, 0.8249]
        .into_iter()
        .flat_map(s15_fixed16)
        .collect()
}

/// A synthetic version 4.3 profile with a connection space of XYZ (ICC.1:2010
/// 7.1 to 7.3): a description, a copyright and `tags`.
pub fn profile(class: &[u8; 4], space: &[u8; 4], tags: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let common = [
        (b"desc", element(b"desc", &[0; 8])),
        (b"cprt", element(b"text", b"none")),
    ];
    let tags = common
        .iter()
        .map(|(signature, element)| (*signature, element))
        .chain(
            tags.iter()
                .map(|(signature, element)| (*signature, element)),
        )
        .collect::<Vec<_>>();
    let start = 132 + 12 * tags.len();
    let (mut table, mut elements) = (Vec::new(), Vec::new());
    for (signature, element) in &tags {
        table.extend(*signature);
        table.extend(((start + elements.len()) as u32).to_be_bytes());
        table.extend((element.len() as u32).to_be_bytes());
        elements.extend(*element);
        elements.resize(elements.len().next_multiple_of(4), 0);
    }
    let mut header = vec![0; 128];
    header[..4].copy_from_slice(&((start + elements.len()) as u32).to_be_bytes());
    header[8..10].copy_from_slice(&[4, 0x30]);
    header[12..16].copy_from_slice(class);
    header[16..20].copy_from_slice(space);
    header[20..24].copy_from_slice(b"XYZ ");
    header[36..40].copy_from_slice(b"acsp");
    header[68..80].copy_from_slice(&illuminant());
    let count = (tags.len() as u32).to_be_bytes().to_vec();
    [header, count, table, elements].concat()
}
