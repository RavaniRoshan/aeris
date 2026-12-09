//! Property descriptors and [[DefineOwnProperty]] / [[GetOwnProperty]] for ordinary objects
//! and Array exotic objects (ECMA-262 6.2.6, 10.1.6.3 ValidateAndApplyPropertyDescriptor,
//! 10.4.2.1 Array [[DefineOwnProperty]], 10.4.2.4 ArraySetLength).
//!
//! Storage model for arrays: `Kind::Array(items)` holds the length (`items.len()`) and elements
//! whose attributes are the defaults {writable, enumerable, configurable}. Elements with any
//! other attributes (or accessors) live in the property map with `items[i] == Empty`. An index
//! is never stored in both places. `Obj::array_len_ro` records a non-writable `length`.
use crate::vm::*;

#[derive(Clone, Default, Debug)]
pub struct PropDesc {
    pub value: Option<Value>,
    pub writable: Option<bool>,
    pub get: Option<Value>,
    pub set: Option<Value>,
    pub enumerable: Option<bool>,
    pub configurable: Option<bool>,
}

impl PropDesc {
    pub fn is_accessor(&self) -> bool {
        self.get.is_some() || self.set.is_some()
    }
    pub fn is_data(&self) -> bool {
        self.value.is_some() || self.writable.is_some()
    }
    pub fn is_empty(&self) -> bool {
        !self.is_accessor()
            && !self.is_data()
            && self.enumerable.is_none()
            && self.configurable.is_none()
    }
    pub fn data(v: Value, flags: u8) -> PropDesc {
        PropDesc {
            value: Some(v),
            writable: Some(flags & WRITABLE != 0),
            enumerable: Some(flags & ENUMERABLE != 0),
            configurable: Some(flags & CONFIGURABLE != 0),
            ..Default::default()
        }
    }
    fn flags(&self) -> u8 {
        let mut f = 0;
        if self.enumerable == Some(true) {
            f |= ENUMERABLE;
        }
        if self.configurable == Some(true) {
            f |= CONFIGURABLE;
        }
        if self.is_accessor() {
            f |= ACCESSOR;
        } else if self.writable == Some(true) {
            f |= WRITABLE;
        }
        f
    }
}

pub fn same_value(x: &Value, y: &Value) -> bool {
    match (x, y) {
        (Value::Num(a), Value::Num(b)) => {
            (a.is_nan() && b.is_nan()) || (a == b && a.is_sign_negative() == b.is_sign_negative())
        }
        _ => strict_equals(x, y),
    }
}

fn index_of(k: &PKey) -> Option<u32> {
    match k {
        PKey::S(s) => array_index(s),
        PKey::Y(_) => None,
    }
}

impl Vm {
    /// [[GetOwnProperty]]: a complete descriptor, or None.
    pub fn get_own_property(&self, o: ObjRef, k: &PKey) -> Option<PropDesc> {
        let obj = self.heap.get(o);
        if let Kind::TypedArray(v) = &obj.kind {
            if let Some(n) = crate::builtins_typed::canonical_numeric(k) {
                let i = crate::builtins_typed::valid_index(self, o, n)?;
                let x = crate::builtins_typed::get_el(self, v, i)?;
                return Some(PropDesc::data(
                    crate::builtins_typed::el_to_value(v.kind, x),
                    DEFAULT_FLAGS,
                ));
            }
        }
        if let PKey::S(s) = k {
            match &obj.kind {
                Kind::Array(items) => {
                    if **s == *LENGTH {
                        let fl = if obj.array_len_ro { 0 } else { WRITABLE };
                        return Some(PropDesc::data(Value::Num(items.len() as f64), fl));
                    }
                    if let Some(i) = array_index(s) {
                        if let Some(v) = items.get(i as usize) {
                            if !matches!(v, Value::Empty) {
                                return Some(PropDesc::data(v.clone(), DEFAULT_FLAGS));
                            }
                        }
                    }
                }
                Kind::Primitive(Value::Str(st)) => {
                    if **s == *LENGTH {
                        return Some(PropDesc::data(Value::Num(st.len() as f64), 0));
                    }
                    if let Some(i) = array_index(s) {
                        if let Some(u) = st.get(i as usize) {
                            return Some(PropDesc::data(Value::Str(vec![*u].into()), ENUMERABLE));
                        }
                    }
                }
                _ => {}
            }
        }
        let f = obj.props.flags(k)?;
        let v = match self.mapped_slot(o, k) {
            Some((env, slot)) => match &self.heap.get(env).kind {
                Kind::Env { slots, .. } => slots[slot as usize].clone(),
                _ => Value::Undefined,
            },
            None => obj.props.get(k).cloned().unwrap_or(Value::Undefined),
        };
        let mut d = PropDesc {
            enumerable: Some(f & ENUMERABLE != 0),
            configurable: Some(f & CONFIGURABLE != 0),
            ..Default::default()
        };
        if f & ACCESSOR != 0 {
            d.get = Some(self.accessor_part(o, k, true));
            d.set = Some(self.accessor_part(o, k, false));
        } else {
            d.value = Some(v);
            d.writable = Some(f & WRITABLE != 0);
        }
        Some(d)
    }

    /// Write a complete descriptor into storage (no validation).
    fn store_own(&mut self, o: ObjRef, k: PKey, d: PropDesc) {
        let flags = d.flags();
        let stored = if d.is_accessor() {
            let pair = self.alloc(
                None,
                Kind::Accessor {
                    get: d.get.unwrap_or(Value::Undefined),
                    set: d.set.unwrap_or(Value::Undefined),
                },
            );
            Value::Obj(pair)
        } else {
            d.value.unwrap_or(Value::Undefined)
        };
        let idx = index_of(&k);
        let obj = self.heap.get_mut(o);
        if let (Kind::Array(items), Some(i)) = (&mut obj.kind, idx) {
            let i = i as usize;
            if flags == DEFAULT_FLAGS {
                obj.props.remove(&k);
                if i >= items.len() {
                    items.resize(i + 1, Value::Empty);
                }
                items[i] = stored;
                return;
            }
            if i >= items.len() {
                items.resize(i + 1, Value::Empty);
            }
            items[i] = Value::Empty;
        }
        obj.props.define(k, stored, flags);
    }

    /// ValidateAndApplyPropertyDescriptor (10.1.6.3) against `current`.
    fn validate_and_apply(
        &mut self,
        o: ObjRef,
        k: PKey,
        extensible: bool,
        desc: PropDesc,
        current: Option<PropDesc>,
    ) -> bool {
        let Some(cur) = current else {
            if !extensible {
                return false;
            }
            let full = if desc.is_accessor() {
                PropDesc {
                    get: Some(desc.get.unwrap_or(Value::Undefined)),
                    set: Some(desc.set.unwrap_or(Value::Undefined)),
                    enumerable: Some(desc.enumerable.unwrap_or(false)),
                    configurable: Some(desc.configurable.unwrap_or(false)),
                    ..Default::default()
                }
            } else {
                PropDesc {
                    value: Some(desc.value.unwrap_or(Value::Undefined)),
                    writable: Some(desc.writable.unwrap_or(false)),
                    enumerable: Some(desc.enumerable.unwrap_or(false)),
                    configurable: Some(desc.configurable.unwrap_or(false)),
                    ..Default::default()
                }
            };
            self.store_own(o, k, full);
            return true;
        };
        if desc.is_empty() {
            return true;
        }
        if !descriptor_compatible(true, &desc, Some(&cur)) {
            return false;
        }

        let mut new = cur.clone();
        if desc.is_accessor() && !cur.is_accessor() {
            new.value = None;
            new.writable = None;
            new.get = Some(Value::Undefined);
            new.set = Some(Value::Undefined);
        } else if desc.is_data() && cur.is_accessor() {
            new.get = None;
            new.set = None;
            new.value = Some(Value::Undefined);
            new.writable = Some(false);
        }
        for (dst, src) in [
            (&mut new.value, desc.value),
            (&mut new.get, desc.get),
            (&mut new.set, desc.set),
        ] {
            if src.is_some() {
                *dst = src;
            }
        }
        for (dst, src) in [
            (&mut new.writable, desc.writable),
            (&mut new.enumerable, desc.enumerable),
            (&mut new.configurable, desc.configurable),
        ] {
            if src.is_some() {
                *dst = src;
            }
        }
        self.store_own(o, k, new);
        true
    }

    /// [[DefineOwnProperty]] (ordinary + Array exotic). Ok(false) means the definition was
    /// rejected; Err only for abrupt conversions in ArraySetLength.
    pub fn define_own_property(
        &mut self,
        o: ObjRef,
        k: PKey,
        desc: PropDesc,
    ) -> Result<bool, Abrupt> {
        if self.is_proxy(o) {
            return self.proxy_define_own_property(o, k, desc);
        }
        let extensible = self.heap.get(o).extensible;
        if let Kind::TypedArray(v) = self.heap.get(o).kind {
            if let Some(n) = crate::builtins_typed::canonical_numeric(&k) {
                // 10.4.5.3 [[DefineOwnProperty]] for integer-indexed exotic objects.
                let Some(i) = crate::builtins_typed::valid_index(self, o, n) else {
                    return Ok(false);
                };
                if desc.configurable == Some(false)
                    || desc.enumerable == Some(false)
                    || desc.is_accessor()
                    || desc.writable == Some(false)
                {
                    return Ok(false);
                }
                if let Some(val) = desc.value {
                    let num = crate::builtins_typed::to_el(self, v.kind, &val)?;
                    if crate::builtins_typed::valid_index(self, o, n).is_some() {
                        crate::builtins_typed::put_el(self, &v, i, num);
                    }
                }
                return Ok(true);
            }
        }
        match (&self.heap.get(o).kind, &k) {
            (Kind::Array(_), PKey::S(s)) if **s == *LENGTH => {
                return self.array_set_length(o, desc)
            }
            (Kind::Array(items), _) if index_of(&k).is_some() => {
                let i = index_of(&k).unwrap() as usize;
                let len = items.len();
                if i >= len && self.heap.get(o).array_len_ro {
                    return Ok(false);
                }
                let max_len = self.limits.max_heap_objects.max(1 << 24);
                if i >= max_len {
                    return Err(self.error(
                        "RangeError",
                        format!("unsupported: sparse array index {i} exceeds dense array limit"),
                    ));
                }
                let cur = self.get_own_property(o, &k);
                return Ok(self.validate_and_apply(o, k, extensible, desc, cur));
            }
            (Kind::Primitive(Value::Str(_)), _) => {
                // String exotic objects: index/length properties are immutable (10.4.3.2).
                if let Some(cur) = self.get_own_property(o, &k) {
                    if self.heap.get(o).props.flags(&k).is_none() {
                        return Ok(compatible_with_immutable(&desc, &cur));
                    }
                }
            }
            (Kind::Arguments { .. }, _) => return Ok(self.arguments_define(o, k, desc)),
            _ => {}
        }
        let cur = self.get_own_property(o, &k);
        Ok(self.validate_and_apply(o, k, extensible, desc, cur))
    }

    /// Arguments exotic [[DefineOwnProperty]] (10.4.4.2).
    fn arguments_define(&mut self, o: ObjRef, k: PKey, mut desc: PropDesc) -> bool {
        let extensible = self.heap.get(o).extensible;
        let mapped = self.mapped_slot(o, &k);
        let cur = self.get_own_property(o, &k);
        if let Some(c) = &cur {
            if mapped.is_some()
                && desc.is_data()
                && desc.value.is_none()
                && desc.writable == Some(false)
            {
                desc.value = c.value.clone();
            }
        }
        // Keep the stored value in sync before validation so the property map is current.
        if let (Some(_), Some(c)) = (mapped, &cur) {
            if let Some(v) = &c.value {
                let f = self.heap.get(o).props.flags(&k).unwrap();
                self.heap.get_mut(o).props.define(k.clone(), v.clone(), f);
            }
        }
        if !self.validate_and_apply(o, k.clone(), extensible, desc.clone(), cur) {
            return false;
        }
        if let Some((env, slot)) = mapped {
            if desc.is_accessor() {
                self.unmap_arg(o, &k);
            } else {
                if let Some(v) = desc.value {
                    self.write_mapped(env, slot, v);
                }
                if desc.writable == Some(false) {
                    self.unmap_arg(o, &k);
                }
            }
        }
        true
    }

    /// ArraySetLength (10.4.2.4).
    fn array_set_length(&mut self, o: ObjRef, desc: PropDesc) -> Result<bool, Abrupt> {
        let ro = self.heap.get(o).array_len_ro;
        let old_len = match &self.heap.get(o).kind {
            Kind::Array(items) => items.len(),
            _ => unreachable!(),
        };
        let generic_ok = |d: &PropDesc, ro: bool| {
            !(d.configurable == Some(true)
                || d.enumerable == Some(true)
                || d.is_accessor()
                || (ro && d.writable == Some(true)))
        };
        let Some(v) = desc.value.clone() else {
            if !generic_ok(&desc, ro) {
                return Ok(false);
            }
            if desc.writable == Some(false) {
                self.heap.get_mut(o).array_len_ro = true;
            }
            return Ok(true);
        };
        let new_len = to_uint32(self.to_number(&v)?);
        let number_len = self.to_number(&v)?;
        if new_len as f64 != number_len {
            return Err(self.error("RangeError", "Invalid array length".into()));
        }
        let new_len = new_len as usize;
        if !generic_ok(&desc, ro) {
            return Ok(false);
        }
        if ro && new_len != old_len {
            return Ok(false);
        }
        let max_len = self.limits.max_heap_objects.max(1 << 24);
        if new_len > max_len {
            return Err(self.error(
                "RangeError",
                format!("unsupported: array length {new_len} exceeds dense array limit"),
            ));
        }
        let mut ok = true;
        let mut final_len = new_len;
        if new_len < old_len {
            // Non-configurable elements stop the truncation at the highest such index.
            let obj = self.heap.get(o);
            let blocker = obj
                .props
                .keys()
                .filter_map(|(k, f)| {
                    let i = index_of(k)? as usize;
                    (i >= new_len && f & CONFIGURABLE == 0).then_some(i)
                })
                .max();
            if let Some(b) = blocker {
                final_len = b + 1;
                ok = false;
            }
            let doomed: Vec<PKey> = obj
                .props
                .keys()
                .filter(|(k, _)| index_of(k).is_some_and(|i| i as usize >= final_len))
                .map(|(k, _)| k.clone())
                .collect();
            let obj = self.heap.get_mut(o);
            for k in doomed {
                obj.props.remove(&k);
            }
        }
        if let Kind::Array(items) = &mut self.heap.get_mut(o).kind {
            items.resize(final_len, Value::Empty);
        }
        if desc.writable == Some(false) {
            self.heap.get_mut(o).array_len_ro = true;
        }
        Ok(ok)
    }

    /// ToPropertyDescriptor (6.2.6.5).
    pub fn to_property_descriptor(&mut self, d: &Value) -> Result<PropDesc, Abrupt> {
        let Value::Obj(_) = d else {
            return Err(self.error("TypeError", "Property description must be an object".into()));
        };
        let mut out = PropDesc::default();
        for name in [
            "enumerable",
            "configurable",
            "value",
            "writable",
            "get",
            "set",
        ] {
            let k = key(name);
            if !self.x_has(d, &k)? {
                continue;
            }
            let v = self.get(d, &k)?;
            match name {
                "enumerable" => out.enumerable = Some(self.truthy(&v)),
                "configurable" => out.configurable = Some(self.truthy(&v)),
                "value" => out.value = Some(v),
                "writable" => out.writable = Some(self.truthy(&v)),
                _ => {
                    if !matches!(v, Value::Undefined) && !self.is_callable(&v) {
                        let m = format!("Getter must be a function: {}", crate::inspect(self, &v));
                        return Err(self.error(
                            "TypeError",
                            m.replace("Getter", if name == "get" { "Getter" } else { "Setter" }),
                        ));
                    }
                    if name == "get" {
                        out.get = Some(v);
                    } else {
                        out.set = Some(v);
                    }
                }
            }
        }
        if out.is_accessor() && out.is_data() {
            return Err(self.error(
                "TypeError",
                "Invalid property descriptor. Cannot both specify accessors and a value or writable attribute".into(),
            ));
        }
        Ok(out)
    }

    /// FromPropertyDescriptor (6.2.6.4).
    pub fn from_property_descriptor(&mut self, d: &PropDesc) -> Value {
        let o = self.new_object();
        let put =
            |vm: &mut Vm, n: &str, v: Value| vm.heap.get_mut(o).props.set(key(n), v, DEFAULT_FLAGS);
        if let Some(v) = &d.value {
            put(self, "value", v.clone());
        }
        if let Some(w) = d.writable {
            put(self, "writable", Value::Bool(w));
        }
        if let Some(g) = &d.get {
            put(self, "get", g.clone());
        }
        if let Some(s) = &d.set {
            put(self, "set", s.clone());
        }
        if let Some(e) = d.enumerable {
            put(self, "enumerable", Value::Bool(e));
        }
        if let Some(c) = d.configurable {
            put(self, "configurable", Value::Bool(c));
        }
        Value::Obj(o)
    }

    /// HasProperty walking the prototype chain (ordinary objects only).
    pub fn has_property(&self, v: &Value, k: &PKey) -> bool {
        let Value::Obj(o) = v else { return false };
        let mut cur = Some(*o);
        while let Some(c) = cur {
            if self.get_own_property(c, k).is_some() {
                return true;
            }
            cur = self.heap.get(c).proto;
        }
        false
    }

    /// [[Get]](P, Receiver) for ordinary objects (10.1.8.1).
    pub fn get_with_receiver(
        &mut self,
        o: ObjRef,
        k: &PKey,
        receiver: &Value,
    ) -> Result<Value, Abrupt> {
        let mut cur = Some(o);
        while let Some(c) = cur {
            if self.is_proxy(c) {
                return self.proxy_get(c, k, receiver);
            }
            if let Some(d) = self.get_own_property(c, k) {
                if d.is_accessor() {
                    let g = d.get.unwrap_or(Value::Undefined);
                    if matches!(g, Value::Undefined) {
                        return Ok(Value::Undefined);
                    }
                    return self.call(&g, receiver.clone(), &[]);
                }
                return Ok(d.value.unwrap_or(Value::Undefined));
            }
            cur = self.heap.get(c).proto;
        }
        Ok(Value::Undefined)
    }

    /// [[Set]](P, V, Receiver) for ordinary objects (10.1.9.2 OrdinarySetWithOwnDescriptor).
    pub fn set_with_receiver(
        &mut self,
        o: ObjRef,
        k: PKey,
        v: Value,
        receiver: &Value,
    ) -> Result<bool, Abrupt> {
        let mut cur = Some(o);
        let mut found = None;
        while let Some(c) = cur {
            if self.is_proxy(c) {
                return self.proxy_set(c, k, v, receiver);
            }
            if let Some(d) = self.get_own_property(c, &k) {
                found = Some(d);
                break;
            }
            cur = self.heap.get(c).proto;
        }
        let d = found.unwrap_or_else(|| PropDesc::data(Value::Undefined, DEFAULT_FLAGS));
        if d.is_accessor() {
            let s = d.set.unwrap_or(Value::Undefined);
            if matches!(s, Value::Undefined) {
                return Ok(false);
            }
            self.call(&s, receiver.clone(), &[v])?;
            return Ok(true);
        }
        if d.writable == Some(false) {
            return Ok(false);
        }
        let Value::Obj(r) = receiver else {
            return Ok(false);
        };
        match self.x_get_own_property(*r, &k)? {
            Some(e) => {
                if e.is_accessor() || e.writable == Some(false) {
                    return Ok(false);
                }
                self.define_own_property(
                    *r,
                    k,
                    PropDesc {
                        value: Some(v),
                        ..Default::default()
                    },
                )
            }
            None => self.define_own_property(*r, k, PropDesc::data(v, DEFAULT_FLAGS)),
        }
    }

    /// SetIntegrityLevel (7.3.15).
    pub fn set_integrity_level(&mut self, o: ObjRef, frozen: bool) -> Result<bool, Abrupt> {
        if !self.x_prevent_extensions(o)? {
            return Err(self.error("TypeError", "Cannot prevent extensions".into()));
        }
        for k in self.x_own_property_keys(o)? {
            let mut d = PropDesc {
                configurable: Some(false),
                ..Default::default()
            };
            if frozen {
                let Some(cur) = self.x_get_own_property(o, &k)? else {
                    continue;
                };
                if !cur.is_accessor() {
                    d.writable = Some(false);
                }
            }
            if !self.define_own_property(o, k.clone(), d)? {
                let m = format!("Cannot redefine property: {}", k.display());
                return Err(self.error("TypeError", m));
            }
        }
        Ok(true)
    }

    /// TestIntegrityLevel (7.3.16).
    pub fn test_integrity_level(&mut self, o: ObjRef, frozen: bool) -> Result<bool, Abrupt> {
        if self.x_is_extensible(o)? {
            return Ok(false);
        }
        for k in self.x_own_property_keys(o)? {
            if let Some(d) = self.x_get_own_property(o, &k)? {
                if d.configurable == Some(true)
                    || (frozen && d.is_data() && d.writable == Some(true))
                {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}

/// IsCompatiblePropertyDescriptor (10.1.6.2): the validation half of
/// ValidateAndApplyPropertyDescriptor with no object to apply to.
pub fn descriptor_compatible(
    extensible: bool,
    desc: &PropDesc,
    current: Option<&PropDesc>,
) -> bool {
    let Some(cur) = current else {
        return extensible;
    };
    if desc.is_empty() {
        return true;
    }
    if cur.configurable == Some(false) {
        if desc.configurable == Some(true) {
            return false;
        }
        if desc.enumerable.is_some() && desc.enumerable != cur.enumerable {
            return false;
        }
        let generic = !desc.is_accessor() && !desc.is_data();
        if !generic && desc.is_accessor() != cur.is_accessor() {
            return false;
        }
        if cur.is_accessor() {
            if let Some(g) = &desc.get {
                if !same_value(g, cur.get.as_ref().unwrap_or(&Value::Undefined)) {
                    return false;
                }
            }
            if let Some(s) = &desc.set {
                if !same_value(s, cur.set.as_ref().unwrap_or(&Value::Undefined)) {
                    return false;
                }
            }
        } else if cur.writable == Some(false) {
            if desc.writable == Some(true) {
                return false;
            }
            if let Some(v) = &desc.value {
                if !same_value(v, cur.value.as_ref().unwrap_or(&Value::Undefined)) {
                    return false;
                }
            }
        }
    }
    true
}

fn compatible_with_immutable(desc: &PropDesc, cur: &PropDesc) -> bool {
    if desc.configurable == Some(true) || desc.is_accessor() || desc.writable == Some(true) {
        return false;
    }
    if desc.enumerable.is_some() && desc.enumerable != cur.enumerable {
        return false;
    }
    if let Some(v) = &desc.value {
        return same_value(v, cur.value.as_ref().unwrap());
    }
    true
}
