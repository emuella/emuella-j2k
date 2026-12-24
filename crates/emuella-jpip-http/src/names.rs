//! Names for channels, which must not be guessed: whoever knows one can use it.

use std::hash::{BuildHasher, RandomState};

/// 32 hexadecimal digits from the random numbers of the operating system.
///
/// The standard library gives those out only as the seeds of its hash maps. So
/// they are read from the device that Unix systems have for them, and where
/// there is none, a name is a keyed hash whose keys are such seeds.
pub(crate) fn channel_name() -> String {
    let bytes = random_device().unwrap_or_else(|_| {
        let mut bytes = [0; 16];
        for (half, bytes) in bytes.chunks_mut(8).enumerate() {
            bytes.copy_from_slice(&RandomState::new().hash_one(half).to_ne_bytes());
        }
        bytes
    });
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(unix)]
fn random_device() -> std::io::Result<[u8; 16]> {
    use std::io::Read;
    let mut bytes = [0; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// Elsewhere that path would name an ordinary file, whose contents are anything.
#[cfg(not(unix))]
fn random_device() -> std::io::Result<[u8; 16]> {
    Err(std::io::ErrorKind::Unsupported.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_long_and_do_not_repeat() {
        let names: std::collections::BTreeSet<_> = (0..1000).map(|_| channel_name()).collect();
        assert_eq!(names.len(), 1000);
        let hexadecimal = |name: &String| name.bytes().all(|byte| byte.is_ascii_hexdigit());
        assert!(
            names
                .iter()
                .all(|name| name.len() == 32 && hexadecimal(name))
        );
    }
}
