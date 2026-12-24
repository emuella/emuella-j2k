//! Names for channels, which must not be guessed: whoever knows one can use it.

use std::{
    fs::File,
    hash::{BuildHasher, RandomState},
    io::Read,
};

/// 32 hexadecimal digits from the random numbers of the operating system.
///
/// The standard library gives those out only as the seeds of its hash maps. So
/// they are read from the device that Unix systems have for them, and where
/// there is none, a name is a keyed hash whose keys are such seeds.
pub(crate) fn channel_name() -> String {
    let mut bytes = [0; 16];
    let device = File::open("/dev/urandom").and_then(|mut device| device.read_exact(&mut bytes));
    if device.is_err() {
        for (half, bytes) in bytes.chunks_mut(8).enumerate() {
            bytes.copy_from_slice(&RandomState::new().hash_one(half).to_ne_bytes());
        }
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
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
