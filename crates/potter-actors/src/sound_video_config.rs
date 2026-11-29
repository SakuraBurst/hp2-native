//! Native `62BCC` construction and `5EC38..5F12C` `PutDispEnv` configuration.
//!
//! The split prefix API stops at `5EE1C` and becomes continuation-pending. The full API executes
//! prefix, horizontal/vertical commands and the actual cache copy atomically. No renderer or clock
//! is supplied here.

/// Number of bytes in the original `DispEnv` layout used by this component.
pub const ENV_BYTES: usize = 20;
/// First instruction after the bounded mode-producing prefix, for either cache outcome.
pub const CONTINUATION_PC: u32 = 0x5EE1C;
/// Original JR instruction of the complete function; the caller owns its actual continuation.
pub const RETURN_PC: u32 = 0x5F128;
/// Actual hardware store executed by the source `6005C` GP1 writer.
pub const GP1_WRITER_PC: u32 = 0x6006C;

const STATUS_ADDRESS: u32 = 0x74A82;
const REVERSE_ADDRESS: u32 = 0x74A83;
const CACHE_ADDRESS: u32 = 0x74AEC;
const DISPATCH_POINTER: u32 = 0x74A78;
const GP1_CALLBACK: u32 = 0x74A48;
const ERROR_CALLBACK: u32 = 0x74A7C;
const GP1_ADDRESS_POINTER: u32 = 0x74B88;
const RANGE_TABLE_ADDRESS: u32 = 0x74B54;
const MULTIPLIER_TABLE_ADDRESS: u32 = 0x74B7C;
const DISPATCH_BASE: u32 = 0x74A38;
const GP1_CALLBACK_KEY: u32 = 0x6005C;
const ERROR_CALLBACK_KEY: u32 = 0x60D9C;
const GP1_ADDRESS: u32 = 0x1F80_1814;
const ERROR_FORMAT: u32 = 0x8BDB0;

/// A checked byte-level access failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessError {
    /// The access falls outside the 20-byte environment.
    OutOfRange {
        /// First byte offset.
        offset: usize,
        /// Access width in bytes.
        width: usize,
    },
    /// The access is not naturally aligned.
    Unaligned {
        /// First byte offset.
        offset: usize,
        /// Access width in bytes.
        width: usize,
    },
    /// A source read needs bytes that have no established value.
    Missing {
        /// Source instruction performing the read.
        pc: u32,
        /// First byte offset.
        offset: usize,
        /// Access width in bytes.
        width: usize,
    },
}

/// One completed environment store with independent byte validity before and after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Store {
    /// Original store instruction.
    pub pc: u32,
    /// Environment-relative byte offset.
    pub offset: usize,
    /// Store width in bytes.
    pub width: usize,
    /// Original register value; only its low `width` bytes are stored.
    pub value: u32,
    /// Previous bytes at the store location; unused entries are `None`.
    pub before: [Option<u8>; 4],
    /// New bytes at the store location; unused entries are `None`.
    pub after: [Option<u8>; 4],
}

/// Completed external effects and environment stores in producer order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A completed `DispEnv` store.
    Store(Store),
    /// The required invalid-environment callback returned.
    Report {
        /// Original indirect call instruction.
        pc: u32,
        /// Original format argument.
        format: u32,
    },
    /// The actual `75614` word was read by `67A08`.
    VideoMode {
        /// Original load instruction.
        pc: u32,
        /// Full word returned by the required backend.
        value: u32,
    },
    /// A GP1 write completed through the original `6005C` dispatch.
    Gp1 {
        /// Original indirect call instruction.
        pc: u32,
        /// Actual hardware store instruction inside the called writer.
        writer_pc: u32,
        /// Raw command word supplied to the backend.
        command: u32,
    },
    /// One actual byte copied to the single cache owner by `6595C`.
    CacheStore {
        /// Actual store instruction inside the copy helper.
        pc: u32,
        /// Cache-relative byte offset.
        offset: usize,
        /// Previous cached byte, including independent validity.
        before: Option<u8>,
        /// Copied byte, preserving unknown validity rather than inventing zero.
        after: Option<u8>,
    },
}

/// Snapshot-able 20-byte display environment with independent byte validity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DispEnv {
    bytes: [Option<u8>; ENV_BYTES],
}

impl DispEnv {
    /// Creates an environment from explicit bytes; no missing byte is replaced by zero.
    pub const fn from_bytes(bytes: [Option<u8>; ENV_BYTES]) -> Self {
        Self { bytes }
    }

    /// Returns a clonable snapshot, leaving the authoritative mutable owner unchanged.
    pub const fn bytes(&self) -> [Option<u8>; ENV_BYTES] {
        self.bytes
    }

    /// Executes a checked source-shaped byte/halfword/word store.
    pub fn store_bits(
        &mut self,
        pc: u32,
        offset: usize,
        width: usize,
        value: u32,
    ) -> Result<Store, AccessError> {
        if !matches!(width, 1 | 2 | 4)
            || offset.checked_add(width).is_none_or(|end| end > ENV_BYTES)
        {
            return Err(AccessError::OutOfRange { offset, width });
        }
        if !offset.is_multiple_of(width) {
            return Err(AccessError::Unaligned { offset, width });
        }
        let mut before = [None; 4];
        for (index, slot) in before.iter_mut().enumerate().take(width) {
            let address = offset
                .checked_add(index)
                .ok_or(AccessError::OutOfRange { offset, width })?;
            *slot = self
                .bytes
                .get(address)
                .copied()
                .ok_or(AccessError::OutOfRange { offset, width })?;
        }
        let mut after = [None; 4];
        for (index, slot) in after.iter_mut().enumerate().take(width) {
            let address = offset
                .checked_add(index)
                .ok_or(AccessError::OutOfRange { offset, width })?;
            let byte = value.wrapping_shr((index as u32).wrapping_mul(8)) as u8;
            let destination = self
                .bytes
                .get_mut(address)
                .ok_or(AccessError::OutOfRange { offset, width })?;
            *destination = Some(byte);
            *slot = Some(byte);
        }
        Ok(Store {
            pc,
            offset,
            width,
            value,
            before,
            after,
        })
    }

    /// Constructs all 20 bytes using the twelve stores of `62BCC`, including its return delay slot.
    pub fn construct_62bcc(
        x: u16,
        y: u16,
        width: u16,
        height: u16,
        mut observe: impl FnMut(Event),
    ) -> Result<Self, AccessError> {
        let mut env = Self::from_bytes([None; ENV_BYTES]);
        for (pc, offset, store_width, value) in [
            (0x62BD4, 0, 2, u32::from(x)),
            (0x62BD8, 2, 2, u32::from(y)),
            (0x62BDC, 4, 2, u32::from(width)),
            (0x62BE0, 8, 2, 0),
            (0x62BE4, 10, 2, 0),
            (0x62BE8, 12, 2, 0),
            (0x62BEC, 14, 2, 0),
            (0x62BF0, 17, 1, 0),
            (0x62BF4, 16, 1, 0),
            (0x62BF8, 19, 1, 0),
            (0x62BFC, 18, 1, 0),
            (0x62C04, 6, 2, u32::from(height)),
        ] {
            let store = env.store_bits(pc, offset, store_width, value)?;
            observe(Event::Store(store));
        }
        Ok(env)
    }

    fn byte(&self, pc: u32, offset: usize, width: usize) -> Result<u8, AccessError> {
        match self.bytes.get(offset) {
            Some(Some(value)) => Ok(*value),
            Some(None) => Err(AccessError::Missing { pc, offset, width }),
            None => Err(AccessError::OutOfRange { offset, width }),
        }
    }

    fn half(&self, pc: u32, offset: usize) -> Result<u16, AccessError> {
        let low = self.byte(pc, offset, 2)?;
        let high_offset = offset
            .checked_add(1)
            .ok_or(AccessError::OutOfRange { offset, width: 2 })?;
        let high = self.byte(pc, high_offset, 2)?;
        Ok(u16::from_le_bytes([low, high]))
    }

    fn signed_half(&self, pc: u32, offset: usize) -> Result<i32, AccessError> {
        Ok(i32::from(self.half(pc, offset)? as i16))
    }

    fn word(&self, pc: u32, offset: usize) -> Result<u32, AccessError> {
        let mut bytes = [0u8; 4];
        for (index, slot) in bytes.iter_mut().enumerate() {
            let address = offset
                .checked_add(index)
                .ok_or(AccessError::OutOfRange { offset, width: 4 })?;
            *slot = self.byte(pc, address, 4)?;
        }
        Ok(u32::from_le_bytes(bytes))
    }
}

/// Resource initialization failure for the bounded dispatch/cache variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceError {
    /// A required initialized byte or word is absent.
    Truncated {
        /// First unavailable source address.
        address: u32,
    },
    /// An immutable dispatch pointer differs from the supported original variant.
    Pointer {
        /// Pointer location in US.GAM.
        address: u32,
        /// Required source value.
        expected: u32,
        /// Actual source value.
        actual: u32,
    },
}

/// Required native services; no default video mode or GP1 success is supplied.
pub trait Backend {
    /// Backend-specific failure, including an unavailable actual video-mode word.
    type Error;

    /// Reports an environment status of at least two through `60D9C`.
    fn report_60d9c(&mut self, pc: u32, format: u32, env: &DispEnv) -> Result<(), Self::Error>;

    /// Reads the actual `75614` word for `67A08`.
    fn read_video_mode_67a08(&mut self, pc: u32) -> Result<u32, Self::Error>;

    /// Writes one raw GP1 command through the actual native video owner.
    fn write_gp1(&mut self, pc: u32, command: u32) -> Result<(), Self::Error>;
}

/// Explicit result of the bounded prefix. Both variants continue at `5EE1C`, not function completion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The origin and mode commands were emitted and env `+0x12` was changed to eight.
    Produced {
        /// Retained continuation cursor.
        next_pc: u32,
        /// Completed display-origin command at `5ECB4`.
        origin: u32,
        /// Completed display-mode command at `5EE0C`.
        mode: u32,
    },
    /// The cached environment matched after the origin command; mode production was skipped.
    CacheHit {
        /// Retained continuation cursor.
        next_pc: u32,
    },
}

/// Result of one atomic full `PutDispEnv` call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FullOutcome {
    /// The completed prefix result, including whether mode was cached.
    pub prefix: Outcome,
    /// Horizontal range command, or `None` when the suffix cache gate skipped it.
    pub horizontal: Option<u32>,
    /// Vertical range command, or `None` when the suffix cache gate skipped it.
    pub vertical: Option<u32>,
    /// Original JR instruction; the caller owns its actual continuation.
    pub return_pc: u32,
}

struct RangeCommands {
    horizontal: Option<u32>,
    vertical: Option<u32>,
}

/// A failed call retains completed effects and cannot be retried from a later instruction.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// A previous failure made this owner terminal.
    Terminal,
    /// A split prefix returned successfully but its suffix was not executed.
    ContinuationPending {
        /// Required suffix cursor.
        next_pc: u32,
    },
    /// A required environment byte was unavailable or an access was invalid.
    Access(AccessError),
    /// The video byte indexes outside the bounded ten-entry source table.
    UnsupportedVideo {
        /// First table access requiring this entry.
        pc: u32,
        /// Actual video byte.
        video: u8,
    },
    /// A required native service failed.
    Backend {
        /// Source instruction or call at the failure boundary.
        pc: u32,
        /// Backend-specific error.
        source: E,
    },
}

impl<E> From<AccessError> for Error<E> {
    fn from(error: AccessError) -> Self {
        Self::Access(error)
    }
}

/// Move-only owner of source tables, status, reverse flag and the single current cached environment.
/// The backend owns actual video/GP1 state; this component never mirrors it.
#[derive(Debug)]
pub struct ModePrefix {
    status: u8,
    reverse: u8,
    cached: DispEnv,
    ranges: [(u16, u16); 10],
    multipliers: [u8; 5],
    prefix_pending: bool,
    terminal: bool,
}

impl ModePrefix {
    /// Loads the bounded source variant and its current cache from US.GAM initialized bytes.
    pub fn from_us_gam(source: &[u8]) -> Result<Self, ResourceError> {
        for (address, expected) in [
            (DISPATCH_POINTER, DISPATCH_BASE),
            (GP1_CALLBACK, GP1_CALLBACK_KEY),
            (ERROR_CALLBACK, ERROR_CALLBACK_KEY),
            (GP1_ADDRESS_POINTER, GP1_ADDRESS),
        ] {
            let actual = source_word(source, address)?;
            if actual != expected {
                return Err(ResourceError::Pointer {
                    address,
                    expected,
                    actual,
                });
            }
        }
        let mut cache = [None; ENV_BYTES];
        for (index, slot) in cache.iter_mut().enumerate() {
            let offset = u32::try_from(index).map_err(|_| ResourceError::Truncated {
                address: CACHE_ADDRESS,
            })?;
            let address = CACHE_ADDRESS
                .checked_add(offset)
                .ok_or(ResourceError::Truncated {
                    address: CACHE_ADDRESS,
                })?;
            *slot = Some(source_byte(source, address)?);
        }
        let mut ranges = [(0, 0); 10];
        for (index, slot) in ranges.iter_mut().enumerate() {
            let offset = u32::try_from(index).map_err(|_| ResourceError::Truncated {
                address: RANGE_TABLE_ADDRESS,
            })?;
            let address = RANGE_TABLE_ADDRESS
                .checked_add(offset.wrapping_mul(4))
                .ok_or(ResourceError::Truncated {
                    address: RANGE_TABLE_ADDRESS,
                })?;
            let start = source_half(source, address)?;
            let end = source_half(source, address.wrapping_add(2))?;
            *slot = (start, end);
        }
        let mut multipliers = [0; 5];
        for (index, slot) in multipliers.iter_mut().enumerate() {
            let address = MULTIPLIER_TABLE_ADDRESS.wrapping_add(index as u32);
            *slot = source_byte(source, address)?;
        }
        let mut owner = Self::from_initialized(
            source_byte(source, STATUS_ADDRESS)?,
            source_byte(source, REVERSE_ADDRESS)?,
            DispEnv::from_bytes(cache),
        );
        owner.ranges = ranges;
        owner.multipliers = multipliers;
        Ok(owner)
    }

    /// Uses explicit current cache inputs and the verified original range tables.
    pub const fn from_initialized(status: u8, reverse: u8, cached: DispEnv) -> Self {
        Self {
            status,
            reverse,
            cached,
            ranges: [
                (590, 3150),
                (600, 3160),
                (539, 3227),
                (615, 3175),
                (620, 3180),
                (610, 3170),
                (624, 3184),
                (560, 3248),
                (635, 3195),
                (640, 3200),
            ],
            multipliers: [10, 8, 7, 5, 4],
            prefix_pending: false,
            terminal: false,
        }
    }

    /// Returns the source/current cache owned by this prefix.
    pub const fn cached(&self) -> &DispEnv {
        &self.cached
    }

    /// Executes only `5EC38..5EE18`; success makes this split owner continuation-pending.
    pub fn execute<B: Backend>(
        &mut self,
        env: &mut DispEnv,
        backend: &mut B,
        mut observe: impl FnMut(Event),
    ) -> Result<Outcome, Error<B::Error>> {
        if self.terminal {
            return Err(Error::Terminal);
        }
        if self.prefix_pending {
            return Err(Error::ContinuationPending {
                next_pc: CONTINUATION_PC,
            });
        }
        let result = self.inner(env, backend, &mut observe);
        match &result {
            Ok(_) => self.prefix_pending = true,
            Err(_) => self.terminal = true,
        }
        result
    }

    /// Executes all of `5EC38..5F12C` as one native call, including the actual cache copy.
    pub fn execute_full<B: Backend>(
        &mut self,
        env: &mut DispEnv,
        backend: &mut B,
        mut observe: impl FnMut(Event),
    ) -> Result<FullOutcome, Error<B::Error>> {
        if self.terminal {
            return Err(Error::Terminal);
        }
        if self.prefix_pending {
            return Err(Error::ContinuationPending {
                next_pc: CONTINUATION_PC,
            });
        }
        let result = (|| {
            let prefix = self.inner(env, backend, &mut observe)?;
            let commands = self.suffix(env, backend, &mut observe)?;
            Ok(FullOutcome {
                prefix,
                horizontal: commands.horizontal,
                vertical: commands.vertical,
                return_pc: RETURN_PC,
            })
        })();
        if result.is_err() {
            self.terminal = true;
        }
        result
    }

    fn inner<B: Backend>(
        &self,
        env: &mut DispEnv,
        backend: &mut B,
        observe: &mut impl FnMut(Event),
    ) -> Result<Outcome, Error<B::Error>> {
        if self.status >= 2 {
            backend
                .report_60d9c(0x5EC80, ERROR_FORMAT, env)
                .map_err(|source| Error::Backend {
                    pc: 0x5EC80,
                    source,
                })?;
            observe(Event::Report {
                pc: 0x5EC80,
                format: ERROR_FORMAT,
            });
        }

        let y = env.half(0x5EC8C, 2)?;
        let x = env.half(0x5EC90, 0)?;
        let origin = 0x0500_0000 | (u32::from(y) & 0x3FF).wrapping_shl(10) | (u32::from(x) & 0x3FF);
        backend
            .write_gp1(0x5ECB4, origin)
            .map_err(|source| Error::Backend {
                pc: 0x5ECB4,
                source,
            })?;
        observe(Event::Gp1 {
            pc: 0x5ECB4,
            writer_pc: GP1_WRITER_PC,
            command: origin,
        });

        if self.cached.word(0x5ECBC, 16)? == env.word(0x5ECC0, 16)?
            && self.cached.signed_half(0x5ECD0, 0)? == env.signed_half(0x5ECD4, 0)?
            && self.cached.signed_half(0x5ECE8, 2)? == env.signed_half(0x5ECEC, 2)?
            && self.cached.signed_half(0x5ED00, 4)? == env.signed_half(0x5ED04, 4)?
            && self.cached.signed_half(0x5ED18, 6)? == env.signed_half(0x5ED1C, 6)?
        {
            return Ok(Outcome::CacheHit {
                next_pc: CONTINUATION_PC,
            });
        }

        let video = backend
            .read_video_mode_67a08(0x67A0C)
            .map_err(|source| Error::Backend {
                pc: 0x67A0C,
                source,
            })?;
        observe(Event::VideoMode {
            pc: 0x67A0C,
            value: video,
        });
        let video_byte = video as u8;
        let store = env.store_bits(0x5ED38, 18, 1, u32::from(video_byte))?;
        observe(Event::Store(store));

        let mut mode = 0x0800_0000u32;
        if video_byte == 1 {
            mode |= 0x08;
        }
        if env.byte(0x5ED50, 17, 1)? != 0 {
            mode |= 0x10;
        }
        if env.byte(0x5ED64, 16, 1)? != 0 {
            mode |= 0x20;
        }
        if self.reverse != 0 {
            mode |= 0x80;
        }
        let width = env.signed_half(0x5ED90, 4)?;
        if width >= 281 {
            if width < 353 {
                mode |= 0x01;
            } else if width < 401 {
                mode |= 0x40;
            } else if width < 561 {
                mode |= 0x02;
            } else {
                mode |= 0x03;
            }
        }
        let height = env.signed_half(0x5EDDC, 6)?;
        let height_limit = if video_byte == 0 { 257 } else { 289 };
        if height >= height_limit {
            mode |= 0x24;
        }

        backend
            .write_gp1(0x5EE0C, mode)
            .map_err(|source| Error::Backend {
                pc: 0x5EE0C,
                source,
            })?;
        observe(Event::Gp1 {
            pc: 0x5EE0C,
            writer_pc: GP1_WRITER_PC,
            command: mode,
        });
        let store = env.store_bits(0x5EE18, 18, 1, 8)?;
        observe(Event::Store(store));
        Ok(Outcome::Produced {
            next_pc: CONTINUATION_PC,
            origin,
            mode,
        })
    }

    fn suffix<B: Backend>(
        &mut self,
        env: &mut DispEnv,
        backend: &mut B,
        observe: &mut impl FnMut(Event),
    ) -> Result<RangeCommands, Error<B::Error>> {
        if self.cached.signed_half(0x5EE24, 8)? == env.signed_half(0x5EE28, 8)?
            && self.cached.signed_half(0x5EE3C, 10)? == env.signed_half(0x5EE40, 10)?
            && self.cached.signed_half(0x5EE54, 12)? == env.signed_half(0x5EE58, 12)?
            && self.cached.signed_half(0x5EE6C, 14)? == env.signed_half(0x5EE70, 14)?
            && env.byte(0x5EE84, 18, 1)? != 8
        {
            self.copy_cache(env, observe)?;
            return Ok(RangeCommands {
                horizontal: None,
                vertical: None,
            });
        }

        let video = backend
            .read_video_mode_67a08(0x67A0C)
            .map_err(|source| Error::Backend {
                pc: 0x67A0C,
                source,
            })?;
        observe(Event::VideoMode {
            pc: 0x67A0C,
            value: video,
        });
        let video_byte = video as u8;
        let store = env.store_bits(0x5EE9C, 18, 1, u32::from(video_byte))?;
        observe(Event::Store(store));

        let screen_y = env.signed_half(0x5EEA4, 10)?;
        let mut vertical_start = screen_y.wrapping_add(if video_byte == 0 { 16 } else { 19 });
        let screen_height = env.signed_half(0x5EEB4, 14)?;
        let mut vertical_end = vertical_start.wrapping_add(if screen_height == 0 {
            240
        } else {
            screen_height
        });

        let width = env.signed_half(0x5EEC8, 4)?;
        let category = if width < 281 {
            0usize
        } else if width < 353 {
            1
        } else if width < 401 {
            2
        } else if width < 561 {
            3
        } else {
            4
        };
        let screen_x = env.signed_half(0x5EF04, 8)?;
        let multiplier = self
            .multipliers
            .get(category)
            .copied()
            .map(i32::from)
            .ok_or(Error::UnsupportedVideo {
                pc: 0x5EF10,
                video: video_byte,
            })?;
        let table_index = usize::from(video_byte)
            .checked_mul(5)
            .and_then(|base| base.checked_add(category))
            .ok_or(Error::UnsupportedVideo {
                pc: 0x5EF3C,
                video: video_byte,
            })?;
        let (table_start, table_end) =
            self.ranges
                .get(table_index)
                .copied()
                .ok_or(Error::UnsupportedVideo {
                    pc: 0x5EF3C,
                    video: video_byte,
                })?;

        let horizontal_start =
            i32::from(table_start).wrapping_add(screen_x.wrapping_mul(multiplier));
        let difference = i32::from(table_end).wrapping_sub(i32::from(table_start));
        let screen_width = env.signed_half(0x5EF4C, 12)?;
        let adjustment = if screen_width == 0 {
            difference
        } else {
            difference.wrapping_mul(screen_width) >> 8
        };
        let horizontal_end = horizontal_start.wrapping_add(adjustment);

        let (
            start_min,
            start_limit,
            end_limit,
            vertical_start_min,
            vertical_start_limit,
            vertical_end_limit,
        ) = if env.byte(0x5EF70, 18, 1)? == 0 {
            (500, 3251, 3291, 16, 258, 259)
        } else {
            (540, 3221, 3261, 19, 304, 306)
        };
        let horizontal_start = clamp_source(horizontal_start, start_min, start_limit);
        let horizontal_end = clamp_source(
            horizontal_end,
            horizontal_start.wrapping_add(multiplier.wrapping_mul(4)),
            end_limit,
        );
        vertical_start = clamp_source(vertical_start, vertical_start_min, vertical_start_limit);
        vertical_end = clamp_source(
            vertical_end,
            vertical_start.wrapping_add(2),
            vertical_end_limit,
        );

        let horizontal = 0x0600_0000
            | ((horizontal_start as u32) & 0x0FFF)
            | (((horizontal_end as u32) & 0x0FFF).wrapping_shl(12));
        backend
            .write_gp1(0x5F0CC, horizontal)
            .map_err(|source| Error::Backend {
                pc: 0x5F0CC,
                source,
            })?;
        observe(Event::Gp1 {
            pc: 0x5F0CC,
            writer_pc: GP1_WRITER_PC,
            command: horizontal,
        });

        let vertical = 0x0700_0000
            | ((vertical_start as u32) & 0x03FF)
            | (((vertical_end as u32) & 0x03FF).wrapping_shl(10));
        backend
            .write_gp1(0x5F0F8, vertical)
            .map_err(|source| Error::Backend {
                pc: 0x5F0F8,
                source,
            })?;
        observe(Event::Gp1 {
            pc: 0x5F0F8,
            writer_pc: GP1_WRITER_PC,
            command: vertical,
        });
        self.copy_cache(env, observe)?;
        Ok(RangeCommands {
            horizontal: Some(horizontal),
            vertical: Some(vertical),
        })
    }

    fn copy_cache(
        &mut self,
        env: &DispEnv,
        observe: &mut impl FnMut(Event),
    ) -> Result<(), AccessError> {
        for offset in 0..ENV_BYTES {
            let after = env
                .bytes
                .get(offset)
                .copied()
                .ok_or(AccessError::OutOfRange { offset, width: 1 })?;
            let before = self
                .cached
                .bytes
                .get(offset)
                .copied()
                .ok_or(AccessError::OutOfRange { offset, width: 1 })?;
            let destination = self
                .cached
                .bytes
                .get_mut(offset)
                .ok_or(AccessError::OutOfRange { offset, width: 1 })?;
            *destination = after;
            observe(Event::CacheStore {
                pc: 0x65978,
                offset,
                before,
                after,
            });
        }
        Ok(())
    }
}

fn clamp_source(value: i32, minimum: i32, limit: i32) -> i32 {
    if value < minimum {
        minimum
    } else if value < limit {
        value
    } else {
        limit.wrapping_sub(1)
    }
}

fn source_byte(source: &[u8], address: u32) -> Result<u8, ResourceError> {
    let index = address
        .checked_sub(0xF800)
        .and_then(|offset| usize::try_from(offset).ok())
        .ok_or(ResourceError::Truncated { address })?;
    source
        .get(index)
        .copied()
        .ok_or(ResourceError::Truncated { address })
}

fn source_half(source: &[u8], address: u32) -> Result<u16, ResourceError> {
    let low = source_byte(source, address)?;
    let high = source_byte(source, address.wrapping_add(1))?;
    Ok(u16::from_le_bytes([low, high]))
}

fn source_word(source: &[u8], address: u32) -> Result<u32, ResourceError> {
    let mut bytes = [0u8; 4];
    for (index, slot) in bytes.iter_mut().enumerate() {
        let offset = u32::try_from(index).map_err(|_| ResourceError::Truncated { address })?;
        let current = address
            .checked_add(offset)
            .ok_or(ResourceError::Truncated { address })?;
        *slot = source_byte(source, current)?;
    }
    Ok(u32::from_le_bytes(bytes))
}
