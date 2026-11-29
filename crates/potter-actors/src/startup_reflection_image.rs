//! RAM `5C6C8..5D6E8` after boot `10688..106A4` reads `FE0_REFL.IMG`.
//! Map setup `23C2C` uploads its first palette and texels; executable zeros are not this owner.

use crate::{ActorError, startup_graphics_device::ImageSource};

/// Byte count passed to `10CF4` by the boot reader at `1069C`.
pub const BYTE_LEN: usize = 0x1020;
/// Destination RAM of the boot resource read.
pub const ADDRESS: u32 = 0x5C6C8;

/// Immutable boot resource, kept available for the queued `23C2C` sync/upload/sync calls.
///
/// Checkpoints encode no bytes for this immutable input: the application reopens it from the
/// medium verified by the cache's disc identity and supplies it to the decoder. This preserves
/// the existing state encoding apart from the actual GPU VRAM written by `23C2C`.
#[derive(Debug)]
pub struct ReflectionImage {
    words: Vec<u16>,
    known: Vec<bool>,
}

impl ReflectionImage {
    /// Owns exactly the `1069C` read, rejecting a truncated or oversized resource before upload.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, ActorError> {
        if bytes.len() != BYTE_LEN {
            return Err(ActorError::Range(format!(
                "FE0_REFL.IMG 1069C read: {:#x} bytes, expected {BYTE_LEN:#x}",
                bytes.len()
            )));
        }
        let words: Vec<_> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect();
        let known = vec![true; words.len()];
        Ok(Self { words, known })
    }

    /// The full original RAM payload in little-endian halfwords, starting with the 16-color CLUT.
    pub fn words(&self) -> &[u16] {
        &self.words
    }

    /// Borrowed physical source consumed by `23C2C` at `5C6C8` and `5C6E8`.
    pub(crate) fn image(&self) -> Result<ImageSource<'_>, ActorError> {
        ImageSource::new(ADDRESS, &self.words, &self.known)
    }
}

impl hp2_checkpoint::Snapshot for ReflectionImage {
    fn encode(&self, _: &mut hp2_checkpoint::Encoder) -> Result<(), hp2_checkpoint::Error> {
        Ok(())
    }

    fn decode(d: &mut hp2_checkpoint::Decoder<'_>) -> Result<Self, hp2_checkpoint::Error> {
        d.take()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use hp2_checkpoint::Snapshot;

    #[test]
    fn reflection067_rejects_wrong_length_before_an_image_source_exists() {
        for len in [0, BYTE_LEN - 1, BYTE_LEN + 1] {
            assert!(matches!(
                ReflectionImage::from_bytes(vec![0; len]),
                Err(ActorError::Range(_))
            ));
        }
    }

    #[test]
    fn reflection067_checkpoint_requires_reopened_resource_without_body_bytes() {
        let image = ReflectionImage::from_bytes(vec![0x42; BYTE_LEN]).unwrap();
        let mut encoder = hp2_checkpoint::Encoder::new();
        image.encode(&mut encoder).unwrap();
        assert!(encoder.finish().is_empty());
        let mut decoder = hp2_checkpoint::Decoder::new(&[], &[]);
        assert!(ReflectionImage::decode(&mut decoder).is_err());
        decoder.supply(image).unwrap();
        let restored = ReflectionImage::decode(&mut decoder).unwrap();
        assert!(restored.words().iter().all(|word| *word == 0x4242));
        decoder.finish().unwrap();
    }
}
