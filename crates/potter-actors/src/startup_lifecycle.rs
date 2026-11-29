//! Host ownership capabilities for the native startup lifecycle.
//!
//! Moving an owner preserves its identity. Cloning a mutable owner creates a different identity;
//! copied guest coordinates or payload bytes do not authorize an earlier execution.

use std::rc::Rc;

/// Opaque identity of one mutable World owner.
///
/// A default value starts a new owner. A clone also starts a new owner and cannot continue an
/// execution bound to the original. Move this value with the state it owns during an explicit
/// ownership transfer; it contains no guest data or compatibility address.
#[derive(Debug, Default, hp2_checkpoint::Snapshot)]
pub struct WorldOwner {
    identity: OwnerIdentity,
    loaded_sound: Option<crate::sound_voice_init::SoundContextIdentity>,
}

impl Clone for WorldOwner {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl WorldOwner {
    /// Read-only host identity for presentation. Cloning the World itself creates a
    /// different identity; copying coordinates or guest addresses cannot match it.
    pub fn identity(&self) -> WorldIdentity {
        WorldIdentity(self.identity.key())
    }
    pub(crate) fn from_loaded_sound(sound: &crate::sound_voice_init::SoundContextIdentity) -> Self {
        Self {
            identity: OwnerIdentity::default(),
            loaded_sound: Some(sound.clone()),
        }
    }
    pub(crate) fn accepts_sound(
        &self,
        sound: &crate::sound_voice_init::SoundContextIdentity,
    ) -> bool {
        self.loaded_sound
            .as_ref()
            .is_none_or(|actual| actual.same_owner(sound))
    }
    pub(crate) fn key(&self) -> OwnerKey {
        self.identity.key()
    }
}

/// Read-only capability identifying one actual World lifetime.
#[derive(Clone, Debug, hp2_checkpoint::Snapshot)]
pub struct WorldIdentity(OwnerKey);

impl WorldIdentity {
    /// Whether both capabilities name the same mutable World owner.
    pub fn same_world(&self, other: &Self) -> bool {
        self.0.matches(&other.0)
    }
}

#[derive(Debug, Default, hp2_checkpoint::Snapshot)]
pub(crate) struct OwnerIdentity(Rc<()>);

impl Clone for OwnerIdentity {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl OwnerIdentity {
    pub(crate) fn key(&self) -> OwnerKey {
        OwnerKey(Rc::clone(&self.0))
    }
}

#[derive(Clone, Debug, hp2_checkpoint::Snapshot)]
pub(crate) struct OwnerKey(Rc<()>);

impl OwnerKey {
    pub(crate) fn matches(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}
