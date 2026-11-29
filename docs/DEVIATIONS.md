# Behavior differences and native policies

This document describes current deliberate policies, including cases where the
original reads memory left by earlier allocations. Addresses refer to NTSC-U
`US.GAM` unless identified as a BIOS address. Unsupported branches remain typed
errors. Architecture-only decisions and removed prototype modes are omitted.
The old menu/progress boundary policies 0050, 0052 and 0053 were superseded by
initialization and ordinary play from the executable's root.

## Functional time and native sound (ADR 0028)

The console advances CPU, CD and SPU hardware asynchronously. The native scheduler
passes two functional VBlanks per simulation frame, giving 30 Hz, and runs the
reached sound preparation, command queue and callback paths (`3E0DC`, `3DF40`).
Completion comes from those owners, not a recorded frame number. Poll counts and
loading duration can differ from the console; CPU-cycle equality is not claimed.

## Scene handoff (ADR 0030)

Original `10160`, `10328` and `27E88` can leave a room and enter another before the
next completed presentation. The port performs both on retained native owners;
one application step can include both prefixes. Loading callbacks run to their
functional completion, so physical disc seek time and original wall-clock loading
length are not reproduced. Simulation does not wait for a chosen screenshot.

## Presentation interpolation (ADR 0031)

The original renders integer simulation states. The window can interpolate
positions, source angles and animation clocks between adjacent native states,
then use the same integer transform/raster paths (`13ED4`, `63778`). UI, visibility,
materials and discrete state stay current; reloads, lifetime changes and large
jumps snap. This adds up to one simulation frame of latency and smooths display
without changing the 30 Hz VM, physics, random stream or sound.

## Virgin allocation bytes (ADR 0032)

The original startup clear at BIOS `BFC0D864` covers `10000..1FFE00`. Native virgin
sound allocations inherit the bounded clear; retired sound backing can be reused
by the same allocator, with intervening allocations invalidating stale backing.
The engine loads no BIOS and supplies no general console RAM image. Bytes outside
established owned histories remain unknown rather than receiving arbitrary zeros.

## Native quick-start cache (ADR 0033)

The original uses its memory-card format. Quick starts are a host convenience:
ordinary native input prepares fixed story boundaries, then a field codec stores
the complete World/VM/resource/device graph. Restore remints host capabilities,
checks ownership and validates the boundary. Executable/disc identities and body
checksums reject incompatible files. This is separate from in-game saves and is
not an arbitrary save-state UI or a replacement for original save/load logic.

## SPU and host audio timing (ADR 0034)

The native mixer produces 735 stereo samples per VBlank at 44.1 kHz. Original
register writes are delivered at the retained functional VBlank boundaries rather
than exact physical sample times. Mixing does not control ENVX/ENDX, DMA, IRQ or
VM readiness. A host device at another rate is resampled; an underrun emits zeros,
and excessive queued latency discards old PCM. These output policies never
advance or rewind simulation. XA audio is decoded separately from SPU voices.

## Transition presentation (ADR 0035)

The original striped transition (`2ACF0`, `2B2D0`, `2B338`) uses the game's position,
step and packet state. The port executes that transition through the native GPU
path and the same blend arithmetic. Its duration follows functional callbacks,
not mechanical disc timing. An absent player/camera during loading is represented
by a checked host sentinel, never a fabricated character position.

## Sound selector inside packet storage (ADR 0037)

At `52C88`, selector `0xFFFF` can address a byte of GPU packet storage. The original
may accidentally choose one of four language samples from a previous tag/color/UV
byte. After real language-table and DPSX reads are tried, the port returns `0xFF`
inside the current checked packet allocations. The ordinary request path treats
that value as silence. Other unowned addresses remain errors.

## Rounded SPSX DMA tail (ADR 0038)

Sample loading at `4C9A0` rounds to 64 bytes; the original may read old heap bytes
past the SPSX resource. The port zero-fills only the external rounded tail, at most
63 bytes, on the normal slot-1/slot-2 path. Bytes still inside the resource are
read normally. The reached ADPCM streams terminate before that tail, so it is not
played. Other DMA sources and paths retain their checked behavior.

## Reverb-clear chunk completes before WaitEvent

The reverb clear loop `6F174..6F1C4` starts one 1-KiB SPU DMA chunk (`_spu_t` at
`6F1A8`) and then calls `WaitEvent` at `6F1BC`. On the console the chunk finishes
on its own within microseconds. The port has no free-running DMA clock, so it
completes the current chunk at that `WaitEvent` call, before an older, already
delivered music event can be consumed in its place. BIOS events coalesce, so the
game still sees one event. Without this, a confirm press during the first startup
frames left the chunk pending and the next `_spu_t` stopped with `Dma4(Busy)`.

## Unknown event mask with no possible delivery (ADR 0039)

Original broadcast `4757C` reads an object mask even when later known conditions
make delivery impossible. The port may leave an unwritten mask unknown when the
known `9C`/`AE` gates prove false, or known event records contain no matching kind-8
ID (`475F0..4761C`). It still follows the real object links and preserves counters.
A possible matching delivery or any other unknown input retains the typed error.

## Scene image during book transitions (ADR 0040)

`11668` reads the displayed buffer using `5F130`/`5E8E8`, and `5A3FC` copies it to
the loading buffer. Since the CPU world renderer is separate from native UI VRAM,
the port explicitly rasterizes the final required simulation state into that draw
buffer before its original present. It never selects a host display-history image;
window frequency, captures and interpolation cannot change the copied contents.

## One real light beside a sentinel (ADR 0041)

`3C29C` can compare a position for light `0xFF` outside known resource storage.
When held/candidate slots contain exactly one distinct real light within the source
threshold, the port omits that unknown sentinel comparison: `20958` still places
the sole real light in lighting row 2. Internal slot order can differ, visible
lighting does not. Two distinct real lights or malformed/partly known data retain
the original checked path or error.

## Unowned sentinel sound selector (ADR 0042)

The same `52C88` selector `0xFFFF` can point into discarded packet bytes from a
previous map. After actual language/DPSX/current-packet owners are tried, the port
uses `0xFF` silence for this selector alone. It does not carry arbitrary old-map
heap residue across reloads. Every other unowned selector remains an error.

## Broom ceiling before its first floor pass (ADR 0043)

Property 49 (`42090`) can read an entirely unwritten object ceiling at `+0x108` on
the first broom frame. The console reads old packet bytes. The port returns the
floor writer's own no-surface value `0x3E8000` (`489B8`) without writing the field,
which normally selects the ordinary height branch. This deliberately chooses a
stable first-frame result; partial fields and other owners/readers still fail.

## Unknown off-grid actor cells (ADR 0044)

Visibility `203BC`/`203E4` can read beyond the map's cell grid into old heap data.
The port tries live resource and frame owners first. Only an off-grid unowned or
unwritten byte takes the hidden branch (`A0 | 0x8800`, or `A0 | 0x800` for marks).
It stores no invented cell value. In-grid, non-scalar and malformed accesses keep
their typed errors. Effects likewise treat an unowned off-grid mark as unmarked
at `55CF4`; real known bytes retain their original behavior.

## Bone position before the first calculation (ADR 0045)

Properties 81–83 (`4248C`, `4249C`, `424AC`) may read an entirely unwritten bone
coordinate before opcode `C5` (`3E880`). The console sees prior-slot residue.
For each wholly unknown axis the port returns the executing reader object's own
current coordinate, leaving the reader in place. It does not write the subject's
bone field. Known and partially known fields keep their ordinary behavior/error;
the reached cases occur while the screen is black.

## Floor height without a floor pass (ADR 0046)

Property 47 (`42058`) can read a wholly unwritten `+0xE8` when the object never
runs the floor pass (`9C & 0x8000 == 0`). The reached script overwrites the resulting
particle local before reading it. The port returns zero without writing the field.
This narrow result is unobservable in those readers; partial fields, other offsets
or an enabled floor pass retain errors until a real writer establishes the value.

## Signal to a null target (ADR 0047)

Opcode `1E5` (`474D8..47578`) dereferences `target+0x9C` even for target zero. The
original BIOS-reserved word has no `0x100` bit. The port models that one known zero
word and preserves both stack pops, producing no delivery. Other non-object targets
remain errors; there is no general low-RAM or BIOS-memory provider.

## Contact direction with zero depth (ADR 0048)

Property 108 (`42754`) may read an entirely unwritten direction at `+0x132` while
known contact depth `+0x130` is zero. All reached readers multiply its sine/cosine
by that zero depth, so the port returns zero without writing the direction. A
partial direction or unknown/nonzero depth retains an error. This avoids carrying
unobservable prior-slot residue through the host object lifetime.

## Last effect record and an empty pool (ADR 0049)

The original empty-pool branch consumes one random value and creates nothing
(`53B94`, `53BA4`); the port does the same. Removing the last free record also
stores zero at physical address 4 (`5402C`). The port drops this otherwise unused
low-RAM store, keeps the original pool size and preserves the active/free links.
It does not enlarge the pool to hide exhaustion.

## Write-only memory-card bytes (ADR 0051)

The original card test writes BIOS low-RAM bytes to sector 63 (`6D1FC`), and saves
write an entire `0x2000`-byte file. The port supplies the established test pattern
for that one low-RAM source. Unknown bytes in the never-read save tail
`0x1580..0x1FFF` are written as zeros. Unknown header or actual slot bytes remain
errors. The original game can read the generated cards; arbitrary RAM reads are
not authorized by this policy.

## Releasing a null descriptor (ADR 0054)

Opcode `18F` (`54C68`, `5460C..54620`) can release node zero. The original reads
BIOS word 8 (`0x03400008`) and decrements the halfword at `0xC`. The port models
only that owner word and a wrapping native counter initialized to zero, retaining
the original stores. The 65,536th release, which would unlink a null node, remains
a typed error. Other null-node operations and low-RAM accesses still fail.
