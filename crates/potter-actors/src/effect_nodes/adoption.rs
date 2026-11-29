//! Move actual reset bytes into typed nodes without executing539D0 again.
use super::*;

/// Byte-valid node snapshot, actual list heads and optional complete template.
pub type GuestNodeSnapshot = (Vec<Option<u8>>, u32, u32, Option<[u8; DESCRIPTOR_BYTES]>);
impl Nodes {
    pub(super) fn mark_known(&mut self, node: usize, offset: usize, bytes: usize) {
        if let Some(mask) = self.known.as_mut().and_then(|m| m.get_mut(node)) {
            *mask |= ((1u128 << bytes) - 1) << offset;
        }
    }
    pub(super) fn require_known(
        &self,
        node: usize,
        offset: usize,
        bytes: usize,
    ) -> Result<(), ActorError> {
        self.node(node)?;
        if let Some(masks) = &self.known {
            let need = ((1u128 << bytes) - 1) << offset;
            if masks.get(node).is_none_or(|known| known & need != need) {
                return unsupported(format!(
                    "descriptor node{node} unknown bytes+{offset:X}..+{:X}",
                    offset + bytes
                ));
            }
        }
        Ok(())
    }
    /// Preserve established and unknown lanes after the actual reset; no incoming bytes are
    /// invented. Only the all-free boundary is supported by this one-time storage transfer.
    pub(crate) fn adopt_reset(
        bytes: &[Option<u8>],
        used: u32,
        free: u32,
        template: Option<&[u8]>,
    ) -> Result<Self, ActorError> {
        if bytes.len() != NODES * NODE_LEN || used != 0 {
            return Err(ActorError::Range(
                "native descriptor reset span/used head".into(),
            ));
        }
        let mut masks = Vec::with_capacity(NODES);
        for record in bytes.chunks_exact(NODE_LEN) {
            let mask = record
                .iter()
                .enumerate()
                .fold(0u128, |m, (i, b)| m | ((u128::from(b.is_some())) << i));
            if mask & 0x30FF != 0x30FF {
                return unsupported("native descriptor reset missing links/reference bytes");
            }
            masks.push(mask);
        }
        // Uninitialized host backing lanes are masked before any read or export can consume them.
        let backing = bytes.iter().map(|b| b.unwrap_or(0)).collect::<Vec<_>>();
        let mut nodes = Self::from_guest(&backing, used, free, template, |_| {
            Err(ActorError::Range("unbound stale owner".into()))
        })?;
        if nodes.list(nodes.free)? != (0..NODES).rev().collect::<Vec<_>>()
            || nodes.nodes.iter().any(|n| n.refs != 0)
        {
            return Err(ActorError::Range(
                "native descriptor reset list/reference values".into(),
            ));
        }
        nodes.known = Some(masks);
        Ok(nodes)
    }
    /// Every established node byte plus untouched unknown padding/payload. Observation performs
    /// no source writes and never substitutes zero for an unknown byte.
    pub fn guest_snapshot(
        &self,
        owner: impl Fn(usize) -> Result<u32, ActorError>,
    ) -> Result<GuestNodeSnapshot, ActorError> {
        let (bytes, used, free, template) = self.encode_guest(owner)?;
        let bytes = bytes
            .into_iter()
            .enumerate()
            .map(|(i, b)| {
                self.known
                    .as_ref()
                    .is_none_or(|m| {
                        m.get(i / NODE_LEN)
                            .is_some_and(|v| v & (1u128 << (i % NODE_LEN)) != 0)
                    })
                    .then_some(b)
            })
            .collect();
        Ok((bytes, used, free, template))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::unreachable)]
mod tests {
    use super::*;

    fn reset_bytes() -> Vec<Option<u8>> {
        let (all, _, _, _) = Nodes::fresh().to_guest(|_| unreachable!()).unwrap();
        all.into_iter()
            .enumerate()
            .map(|(i, b)| (i % NODE_LEN < 8 || matches!(i % NODE_LEN, 12 | 13)).then_some(b))
            .collect()
    }

    #[test]
    fn adopted_residue_stays_partial_until_actual_allocation_writes_it() {
        let mut bytes = reset_bytes();
        let last = (NODES - 1) * NODE_LEN;
        bytes[last + 14] = Some(0xA9);
        bytes[last + 19] = Some(0x37);
        for (i, b) in 0xDEAD_BEEFu32.to_le_bytes().into_iter().enumerate() {
            bytes[last + 8 + i] = Some(b);
        }
        let template = [0x5A; DESCRIPTOR_BYTES];
        let mut nodes = Nodes::adopt_reset(&bytes, 0, node_address(47), Some(&template)).unwrap();
        assert_eq!(nodes.guest_snapshot(|_| unreachable!()).unwrap().0, bytes);
        assert!(nodes.descriptor(47).is_err());
        nodes.journal = Some(Vec::new());
        assert_eq!(nodes.allocate(Owner::Object(3), 0x1234).unwrap(), Some(47));
        assert_eq!(nodes.descriptor(47).unwrap().0, template);
        let after = nodes
            .guest_snapshot(|i| {
                assert_eq!(i, 3);
                Ok(0x1234)
            })
            .unwrap()
            .0;
        assert_eq!(after[last + 14], Some(0xA9));
        assert_eq!(after[last + 15], None);
        assert_eq!(&after[last + 16..last + NODE_LEN], &template.map(Some));
        assert!(nodes.descriptor(46).is_err());
        nodes.release(3, 47).unwrap();
        assert_eq!(nodes.free, Some(47));
        assert_eq!(nodes.descriptor(47).unwrap().0, template);
        assert!(nodes.to_guest(|_| unreachable!()).is_err());
        assert!(
            !nodes
                .journal
                .as_ref()
                .unwrap()
                .iter()
                .any(|s| s.address == node_address(47) + 14)
        );
    }

    #[test]
    fn template_copy_retains_only_completed_four_word_groups() {
        for missing in [0, 15, 16, 31, 32, 47, 48, 63, 64, 67, 68] {
            for prior in [None, Some([0xAD; DESCRIPTOR_BYTES])] {
                let mut bytes = reset_bytes();
                let mut expected = prior.map_or([None; DESCRIPTOR_BYTES], |t| t.map(Some));
                for i in 0..missing {
                    bytes[16 + i] = Some((i as u8) ^ 0x57);
                }
                let mut nodes = Nodes::adopt_reset(
                    &bytes,
                    0,
                    node_address(47),
                    prior.as_ref().map(|a| a.as_slice()),
                )
                .unwrap();
                nodes.journal = Some(Vec::new());
                assert_eq!(nodes.load_template(0).is_ok(), missing == 68);
                let completed = if missing == 68 { 68 } else { missing / 16 * 16 };
                expected[..completed].copy_from_slice(&bytes[16..16 + completed]);
                assert_eq!(nodes.template_snapshot(), expected, "missing{missing}");
                assert_eq!(nodes.journal.as_ref().unwrap().len(), completed / 4);
                assert_eq!(nodes.template().is_ok(), prior.is_some() || missing == 68);
                for (i, s) in nodes.journal.as_ref().unwrap().iter().enumerate() {
                    assert_eq!(s.address, TEMPLATE_ADDRESS + i as u32 * 4);
                    assert_eq!(
                        s.pc,
                        if i == 16 {
                            0x54608
                        } else {
                            0x545E4 + i as u32 % 4 * 4
                        }
                    );
                }
            }
        }
    }

    #[test]
    fn adoption_requires_all_reset_lanes_and_exact_complete_free_list() {
        let bytes = reset_bytes();
        for offset in [0, 7, 12, 13, 47 * NODE_LEN + 4] {
            let mut broken = bytes.clone();
            broken[offset] = None;
            assert!(Nodes::adopt_reset(&broken, 0, node_address(47), None).is_err());
        }
        assert!(Nodes::adopt_reset(&bytes, node_address(47), node_address(46), None).is_err());
        assert!(Nodes::adopt_reset(&bytes, 0, node_address(46), None).is_err());
        let mut broken = bytes.clone();
        broken[12] = Some(1);
        assert!(Nodes::adopt_reset(&broken, 0, node_address(47), None).is_err());
    }
}
