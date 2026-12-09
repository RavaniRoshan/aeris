//! ArrayBuffer (25.1), TypedArrays (23.2) and DataView (25.3), including resizable buffers,
//! length-tracking views, detaching (transfer) and the integer-indexed exotic object
//! behavior (10.4.5), BigInt64Array/BigUint64Array and the DataView BigInt accessors.
//!
//! Element values travel through this module as f64. For the BigInt kinds the f64 carries the
//! element's 64-bit pattern in its bits (`f64::from_bits`) and is never used arithmetically;
//! `to_el`/`el_to_value` convert at the boundary with script values.
use crate::builtins_array::{iterator_step_value, rooted, to_integer_or_infinity};
use crate::vm::*;

fn arg(a: &[Value], i: usize) -> Value {
    a.get(i).cloned().unwrap_or(Value::Undefined)
}

fn type_error(vm: &mut Vm, m: &str) -> Abrupt {
    vm.error("TypeError", m.into())
}

fn range_error(vm: &mut Vm, m: &str) -> Abrupt {
    vm.error("RangeError", m.into())
}

pub struct BufData {
    /// None once detached.
    pub data: Option<Vec<u8>>,
    pub max: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TaKind {
    Int8,
    Uint8,
    Uint8C,
    Int16,
    Uint16,
    Int32,
    Uint32,
    Float16,
    Float32,
    Float64,
    BigInt64,
    BigUint64,
}

pub const KINDS: [(TaKind, &str); 12] = [
    (TaKind::Int8, "Int8Array"),
    (TaKind::Uint8, "Uint8Array"),
    (TaKind::Uint8C, "Uint8ClampedArray"),
    (TaKind::Int16, "Int16Array"),
    (TaKind::Uint16, "Uint16Array"),
    (TaKind::Int32, "Int32Array"),
    (TaKind::Uint32, "Uint32Array"),
    (TaKind::Float16, "Float16Array"),
    (TaKind::Float32, "Float32Array"),
    (TaKind::Float64, "Float64Array"),
    (TaKind::BigInt64, "BigInt64Array"),
    (TaKind::BigUint64, "BigUint64Array"),
];

impl TaKind {
    pub fn size(self) -> usize {
        match self {
            TaKind::Int8 | TaKind::Uint8 | TaKind::Uint8C => 1,
            TaKind::Int16 | TaKind::Uint16 | TaKind::Float16 => 2,
            TaKind::Int32 | TaKind::Uint32 | TaKind::Float32 => 4,
            TaKind::Float64 | TaKind::BigInt64 | TaKind::BigUint64 => 8,
        }
    }
    /// [[ContentType]] is BigInt.
    pub fn is_big(self) -> bool {
        matches!(self, TaKind::BigInt64 | TaKind::BigUint64)
    }
    fn index(self) -> usize {
        KINDS.iter().position(|(k, _)| *k == self).unwrap()
    }
    pub fn name(self) -> &'static str {
        KINDS[self.index()].1
    }
}

/// Typed array view state.
#[derive(Clone, Copy, Debug)]
pub struct TaView {
    pub buffer: ObjRef,
    pub kind: TaKind,
    pub offset: usize,
    /// None: length-tracking view of a resizable buffer.
    pub length: Option<usize>,
}

// ---------- numeric conversions (7.1.x) ----------

fn modulo_int(n: f64, bits: u32) -> u64 {
    if !n.is_finite() {
        return 0;
    }
    let m = 2f64.powi(bits as i32);
    let r = n.trunc().rem_euclid(m);
    r as u64
}

fn f32_to_f16_bits(x: f64) -> u16 {
    // Round to nearest, ties to even, from f64 directly (no double rounding).
    let bits = x.to_bits();
    let sign = ((bits >> 48) & 0x8000) as u16;
    if x.is_nan() {
        return sign | 0x7e00;
    }
    let a = x.abs();
    if a.is_infinite() || a >= 65520.0 {
        return sign | 0x7c00;
    }
    if a < 2f64.powi(-24) * 0.5 {
        // Below half the smallest subnormal: +-0 (exactly half rounds to even = 0).
        return sign;
    }
    let e = a.log2().floor() as i32;
    if e < -14 {
        // Subnormal: value = m * 2^-24
        let m = a / 2f64.powi(-24);
        let r = round_half_even(m);
        return sign | r as u16;
    }
    let m = a / 2f64.powi(e) - 1.0; // [0,1)
    let mut frac = round_half_even(m * 1024.0) as u32;
    let mut exp = (e + 15) as u32;
    if frac == 1024 {
        frac = 0;
        exp += 1;
    }
    if exp >= 31 {
        return sign | 0x7c00;
    }
    sign | ((exp as u16) << 10) | frac as u16
}

fn round_half_even(x: f64) -> f64 {
    let f = x.floor();
    let d = x - f;
    if d > 0.5 || (d == 0.5 && f % 2.0 != 0.0) {
        f + 1.0
    } else {
        f
    }
}

fn f16_bits_to_f64(h: u16) -> f64 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = ((h >> 10) & 0x1f) as i32;
    let frac = (h & 0x3ff) as f64;
    sign * match exp {
        0 => frac * 2f64.powi(-24),
        31 => {
            if frac == 0.0 {
                f64::INFINITY
            } else {
                f64::NAN
            }
        }
        e => (1.0 + frac / 1024.0) * 2f64.powi(e - 15),
    }
}

/// NumericToRawBytes (25.1.3.17), little-endian.
pub fn encode(kind: TaKind, n: f64, out: &mut [u8]) {
    match kind {
        TaKind::Int8 | TaKind::Uint8 => out[0] = modulo_int(n, 8) as u8,
        TaKind::Uint8C => {
            out[0] = if n.is_nan() {
                0
            } else {
                round_half_even(n.clamp(0.0, 255.0)) as u8
            }
        }
        TaKind::Int16 | TaKind::Uint16 => {
            out[..2].copy_from_slice(&(modulo_int(n, 16) as u16).to_le_bytes())
        }
        TaKind::Int32 | TaKind::Uint32 => {
            out[..4].copy_from_slice(&(modulo_int(n, 32) as u32).to_le_bytes())
        }
        TaKind::Float16 => out[..2].copy_from_slice(&f32_to_f16_bits(n).to_le_bytes()),
        TaKind::Float32 => out[..4].copy_from_slice(&(n as f32).to_le_bytes()),
        TaKind::Float64 => out[..8].copy_from_slice(&n.to_le_bytes()),
        TaKind::BigInt64 | TaKind::BigUint64 => {
            out[..8].copy_from_slice(&n.to_bits().to_le_bytes())
        }
    }
}

/// ToNumber, or ToBigInt64/ToBigUint64 for BigInt kinds (bit pattern carried in the f64).
pub fn to_el(vm: &mut Vm, kind: TaKind, v: &Value) -> Result<f64, Abrupt> {
    if kind.is_big() {
        let b = vm.to_bigint(v)?;
        Ok(f64::from_bits(b.to_u64_wrapping()))
    } else {
        vm.to_number(v)
    }
}

/// Script value of an element read with `get_el`.
pub fn el_to_value(kind: TaKind, x: f64) -> Value {
    match kind {
        TaKind::BigInt64 => {
            crate::builtins_bigint::big(crate::bigint::BigInt::from_i64(x.to_bits() as i64))
        }
        TaKind::BigUint64 => {
            crate::builtins_bigint::big(crate::bigint::BigInt::from_u64(x.to_bits()))
        }
        _ => Value::Num(x),
    }
}

fn content_mismatch(vm: &mut Vm) -> Abrupt {
    type_error(
        vm,
        "Cannot mix BigInt and other types, use explicit conversions",
    )
}

/// RawBytesToNumeric (25.1.3.15), little-endian.
pub fn decode(kind: TaKind, b: &[u8]) -> f64 {
    match kind {
        TaKind::Int8 => b[0] as i8 as f64,
        TaKind::Uint8 | TaKind::Uint8C => b[0] as f64,
        TaKind::Int16 => i16::from_le_bytes([b[0], b[1]]) as f64,
        TaKind::Uint16 => u16::from_le_bytes([b[0], b[1]]) as f64,
        TaKind::Int32 => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
        TaKind::Uint32 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
        TaKind::Float16 => f16_bits_to_f64(u16::from_le_bytes([b[0], b[1]])),
        TaKind::Float32 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
        TaKind::Float64 => f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]),
        TaKind::BigInt64 | TaKind::BigUint64 => f64::from_bits(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ])),
    }
}

// ---------- buffer / view access ----------

pub fn buf_len(vm: &Vm, b: ObjRef) -> Option<usize> {
    match &vm.heap.get(b).kind {
        Kind::ArrayBuffer(d) => d.data.as_ref().map(|v| v.len()),
        _ => None,
    }
}

pub fn view(vm: &Vm, o: ObjRef) -> Option<TaView> {
    match &vm.heap.get(o).kind {
        Kind::TypedArray(v) => Some(*v),
        _ => None,
    }
}

/// TypedArrayLength with out-of-bounds detection: None when detached or out of bounds.
pub fn ta_length(vm: &Vm, v: &TaView) -> Option<usize> {
    let bl = buf_len(vm, v.buffer)?;
    match v.length {
        Some(l) => (v.offset + l * v.kind.size() <= bl).then_some(l),
        None => (v.offset <= bl).then(|| (bl - v.offset) / v.kind.size()),
    }
}

pub fn get_el(vm: &Vm, v: &TaView, i: usize) -> Option<f64> {
    let len = ta_length(vm, v)?;
    if i >= len {
        return None;
    }
    let sz = v.kind.size();
    match &vm.heap.get(v.buffer).kind {
        Kind::ArrayBuffer(d) => {
            let data = d.data.as_ref()?;
            let at = v.offset + i * sz;
            Some(decode(v.kind, &data[at..at + sz]))
        }
        _ => None,
    }
}

/// Store an already-converted number; silently ignored when out of bounds (spec).
pub fn put_el(vm: &mut Vm, v: &TaView, i: usize, n: f64) {
    let Some(len) = ta_length(vm, v) else { return };
    if i >= len {
        return;
    }
    let sz = v.kind.size();
    if let Kind::ArrayBuffer(d) = &mut vm.heap.get_mut(v.buffer).kind {
        if let Some(data) = d.data.as_mut() {
            let at = v.offset + i * sz;
            encode(v.kind, n, &mut data[at..at + sz]);
        }
    }
}

/// CanonicalNumericIndexString (7.1.21).
pub fn canonical_numeric(k: &PKey) -> Option<f64> {
    let PKey::S(s) = k else { return None };
    if **s == *crate::vm::jstr("-0") {
        return Some(-0.0);
    }
    let n = crate::vm::string_to_number(s);
    let back: Vec<u16> = crate::value::number_to_string(n).encode_utf16().collect();
    (back.as_slice() == &**s).then_some(n)
}

/// IsValidIntegerIndex (10.4.5.14) -> element index.
pub fn valid_index(vm: &Vm, o: ObjRef, n: f64) -> Option<usize> {
    let v = view(vm, o)?;
    if n.fract() != 0.0 || (n == 0.0 && n.is_sign_negative()) || n < 0.0 || !n.is_finite() {
        return None;
    }
    let len = ta_length(vm, &v)?;
    ((n as usize) < len).then_some(n as usize)
}

fn validate(vm: &mut Vm, t: &Value, what: &str) -> Result<(ObjRef, TaView, usize), Abrupt> {
    let v = match t {
        Value::Obj(o) => view(vm, *o).map(|v| (*o, v)),
        _ => None,
    };
    let Some((o, v)) = v else {
        return Err(type_error(
            vm,
            &format!("%TypedArray%.prototype.{what} called on incompatible receiver"),
        ));
    };
    match ta_length(vm, &v) {
        Some(l) => Ok((o, v, l)),
        None => Err(type_error(
            vm,
            &format!("%TypedArray%.prototype.{what}: typed array is detached or out of bounds"),
        )),
    }
}

// ---------- allocation ----------

/// Per-buffer size limit (CreateByteDataBlock may throw RangeError when allocation fails).
pub const MAX_BUFFER: usize = 1 << 30;

/// Fallible zeroed allocation: an allocation failure becomes a RangeError, not an abort.
pub fn zeroed(vm: &mut Vm, len: usize) -> Result<Vec<u8>, Abrupt> {
    if len > MAX_BUFFER {
        return Err(range_error(
            vm,
            "Array buffer allocation failed (exceeds the 1 GiB limit)",
        ));
    }
    let mut v: Vec<u8> = Vec::new();
    if v.try_reserve_exact(len).is_err() {
        return Err(range_error(vm, "Array buffer allocation failed"));
    }
    v.resize(len, 0);
    Ok(v)
}

fn new_buffer(
    vm: &mut Vm,
    len: usize,
    max: Option<usize>,
    proto: Option<ObjRef>,
) -> Result<ObjRef, Abrupt> {
    if max.is_some_and(|m| m > MAX_BUFFER) {
        return Err(range_error(
            vm,
            "Array buffer allocation failed (exceeds the 1 GiB limit)",
        ));
    }
    let data = zeroed(vm, len)?;
    let p = proto.or(vm.array_buffer_proto);
    Ok(vm.alloc(
        p,
        Kind::ArrayBuffer(Box::new(BufData {
            data: Some(data),
            max,
        })),
    ))
}

fn ta_proto(vm: &Vm, k: TaKind) -> Option<ObjRef> {
    vm.typed_protos.get(k.index()).copied()
}

fn ta_ctor(vm: &Vm, k: TaKind) -> Value {
    vm.get_own_global(k.name())
}

/// AllocateTypedArray with a fresh buffer.
pub fn alloc_ta(
    vm: &mut Vm,
    k: TaKind,
    len: usize,
    proto: Option<ObjRef>,
) -> Result<ObjRef, Abrupt> {
    let bytes = len
        .checked_mul(k.size())
        .ok_or_else(|| range_error(vm, "Invalid typed array length"))?;
    let b = new_buffer(vm, bytes, None, None)?;
    vm.temp_roots.push(Value::Obj(b));
    let p = proto.or_else(|| ta_proto(vm, k));
    let o = vm.alloc(
        p,
        Kind::TypedArray(TaView {
            buffer: b,
            kind: k,
            offset: 0,
            length: Some(len),
        }),
    );
    vm.temp_roots.pop();
    Ok(o)
}

fn to_index(vm: &mut Vm, v: &Value) -> Result<usize, Abrupt> {
    if matches!(v, Value::Undefined) {
        return Ok(0);
    }
    let n = to_integer_or_infinity(vm, v)?;
    if !(0.0..=9007199254740991.0).contains(&n) {
        return Err(range_error(vm, "Invalid index"));
    }
    Ok(n as usize)
}

/// TypedArraySpeciesCreate / TypedArrayCreateFromConstructor with a length argument.
fn species_create(
    vm: &mut Vm,
    exemplar: ObjRef,
    kind: TaKind,
    args: &[Value],
) -> Result<ObjRef, Abrupt> {
    let default = ta_ctor(vm, kind);
    let c = crate::builtins_promise::species_constructor(vm, &Value::Obj(exemplar), default)?;
    let r = create_from_ctor(vm, &c, args)?;
    if view(vm, r).is_some_and(|rv| rv.kind.is_big() != kind.is_big()) {
        return Err(content_mismatch(vm));
    }
    Ok(r)
}

fn create_from_ctor(vm: &mut Vm, c: &Value, args: &[Value]) -> Result<ObjRef, Abrupt> {
    let r = vm.construct(c, args, "TypedArray species constructor")?;
    let Value::Obj(o) = r else { unreachable!() };
    let Some(v) = view(vm, o) else {
        return Err(type_error(
            vm,
            "species constructor did not return a TypedArray",
        ));
    };
    let Some(len) = ta_length(vm, &v) else {
        return Err(type_error(
            vm,
            "species constructor returned a detached TypedArray",
        ));
    };
    if let [Value::Num(n)] = args {
        if (len as f64) < *n {
            return Err(type_error(
                vm,
                "species constructor returned a TypedArray that is too short",
            ));
        }
    }
    Ok(o)
}

// ---------- constructors ----------

fn typed_array_ctor(vm: &mut Vm, t: Value, a: &[Value], k: TaKind) -> Result<Value, Abrupt> {
    if !vm.constructing {
        return Err(type_error(
            vm,
            &format!("Constructor {} requires 'new'", k.name()),
        ));
    }
    let Value::Obj(this) = t else { unreachable!() };
    let first = arg(a, 0);
    let sz = k.size();
    let setup = |vm: &mut Vm, view: TaView| {
        vm.heap.get_mut(this).kind = Kind::TypedArray(view);
    };
    match &first {
        Value::Obj(o) => {
            let o = *o;
            if let Kind::ArrayBuffer(d) = &vm.heap.get(o).kind {
                let resizable = d.max.is_some();
                let offset = to_index(vm, &arg(a, 1))?;
                if offset % sz != 0 {
                    return Err(range_error(
                        vm,
                        "start offset of the typed array must be a multiple of the element size",
                    ));
                }
                let new_len = match arg(a, 2) {
                    Value::Undefined => None,
                    l => Some(to_index(vm, &l)?),
                };
                let Some(bl) = buf_len(vm, o) else {
                    return Err(type_error(
                        vm,
                        "Cannot construct a typed array on a detached ArrayBuffer",
                    ));
                };
                let length = match new_len {
                    None if resizable => {
                        if offset > bl {
                            return Err(range_error(
                                vm,
                                "start offset is outside the bounds of the buffer",
                            ));
                        }
                        None
                    }
                    None => {
                        if bl % sz != 0 {
                            return Err(range_error(
                                vm,
                                "byte length of the buffer must be a multiple of the element size",
                            ));
                        }
                        if offset > bl {
                            return Err(range_error(
                                vm,
                                "start offset is outside the bounds of the buffer",
                            ));
                        }
                        Some((bl - offset) / sz)
                    }
                    Some(l) => {
                        if offset + l * sz > bl {
                            return Err(range_error(vm, "invalid typed array length"));
                        }
                        Some(l)
                    }
                };
                setup(
                    vm,
                    TaView {
                        buffer: o,
                        kind: k,
                        offset,
                        length,
                    },
                );
                return Ok(Value::Obj(this));
            }
            if let Some(src) = view(vm, o) {
                let Some(len) = ta_length(vm, &src) else {
                    return Err(type_error(
                        vm,
                        "source typed array is detached or out of bounds",
                    ));
                };
                if src.kind.is_big() != k.is_big() {
                    return Err(content_mismatch(vm));
                }
                let b = new_buffer(vm, len * sz, None, None)?;
                setup(
                    vm,
                    TaView {
                        buffer: b,
                        kind: k,
                        offset: 0,
                        length: Some(len),
                    },
                );
                let dst = view(vm, this).unwrap();
                for i in 0..len {
                    let x = get_el(vm, &src, i).unwrap_or(f64::NAN);
                    put_el(vm, &dst, i, x);
                }
                return Ok(Value::Obj(this));
            }
            // Iterable or array-like object.
            let using =
                crate::builtins_array::get_method(vm, &first, &PKey::Y(vm.wks.iterator.clone()))?;
            let values: Vec<Value> = match using {
                Some(m) => {
                    let rec = crate::builtins_array::get_iterator_from_method(vm, &first, &m)?;
                    let base = vm.temp_roots.len();
                    vm.temp_roots.push(rec.iterator.clone());
                    let mut out = vec![];
                    let r = (|| {
                        while let Some(v) = iterator_step_value(vm, &rec)? {
                            vm.temp_roots.push(v.clone());
                            out.push(v);
                        }
                        Ok(())
                    })();
                    vm.temp_roots.truncate(base);
                    r?;
                    out
                }
                None => {
                    // InitializeTypedArrayFromArrayLike: allocate first, then copy element-wise.
                    let len = crate::builtins_array::length_of(vm, o)?;
                    if len * sz as f64 > MAX_BUFFER as f64 {
                        return Err(range_error(vm, "Invalid typed array length"));
                    }
                    let len = len as usize;
                    let b = new_buffer(vm, len * sz, None, None)?;
                    setup(
                        vm,
                        TaView {
                            buffer: b,
                            kind: k,
                            offset: 0,
                            length: Some(len),
                        },
                    );
                    let dst = view(vm, this).unwrap();
                    for i in 0..len {
                        let v = vm.get(&first, &key(&i.to_string()))?;
                        let n = to_el(vm, k, &v)?;
                        put_el(vm, &dst, i, n);
                    }
                    return Ok(Value::Obj(this));
                }
            };
            rooted(vm, &values, |vm| {
                let b = new_buffer(vm, values.len() * sz, None, None)?;
                setup(
                    vm,
                    TaView {
                        buffer: b,
                        kind: k,
                        offset: 0,
                        length: Some(values.len()),
                    },
                );
                let dst = view(vm, this).unwrap();
                for (i, v) in values.iter().enumerate() {
                    let n = to_el(vm, k, v)?;
                    put_el(vm, &dst, i, n);
                }
                Ok(Value::Obj(this))
            })
        }
        _ => {
            let len = to_index(vm, &first)?;
            let Some(bytes) = len.checked_mul(sz) else {
                return Err(range_error(vm, "Invalid typed array length"));
            };
            let b = new_buffer(vm, bytes, None, None)?;
            setup(
                vm,
                TaView {
                    buffer: b,
                    kind: k,
                    offset: 0,
                    length: Some(len),
                },
            );
            Ok(Value::Obj(this))
        }
    }
}

fn this_buffer(vm: &mut Vm, t: &Value, what: &str) -> Result<ObjRef, Abrupt> {
    match t {
        Value::Obj(o) if matches!(vm.heap.get(*o).kind, Kind::ArrayBuffer(_)) => Ok(*o),
        _ => Err(type_error(
            vm,
            &format!("ArrayBuffer.prototype.{what} called on incompatible receiver"),
        )),
    }
}

fn buf_data(vm: &Vm, b: ObjRef) -> &BufData {
    match &vm.heap.get(b).kind {
        Kind::ArrayBuffer(d) => d,
        _ => unreachable!(),
    }
}

/// ArrayBufferCopyAndDetach (25.1.3.3).
fn transfer(vm: &mut Vm, t: Value, a: &[Value], preserve: bool) -> Result<Value, Abrupt> {
    let b = this_buffer(vm, &t, "transfer")?;
    let new_len = match arg(a, 0) {
        Value::Undefined => buf_len(vm, b),
        v => Some(to_index(vm, &v)?),
    };
    let Some(cur) = buf_len(vm, b) else {
        return Err(type_error(vm, "ArrayBuffer is detached"));
    };
    let new_len = new_len.unwrap_or(cur);
    let max = if preserve { buf_data(vm, b).max } else { None };
    if max.is_some_and(|m| new_len > m) {
        return Err(range_error(vm, "new length exceeds maxByteLength"));
    }
    let nb = new_buffer(vm, new_len, max, None)?;
    let old = match &mut vm.heap.get_mut(b).kind {
        Kind::ArrayBuffer(d) => d.data.take().unwrap_or_default(),
        _ => unreachable!(),
    };
    if let Kind::ArrayBuffer(d) = &mut vm.heap.get_mut(nb).kind {
        let data = d.data.as_mut().unwrap();
        let n = new_len.min(old.len());
        data[..n].copy_from_slice(&old[..n]);
    }
    Ok(Value::Obj(nb))
}

fn getter(vm: &mut Vm, o: ObjRef, name: &'static str, f: NativeFn) {
    let gname = match name {
        "byteLength" => "get byteLength",
        "maxByteLength" => "get maxByteLength",
        "resizable" => "get resizable",
        "detached" => "get detached",
        "buffer" => "get buffer",
        "byteOffset" => "get byteOffset",
        "length" => "get length",
        _ => "get",
    };
    let g = vm.native(gname, f, 0, false);
    vm.define_accessor(o, key(name), Value::Obj(g), true, CONFIGURABLE);
}

/// DetachArrayBuffer (25.1.3.5), for hosts ($262.detachArrayBuffer, structured transfer).
pub fn detach(vm: &mut Vm, b: &Value) -> Result<(), Abrupt> {
    match b {
        Value::Obj(o) if matches!(vm.heap.get(*o).kind, Kind::ArrayBuffer(_)) => {
            if let Kind::ArrayBuffer(d) = &mut vm.heap.get_mut(*o).kind {
                d.data = None;
            }
            Ok(())
        }
        _ => Err(type_error(vm, "not an ArrayBuffer")),
    }
}

fn install_array_buffer(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let p = vm.alloc(Some(op), Kind::Ordinary);
    vm.host_roots.push(p);
    vm.array_buffer_proto = Some(p);
    let c = vm.native(
        "ArrayBuffer",
        |vm, t, a| {
            if !vm.constructing {
                return Err(type_error(vm, "Constructor ArrayBuffer requires 'new'"));
            }
            let len = to_index(vm, &arg(a, 0))?;
            let max = match arg(a, 1) {
                Value::Obj(_) => {
                    let m = vm.get(&arg(a, 1), &key("maxByteLength"))?;
                    if matches!(m, Value::Undefined) {
                        None
                    } else {
                        Some(to_index(vm, &m)?)
                    }
                }
                _ => None,
            };
            if max.is_some_and(|m| len > m) {
                return Err(range_error(vm, "byteLength exceeds maxByteLength"));
            }
            if max.is_some_and(|m| m > MAX_BUFFER) {
                return Err(range_error(
                    vm,
                    "Array buffer allocation failed (exceeds the 1 GiB limit)",
                ));
            }
            let data = zeroed(vm, len)?;
            let Value::Obj(o) = t else { unreachable!() };
            vm.heap.get_mut(o).kind = Kind::ArrayBuffer(Box::new(BufData {
                data: Some(data),
                max,
            }));
            Ok(Value::Obj(o))
        },
        1,
        true,
    );
    vm.heap
        .get_mut(c)
        .props
        .define(key("prototype"), Value::Obj(p), 0);
    vm.heap
        .get_mut(p)
        .props
        .define(key("constructor"), Value::Obj(c), HIDDEN);
    let tag = PKey::Y(vm.wks.to_string_tag.clone());
    vm.heap
        .get_mut(p)
        .props
        .define(tag, js("ArrayBuffer"), CONFIGURABLE);
    let g = vm.global;
    vm.heap
        .get_mut(g)
        .props
        .define(key("ArrayBuffer"), Value::Obj(c), HIDDEN);
    let sp = vm.native("get [Symbol.species]", |_, t, _| Ok(t), 0, false);
    let k = PKey::Y(vm.wks.species.clone());
    vm.define_accessor(c, k, Value::Obj(sp), true, CONFIGURABLE);
    vm.define_native(
        c,
        "isView",
        |vm, _, a| Ok(Value::Bool(matches!(arg(a, 0), Value::Obj(o) if matches!(vm.heap.get(o).kind, Kind::TypedArray(_) | Kind::DataView(..))))),
        1,
    );
    getter(vm, p, "byteLength", |vm, t, _| {
        let b = this_buffer(vm, &t, "byteLength")?;
        Ok(Value::Num(buf_len(vm, b).unwrap_or(0) as f64))
    });
    getter(vm, p, "maxByteLength", |vm, t, _| {
        let b = this_buffer(vm, &t, "maxByteLength")?;
        let d = buf_data(vm, b);
        Ok(Value::Num(match (&d.data, d.max) {
            (None, _) => 0.0,
            (Some(_), Some(m)) => m as f64,
            (Some(v), None) => v.len() as f64,
        }))
    });
    getter(vm, p, "resizable", |vm, t, _| {
        let b = this_buffer(vm, &t, "resizable")?;
        Ok(Value::Bool(buf_data(vm, b).max.is_some()))
    });
    getter(vm, p, "detached", |vm, t, _| {
        let b = this_buffer(vm, &t, "detached")?;
        Ok(Value::Bool(buf_data(vm, b).data.is_none()))
    });
    vm.define_native(
        p,
        "resize",
        |vm, t, a| {
            let b = this_buffer(vm, &t, "resize")?;
            let Some(max) = buf_data(vm, b).max else {
                return Err(type_error(vm, "ArrayBuffer is not resizable"));
            };
            let n = to_index(vm, &arg(a, 0))?;
            if buf_len(vm, b).is_none() {
                return Err(type_error(vm, "ArrayBuffer is detached"));
            }
            if n > max {
                return Err(range_error(vm, "new length exceeds maxByteLength"));
            }
            let cur = buf_len(vm, b).unwrap();
            if n > cur {
                // Grow into a fresh exact-size allocation (fallible; no capacity doubling).
                let mut grown = zeroed(vm, n)?;
                if let Kind::ArrayBuffer(d) = &mut vm.heap.get_mut(b).kind {
                    let old = d.data.as_ref().unwrap();
                    grown[..cur].copy_from_slice(old);
                    d.data = Some(grown);
                }
            } else if let Kind::ArrayBuffer(d) = &mut vm.heap.get_mut(b).kind {
                d.data.as_mut().unwrap().truncate(n);
            }
            Ok(Value::Undefined)
        },
        1,
    );
    vm.define_native(
        p,
        "slice",
        |vm, t, a| {
            let b = this_buffer(vm, &t, "slice")?;
            let Some(len) = buf_len(vm, b) else {
                return Err(type_error(vm, "ArrayBuffer is detached"));
            };
            let rel = |vm: &mut Vm, v: &Value, d: f64| -> Result<f64, Abrupt> {
                if matches!(v, Value::Undefined) {
                    return Ok(d);
                }
                let n = to_integer_or_infinity(vm, v)?;
                Ok(if n < 0.0 {
                    (len as f64 + n).max(0.0)
                } else {
                    n.min(len as f64)
                })
            };
            let first = rel(vm, &arg(a, 0), 0.0)?;
            let fin = rel(vm, &arg(a, 1), len as f64)?;
            let new_len = (fin - first).max(0.0) as usize;
            let ctor = vm.get_own_global("ArrayBuffer");
            let c = crate::builtins_promise::species_constructor(vm, &t, ctor)?;
            let r = vm.construct(
                &c,
                &[Value::Num(new_len as f64)],
                "ArrayBuffer species constructor",
            )?;
            let Value::Obj(nb) = r else { unreachable!() };
            if !matches!(vm.heap.get(nb).kind, Kind::ArrayBuffer(_)) {
                return Err(type_error(
                    vm,
                    "species constructor did not return an ArrayBuffer",
                ));
            }
            if buf_len(vm, nb).is_none() {
                return Err(type_error(
                    vm,
                    "species constructor returned a detached ArrayBuffer",
                ));
            }
            if nb == b {
                return Err(type_error(
                    vm,
                    "species constructor returned the same ArrayBuffer",
                ));
            }
            if buf_len(vm, nb).unwrap() < new_len {
                return Err(type_error(
                    vm,
                    "species constructor returned a too small ArrayBuffer",
                ));
            }
            let Some(cur) = buf_len(vm, b) else {
                return Err(type_error(vm, "ArrayBuffer was detached"));
            };
            let first = first as usize;
            let end = (first + new_len).min(cur);
            let mut src = zeroed(vm, end.saturating_sub(first))?;
            if let Kind::ArrayBuffer(d) = &vm.heap.get(b).kind {
                let data = d.data.as_ref().unwrap();
                if first < end {
                    src.copy_from_slice(&data[first..end]);
                }
            }
            if let Kind::ArrayBuffer(d) = &mut vm.heap.get_mut(nb).kind {
                d.data.as_mut().unwrap()[..src.len()].copy_from_slice(&src);
            }
            Ok(r)
        },
        2,
    );
    vm.define_native(p, "transfer", |vm, t, a| transfer(vm, t, a, true), 0);
    vm.define_native(
        p,
        "transferToFixedLength",
        |vm, t, a| transfer(vm, t, a, false),
        0,
    );
}

// ---------- %TypedArray% prototype ----------

fn el_value(vm: &Vm, v: &TaView, i: usize) -> Value {
    match get_el(vm, v, i) {
        Some(n) => el_to_value(v.kind, n),
        None => Value::Undefined,
    }
}

fn callback(vm: &mut Vm, a: &[Value], what: &str) -> Result<Value, Abrupt> {
    let cb = arg(a, 0);
    if !vm.is_callable(&cb) {
        return Err(type_error(
            vm,
            &format!("%TypedArray%.prototype.{what}: callback is not a function"),
        ));
    }
    Ok(cb)
}

fn rel_index(vm: &mut Vm, v: &Value, len: f64, d: f64) -> Result<f64, Abrupt> {
    if matches!(v, Value::Undefined) {
        return Ok(d);
    }
    let n = to_integer_or_infinity(vm, v)?;
    Ok(if n < 0.0 {
        (len + n).max(0.0)
    } else {
        n.min(len)
    })
}

fn same_value_zero(a: f64, b: f64) -> bool {
    a == b || (a.is_nan() && b.is_nan())
}

fn ta_method(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let name = vm.native_name;
    let (o, v, len) = validate(vm, &t, name)?;
    rooted(vm, std::slice::from_ref(&t), |vm| {
        ta_method_inner(vm, name, t.clone(), o, v, len, a)
    })
}

#[allow(clippy::too_many_arguments)]
fn ta_method_inner(
    vm: &mut Vm,
    name: &str,
    t: Value,
    o: ObjRef,
    v: TaView,
    len: usize,
    a: &[Value],
) -> Result<Value, Abrupt> {
    let lenf = len as f64;
    match name {
        "at" => {
            let r = to_integer_or_infinity(vm, &arg(a, 0))?;
            let k = if r >= 0.0 { r } else { lenf + r };
            if k < 0.0 || k >= lenf {
                return Ok(Value::Undefined);
            }
            Ok(el_value(vm, &v, k as usize))
        }
        "every" | "some" | "find" | "findIndex" | "findLast" | "findLastIndex" | "forEach" => {
            let cb = callback(vm, a, name)?;
            let this_arg = arg(a, 1);
            let rev = name.starts_with("findLast");
            for j in 0..len {
                let i = if rev { len - 1 - j } else { j };
                let x = el_value(vm, &v, i);
                let r = vm.call(
                    &cb,
                    this_arg.clone(),
                    &[x.clone(), Value::Num(i as f64), t.clone()],
                )?;
                let b = vm.truthy(&r);
                match name {
                    "every" if !b => return Ok(Value::Bool(false)),
                    "some" if b => return Ok(Value::Bool(true)),
                    "find" | "findLast" if b => return Ok(x),
                    "findIndex" | "findLastIndex" if b => return Ok(Value::Num(i as f64)),
                    _ => {}
                }
            }
            Ok(match name {
                "every" => Value::Bool(true),
                "some" => Value::Bool(false),
                "findIndex" | "findLastIndex" => Value::Num(-1.0),
                _ => Value::Undefined,
            })
        }
        "fill" => {
            let n = to_el(vm, v.kind, &arg(a, 0))?;
            let k = rel_index(vm, &arg(a, 1), lenf, 0.0)? as usize;
            let fin = rel_index(vm, &arg(a, 2), lenf, lenf)? as usize;
            let Some(len2) = ta_length(vm, &v) else {
                return Err(type_error(vm, "typed array is detached or out of bounds"));
            };
            for i in k..fin.min(len2) {
                put_el(vm, &v, i, n);
            }
            Ok(t)
        }
        "includes" | "indexOf" | "lastIndexOf" => {
            if len == 0 {
                return Ok(if name == "includes" {
                    Value::Bool(false)
                } else {
                    Value::Num(-1.0)
                });
            }
            let target = arg(a, 0);
            if name == "lastIndexOf" {
                let n = if a.len() > 1 {
                    to_integer_or_infinity(vm, &a[1])?
                } else {
                    lenf - 1.0
                };
                if n == f64::NEG_INFINITY {
                    return Ok(Value::Num(-1.0));
                }
                let mut k = if n >= 0.0 {
                    n.min(lenf - 1.0)
                } else {
                    lenf + n
                };
                while k >= 0.0 {
                    if let Some(x) = get_el(vm, &v, k as usize) {
                        if strict_equals(&el_to_value(v.kind, x), &target) {
                            return Ok(Value::Num(k));
                        }
                    }
                    k -= 1.0;
                }
                return Ok(Value::Num(-1.0));
            }
            let n = to_integer_or_infinity(vm, &arg(a, 1))?;
            if n == f64::INFINITY {
                return Ok(if name == "includes" {
                    Value::Bool(false)
                } else {
                    Value::Num(-1.0)
                });
            }
            let mut k = if n >= 0.0 { n } else { (lenf + n).max(0.0) };
            while k < lenf {
                let x = get_el(vm, &v, k as usize).map(|x| el_to_value(v.kind, x));
                if name == "includes" {
                    let hit = match (x, &target) {
                        (Some(Value::Num(x)), Value::Num(tn)) => same_value_zero(x, *tn),
                        (Some(x), t) => strict_equals(&x, t),
                        (None, Value::Undefined) => true,
                        _ => false,
                    };
                    if hit {
                        return Ok(Value::Bool(true));
                    }
                } else if let Some(x) = x {
                    if strict_equals(&x, &target) {
                        return Ok(Value::Num(k));
                    }
                }
                k += 1.0;
            }
            Ok(if name == "includes" {
                Value::Bool(false)
            } else {
                Value::Num(-1.0)
            })
        }
        "join" | "toLocaleString" => {
            let sep: Vec<u16> = match (name, arg(a, 0)) {
                ("join", Value::Undefined) | ("toLocaleString", _) => vec![b',' as u16],
                (_, s) => vm.to_string(&s)?.to_vec(),
            };
            let mut out: Vec<u16> = vec![];
            for i in 0..len {
                if i > 0 {
                    out.extend_from_slice(&sep);
                }
                let x = el_value(vm, &v, i);
                if matches!(x, Value::Undefined) {
                    continue;
                }
                let s = if name == "toLocaleString" {
                    let f = vm.get(&x, &key("toLocaleString"))?;
                    let r = vm.call(&f, x.clone(), &[])?;
                    vm.to_string(&r)?
                } else {
                    vm.to_string(&x)?
                };
                out.extend_from_slice(&s);
            }
            vm.make_str(out)
        }
        "keys" | "values" | "entries" => {
            let mode = match name {
                "keys" => 0,
                "values" => 1,
                _ => 2,
            };
            let p = vm.intr.array_iter_proto;
            Ok(Value::Obj(vm.alloc(
                Some(p),
                Kind::Iter {
                    target: Value::Obj(o),
                    index: 0,
                    mode,
                },
            )))
        }
        "map" | "filter" => {
            let cb = callback(vm, a, name)?;
            let this_arg = arg(a, 1);
            if name == "map" {
                let r = species_create(vm, o, v.kind, &[Value::Num(lenf)])?;
                vm.temp_roots.push(Value::Obj(r));
                for i in 0..len {
                    let x = el_value(vm, &v, i);
                    let m =
                        vm.call(&cb, this_arg.clone(), &[x, Value::Num(i as f64), t.clone()])?;
                    vm.set_strict(&Value::Obj(r), key(&i.to_string()), m)?;
                }
                return Ok(Value::Obj(r));
            }
            let mut kept = vec![];
            for i in 0..len {
                let x = el_value(vm, &v, i);
                let r = vm.call(
                    &cb,
                    this_arg.clone(),
                    &[x.clone(), Value::Num(i as f64), t.clone()],
                )?;
                if vm.truthy(&r) {
                    kept.push(x);
                }
            }
            let r = species_create(vm, o, v.kind, &[Value::Num(kept.len() as f64)])?;
            vm.temp_roots.push(Value::Obj(r));
            for (i, x) in kept.into_iter().enumerate() {
                vm.set_strict(&Value::Obj(r), key(&i.to_string()), x)?;
            }
            Ok(Value::Obj(r))
        }
        "reduce" | "reduceRight" => {
            let cb = callback(vm, a, name)?;
            let right = name == "reduceRight";
            let idx = |k: usize| if right { len - 1 - k } else { k };
            let mut k = 0;
            let mut acc = if a.len() >= 2 {
                a[1].clone()
            } else {
                if len == 0 {
                    return Err(type_error(
                        vm,
                        "Reduce of empty array with no initial value",
                    ));
                }
                k = 1;
                el_value(vm, &v, idx(0))
            };
            let slot = vm.temp_roots.len();
            vm.temp_roots.push(acc.clone());
            while k < len {
                let i = idx(k);
                let x = el_value(vm, &v, i);
                acc = vm.call(
                    &cb,
                    Value::Undefined,
                    &[acc.clone(), x, Value::Num(i as f64), t.clone()],
                )?;
                vm.temp_roots[slot] = acc.clone();
                k += 1;
            }
            Ok(acc)
        }
        "reverse" => {
            let (mut lo, mut hi) = (0usize, len);
            while lo + 1 < hi {
                hi -= 1;
                let (x, y) = (
                    get_el(vm, &v, lo).unwrap_or(0.0),
                    get_el(vm, &v, hi).unwrap_or(0.0),
                );
                put_el(vm, &v, lo, y);
                put_el(vm, &v, hi, x);
                lo += 1;
            }
            Ok(t)
        }
        "toReversed" => {
            let r = alloc_ta(vm, v.kind, len, None)?;
            let rv = view(vm, r).unwrap();
            for i in 0..len {
                let x = get_el(vm, &v, len - 1 - i).unwrap_or(0.0);
                put_el(vm, &rv, i, x);
            }
            Ok(Value::Obj(r))
        }
        "set" => {
            let offset = to_integer_or_infinity(vm, &arg(a, 1))?;
            if offset < 0.0 {
                return Err(range_error(vm, "offset is out of bounds"));
            }
            let src = arg(a, 0);
            let src_view = match &src {
                Value::Obj(so) => view(vm, *so),
                _ => None,
            };
            let Some(len) = ta_length(vm, &v) else {
                return Err(type_error(vm, "typed array is detached or out of bounds"));
            };
            if let Some(sv) = src_view {
                let Some(slen) = ta_length(vm, &sv) else {
                    return Err(type_error(
                        vm,
                        "source typed array is detached or out of bounds",
                    ));
                };
                if sv.kind.is_big() != v.kind.is_big() {
                    return Err(content_mismatch(vm));
                }
                if offset == f64::INFINITY || slen as f64 + offset > len as f64 {
                    return Err(range_error(vm, "offset is out of bounds"));
                }
                let vals: Vec<f64> = (0..slen)
                    .map(|i| get_el(vm, &sv, i).unwrap_or(0.0))
                    .collect();
                for (i, x) in vals.into_iter().enumerate() {
                    put_el(vm, &v, offset as usize + i, x);
                }
                return Ok(Value::Undefined);
            }
            let so = vm.to_object(&src)?;
            let slen = crate::builtins_array::length_of(vm, so)?;
            if offset == f64::INFINITY || slen + offset > len as f64 {
                return Err(range_error(vm, "offset is out of bounds"));
            }
            for i in 0..slen as usize {
                let x = vm.get(&Value::Obj(so), &key(&i.to_string()))?;
                let n = to_el(vm, v.kind, &x)?;
                put_el(vm, &v, offset as usize + i, n);
            }
            Ok(Value::Undefined)
        }
        "slice" => {
            let k = rel_index(vm, &arg(a, 0), lenf, 0.0)?;
            let fin = rel_index(vm, &arg(a, 1), lenf, lenf)?;
            let count = (fin - k).max(0.0);
            let r = species_create(vm, o, v.kind, &[Value::Num(count)])?;
            if count > 0.0 {
                let Some(len2) = ta_length(vm, &v) else {
                    return Err(type_error(vm, "typed array is detached or out of bounds"));
                };
                let rv = view(vm, r).unwrap();
                let fin = fin.min(len2 as f64) as usize;
                for (n, i) in (k as usize..fin).enumerate() {
                    let x = get_el(vm, &v, i).unwrap_or(0.0);
                    if rv.kind == v.kind {
                        put_el(vm, &rv, n, x);
                    } else {
                        let xv = el_to_value(v.kind, x);
                        vm.set_strict(&Value::Obj(r), key(&n.to_string()), xv)?;
                    }
                }
            }
            Ok(Value::Obj(r))
        }
        "sort" | "toSorted" => {
            let cmp = arg(a, 0);
            if !matches!(cmp, Value::Undefined) && !vm.is_callable(&cmp) {
                return Err(type_error(
                    vm,
                    "The comparison function must be either a function or undefined",
                ));
            }
            let mut vals: Vec<f64> = (0..len).map(|i| get_el(vm, &v, i).unwrap_or(0.0)).collect();
            let mut err = None;
            if matches!(cmp, Value::Undefined) && v.kind.is_big() {
                let signed = v.kind == TaKind::BigInt64;
                vals.sort_by(|x, y| {
                    if signed {
                        (x.to_bits() as i64).cmp(&(y.to_bits() as i64))
                    } else {
                        x.to_bits().cmp(&y.to_bits())
                    }
                });
            } else if matches!(cmp, Value::Undefined) {
                vals.sort_by(|x, y| {
                    if x.is_nan() {
                        return if y.is_nan() {
                            std::cmp::Ordering::Equal
                        } else {
                            std::cmp::Ordering::Greater
                        };
                    }
                    if y.is_nan() {
                        return std::cmp::Ordering::Less;
                    }
                    if *x == 0.0 && *y == 0.0 {
                        return x.is_sign_positive().cmp(&y.is_sign_positive());
                    }
                    x.partial_cmp(y).unwrap()
                });
            } else {
                // Insertion-merge via a stable sort with a fallible comparator.
                let mut idx: Vec<f64> = vals.clone();
                let mut out = Vec::with_capacity(idx.len());
                for x in idx.drain(..) {
                    let mut pos = out.len();
                    while pos > 0 && err.is_none() {
                        match vm
                            .call(
                                &cmp,
                                Value::Undefined,
                                &[el_to_value(v.kind, out[pos - 1]), el_to_value(v.kind, x)],
                            )
                            .and_then(|r| vm.to_number(&r))
                        {
                            Ok(n) if n > 0.0 => pos -= 1,
                            Ok(_) => break,
                            Err(e) => err = Some(e),
                        }
                    }
                    out.insert(pos, x);
                }
                vals = out;
            }
            if let Some(e) = err {
                return Err(e);
            }
            let target = if name == "toSorted" {
                alloc_ta(vm, v.kind, len, None)?
            } else {
                o
            };
            let tv = view(vm, target).unwrap();
            for (i, x) in vals.into_iter().enumerate() {
                put_el(vm, &tv, i, x);
            }
            Ok(Value::Obj(target))
        }
        "subarray" => {
            let src_len = lenf;
            let begin = rel_index(vm, &arg(a, 0), src_len, 0.0)?;
            let end_v = arg(a, 1);
            let length_tracking = v.length.is_none() && matches!(end_v, Value::Undefined);
            let end = rel_index(vm, &end_v, src_len, src_len)?;
            let sz = v.kind.size();
            let begin_byte = v.offset + begin as usize * sz;
            let mut args = vec![Value::Obj(v.buffer), Value::Num(begin_byte as f64)];
            if !length_tracking {
                args.push(Value::Num((end - begin).max(0.0)));
            }
            let default = ta_ctor(vm, v.kind);
            let c = crate::builtins_promise::species_constructor(vm, &t, default)?;
            Ok(Value::Obj(create_from_ctor(vm, &c, &args)?))
        }
        "with" => {
            let r = to_integer_or_infinity(vm, &arg(a, 0))?;
            let actual = if r >= 0.0 { r } else { lenf + r };
            let n = to_el(vm, v.kind, &arg(a, 1))?;
            let Some(len2) = ta_length(vm, &v) else {
                return Err(range_error(vm, "Invalid typed array index"));
            };
            if actual < 0.0 || actual >= len2 as f64 || actual.fract() != 0.0 {
                return Err(range_error(vm, "Invalid typed array index"));
            }
            let res = alloc_ta(vm, v.kind, len, None)?;
            let rv = view(vm, res).unwrap();
            for i in 0..len {
                let x = if i == actual as usize {
                    n
                } else {
                    get_el(vm, &v, i).unwrap_or(0.0)
                };
                put_el(vm, &rv, i, x);
            }
            Ok(Value::Obj(res))
        }
        "copyWithin" => {
            let to = rel_index(vm, &arg(a, 0), lenf, 0.0)?;
            let from = rel_index(vm, &arg(a, 1), lenf, 0.0)?;
            let fin = rel_index(vm, &arg(a, 2), lenf, lenf)?;
            let count = (fin - from).min(lenf - to);
            if count > 0.0 {
                let Some(len2) = ta_length(vm, &v) else {
                    return Err(type_error(vm, "typed array is detached or out of bounds"));
                };
                let count = count.min(len2 as f64 - from).min(len2 as f64 - to);
                if count > 0.0 {
                    let vals: Vec<f64> = (from as usize..(from + count) as usize)
                        .map(|i| get_el(vm, &v, i).unwrap_or(0.0))
                        .collect();
                    for (j, x) in vals.into_iter().enumerate() {
                        put_el(vm, &v, to as usize + j, x);
                    }
                }
            }
            Ok(t)
        }
        _ => unreachable!("unknown %TypedArray% method {name}"),
    }
}

fn install_typed_arrays(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let fp = vm.intr.function_proto;
    let tap = vm.alloc(Some(op), Kind::Ordinary);
    vm.host_roots.push(tap);
    let tac = vm.native(
        "TypedArray",
        |vm, _, _| {
            Err(type_error(
                vm,
                "Abstract class TypedArray not directly constructable",
            ))
        },
        0,
        true,
    );
    vm.host_roots.push(tac);
    vm.heap
        .get_mut(tac)
        .props
        .define(key("prototype"), Value::Obj(tap), 0);
    vm.heap
        .get_mut(tap)
        .props
        .define(key("constructor"), Value::Obj(tac), HIDDEN);
    let sp = vm.native("get [Symbol.species]", |_, t, _| Ok(t), 0, false);
    let k = PKey::Y(vm.wks.species.clone());
    vm.define_accessor(tac, k, Value::Obj(sp), true, CONFIGURABLE);
    let _ = fp;
    for n in [
        "at",
        "copyWithin",
        "entries",
        "every",
        "fill",
        "filter",
        "find",
        "findIndex",
        "findLast",
        "findLastIndex",
        "forEach",
        "includes",
        "indexOf",
        "join",
        "keys",
        "lastIndexOf",
        "map",
        "reduce",
        "reduceRight",
        "reverse",
        "set",
        "slice",
        "some",
        "sort",
        "subarray",
        "toLocaleString",
        "toReversed",
        "toSorted",
        "with",
    ] {
        let arity = match n {
            "copyWithin" | "with" | "slice" | "subarray" => 2,
            "entries" | "keys" | "reverse" | "toLocaleString" | "toReversed" | "join" => {
                if n == "join" {
                    1
                } else {
                    0
                }
            }
            "fill" | "set" => 1,
            _ => 1,
        };
        vm.define_native(tap, n, ta_method, arity);
    }
    let values = vm.define_native(tap, "values", ta_method, 0);
    let k = PKey::Y(vm.wks.iterator.clone());
    vm.heap
        .get_mut(tap)
        .props
        .define(k, Value::Obj(values), HIDDEN);
    // toString is the same function object as Array.prototype.toString.
    let ats = vm
        .heap
        .get(vm.intr.array_proto)
        .props
        .get(&key("toString"))
        .cloned()
        .unwrap();
    vm.heap
        .get_mut(tap)
        .props
        .define(key("toString"), ats, HIDDEN);
    getter(vm, tap, "buffer", |vm, t, _| match &t {
        Value::Obj(o) if view(vm, *o).is_some() => Ok(Value::Obj(view(vm, *o).unwrap().buffer)),
        _ => Err(type_error(
            vm,
            "%TypedArray%.prototype.buffer called on incompatible receiver",
        )),
    });
    getter(vm, tap, "byteLength", |vm, t, _| match &t {
        Value::Obj(o) if view(vm, *o).is_some() => {
            let v = view(vm, *o).unwrap();
            Ok(Value::Num(
                ta_length(vm, &v).map(|l| l * v.kind.size()).unwrap_or(0) as f64,
            ))
        }
        _ => Err(type_error(
            vm,
            "%TypedArray%.prototype.byteLength called on incompatible receiver",
        )),
    });
    getter(vm, tap, "byteOffset", |vm, t, _| match &t {
        Value::Obj(o) if view(vm, *o).is_some() => {
            let v = view(vm, *o).unwrap();
            Ok(Value::Num(if ta_length(vm, &v).is_some() {
                v.offset as f64
            } else {
                0.0
            }))
        }
        _ => Err(type_error(
            vm,
            "%TypedArray%.prototype.byteOffset called on incompatible receiver",
        )),
    });
    getter(vm, tap, "length", |vm, t, _| match &t {
        Value::Obj(o) if view(vm, *o).is_some() => {
            let v = view(vm, *o).unwrap();
            Ok(Value::Num(ta_length(vm, &v).unwrap_or(0) as f64))
        }
        _ => Err(type_error(
            vm,
            "%TypedArray%.prototype.length called on incompatible receiver",
        )),
    });
    let tag = vm.native(
        "get [Symbol.toStringTag]",
        |vm, t, _| match &t {
            Value::Obj(o) => Ok(view(vm, *o)
                .map(|v| js(v.kind.name()))
                .unwrap_or(Value::Undefined)),
            _ => Ok(Value::Undefined),
        },
        0,
        false,
    );
    let k = PKey::Y(vm.wks.to_string_tag.clone());
    vm.define_accessor(tap, k, Value::Obj(tag), true, CONFIGURABLE);
    vm.define_native(
        tac,
        "of",
        |vm, t, a| {
            if !vm.is_constructor(&t) {
                return Err(type_error(vm, "%TypedArray%.of: this is not a constructor"));
            }
            let r = create_from_ctor(vm, &t, &[Value::Num(a.len() as f64)])?;
            rooted(vm, &[Value::Obj(r)], |vm| {
                for (i, x) in a.iter().enumerate() {
                    vm.set_strict(&Value::Obj(r), key(&i.to_string()), x.clone())?;
                }
                Ok(Value::Obj(r))
            })
        },
        0,
    );
    vm.define_native(
        tac,
        "from",
        |vm, t, a| {
            if !vm.is_constructor(&t) {
                return Err(type_error(
                    vm,
                    "%TypedArray%.from: this is not a constructor",
                ));
            }
            let src = arg(a, 0);
            let mapfn = arg(a, 1);
            let mapping = !matches!(mapfn, Value::Undefined);
            if mapping && !vm.is_callable(&mapfn) {
                return Err(type_error(
                    vm,
                    "%TypedArray%.from: mapper is not a function",
                ));
            }
            let using =
                crate::builtins_array::get_method(vm, &src, &PKey::Y(vm.wks.iterator.clone()))?;
            let vals: Vec<Value> = match using {
                Some(m) => {
                    let rec = crate::builtins_array::get_iterator_from_method(vm, &src, &m)?;
                    let mut out = vec![];
                    vm.temp_roots.push(rec.iterator.clone());
                    while let Some(v) = iterator_step_value(vm, &rec)? {
                        vm.temp_roots.push(v.clone());
                        out.push(v);
                    }
                    out
                }
                None => {
                    let so = vm.to_object(&src)?;
                    let len = crate::builtins_array::length_of(vm, so)? as usize;
                    let mut out = vec![];
                    for i in 0..len {
                        let v = vm.get(&Value::Obj(so), &key(&i.to_string()))?;
                        vm.temp_roots.push(v.clone());
                        out.push(v);
                    }
                    out
                }
            };
            let r = create_from_ctor(vm, &t, &[Value::Num(vals.len() as f64)])?;
            rooted(vm, &[Value::Obj(r), mapfn.clone()], |vm| {
                for (i, x) in vals.iter().enumerate() {
                    let x = if mapping {
                        vm.call(&mapfn, arg(a, 2), &[x.clone(), Value::Num(i as f64)])?
                    } else {
                        x.clone()
                    };
                    vm.set_strict(&Value::Obj(r), key(&i.to_string()), x)?;
                }
                Ok(Value::Obj(r))
            })
        },
        1,
    );

    let ctors: [NativeFn; 12] = [
        |vm, t, a| typed_array_ctor(vm, t, a, TaKind::Int8),
        |vm, t, a| typed_array_ctor(vm, t, a, TaKind::Uint8),
        |vm, t, a| typed_array_ctor(vm, t, a, TaKind::Uint8C),
        |vm, t, a| typed_array_ctor(vm, t, a, TaKind::Int16),
        |vm, t, a| typed_array_ctor(vm, t, a, TaKind::Uint16),
        |vm, t, a| typed_array_ctor(vm, t, a, TaKind::Int32),
        |vm, t, a| typed_array_ctor(vm, t, a, TaKind::Uint32),
        |vm, t, a| typed_array_ctor(vm, t, a, TaKind::Float16),
        |vm, t, a| typed_array_ctor(vm, t, a, TaKind::Float32),
        |vm, t, a| typed_array_ctor(vm, t, a, TaKind::Float64),
        |vm, t, a| typed_array_ctor(vm, t, a, TaKind::BigInt64),
        |vm, t, a| typed_array_ctor(vm, t, a, TaKind::BigUint64),
    ];
    let g = vm.global;
    for ((kind, name), f) in KINDS.iter().zip(ctors) {
        let p = vm.alloc(Some(tap), Kind::Ordinary);
        vm.host_roots.push(p);
        vm.typed_protos.push(p);
        let c = vm.native(name, f, 3, true);
        vm.heap.get_mut(c).proto = Some(tac);
        let bpe = Value::Num(kind.size() as f64);
        vm.heap
            .get_mut(c)
            .props
            .define(key("prototype"), Value::Obj(p), 0);
        vm.heap
            .get_mut(c)
            .props
            .define(key("BYTES_PER_ELEMENT"), bpe.clone(), 0);
        vm.heap
            .get_mut(p)
            .props
            .define(key("constructor"), Value::Obj(c), HIDDEN);
        vm.heap
            .get_mut(p)
            .props
            .define(key("BYTES_PER_ELEMENT"), bpe, 0);
        vm.heap
            .get_mut(g)
            .props
            .define(key(name), Value::Obj(c), HIDDEN);
    }
}

// ---------- DataView ----------

fn this_dv(vm: &mut Vm, t: &Value, what: &str) -> Result<(ObjRef, usize, Option<usize>), Abrupt> {
    match t {
        Value::Obj(o) => match &vm.heap.get(*o).kind {
            Kind::DataView(b, off, len) => Ok((*b, *off, *len)),
            _ => Err(type_error(
                vm,
                &format!("DataView.prototype.{what} called on incompatible receiver"),
            )),
        },
        _ => Err(type_error(
            vm,
            &format!("DataView.prototype.{what} called on incompatible receiver"),
        )),
    }
}

/// GetViewByteLength with bounds: None when detached or out of bounds.
fn dv_len(vm: &Vm, b: ObjRef, off: usize, len: Option<usize>) -> Option<usize> {
    let bl = buf_len(vm, b)?;
    match len {
        Some(l) => (off + l <= bl).then_some(l),
        None => (off <= bl).then(|| bl - off),
    }
}

fn dv_access(vm: &mut Vm, t: Value, a: &[Value], set: bool) -> Result<Value, Abrupt> {
    let name = vm.native_name;
    let (b, off, len) = this_dv(vm, &t, name)?;
    let kind = match &name[3..] {
        "Int8" => TaKind::Int8,
        "Uint8" => TaKind::Uint8,
        "Int16" => TaKind::Int16,
        "Uint16" => TaKind::Uint16,
        "Int32" => TaKind::Int32,
        "Uint32" => TaKind::Uint32,
        "Float16" => TaKind::Float16,
        "Float32" => TaKind::Float32,
        "BigInt64" => TaKind::BigInt64,
        "BigUint64" => TaKind::BigUint64,
        _ => TaKind::Float64,
    };
    let idx = to_index(vm, &arg(a, 0))?;
    let value = if set {
        to_el(vm, kind, &arg(a, 1))?
    } else {
        0.0
    };
    let little = vm.truthy(&arg(a, if set { 2 } else { 1 }));
    let Some(view_len) = dv_len(vm, b, off, len) else {
        return Err(type_error(
            vm,
            "DataView buffer is detached or out of bounds",
        ));
    };
    let sz = kind.size();
    if idx + sz > view_len {
        return Err(range_error(
            vm,
            "Offset is outside the bounds of the DataView",
        ));
    }
    let at = off + idx;
    let Kind::ArrayBuffer(d) = &mut vm.heap.get_mut(b).kind else {
        unreachable!()
    };
    let data = d.data.as_mut().unwrap();
    if set {
        let mut bytes = [0u8; 8];
        encode(kind, value, &mut bytes[..sz]);
        if !little {
            bytes[..sz].reverse();
        }
        data[at..at + sz].copy_from_slice(&bytes[..sz]);
        Ok(Value::Undefined)
    } else {
        let mut bytes = [0u8; 8];
        bytes[..sz].copy_from_slice(&data[at..at + sz]);
        if !little {
            bytes[..sz].reverse();
        }
        Ok(el_to_value(kind, decode(kind, &bytes[..sz])))
    }
}

fn install_data_view(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let p = vm.alloc(Some(op), Kind::Ordinary);
    vm.host_roots.push(p);
    let c = vm.native(
        "DataView",
        |vm, t, a| {
            if !vm.constructing {
                return Err(type_error(vm, "Constructor DataView requires 'new'"));
            }
            let b = match arg(a, 0) {
                Value::Obj(o) if matches!(vm.heap.get(o).kind, Kind::ArrayBuffer(_)) => o,
                _ => {
                    return Err(type_error(
                        vm,
                        "First argument to DataView constructor must be an ArrayBuffer",
                    ))
                }
            };
            let off = to_index(vm, &arg(a, 1))?;
            let Some(bl) = buf_len(vm, b) else {
                return Err(type_error(vm, "ArrayBuffer is detached"));
            };
            if off > bl {
                return Err(range_error(
                    vm,
                    "Start offset is outside the bounds of the buffer",
                ));
            }
            let tracking = matches!(arg(a, 2), Value::Undefined);
            let resizable = buf_data(vm, b).max.is_some();
            let len = if tracking {
                if resizable {
                    None
                } else {
                    Some(bl - off)
                }
            } else {
                let l = to_index(vm, &arg(a, 2))?;
                if off + l > bl {
                    return Err(range_error(vm, "Invalid DataView length"));
                }
                Some(l)
            };
            let Some(bl2) = buf_len(vm, b) else {
                return Err(type_error(vm, "ArrayBuffer is detached"));
            };
            if off > bl2 || len.is_some_and(|l| off + l > bl2) {
                return Err(range_error(vm, "Invalid DataView length"));
            }
            let Value::Obj(o) = t else { unreachable!() };
            vm.heap.get_mut(o).kind = Kind::DataView(b, off, len);
            Ok(Value::Obj(o))
        },
        1,
        true,
    );
    vm.heap
        .get_mut(c)
        .props
        .define(key("prototype"), Value::Obj(p), 0);
    vm.heap
        .get_mut(p)
        .props
        .define(key("constructor"), Value::Obj(c), HIDDEN);
    let tag = PKey::Y(vm.wks.to_string_tag.clone());
    vm.heap
        .get_mut(p)
        .props
        .define(tag, js("DataView"), CONFIGURABLE);
    let g = vm.global;
    vm.heap
        .get_mut(g)
        .props
        .define(key("DataView"), Value::Obj(c), HIDDEN);
    getter(vm, p, "buffer", |vm, t, _| {
        Ok(Value::Obj(this_dv(vm, &t, "buffer")?.0))
    });
    getter(vm, p, "byteLength", |vm, t, _| {
        let (b, off, len) = this_dv(vm, &t, "byteLength")?;
        match dv_len(vm, b, off, len) {
            Some(l) => Ok(Value::Num(l as f64)),
            None => Err(type_error(
                vm,
                "DataView buffer is detached or out of bounds",
            )),
        }
    });
    getter(vm, p, "byteOffset", |vm, t, _| {
        let (b, off, len) = this_dv(vm, &t, "byteOffset")?;
        match dv_len(vm, b, off, len) {
            Some(_) => Ok(Value::Num(off as f64)),
            None => Err(type_error(
                vm,
                "DataView buffer is detached or out of bounds",
            )),
        }
    });
    const GETS: [&str; 11] = [
        "getInt8",
        "getUint8",
        "getInt16",
        "getUint16",
        "getInt32",
        "getUint32",
        "getFloat16",
        "getFloat32",
        "getFloat64",
        "getBigInt64",
        "getBigUint64",
    ];
    const SETS: [&str; 11] = [
        "setInt8",
        "setUint8",
        "setInt16",
        "setUint16",
        "setInt32",
        "setUint32",
        "setFloat16",
        "setFloat32",
        "setFloat64",
        "setBigInt64",
        "setBigUint64",
    ];
    for (gn, sn) in GETS.iter().zip(SETS.iter()) {
        vm.define_native(p, gn, |vm, t, a| dv_access(vm, t, a, false), 1);
        vm.define_native(p, sn, |vm, t, a| dv_access(vm, t, a, true), 2);
    }
}

pub fn install(vm: &mut Vm) {
    install_array_buffer(vm);
    install_typed_arrays(vm);
    install_data_view(vm);
    // Math.f16round (ES2025).
    if let Value::Obj(m) = vm.get_own_global("Math") {
        vm.define_native(
            m,
            "f16round",
            |vm, _, a| {
                let n = vm.to_number(&arg(a, 0))?;
                Ok(Value::Num(f16_bits_to_f64(f32_to_f16_bits(n))))
            },
            1,
        );
    }
}
