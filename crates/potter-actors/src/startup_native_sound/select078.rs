//! Select's original sound calls on the retained native table and hardware.
use super::*;
impl NativeSound {
    pub(crate) fn select_operation(
        &mut self,
        owner: (&crate::startup_lifecycle::WorldOwner, &OwnerKey),
        engine: &mut crate::world::Engine,
        function: u32,
        args: [u32; 2],
        store: &mut dyn FnMut(crate::effect_nodes::Store),
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, ActorError> {
        if self.terminal
            || !self
                .binding
                .as_ref()
                .is_some_and(|(w, v)| w.matches(&owner.0.key()) && v.matches(owner.1))
        {
            return Err(failure("foreign Select sound owner", None));
        }
        let result = match function {
            0x52C14 => {
                let mut resources = self.table.language_selector(&engine.words);
                crate::startup_sound_select::prepare(
                    &mut engine.sound_request,
                    &mut resources,
                    args[0],
                    args[1],
                    store,
                )
            }
            0x52CB0 => self
                .table
                .construct_group_52cb0(args[0], args[1], &mut |s| observe(Event::Group(s)))
                .map(|r| r.returned)
                .map_err(|e| failure(e, None)),
            0x52CF0 => self
                .table
                .release_group_52cf0(args[0], args[1], &mut |s| observe(Event::Group(s)))
                .map(|r| r.returned)
                .map_err(|e| failure(e, None)),
            0x52D58 => self.table.select_query(args[0], engine, store),
            0x52AF8 => self.table.select_active(args[0]),
            0x52B4C => {
                let hardware = self
                    .services
                    .tick_parts_mut()
                    .ok_or_else(|| failure("Select sound hardware", None))?;
                self.table
                    .select_special(hardware, args[0], args[1] != 0, |event| {
                        if let crate::sound_native_table::TickEvent::Payload(s) = event {
                            observe(Event::Group(s));
                        }
                    })
                    .map(|_| 0)
                    .map_err(|e| failure(e, None))
            }
            0x52B80 => self
                .services
                .start(
                    &mut self.table,
                    args[0],
                    &mut engine.sound_request,
                    self.inputs.parameter_address,
                    self.inputs.io_budget,
                    &mut |e| observe(Event::Start(e)),
                )
                .map(|v| v as u32)
                .map_err(|e| failure(e, None)),
            _ => Err(failure(format!("Select sound function{function:#x}"), None)),
        };
        self.complete(result)
    }
}
