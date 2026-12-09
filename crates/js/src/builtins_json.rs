//! JSON.stringify / JSON.parse per ECMA-262 25.5 (replacer functions and property lists,
//! wrapper unwrapping, toJSON with the key, revivers), plus the URI handling functions
//! (19.2.6: encodeURI, encodeURIComponent, decodeURI, decodeURIComponent) and Annex B
//! escape/unescape.
use crate::builtins_array::{is_array, length_of, rooted, to_integer_or_infinity};
use crate::props::PropDesc;
use crate::vm::*;

fn arg(a: &[Value], i: usize) -> Value {
    a.get(i).cloned().unwrap_or(Value::Undefined)
}

struct State {
    replacer: Option<Value>,
    plist: Option<Vec<Key>>,
    gap: Vec<u16>,
    stack: Vec<ObjRef>,
}

fn quote(s: &[u16], out: &mut Vec<u16>) {
    out.push(b'"' as u16);
    let mut i = 0;
    let hex = |c: u16, out: &mut Vec<u16>| {
        out.extend(format!("\\u{c:04x}").encode_utf16());
    };
    while i < s.len() {
        let c = s[i];
        match c {
            0x08 => out.extend("\\b".encode_utf16()),
            0x09 => out.extend("\\t".encode_utf16()),
            0x0a => out.extend("\\n".encode_utf16()),
            0x0c => out.extend("\\f".encode_utf16()),
            0x0d => out.extend("\\r".encode_utf16()),
            0x22 => out.extend("\\\"".encode_utf16()),
            0x5c => out.extend("\\\\".encode_utf16()),
            c if c < 0x20 => hex(c, out),
            0xD800..=0xDBFF if i + 1 < s.len() && (0xDC00..=0xDFFF).contains(&s[i + 1]) => {
                out.push(c);
                out.push(s[i + 1]);
                i += 1;
            }
            0xD800..=0xDFFF => hex(c, out),
            c => out.push(c),
        }
        i += 1;
    }
    out.push(b'"' as u16);
}

/// SerializeJSONProperty (25.5.2.2). None = undefined (property skipped).
fn serialize_property(
    vm: &mut Vm,
    st: &mut State,
    k: &Key,
    holder: ObjRef,
    indent: &[u16],
) -> Result<Option<Vec<u16>>, Abrupt> {
    let mut value = vm.get(&Value::Obj(holder), &PKey::S(k.clone()))?;
    if matches!(value, Value::Obj(_) | Value::Big(_)) {
        let tj = vm.get(&value, &key("toJSON"))?;
        if vm.is_callable(&tj) {
            value = vm.call(&tj, value.clone(), &[Value::Str(k.clone())])?;
        }
    }
    if let Some(r) = st.replacer.clone() {
        value = vm.call(&r, Value::Obj(holder), &[Value::Str(k.clone()), value])?;
    }
    if let Value::Obj(o) = &value {
        match &vm.heap.get(*o).kind {
            Kind::Primitive(Value::Num(_)) => value = Value::Num(vm.to_number(&value)?),
            Kind::Primitive(Value::Str(_)) => value = Value::Str(vm.to_string(&value)?),
            Kind::Primitive(Value::Bool(b)) => value = Value::Bool(*b),
            Kind::Primitive(Value::Big(b)) => value = Value::Big(b.clone()),
            _ => {}
        }
    }
    Ok(Some(match &value {
        Value::Null => "null".encode_utf16().collect(),
        Value::Bool(true) => "true".encode_utf16().collect(),
        Value::Bool(false) => "false".encode_utf16().collect(),
        Value::Str(s) => {
            let mut o = vec![];
            quote(s, &mut o);
            o
        }
        Value::Num(n) => {
            if n.is_finite() {
                crate::value::number_to_string(*n).encode_utf16().collect()
            } else {
                "null".encode_utf16().collect()
            }
        }
        Value::Big(_) => {
            return Err(vm.error("TypeError", "Do not know how to serialize a BigInt".into()))
        }
        Value::Obj(o) if !vm.is_callable(&value) => {
            let o = *o;
            return rooted(vm, &[value.clone()], |vm| {
                if is_array(vm, &value)? {
                    serialize_array(vm, st, o, indent).map(Some)
                } else {
                    serialize_object(vm, st, o, indent).map(Some)
                }
            });
        }
        _ => return Ok(None),
    }))
}

fn enter(vm: &mut Vm, st: &mut State, o: ObjRef) -> Result<(), Abrupt> {
    if st.stack.contains(&o) {
        return Err(vm.error("TypeError", "Converting circular structure to JSON".into()));
    }
    if st.stack.len() > 2000 {
        return Err(vm.error("RangeError", "Maximum call stack size exceeded".into()));
    }
    st.stack.push(o);
    Ok(())
}

fn join(
    parts: Vec<Vec<u16>>,
    open: u16,
    close: u16,
    gap: &[u16],
    indent: &[u16],
    stepback: &[u16],
) -> Vec<u16> {
    let mut out = vec![open];
    if parts.is_empty() {
        out.push(close);
        return out;
    }
    for (i, p) in parts.into_iter().enumerate() {
        if i > 0 {
            out.push(b',' as u16);
        }
        if !gap.is_empty() {
            out.push(b'\n' as u16);
            out.extend_from_slice(indent);
        }
        out.extend(p);
    }
    if !gap.is_empty() {
        out.push(b'\n' as u16);
        out.extend_from_slice(stepback);
    }
    out.push(close);
    out
}

/// EnumerableOwnProperties(O, key) (7.3.23): own enumerable string keys in order.
fn enumerable_keys(vm: &mut Vm, o: ObjRef) -> Result<Vec<Key>, Abrupt> {
    Ok(vm
        .x_own_enumerable_keys(o)?
        .into_iter()
        .filter_map(|k| match k {
            PKey::S(s) => Some(s),
            PKey::Y(_) => None,
        })
        .collect())
}

fn serialize_object(
    vm: &mut Vm,
    st: &mut State,
    o: ObjRef,
    stepback: &[u16],
) -> Result<Vec<u16>, Abrupt> {
    enter(vm, st, o)?;
    let mut indent = stepback.to_vec();
    indent.extend_from_slice(&st.gap.clone());
    let keys = match &st.plist {
        Some(l) => l.clone(),
        None => enumerable_keys(vm, o)?,
    };
    let mut parts = vec![];
    for k in keys {
        if let Some(s) = serialize_property(vm, st, &k, o, &indent)? {
            let mut m = vec![];
            quote(&k, &mut m);
            m.push(b':' as u16);
            if !st.gap.is_empty() {
                m.push(b' ' as u16);
            }
            m.extend(s);
            parts.push(m);
        }
        if parts.iter().map(|p| p.len()).sum::<usize>() > vm.limits.max_string_len {
            return Err(vm.error("RangeError", "Invalid string length".into()));
        }
    }
    st.stack.pop();
    let gap = st.gap.clone();
    Ok(join(
        parts,
        b'{' as u16,
        b'}' as u16,
        &gap,
        &indent,
        stepback,
    ))
}

fn serialize_array(
    vm: &mut Vm,
    st: &mut State,
    o: ObjRef,
    stepback: &[u16],
) -> Result<Vec<u16>, Abrupt> {
    enter(vm, st, o)?;
    let mut indent = stepback.to_vec();
    indent.extend_from_slice(&st.gap.clone());
    let len = length_of(vm, o)? as usize;
    let mut parts = vec![];
    let mut total = 0usize;
    for i in 0..len {
        let s = serialize_property(vm, st, &crate::vm::jstr(&i.to_string()), o, &indent)?
            .unwrap_or_else(|| "null".encode_utf16().collect());
        total += s.len() + 1;
        if total > vm.limits.max_string_len {
            return Err(vm.error("RangeError", "Invalid string length".into()));
        }
        parts.push(s);
    }
    st.stack.pop();
    let gap = st.gap.clone();
    Ok(join(
        parts,
        b'[' as u16,
        b']' as u16,
        &gap,
        &indent,
        stepback,
    ))
}

fn stringify(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let value = arg(a, 0);
    let replacer = arg(a, 1);
    let mut space = arg(a, 2);
    let mut st = State {
        replacer: None,
        plist: None,
        gap: vec![],
        stack: vec![],
    };
    if let Value::Obj(r) = &replacer {
        if vm.is_callable(&replacer) {
            st.replacer = Some(replacer.clone());
        } else if is_array(vm, &replacer)? {
            let len = length_of(vm, *r)? as usize;
            let mut list: Vec<Key> = vec![];
            for i in 0..len {
                let v = vm.get(&replacer, &key(&i.to_string()))?;
                let item = match &v {
                    Value::Str(s) => Some(s.clone()),
                    Value::Num(_) => Some(vm.to_string(&v)?),
                    Value::Obj(o)
                        if matches!(
                            vm.heap.get(*o).kind,
                            Kind::Primitive(Value::Str(_) | Value::Num(_))
                        ) =>
                    {
                        Some(vm.to_string(&v)?)
                    }
                    _ => None,
                };
                if let Some(it) = item {
                    if !list.contains(&it) {
                        list.push(it);
                    }
                }
            }
            st.plist = Some(list);
        }
    }
    if let Value::Obj(o) = &space {
        match &vm.heap.get(*o).kind {
            Kind::Primitive(Value::Num(_)) => space = Value::Num(vm.to_number(&space)?),
            Kind::Primitive(Value::Str(_)) => space = Value::Str(vm.to_string(&space)?),
            _ => {}
        }
    }
    st.gap = match &space {
        Value::Num(_) => {
            let n = to_integer_or_infinity(vm, &space)?.clamp(0.0, 10.0) as usize;
            vec![b' ' as u16; n]
        }
        Value::Str(s) => s.iter().take(10).copied().collect(),
        _ => vec![],
    };
    let wrapper = vm.new_object();
    vm.heap
        .get_mut(wrapper)
        .props
        .set(key(""), value.clone(), DEFAULT_FLAGS);
    let roots = [Value::Obj(wrapper), replacer.clone()];
    rooted(vm, &roots, |vm| {
        match serialize_property(vm, &mut st, &Key::default(), wrapper, &[])? {
            Some(s) => vm.make_str(s),
            None => Ok(Value::Undefined),
        }
    })
}

/// InternalizeJSONProperty (25.5.1.1).
fn internalize(
    vm: &mut Vm,
    holder: ObjRef,
    name: Key,
    reviver: &Value,
    depth: usize,
) -> Result<Value, Abrupt> {
    if depth > 2000 {
        return Err(vm.error("RangeError", "Maximum call stack size exceeded".into()));
    }
    let val = vm.get(&Value::Obj(holder), &PKey::S(name.clone()))?;
    if let Value::Obj(o) = &val {
        let o = *o;
        rooted(vm, std::slice::from_ref(&val), |vm| {
            let keys: Vec<Key> = if is_array(vm, &val)? {
                let len = length_of(vm, o)? as usize;
                (0..len).map(|i| crate::vm::jstr(&i.to_string())).collect()
            } else {
                enumerable_keys(vm, o)?
            };
            for k in keys {
                let ne = internalize(vm, o, k.clone(), reviver, depth + 1)?;
                if matches!(ne, Value::Undefined) {
                    vm.x_delete(o, &PKey::S(k))?;
                } else {
                    vm.define_own_property(o, PKey::S(k), PropDesc::data(ne, DEFAULT_FLAGS))?;
                }
            }
            Ok(())
        })?;
    }
    vm.call(reviver, Value::Obj(holder), &[Value::Str(name), val])
}

fn parse(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let s = vm.to_string(&arg(a, 0))?;
    let v = crate::builtins::json_parse_text(vm, &s)?;
    let reviver = arg(a, 1);
    if !vm.is_callable(&reviver) {
        return Ok(v);
    }
    let root = vm.new_object();
    vm.heap.get_mut(root).props.set(key(""), v, DEFAULT_FLAGS);
    rooted(vm, &[Value::Obj(root), reviver.clone()], |vm| {
        internalize(vm, root, Key::default(), &reviver, 0)
    })
}

// ---------- URI functions (19.2.6) ----------

fn uri_error(vm: &mut Vm, m: &str) -> Abrupt {
    let proto = vm
        .extra_error_protos
        .iter()
        .find(|(n, _)| *n == "URIError")
        .map(|(_, p)| *p)
        .unwrap_or(vm.intr.error_proto);
    let e = vm.alloc(Some(proto), Kind::Error);
    vm.heap.get_mut(e).props.set(key("message"), js(m), HIDDEN);
    Abrupt::Throw(Value::Obj(e))
}

const URI_RESERVED: &str = ";/?:@&=+$,";
const URI_UNESCAPED_MARKS: &str = "-_.!~*'()";

fn encode(vm: &mut Vm, s: &[u16], extra_unescaped: &str) -> Result<Value, Abrupt> {
    let unescaped = |c: u16| {
        let ch = char::from_u32(c as u32).unwrap_or('\0');
        ch.is_ascii_alphanumeric()
            || URI_UNESCAPED_MARKS.contains(ch)
            || extra_unescaped.contains(ch)
            || ch == '#' && extra_unescaped.contains('#')
    };
    let mut out: Vec<u16> = vec![];
    let mut k = 0;
    while k < s.len() {
        let c = s[k];
        if c < 128 && unescaped(c) {
            out.push(c);
            k += 1;
            continue;
        }
        let cp = if (0xDC00..0xE000).contains(&c) {
            return Err(uri_error(vm, "URI malformed"));
        } else if (0xD800..0xDC00).contains(&c) {
            match s.get(k + 1) {
                Some(&d) if (0xDC00..0xE000).contains(&d) => {
                    k += 1;
                    0x10000 + ((c as u32 - 0xD800) << 10) + (d as u32 - 0xDC00)
                }
                _ => return Err(uri_error(vm, "URI malformed")),
            }
        } else {
            c as u32
        };
        let mut buf = [0u8; 4];
        for b in char::from_u32(cp).unwrap().encode_utf8(&mut buf).bytes() {
            out.extend(format!("%{b:02X}").encode_utf16());
        }
        k += 1;
    }
    vm.make_str(out)
}

fn decode(vm: &mut Vm, s: &[u16], preserve: &str) -> Result<Value, Abrupt> {
    let hex = |c: u16| char::from_u32(c as u32).and_then(|c| c.to_digit(16));
    let byte_at = |k: usize| -> Option<u8> {
        if s.get(k) != Some(&(b'%' as u16)) {
            return None;
        }
        Some((hex(*s.get(k + 1)?)? * 16 + hex(*s.get(k + 2)?)?) as u8)
    };
    let mut out: Vec<u16> = vec![];
    let mut k = 0;
    while k < s.len() {
        if s[k] != b'%' as u16 {
            out.push(s[k]);
            k += 1;
            continue;
        }
        let start = k;
        let Some(b) = byte_at(k) else {
            return Err(uri_error(vm, "URI malformed"));
        };
        k += 3;
        if b < 0x80 {
            let ch = b as char;
            if preserve.contains(ch) {
                out.extend_from_slice(&s[start..k]);
            } else {
                out.push(b as u16);
            }
            continue;
        }
        let n = if b & 0xE0 == 0xC0 {
            2
        } else if b & 0xF0 == 0xE0 {
            3
        } else if b & 0xF8 == 0xF0 {
            4
        } else {
            return Err(uri_error(vm, "URI malformed"));
        };
        let mut bytes = vec![b];
        for _ in 1..n {
            match byte_at(k) {
                Some(c) if c & 0xC0 == 0x80 => {
                    bytes.push(c);
                    k += 3;
                }
                _ => return Err(uri_error(vm, "URI malformed")),
            }
        }
        match std::str::from_utf8(&bytes) {
            Ok(st) => out.extend(st.encode_utf16()),
            Err(_) => return Err(uri_error(vm, "URI malformed")),
        }
    }
    vm.make_str(out)
}

pub fn install(vm: &mut Vm) {
    let j = match vm.get_own_global("JSON") {
        Value::Obj(o) => o,
        _ => unreachable!("JSON installed by builtins"),
    };
    vm.define_native(j, "stringify", stringify, 3);
    vm.define_native(j, "parse", parse, 2);
    let k = PKey::Y(vm.wks.to_string_tag.clone());
    vm.heap.get_mut(j).props.define(k, js("JSON"), CONFIGURABLE);
    let g = vm.global;
    vm.define_native(
        g,
        "encodeURI",
        |vm, _, a| {
            let s = vm.to_string(&arg(a, 0))?;
            encode(vm, &s, ";/?:@&=+$,#")
        },
        1,
    );
    vm.define_native(
        g,
        "encodeURIComponent",
        |vm, _, a| {
            let s = vm.to_string(&arg(a, 0))?;
            encode(vm, &s, "")
        },
        1,
    );
    vm.define_native(
        g,
        "decodeURI",
        |vm, _, a| {
            let s = vm.to_string(&arg(a, 0))?;
            let mut preserve = URI_RESERVED.to_string();
            preserve.push('#');
            decode(vm, &s, &preserve)
        },
        1,
    );
    vm.define_native(
        g,
        "decodeURIComponent",
        |vm, _, a| {
            let s = vm.to_string(&arg(a, 0))?;
            decode(vm, &s, "")
        },
        1,
    );
    vm.define_native(
        g,
        "escape",
        |vm, _, a| {
            let s = vm.to_string(&arg(a, 0))?;
            let mut out = vec![];
            for &c in s.iter() {
                let ch = char::from_u32(c as u32).unwrap_or('\0');
                if c < 128 && (ch.is_ascii_alphanumeric() || "@*_+-./".contains(ch)) {
                    out.push(c);
                } else if c < 256 {
                    out.extend(format!("%{c:02X}").encode_utf16());
                } else {
                    out.extend(format!("%u{c:04X}").encode_utf16());
                }
            }
            vm.make_str(out)
        },
        1,
    );
    vm.define_native(
        g,
        "unescape",
        |vm, _, a| {
            let s = vm.to_string(&arg(a, 0))?;
            let hex = |c: u16| char::from_u32(c as u32).and_then(|c| c.to_digit(16));
            let mut out = vec![];
            let mut k = 0;
            while k < s.len() {
                let c = s[k];
                if c == b'%' as u16 {
                    if s.get(k + 1) == Some(&(b'u' as u16)) && k + 6 <= s.len() {
                        if let (Some(a), Some(b), Some(c2), Some(d)) =
                            (hex(s[k + 2]), hex(s[k + 3]), hex(s[k + 4]), hex(s[k + 5]))
                        {
                            out.push(((a << 12) | (b << 8) | (c2 << 4) | d) as u16);
                            k += 6;
                            continue;
                        }
                    }
                    if k + 3 <= s.len() {
                        if let (Some(a), Some(b)) = (hex(s[k + 1]), hex(s[k + 2])) {
                            out.push(((a << 4) | b) as u16);
                            k += 3;
                            continue;
                        }
                    }
                }
                out.push(c);
                k += 1;
            }
            vm.make_str(out)
        },
        1,
    );
}
