//! Host insertion policy; start preparation always runs with an absent device.
use super::*;
/// External slot-one card selection, independent of native checkpoint state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Policy {
    /// Ordinary window default; headless and smoke remain cardless.
    #[default]
    Automatic,
    /// Explicitly absent card.
    None,
    /// Explicit raw image file.
    Path(std::path::PathBuf),
}
impl PlayerPreview {
    /// Current host card path after loader handoff, without reattaching its device.
    #[cfg(feature = "desktop")]
    pub(crate) fn memory_card_path(&self) -> Option<&Path> {
        self.memory_card.as_deref()
    }
    /// Inserts a raw image into the retained native machine.
    pub fn attach_memory_card(&mut self, path: &Path) -> Result<(), PlayerError> {
        let SceneWorld::Native(n) = &mut self.world;
        n.parts.vm.attach_memory_card(path)?;
        self.memory_card = Some(path.to_owned());
        Ok(())
    }
    /// Resolves the default only for an ordinary window, then inserts the image.
    pub fn configure_memory_card(
        &mut self,
        policy: &Policy,
        window: bool,
    ) -> Result<Option<std::path::PathBuf>, PlayerError> {
        let path = match policy {
            Policy::Path(path) => Some(path.clone()),
            Policy::None => None,
            Policy::Automatic if window => Some(
                hp2_potter_actors::user_paths::root(hp2_potter_actors::user_paths::Kind::Data)
                    .map_err(|e| PlayerError::Continuation(e.to_string()))?
                    .join("memory-card-1.mcd"),
            ),
            Policy::Automatic => None,
        };
        if let Some(p) = &path {
            self.attach_memory_card(p)?;
        }
        Ok(path)
    }
}
