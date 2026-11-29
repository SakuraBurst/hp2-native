//! Portable field codec for native checkpoints. Shared references use stream-local ordinals;
//! decoding allocates a new graph and never restores host pointer bits or process capabilities.
#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![deny(
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]
pub use hp2_checkpoint_derive::{Snapshot, snapshot_strings};
use std::{
    any::{Any, TypeId},
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    fmt,
    rc::Rc,
    sync::Arc,
};

/// A malformed, incompatible, unsupported or incomplete checkpoint.
#[derive(Debug)]
pub struct Error(String);
impl Error {
    /// Constructs a precise failure without converting it to a partial success.
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl std::error::Error for Error {}
/// Explicit field serialization. A schema/engine identity outside this codec selects the layout.
pub trait Snapshot: Sized {
    /// Appends the complete value, preserving field order and shared reference identity.
    fn encode(&self, encoder: &mut Encoder) -> Result<(), Error>;
    /// Reconstructs a value from checked bytes and freshly allocated shared references.
    fn decode(decoder: &mut Decoder<'_>) -> Result<Self, Error>;
    /// Canonical sequence encoding; scalar implementations batch writes without changing bytes.
    fn encode_slice(values: &[Self], encoder: &mut Encoder) -> Result<(), Error> {
        for value in values {
            value.encode(encoder)?;
        }
        Ok(())
    }
}
/// One bounded serialization, with no identities shared with another operation.
#[derive(Default)]
pub struct Encoder {
    bytes: Vec<u8>,
    shared: HashMap<(TypeId, usize), (u64, bool)>,
    identities: HashMap<TypeId, BTreeMap<u64, u64>>,
}
impl Encoder {
    /// Fresh stream.
    pub fn new() -> Self {
        Self::default()
    }
    /// Completes the stream.
    pub fn finish(self) -> Vec<u8> {
        self.bytes
    }
    /// Current byte length, without completing the graph namespace.
    pub fn len(&self) -> usize {
        self.bytes.len()
    }
    /// Whether this stream contains no encoded bytes.
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
    /// Writes checked application-specific bytes.
    pub fn write(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if self
            .bytes
            .len()
            .checked_add(bytes.len())
            .is_none_or(|n| n > 256 * 1024 * 1024)
        {
            return Err(Error::new("checkpoint exceeds 256MiB"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }
}
/// One isolated graph reconstruction with explicit application-supplied original resource handles.
pub struct Decoder<'a> {
    bytes: &'a [u8],
    shared: HashMap<u64, Box<dyn Any>>,
    external: HashMap<TypeId, Box<dyn Any>>,
    strings: &'static [&'static str],
    depth: u32,
    next_id: u64,
    identities: HashMap<TypeId, BTreeMap<u64, u64>>,
}
impl<'a> Decoder<'a> {
    /// Starts a new graph. String literals are a schema-owned dictionary, never leaked allocations.
    pub fn new(bytes: &'a [u8], strings: &'static [&'static str]) -> Self {
        Self {
            bytes,
            shared: HashMap::new(),
            external: HashMap::new(),
            strings,
            depth: 0,
            next_id: 0,
            identities: HashMap::new(),
        }
    }
    /// Supplies one new, checked host resource; its descriptor is never decoded from file bytes.
    pub fn supply<T: Any>(&mut self, value: T) -> Result<(), Error> {
        match self.external.entry(TypeId::of::<T>()) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(Box::new(value));
            }
            std::collections::hash_map::Entry::Occupied(_) => {
                return Err(Error::new("duplicate external checkpoint resource"));
            }
        }
        Ok(())
    }
    /// Takes a supplied resource exactly once.
    pub fn take<T: Any>(&mut self) -> Result<T, Error> {
        self.external
            .remove(&TypeId::of::<T>())
            .and_then(|v| v.downcast::<T>().ok())
            .map(|v| *v)
            .ok_or_else(|| Error::new("missing external checkpoint resource"))
    }
    /// Reads exactly the requested byte span.
    pub fn read(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let (head, tail) = self
            .bytes
            .split_at_checked(n)
            .ok_or_else(|| Error::new("truncated checkpoint"))?;
        self.bytes = tail;
        Ok(head)
    }
    /// Rejects unexpected trailing bytes and unused supplied resources.
    pub fn finish(self) -> Result<(), Error> {
        if !self.bytes.is_empty() || !self.external.is_empty() {
            return Err(Error::new("trailing checkpoint bytes/resources"));
        }
        Ok(())
    }
    /// Bounds recursive schema decoding independently of collection lengths.
    pub fn scope<T>(
        &mut self,
        run: impl FnOnce(&mut Self) -> Result<T, Error>,
    ) -> Result<T, Error> {
        if self.depth >= 256 {
            return Err(Error::new("checkpoint nesting limit"));
        }
        self.depth += 1;
        let result = run(self);
        self.depth -= 1;
        result
    }
    fn len(&mut self) -> Result<usize, Error> {
        let n = u32::decode(self)? as usize;
        if n > 4_000_000 {
            return Err(Error::new("checkpoint collection limit"));
        }
        Ok(n)
    }
}

/// Namespace of opaque numeric host capabilities. Values are reminted, never copied from disk.
pub trait IdentityDomain: 'static {
    /// Allocates one fresh capability in the same namespace used by ordinary native constructors.
    fn mint() -> Result<u64, Error>;
}
/// A host identity field whose aliases must survive reminting.
pub trait IdentityValue<D: IdentityDomain>: Sized {
    /// Writes a stream-local ordinal for this host value.
    fn encode_identity(&self, e: &mut Encoder) -> Result<(), Error>;
    /// Resolves an ordinal to a fresh capability, preserving repeated references.
    fn decode_identity(d: &mut Decoder<'_>) -> Result<Self, Error>;
}
impl<D: IdentityDomain> IdentityValue<D> for u64 {
    fn encode_identity(&self, e: &mut Encoder) -> Result<(), Error> {
        if *self == 0 {
            return Err(Error::new("zero host identity"));
        }
        let map = e.identities.entry(TypeId::of::<D>()).or_default();
        let next = map.len() as u64;
        let id = *map.entry(*self).or_insert(next);
        id.encode(e)
    }
    fn decode_identity(d: &mut Decoder<'_>) -> Result<Self, Error> {
        let id = u64::decode(d)?;
        let map = d.identities.entry(TypeId::of::<D>()).or_default();
        if let Some(value) = map.get(&id) {
            return Ok(*value);
        }
        if id != map.len() as u64 {
            return Err(Error::new("noncanonical host identity ordinal"));
        }
        let value = D::mint()?;
        if value == 0 || map.values().any(|existing| *existing == value) {
            return Err(Error::new("identity allocator reused a host capability"));
        }
        map.insert(id, value);
        Ok(value)
    }
}
impl<D: IdentityDomain> IdentityValue<D> for Option<u64> {
    fn encode_identity(&self, e: &mut Encoder) -> Result<(), Error> {
        self.is_some().encode(e)?;
        if let Some(v) = self {
            <u64 as IdentityValue<D>>::encode_identity(v, e)?;
        }
        Ok(())
    }
    fn decode_identity(d: &mut Decoder<'_>) -> Result<Self, Error> {
        if bool::decode(d)? {
            Ok(Some(<u64 as IdentityValue<D>>::decode_identity(d)?))
        } else {
            Ok(None)
        }
    }
}
/// Encodes an explicitly declared opaque host identity field.
pub fn encode_identity<D: IdentityDomain, T: IdentityValue<D>>(
    value: &T,
    e: &mut Encoder,
) -> Result<(), Error> {
    value.encode_identity(e)
}
/// Decodes an explicitly declared opaque host identity field.
pub fn decode_identity<D: IdentityDomain, T: IdentityValue<D>>(
    d: &mut Decoder<'_>,
) -> Result<T, Error> {
    T::decode_identity(d)
}
macro_rules! scalar{($($t:ty),*)=>{$(impl Snapshot for $t{fn encode(&self,e:&mut Encoder)->Result<(),Error>{e.write(&self.to_le_bytes())}fn decode(d:&mut Decoder<'_>)->Result<Self,Error>{let b=d.read(size_of::<Self>())?;let a=b.try_into().map_err(|_|Error::new("scalar width"))?;Ok(Self::from_le_bytes(a))}
fn encode_slice(values:&[Self],e:&mut Encoder)->Result<(),Error>{
    let mut buffer=[0u8;8192];
    for chunk in values.chunks(8192/size_of::<Self>()) {
        let span=buffer.get_mut(..chunk.len()*size_of::<Self>()).ok_or_else(||Error::new("scalar batch width"))?;
        for (out,value) in span.chunks_exact_mut(size_of::<Self>()).zip(chunk){out.copy_from_slice(&value.to_le_bytes());}
        e.write(span)?;
    } Ok(())
}
})*}}
scalar!(u8, i8, u16, i16, u32, i32, u64, i64, u128, i128, f32, f64);
impl Snapshot for usize {
    fn encode(&self, e: &mut Encoder) -> Result<(), Error> {
        u64::try_from(*self)
            .map_err(|_| Error::new("index width"))?
            .encode(e)
    }
    fn decode(d: &mut Decoder<'_>) -> Result<Self, Error> {
        usize::try_from(u64::decode(d)?).map_err(|_| Error::new("index width"))
    }
}
impl Snapshot for bool {
    fn encode(&self, e: &mut Encoder) -> Result<(), Error> {
        u8::from(*self).encode(e)
    }
    fn decode(d: &mut Decoder<'_>) -> Result<Self, Error> {
        match u8::decode(d)? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Error::new("noncanonical checkpoint Boolean")),
        }
    }
}
impl Snapshot for () {
    fn encode(&self, _: &mut Encoder) -> Result<(), Error> {
        Ok(())
    }
    fn decode(_: &mut Decoder<'_>) -> Result<Self, Error> {
        Ok(())
    }
}
impl<T: Snapshot> Snapshot for Option<T> {
    fn encode(&self, e: &mut Encoder) -> Result<(), Error> {
        self.is_some().encode(e)?;
        if let Some(v) = self {
            v.encode(e)?;
        }
        Ok(())
    }
    fn decode(d: &mut Decoder<'_>) -> Result<Self, Error> {
        if bool::decode(d)? {
            Ok(Some(T::decode(d)?))
        } else {
            Ok(None)
        }
    }
}
impl<T: Snapshot> Snapshot for Box<T> {
    fn encode(&self, e: &mut Encoder) -> Result<(), Error> {
        (**self).encode(e)
    }
    fn decode(d: &mut Decoder<'_>) -> Result<Self, Error> {
        d.scope(|d| Ok(Box::new(T::decode(d)?)))
    }
}
impl<T: Snapshot, const N: usize> Snapshot for [T; N] {
    fn encode(&self, e: &mut Encoder) -> Result<(), Error> {
        T::encode_slice(self, e)
    }
    fn decode(d: &mut Decoder<'_>) -> Result<Self, Error> {
        let mut v = Vec::new();
        v.try_reserve_exact(N)
            .map_err(|_| Error::new("checkpoint array allocation"))?;
        for _ in 0..N {
            v.push(T::decode(d)?);
        }
        v.try_into()
            .map_err(|_| Error::new("checkpoint array length"))
    }
}
impl<T: Snapshot> Snapshot for Vec<T> {
    fn encode(&self, e: &mut Encoder) -> Result<(), Error> {
        u32::try_from(self.len())
            .map_err(|_| Error::new("collection length"))?
            .encode(e)?;
        T::encode_slice(self, e)
    }
    fn decode(d: &mut Decoder<'_>) -> Result<Self, Error> {
        let n = d.len()?;
        let mut v = Vec::new();
        v.try_reserve_exact(n)
            .map_err(|_| Error::new("checkpoint allocation"))?;
        for _ in 0..n {
            v.push(T::decode(d)?);
        }
        Ok(v)
    }
}
impl Snapshot for String {
    fn encode(&self, e: &mut Encoder) -> Result<(), Error> {
        self.as_bytes().to_vec().encode(e)
    }
    fn decode(d: &mut Decoder<'_>) -> Result<Self, Error> {
        String::from_utf8(Vec::<u8>::decode(d)?).map_err(|_| Error::new("checkpoint UTF-8"))
    }
}
impl Snapshot for &'static str {
    fn encode(&self, e: &mut Encoder) -> Result<(), Error> {
        self.to_string().encode(e)
    }
    fn decode(d: &mut Decoder<'_>) -> Result<Self, Error> {
        let s = String::decode(d)?;
        d.strings
            .iter()
            .copied()
            .find(|v| *v == s)
            .ok_or_else(|| Error::new(format!("unknown checkpoint literal {s:?}")))
    }
}
impl<K: Snapshot + Ord, V: Snapshot> Snapshot for BTreeMap<K, V> {
    fn encode(&self, e: &mut Encoder) -> Result<(), Error> {
        (self.len() as u32).encode(e)?;
        for (k, v) in self {
            k.encode(e)?;
            v.encode(e)?;
        }
        Ok(())
    }
    fn decode(d: &mut Decoder<'_>) -> Result<Self, Error> {
        let n = d.len()?;
        let mut out = Self::new();
        for _ in 0..n {
            let k = K::decode(d)?;
            if out.last_key_value().is_some_and(|(last, _)| last >= &k) {
                return Err(Error::new("unordered/duplicate checkpoint key"));
            }
            out.insert(k, V::decode(d)?);
        }
        Ok(out)
    }
}
impl<T: Snapshot + Ord> Snapshot for BTreeSet<T> {
    fn encode(&self, e: &mut Encoder) -> Result<(), Error> {
        (self.len() as u32).encode(e)?;
        for v in self {
            v.encode(e)?;
        }
        Ok(())
    }
    fn decode(d: &mut Decoder<'_>) -> Result<Self, Error> {
        let n = d.len()?;
        let mut out = Self::new();
        for _ in 0..n {
            let v = T::decode(d)?;
            if out.last().is_some_and(|last| last >= &v) {
                return Err(Error::new("unordered/duplicate checkpoint member"));
            }
            out.insert(v);
        }
        Ok(out)
    }
}
impl<T: Snapshot> Snapshot for VecDeque<T> {
    fn encode(&self, e: &mut Encoder) -> Result<(), Error> {
        (self.len() as u32).encode(e)?;
        for v in self {
            v.encode(e)?;
        }
        Ok(())
    }
    fn decode(d: &mut Decoder<'_>) -> Result<Self, Error> {
        Ok(Vec::<T>::decode(d)?.into())
    }
}
impl<T: Snapshot> Snapshot for std::ops::Range<T> {
    fn encode(&self, e: &mut Encoder) -> Result<(), Error> {
        self.start.encode(e)?;
        self.end.encode(e)
    }
    fn decode(d: &mut Decoder<'_>) -> Result<Self, Error> {
        Ok(T::decode(d)?..T::decode(d)?)
    }
}
impl<T: Snapshot> Snapshot for RefCell<T> {
    fn encode(&self, e: &mut Encoder) -> Result<(), Error> {
        self.try_borrow()
            .map_err(|_| Error::new("checkpoint during mutable borrow"))?
            .encode(e)
    }
    fn decode(d: &mut Decoder<'_>) -> Result<Self, Error> {
        Ok(Self::new(T::decode(d)?))
    }
}
impl<T: Snapshot + Copy> Snapshot for Cell<T> {
    fn encode(&self, e: &mut Encoder) -> Result<(), Error> {
        self.get().encode(e)
    }
    fn decode(d: &mut Decoder<'_>) -> Result<Self, Error> {
        Ok(Self::new(T::decode(d)?))
    }
}
macro_rules! shared {
    ($p:ident) => {
        impl<T: Snapshot + 'static> Snapshot for $p<T> {
            fn encode(&self, e: &mut Encoder) -> Result<(), Error> {
                let key = (TypeId::of::<Self>(), $p::as_ptr(self) as usize);
                if let Some(&(id, complete)) = e.shared.get(&key) {
                    if !complete {
                        return Err(Error::new("cyclic checkpoint graph"));
                    }
                    false.encode(e)?;
                    id.encode(e)
                } else {
                    let id = e.shared.len() as u64;
                    true.encode(e)?;
                    id.encode(e)?;
                    e.shared.insert(key, (id, false));
                    (**self).encode(e)?;
                    e.shared.insert(key, (id, true));
                    Ok(())
                }
            }
            fn decode(d: &mut Decoder<'_>) -> Result<Self, Error> {
                let fresh = bool::decode(d)?;
                let id = u64::decode(d)?;
                if fresh {
                    if id != d.next_id {
                        return Err(Error::new("noncanonical checkpoint graph ordinal"));
                    }
                    d.next_id += 1;
                    let value = d.scope(|d| Ok(Self::new(T::decode(d)?)))?;
                    if d.shared.insert(id, Box::new(Self::clone(&value))).is_some() {
                        return Err(Error::new("duplicate graph ordinal"));
                    }
                    Ok(value)
                } else {
                    d.shared
                        .get(&id)
                        .and_then(|v| v.downcast_ref::<Self>())
                        .map(Self::clone)
                        .ok_or_else(|| {
                            Error::new("foreign, forward or mistyped checkpoint graph reference")
                        })
                }
            }
        }
    };
}
shared!(Rc);
shared!(Arc);
macro_rules! tuple{($($t:ident:$i:tt),+)=>{impl<$($t:Snapshot),+> Snapshot for ($($t,)+){fn encode(&self,e:&mut Encoder)->Result<(),Error>{$ (self.$i.encode(e)?;)+Ok(())}fn decode(d:&mut Decoder<'_>)->Result<Self,Error>{Ok(($($t::decode(d)?,)+))}}}}
tuple!(A:0,B:1);
tuple!(A:0,B:1,C:2);
tuple!(A:0,B:1,C:2,D:3);
tuple!(A:0,B:1,C:2,D:3,E:4);
/// Fields intentionally absent at this successful fixed boundary. Encoding rejects nonempty state.
pub trait Empty: Default {
    /// Whether omission is lossless at this boundary.
    fn is_empty(&self) -> bool;
}
impl<T> Empty for Option<T> {
    fn is_empty(&self) -> bool {
        self.is_none()
    }
}
impl<T> Empty for Vec<T> {
    fn is_empty(&self) -> bool {
        self.is_empty()
    }
}
/// Encodes an explicitly required empty field without needing its unsupported error type.
pub fn empty_encode<T: Empty>(v: &T, e: &mut Encoder) -> Result<(), Error> {
    if !v.is_empty() {
        return Err(Error::new(
            "checkpoint boundary requires empty failure/diagnostic field",
        ));
    }
    0u8.encode(e)
}
/// Rejects attempts to populate an omitted field.
pub fn empty_decode<T: Empty>(d: &mut Decoder<'_>) -> Result<T, Error> {
    if u8::decode(d)? != 0 {
        return Err(Error::new("nonempty checkpoint boundary field"));
    }
    Ok(T::default())
}

impl<T: Snapshot, E: Snapshot> Snapshot for Result<T, E> {
    fn encode(&self, e: &mut Encoder) -> Result<(), Error> {
        match self {
            Ok(v) => {
                0u8.encode(e)?;
                v.encode(e)
            }
            Err(v) => {
                1u8.encode(e)?;
                v.encode(e)
            }
        }
    }
    fn decode(d: &mut Decoder<'_>) -> Result<Self, Error> {
        match u8::decode(d)? {
            0 => Ok(Ok(T::decode(d)?)),
            1 => Ok(Err(E::decode(d)?)),
            _ => Err(Error::new("checkpoint result tag")),
        }
    }
}
// Observers at the supported production boundary are passive no-op callbacks, not game callbacks.
// Their code addresses cannot cross processes. Decode recreates that explicit observer policy.
impl<A> Snapshot for fn(A) {
    fn encode(&self, e: &mut Encoder) -> Result<(), Error> {
        0u8.encode(e)
    }
    fn decode(d: &mut Decoder<'_>) -> Result<Self, Error> {
        if u8::decode(d)? != 0 {
            return Err(Error::new("checkpoint observer tag"));
        }
        fn silent<A>(_: A) {}
        Ok(silent::<A>)
    }
}
