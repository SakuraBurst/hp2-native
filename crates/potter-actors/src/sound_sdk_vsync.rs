//! Native `60EBC`/`61034` waits over the actual kernel counter and hardware reads.
//! The backend must supply causal clock progress. This component never advances the counter,
//! invents a raster phase, or treats its own execution limit as an original timeout.

use std::{cell::Cell, rc::Rc};

/// Actual software VBlank counter, owned by the kernel callback state.
pub const COUNTER: u32 = 0x755D4;
const GPU_STATUS: u32 = 0x1F80_1814;
const TIMER1_COUNT: u32 = 0x1F80_1110;

/// Native scheduler opportunity at an unsatisfied original wait, separate from source reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitPoint {
    /// `61034` will perform its next counter read after decrementing the original budget.
    Counter {
        /// Original read about to execute.
        pc: u32,
        /// Actual signed-comparison target.
        target: u32,
        /// Original remaining loop budget; this is not a native frame count.
        remaining: u32,
    },
    /// A repeated parity comparison has not observed a transition.
    Parity {
        /// Original read about to execute.
        pc: u32,
        /// Original baseline GPU status.
        baseline: u32,
    },
    /// The previous timer read pair was unstable.
    Timer {
        /// Original first read of the next pair.
        pc: u32,
    },
}

/// Required accesses to the same kernel/device owners and timeout services.
pub trait Backend {
    /// Backend failure, including unknown input or unavailable clock progress.
    type Error;
    /// Shares read-only access to the retained timer with reentrant callbacks. Backends without
    /// nested callbacks need not retain it. This is host ownership binding, not a guest operation.
    fn bind_timer_view(&mut self, _view: TimerView) -> Result<(), Self::Error> {
        Ok(())
    }
    /// Reads the actual counter or MMIO word at the specified instruction.
    fn read_word(&mut self, pc: u32, address: u32) -> Result<u32, Self::Error>;
    /// Reads only source-consumed bits; a zero mask still performs the original access but claims
    /// no value for the discarded result. The default uses a fully known device read.
    fn read_word_masked(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, Self::Error> {
        self.read_word(pc, address).map(|value| value & mask)
    }
    /// Gives control to the native scheduler at an unsatisfied wait. Read-only backends may leave
    /// externally supplied observations unchanged. Implementations must not manufacture the waited
    /// value: any progress must come from their actual device/event owners.
    fn wait_progress(&mut self, point: WaitPoint) -> Result<(), Self::Error>;
    /// Executes the timeout diagnostic at `61080`, format `7BE08`.
    fn diagnostic_6b3f0(&mut self, pc: u32, format: u32) -> Result<(), Self::Error>;
    /// Executes the required native PAD clear-mode operation.
    fn change_clear_pad_679b8(&mut self, pc: u32, value: u32) -> Result<(), Self::Error>;
    /// Executes the required native root-counter clear-mode operation.
    fn change_clear_rcnt_679c8(
        &mut self,
        pc: u32,
        counter: u32,
        value: u32,
    ) -> Result<(), Self::Error>;
}

/// Explicit execution policy, separate from the original `mode << 15` timeout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Limits {
    /// Maximum pairs for each stable timer-read loop.
    pub timer_pairs: u32,
    /// Maximum GPU parity reads after the second counter wait.
    pub parity_reads: u32,
    /// Maximum counter reads per `61034` invocation, including its first read.
    pub counter_reads: u32,
}

/// Completed source operations in their actual order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Event {
    /// Completed read, including initialized-data reads.
    Read {
        /// Original instruction.
        pc: u32,
        /// Actual address.
        address: u32,
        /// Bits consumed by the source; other result bits are not asserted known.
        mask: u32,
        /// Read result restricted to the consumed bits.
        value: u32,
    },
    /// Completed global store; earlier writes survive a later failed read.
    Store {
        /// Original instruction.
        pc: u32,
        /// Actual address.
        address: u32,
        /// Previous word in the same owner.
        before: u32,
        /// Written word.
        after: u32,
    },
    /// A counter wait returned, including its ordinary timeout return.
    Wait {
        /// Original call instruction.
        pc: u32,
        /// Actual wrapping target.
        target: u32,
        /// Original timeout argument before the shift.
        mode: u32,
        /// Whether the original timeout services executed.
        timed_out: bool,
    },
    /// A required timeout service completed.
    Service {
        /// Original call instruction.
        pc: u32,
    },
}

/// Source data cannot construct the supported initialized owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceError {
    /// Required source words are absent.
    Truncated,
    /// Immutable MMIO pointer differs from the source-backed variant.
    Pointer {
        /// Initialized-data address.
        address: u32,
        /// Actual source word.
        value: u32,
    },
}

/// Failed execution retains all preceding state and external effects.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// A previous failure forbids retrying from a later instruction.
    Terminal,
    /// Explicit policy ended before this next read, not an original timeout.
    Limit {
        /// Next source read.
        pc: u32,
    },
    /// Actual backend operation failed.
    Backend {
        /// Failed source instruction or call.
        pc: u32,
        /// Backend error.
        source: E,
    },
}

/// Read-only handle to the actual retained timer word; it cannot write or create a new epoch.
#[derive(Clone, Debug, hp2_checkpoint::Snapshot)]
pub struct TimerView(Rc<Cell<u32>>);
impl TimerView {
    /// Last completed store on the source owner, including writes after this view was issued.
    pub fn value(&self) -> u32 {
        self.0.get()
    }
    pub(crate) fn same_owner(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// Move-only owner of `74C04` and `74C08`, initialized from US.GAM data.
/// The kernel counter remains in the required backend; it is never mirrored here.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct State {
    previous_timer: Rc<Cell<u32>>,
    previous_counter: u32,
    terminal: bool,
}

impl State {
    /// Reads immutable pointer constants and the two initialized words.
    pub fn from_us_gam(source: &[u8]) -> Result<Self, ResourceError> {
        Self::from_reader(|address| source.get(address.checked_sub(0xF800)? as usize).copied())
    }
    /// Loads the shared VSync implementation's initialized words from another executable.
    pub fn from_reader(read: impl Fn(u32) -> Option<u8>) -> Result<Self, ResourceError> {
        for (address, expected) in [(0x74BFC, GPU_STATUS), (0x74C00, TIMER1_COUNT)] {
            let value = source_word(&read, address)?;
            if value != expected {
                return Err(ResourceError::Pointer { address, value });
            }
        }
        Ok(Self {
            previous_timer: Rc::new(Cell::new(source_word(&read, 0x74C04)?)),
            previous_counter: source_word(&read, 0x74C08)?,
            terminal: false,
        })
    }

    /// Last actual `61000` store or initialized source word.
    pub fn previous_timer(&self) -> u32 {
        self.previous_timer.get()
    }

    /// Issues a read-only alias of this exact retained word for nested native callbacks.
    pub fn timer_view(&self) -> TimerView {
        TimerView(Rc::clone(&self.previous_timer))
    }

    /// Last actual `60FF4` store or initialized source word.
    pub const fn previous_counter(&self) -> u32 {
        self.previous_counter
    }

    /// Whether a failed execution has made this owner terminal.
    pub const fn is_terminal(&self) -> bool {
        self.terminal
    }

    /// Executes `60EBC`. Negative arguments return the actual counter; `1` returns timer delta.
    /// Other nonnegative arguments execute both counter waits and the reached parity/timer loops.
    pub fn vsync<B: Backend>(
        &mut self,
        argument: u32,
        backend: &mut B,
        limits: Limits,
        mut observe: impl FnMut(Event),
    ) -> Result<u32, Error<B::Error>> {
        if self.terminal {
            return Err(Error::Terminal);
        }
        let result = backend
            .bind_timer_view(self.timer_view())
            .map_err(|source| Error::Backend {
                pc: 0x60EBC,
                source,
            })
            .and_then(|()| self.inner(argument, backend, limits, &mut observe));
        self.terminal = result.is_err();
        result
    }

    fn inner<B: Backend>(
        &mut self,
        argument: u32,
        backend: &mut B,
        limits: Limits,
        observe: &mut impl FnMut(Event),
    ) -> Result<u32, Error<B::Error>> {
        let delta = timer_prefix(backend, limits, self.previous_timer.get(), observe)?;
        if (argument as i32) < 0 {
            return read(backend, observe, 0x60F20, COUNTER);
        }
        if argument == 1 {
            return Ok(delta);
        }
        let (target, mode, pc) = if argument == 0 {
            (self.previous_counter, 0, 0x60F5C)
        } else {
            (
                self.previous_counter.wrapping_sub(1).wrapping_add(argument),
                argument.wrapping_sub(1),
                0x60F44,
            )
        };
        read_local(observe, pc, 0x74C08, self.previous_counter);
        wait(backend, observe, limits, 0x60F6C, target, mode)?;
        read_local(observe, 0x60F78, 0x74BFC, GPU_STATUS);
        // This reread, not the entry status, supplies the parity comparison baseline.
        let status = read(backend, observe, 0x60F80, GPU_STATUS)?;
        let counter = read(backend, observe, 0x60F88, COUNTER)?;
        wait(
            backend,
            observe,
            limits,
            0x60F90,
            counter.wrapping_add(1),
            1,
        )?;
        if status & 0x40_0000 != 0 {
            read_local(observe, 0x60FAC, 0x74BFC, GPU_STATUS);
            let mut parity_reads = 0;
            let mut pc = 0x60FB4;
            loop {
                consume(&mut parity_reads, limits.parity_reads, pc)?;
                if parity_reads > 1 {
                    progress(
                        backend,
                        WaitPoint::Parity {
                            pc,
                            baseline: status,
                        },
                    )?;
                }
                if (read(backend, observe, pc, GPU_STATUS)? ^ status) & 0x8000_0000 != 0 {
                    break;
                }
                pc = 0x60FC8;
            }
        }
        let counter = read(backend, observe, 0x60FE4, COUNTER)?;
        read_local(observe, 0x60FEC, 0x74C00, TIMER1_COUNT);
        store(
            observe,
            0x60FF4,
            0x74C08,
            &mut self.previous_counter,
            counter,
        );
        let mut pairs = 0;
        loop {
            consume(&mut pairs, limits.timer_pairs, 0x60FF8)?;
            if pairs > 1 {
                progress(backend, WaitPoint::Timer { pc: 0x60FF8 })?;
            }
            let first = read(backend, observe, 0x60FF8, TIMER1_COUNT)?;
            let before = self.previous_timer.replace(first);
            observe(Event::Store {
                pc: 0x61000,
                address: 0x74C04,
                before,
                after: first,
            });
            read_local(observe, 0x61008, 0x74C04, self.previous_timer.get());
            if self.previous_timer.get() == read(backend, observe, 0x6100C, TIMER1_COUNT)? {
                return Ok(delta);
            }
        }
    }
}

// The negative entry only reads the retained timer word. A synchronous enclosing VSync has not
// written that word while it yields at a counter wait, so nested CD callbacks share its entry value
// without borrowing a second mutable State or advancing time on a read.
pub(crate) fn query_counter<B: Backend>(
    previous_timer: u32,
    backend: &mut B,
    limits: Limits,
    mut observe: impl FnMut(Event),
) -> Result<u32, Error<B::Error>> {
    timer_prefix(backend, limits, previous_timer, &mut observe)?;
    read(backend, &mut observe, 0x60F20, COUNTER)
}

fn timer_prefix<B: Backend>(
    backend: &mut B,
    limits: Limits,
    previous_timer: u32,
    observe: &mut impl FnMut(Event),
) -> Result<u32, Error<B::Error>> {
    read_local(observe, 0x60EC0, 0x74BFC, GPU_STATUS);
    read_local(observe, 0x60EC8, 0x74C00, TIMER1_COUNT);
    read(backend, observe, 0x60EDC, GPU_STATUS)?;
    let mut pairs = 0;
    let timer = loop {
        consume(&mut pairs, limits.timer_pairs, 0x60EE0)?;
        if pairs > 1 {
            progress(backend, WaitPoint::Timer { pc: 0x60EE0 })?;
        }
        let first = read(backend, observe, 0x60EE0, TIMER1_COUNT)?;
        let second = read(backend, observe, 0x60EF0, TIMER1_COUNT)?;
        if first == second {
            break first;
        }
    };
    read_local(observe, 0x60F08, 0x74C04, previous_timer);
    Ok(timer.wrapping_sub(previous_timer) & 0xFFFF)
}

fn wait<B: Backend>(
    backend: &mut B,
    observe: &mut impl FnMut(Event),
    limits: Limits,
    pc: u32,
    target: u32,
    mode: u32,
) -> Result<(), Error<B::Error>> {
    let mut budget = mode.wrapping_shl(15);
    let mut reads = 0;
    consume(&mut reads, limits.counter_reads, 0x61044)?;
    let mut counter = read(backend, observe, 0x61044, COUNTER)?;
    let mut timed_out = false;
    while (counter as i32) < (target as i32) {
        budget = budget.wrapping_sub(1);
        if budget == u32::MAX {
            backend
                .diagnostic_6b3f0(0x61080, 0x7BE08)
                .map_err(|source| Error::Backend {
                    pc: 0x61080,
                    source,
                })?;
            observe(Event::Service { pc: 0x61080 });
            backend
                .change_clear_pad_679b8(0x61088, 0)
                .map_err(|source| Error::Backend {
                    pc: 0x61088,
                    source,
                })?;
            observe(Event::Service { pc: 0x61088 });
            backend
                .change_clear_rcnt_679c8(0x61094, 3, 0)
                .map_err(|source| Error::Backend {
                    pc: 0x61094,
                    source,
                })?;
            observe(Event::Service { pc: 0x61094 });
            timed_out = true;
            break;
        }
        consume(&mut reads, limits.counter_reads, 0x610A8)?;
        progress(
            backend,
            WaitPoint::Counter {
                pc: 0x610A8,
                target,
                remaining: budget,
            },
        )?;
        counter = read(backend, observe, 0x610A8, COUNTER)?;
    }
    observe(Event::Wait {
        pc,
        target,
        mode,
        timed_out,
    });
    Ok(())
}

fn progress<B: Backend>(backend: &mut B, point: WaitPoint) -> Result<(), Error<B::Error>> {
    let (WaitPoint::Counter { pc, .. } | WaitPoint::Parity { pc, .. } | WaitPoint::Timer { pc }) =
        point;
    backend
        .wait_progress(point)
        .map_err(|source| Error::Backend { pc, source })
}

fn consume<E>(used: &mut u32, limit: u32, pc: u32) -> Result<(), Error<E>> {
    if *used >= limit {
        return Err(Error::Limit { pc });
    }
    *used = used.wrapping_add(1);
    Ok(())
}

fn read<B: Backend>(
    backend: &mut B,
    observe: &mut impl FnMut(Event),
    pc: u32,
    address: u32,
) -> Result<u32, Error<B::Error>> {
    let mask = if address == GPU_STATUS {
        match pc {
            0x60EDC => 0, // Completely overwritten before any consumer.
            0x60F80 => 0x8040_0000,
            _ => 0x8000_0000,
        }
    } else {
        u32::MAX
    };
    let value = backend
        .read_word_masked(pc, address, mask)
        .map_err(|source| Error::Backend { pc, source })?
        & mask;
    observe(Event::Read {
        pc,
        address,
        mask,
        value,
    });
    Ok(value)
}

fn read_local(observe: &mut impl FnMut(Event), pc: u32, address: u32, value: u32) {
    observe(Event::Read {
        pc,
        address,
        mask: u32::MAX,
        value,
    });
}

fn store(observe: &mut impl FnMut(Event), pc: u32, address: u32, value: &mut u32, after: u32) {
    let before = *value;
    *value = after;
    observe(Event::Store {
        pc,
        address,
        before,
        after,
    });
}

fn source_word(read: &impl Fn(u32) -> Option<u8>, address: u32) -> Result<u32, ResourceError> {
    let mut bytes = [0; 4];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = read(address.wrapping_add(i as u32)).ok_or(ResourceError::Truncated)?;
    }
    Ok(u32::from_le_bytes(bytes))
}
