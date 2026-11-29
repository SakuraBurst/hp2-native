//! Shared source bodies for the original native sound doubly-linked list helpers.
pub(crate) trait Owner {
    type Error;
    fn read(&mut self, pc: u32, address: u32) -> Result<u32, Self::Error>;
    fn store(&mut self, pc: u32, address: u32, value: u32) -> Result<(), Self::Error>;
}
pub(crate) fn remove<O: Owner>(owner: &mut O, node: u32) -> Result<(), O::Error> {
    let next = owner.read(0x4D2A8, node)?;
    if next != 0 {
        let previous = owner.read(0x4D2B8, node.wrapping_add(4))?;
        owner.store(0x4D2C0, next.wrapping_add(4), previous)?;
    }
    let previous = owner.read(0x4D2C4, node.wrapping_add(4))?;
    if previous != 0 {
        let next = owner.read(0x4D2D4, node)?;
        owner.store(0x4D2DC, previous, next)?;
    }
    Ok(())
}
pub(crate) fn insert<O: Owner>(owner: &mut O, node: u32, tail: u32) -> Result<(), O::Error> {
    let next = owner.read(0x4D280, tail)?;
    owner.store(0x4D284, node.wrapping_add(4), tail)?;
    owner.store(0x4D288, node, next)?;
    let next = owner.read(0x4D28C, node)?;
    if next != 0 {
        owner.store(0x4D29C, next.wrapping_add(4), node)?;
    }
    owner.store(0x4D2A4, tail, node)
}
