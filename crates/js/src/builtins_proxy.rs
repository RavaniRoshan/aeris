//! Proxy exotic objects (ECMA-262 10.5) and the Proxy constructor (28.2).
//!
//! The fallible `x_*` methods are the object internal methods ([[GetPrototypeOf]],
//! [[OwnPropertyKeys]], ...) dispatched on the object kind: proxies run their handler traps and
//! check the invariants of 10.5.*; every other object uses the ordinary/exotic implementation in
//! `props.rs` and `vm.rs`. [[Get]], [[Set]] and [[DefineOwnProperty]] dispatch to the proxy
//! methods here from `Vm::get`, `Vm::set_ret`, `Vm::get_with_receiver`, `Vm::set_with_receiver`
//! and `Vm::define_own_property`.
use crate::props::{descriptor_compatible, same_value, PropDesc};
use crate::vm::*;

fn arg(a: &[Value], i: usize) -> Value {
    a.get(i).cloned().unwrap_or(Value::Undefined)
}

const REVOKED: &str = "Cannot perform operation on a revoked proxy";

/// (target, handler, trap) for a proxy; `trap` is None when the handler does not define it.
type TrapInfo = (ObjRef, ObjRef, Option<Value>);

impl Vm {
    pub fn is_proxy(&self, o: ObjRef) -> bool {
        matches!(self.heap.get(o).kind, Kind::Proxy { .. })
    }

    /// [[ProxyTarget]]/[[ProxyHandler]], TypeError when revoked, None for non-proxies.
    pub fn proxy_parts(&mut self, o: ObjRef) -> Result<Option<(ObjRef, ObjRef)>, Abrupt> {
        match &self.heap.get(o).kind {
            Kind::Proxy {
                target: Some(t),
                handler: Some(h),
                ..
            } => Ok(Some((*t, *h))),
            Kind::Proxy { .. } => Err(self.error("TypeError", REVOKED.into())),
            _ => Ok(None),
        }
    }

    /// Steps shared by every proxy internal method: revocation check and GetMethod(handler, name).
    fn trap(&mut self, o: ObjRef, name: &str) -> Result<Option<TrapInfo>, Abrupt> {
        let Some((t, h)) = self.proxy_parts(o)? else {
            return Ok(None);
        };
        let f = self.get(&Value::Obj(h), &key(name))?;
        if matches!(f, Value::Undefined | Value::Null) {
            return Ok(Some((t, h, None)));
        }
        if !self.is_callable(&f) {
            let m = format!("'{name}' on proxy: trap is not a function");
            return Err(self.error("TypeError", m));
        }
        Ok(Some((t, h, Some(f))))
    }

    /// Run a proxy internal method with target/handler/trap rooted and a recursion guard
    /// (proxy chains recurse natively through their targets).
    fn in_proxy<R>(
        &mut self,
        roots: &[Value],
        f: impl FnOnce(&mut Vm) -> Result<R, Abrupt>,
    ) -> Result<R, Abrupt> {
        let base = self.temp_roots.len();
        self.temp_roots.extend_from_slice(roots);
        self.native_depth += 1;
        let r = if self.native_depth > 200 {
            Err(self.error("RangeError", "Maximum call stack size exceeded".into()))
        } else {
            f(self)
        };
        self.native_depth -= 1;
        self.temp_roots.truncate(base);
        r
    }

    fn proxy_error(&mut self, trap: &str, what: &str) -> Abrupt {
        self.error("TypeError", format!("'{trap}' on proxy: {what}"))
    }

    fn call_trap(&mut self, f: &Value, h: ObjRef, args: &[Value]) -> Result<Value, Abrupt> {
        self.call(f, Value::Obj(h), args)
    }

    // ----- internal methods with proxy dispatch -----

    /// [[GetPrototypeOf]] (10.1.1 / 10.5.1).
    pub fn x_get_prototype_of(&mut self, o: ObjRef) -> Result<Option<ObjRef>, Abrupt> {
        let Some((t, h, f)) = self.trap(o, "getPrototypeOf")? else {
            return Ok(self.heap.get(o).proto);
        };
        let roots = [Value::Obj(t), Value::Obj(h)];
        self.in_proxy(&roots, |vm| {
            let Some(f) = f else {
                return vm.x_get_prototype_of(t);
            };
            let p = match vm.call_trap(&f, h, &[Value::Obj(t)])? {
                Value::Obj(p) => Some(p),
                Value::Null => None,
                _ => {
                    return Err(vm.proxy_error(
                        "getPrototypeOf",
                        "trap returned neither object nor null",
                    ))
                }
            };
            if vm.x_is_extensible(t)? {
                return Ok(p);
            }
            if vm.x_get_prototype_of(t)? != p {
                return Err(vm.proxy_error(
                    "getPrototypeOf",
                    "proxy target is non-extensible but the trap did not return its actual prototype",
                ));
            }
            Ok(p)
        })
    }

    /// [[SetPrototypeOf]] (10.1.2 / 10.5.2).
    pub fn x_set_prototype_of(&mut self, o: ObjRef, p: Option<ObjRef>) -> Result<bool, Abrupt> {
        let Some((t, h, f)) = self.trap(o, "setPrototypeOf")? else {
            return Ok(crate::builtins_core::set_prototype(self, o, p));
        };
        let pv = p.map(Value::Obj).unwrap_or(Value::Null);
        let roots = [Value::Obj(t), Value::Obj(h)];
        self.in_proxy(&roots, |vm| {
            let Some(f) = f else {
                return vm.x_set_prototype_of(t, p);
            };
            let r = vm.call_trap(&f, h, &[Value::Obj(t), pv])?;
            if !vm.truthy(&r) {
                return Ok(false);
            }
            if vm.x_is_extensible(t)? {
                return Ok(true);
            }
            if vm.x_get_prototype_of(t)? != p {
                return Err(vm.proxy_error(
                    "setPrototypeOf",
                    "trap returned truish for setting a new prototype on the non-extensible proxy target",
                ));
            }
            Ok(true)
        })
    }

    /// [[IsExtensible]] (10.1.3 / 10.5.3).
    pub fn x_is_extensible(&mut self, o: ObjRef) -> Result<bool, Abrupt> {
        let Some((t, h, f)) = self.trap(o, "isExtensible")? else {
            return Ok(self.heap.get(o).extensible);
        };
        let roots = [Value::Obj(t), Value::Obj(h)];
        self.in_proxy(&roots, |vm| {
            let Some(f) = f else {
                return vm.x_is_extensible(t);
            };
            let r = vm.call_trap(&f, h, &[Value::Obj(t)])?;
            let r = vm.truthy(&r);
            if r != vm.x_is_extensible(t)? {
                return Err(vm.proxy_error(
                    "isExtensible",
                    "trap result does not reflect extensibility of proxy target",
                ));
            }
            Ok(r)
        })
    }

    /// [[PreventExtensions]] (10.1.4 / 10.5.4).
    pub fn x_prevent_extensions(&mut self, o: ObjRef) -> Result<bool, Abrupt> {
        let Some((t, h, f)) = self.trap(o, "preventExtensions")? else {
            self.heap.get_mut(o).extensible = false;
            return Ok(true);
        };
        let roots = [Value::Obj(t), Value::Obj(h)];
        self.in_proxy(&roots, |vm| {
            let Some(f) = f else {
                return vm.x_prevent_extensions(t);
            };
            let r = vm.call_trap(&f, h, &[Value::Obj(t)])?;
            let r = vm.truthy(&r);
            if r && vm.x_is_extensible(t)? {
                return Err(vm.proxy_error(
                    "preventExtensions",
                    "trap returned truish but the proxy target is extensible",
                ));
            }
            Ok(r)
        })
    }

    /// [[GetOwnProperty]] (10.1.5 / 10.5.5).
    pub fn x_get_own_property(&mut self, o: ObjRef, k: &PKey) -> Result<Option<PropDesc>, Abrupt> {
        let Some((t, h, f)) = self.trap(o, "getOwnPropertyDescriptor")? else {
            return Ok(self.get_own_property(o, k));
        };
        let roots = [Value::Obj(t), Value::Obj(h)];
        const T: &str = "getOwnPropertyDescriptor";
        self.in_proxy(&roots, |vm| {
            let Some(f) = f else {
                return vm.x_get_own_property(t, k);
            };
            let r = vm.call_trap(&f, h, &[Value::Obj(t), k.to_value()])?;
            if !matches!(r, Value::Obj(_) | Value::Undefined) {
                return Err(vm.proxy_error(T, "trap returned neither object nor undefined"));
            }
            vm.temp_roots.push(r.clone());
            let target_desc = vm.x_get_own_property(t, k)?;
            if matches!(r, Value::Undefined) {
                let Some(td) = target_desc else {
                    return Ok(None);
                };
                if td.configurable == Some(false) {
                    return Err(vm.proxy_error(
                        T,
                        "trap returned undefined for a non-configurable property of the target",
                    ));
                }
                if !vm.x_is_extensible(t)? {
                    return Err(vm.proxy_error(
                        T,
                        "trap returned undefined for an existing property of a non-extensible target",
                    ));
                }
                return Ok(None);
            }
            let ext = vm.x_is_extensible(t)?;
            let mut d = vm.to_property_descriptor(&r)?;
            complete_descriptor(&mut d);
            if !descriptor_compatible(ext, &d, target_desc.as_ref()) {
                return Err(vm.proxy_error(
                    T,
                    "trap returned a descriptor incompatible with the target property",
                ));
            }
            if d.configurable == Some(false) {
                match &target_desc {
                    Some(td) if td.configurable == Some(false) => {
                        if d.writable == Some(false) && td.writable == Some(true) {
                            return Err(vm.proxy_error(
                                T,
                                "trap reported non-configurable, non-writable for a writable target property",
                            ));
                        }
                    }
                    _ => {
                        return Err(vm.proxy_error(
                            T,
                            "trap reported non-configurability for a configurable or missing target property",
                        ))
                    }
                }
            }
            Ok(Some(d))
        })
    }

    /// Proxy [[DefineOwnProperty]] (10.5.6); called from `define_own_property`.
    pub(crate) fn proxy_define_own_property(
        &mut self,
        o: ObjRef,
        k: PKey,
        desc: PropDesc,
    ) -> Result<bool, Abrupt> {
        let Some((t, h, f)) = self.trap(o, "defineProperty")? else {
            unreachable!("proxy_define_own_property on a non-proxy")
        };
        let mut roots = vec![Value::Obj(t), Value::Obj(h)];
        roots.extend(
            [&desc.value, &desc.get, &desc.set]
                .into_iter()
                .flatten()
                .cloned(),
        );
        const T: &str = "defineProperty";
        self.in_proxy(&roots, |vm| {
            let Some(f) = f else {
                return vm.define_own_property(t, k, desc);
            };
            let dobj = vm.from_property_descriptor(&desc);
            vm.temp_roots.push(dobj.clone());
            let r = vm.call_trap(&f, h, &[Value::Obj(t), k.to_value(), dobj])?;
            if !vm.truthy(&r) {
                return Ok(false);
            }
            let target_desc = vm.x_get_own_property(t, &k)?;
            let ext = vm.x_is_extensible(t)?;
            let setting_nc = desc.configurable == Some(false);
            match target_desc {
                None => {
                    if !ext {
                        return Err(vm.proxy_error(
                            T,
                            "trap returned truish for adding a property to a non-extensible target",
                        ));
                    }
                    if setting_nc {
                        return Err(vm.proxy_error(
                            T,
                            "trap returned truish for defining a non-configurable property that does not exist on the target",
                        ));
                    }
                }
                Some(td) => {
                    if !descriptor_compatible(ext, &desc, Some(&td)) {
                        return Err(vm.proxy_error(
                            T,
                            "trap returned truish for a descriptor incompatible with the target property",
                        ));
                    }
                    if setting_nc && td.configurable == Some(true) {
                        return Err(vm.proxy_error(
                            T,
                            "trap returned truish for defining a non-configurable property that is configurable on the target",
                        ));
                    }
                    if td.is_data()
                        && td.configurable == Some(false)
                        && td.writable == Some(true)
                        && desc.writable == Some(false)
                    {
                        return Err(vm.proxy_error(
                            T,
                            "trap returned truish for making a non-configurable writable target property non-writable",
                        ));
                    }
                }
            }
            Ok(true)
        })
    }

    /// [[HasProperty]] (10.1.7 / 10.5.7) for an object.
    pub fn x_has_property(&mut self, o: ObjRef, k: &PKey) -> Result<bool, Abrupt> {
        let mut cur = Some(o);
        while let Some(c) = cur {
            if self.is_proxy(c) {
                return self.proxy_has(c, k);
            }
            if let Kind::TypedArray(_) = self.heap.get(c).kind {
                if let Some(n) = crate::builtins_typed::canonical_numeric(k) {
                    return Ok(crate::builtins_typed::valid_index(self, c, n).is_some());
                }
            }
            if self.get_own_property(c, k).is_some() {
                return Ok(true);
            }
            cur = self.heap.get(c).proto;
        }
        Ok(false)
    }

    /// HasProperty on any value (false for primitives).
    pub fn x_has(&mut self, v: &Value, k: &PKey) -> Result<bool, Abrupt> {
        match v {
            Value::Obj(o) => self.x_has_property(*o, k),
            _ => Ok(false),
        }
    }

    fn proxy_has(&mut self, o: ObjRef, k: &PKey) -> Result<bool, Abrupt> {
        let Some((t, h, f)) = self.trap(o, "has")? else {
            unreachable!()
        };
        let roots = [Value::Obj(t), Value::Obj(h)];
        self.in_proxy(&roots, |vm| {
            let Some(f) = f else {
                return vm.x_has_property(t, k);
            };
            let r = vm.call_trap(&f, h, &[Value::Obj(t), k.to_value()])?;
            let r = vm.truthy(&r);
            if !r {
                if let Some(td) = vm.x_get_own_property(t, k)? {
                    if td.configurable == Some(false) {
                        return Err(vm.proxy_error(
                            "has",
                            "trap returned falsish for a non-configurable target property",
                        ));
                    }
                    if !vm.x_is_extensible(t)? {
                        return Err(vm.proxy_error(
                            "has",
                            "trap returned falsish but the target is not extensible",
                        ));
                    }
                }
            }
            Ok(r)
        })
    }

    /// Proxy [[Get]] (10.5.8).
    pub(crate) fn proxy_get(
        &mut self,
        o: ObjRef,
        k: &PKey,
        receiver: &Value,
    ) -> Result<Value, Abrupt> {
        let Some((t, h, f)) = self.trap(o, "get")? else {
            unreachable!()
        };
        let roots = [Value::Obj(t), Value::Obj(h), receiver.clone()];
        self.in_proxy(&roots, |vm| {
            let Some(f) = f else {
                return vm.get_with_receiver(t, k, receiver);
            };
            let r = vm.call_trap(&f, h, &[Value::Obj(t), k.to_value(), receiver.clone()])?;
            vm.temp_roots.push(r.clone());
            if let Some(td) = vm.x_get_own_property(t, k)? {
                if td.configurable == Some(false) {
                    if td.is_data()
                        && td.writable == Some(false)
                        && !same_value(&r, td.value.as_ref().unwrap_or(&Value::Undefined))
                    {
                        return Err(vm.proxy_error(
                            "get",
                            "trap result differs from the value of a non-writable, non-configurable target property",
                        ));
                    }
                    if td.is_accessor()
                        && matches!(td.get, None | Some(Value::Undefined))
                        && !matches!(r, Value::Undefined)
                    {
                        return Err(vm.proxy_error(
                            "get",
                            "trap returned a value for a non-configurable accessor without a getter",
                        ));
                    }
                }
            }
            Ok(r)
        })
    }

    /// Proxy [[Set]] (10.5.9).
    pub(crate) fn proxy_set(
        &mut self,
        o: ObjRef,
        k: PKey,
        v: Value,
        receiver: &Value,
    ) -> Result<bool, Abrupt> {
        let Some((t, h, f)) = self.trap(o, "set")? else {
            unreachable!()
        };
        let roots = [Value::Obj(t), Value::Obj(h), receiver.clone(), v.clone()];
        self.in_proxy(&roots, |vm| {
            let Some(f) = f else {
                return vm.set_with_receiver(t, k, v, receiver);
            };
            let r = vm.call_trap(
                &f,
                h,
                &[Value::Obj(t), k.to_value(), v.clone(), receiver.clone()],
            )?;
            if !vm.truthy(&r) {
                return Ok(false);
            }
            if let Some(td) = vm.x_get_own_property(t, &k)? {
                if td.configurable == Some(false) {
                    if td.is_data()
                        && td.writable == Some(false)
                        && !same_value(&v, td.value.as_ref().unwrap_or(&Value::Undefined))
                    {
                        return Err(vm.proxy_error(
                            "set",
                            "trap returned truish for a non-writable, non-configurable target property with a different value",
                        ));
                    }
                    if td.is_accessor() && matches!(td.set, None | Some(Value::Undefined)) {
                        return Err(vm.proxy_error(
                            "set",
                            "trap returned truish for a non-configurable accessor without a setter",
                        ));
                    }
                }
            }
            Ok(true)
        })
    }

    /// [[Delete]] (10.1.10 / 10.5.10).
    pub fn x_delete(&mut self, o: ObjRef, k: &PKey) -> Result<bool, Abrupt> {
        let Some((t, h, f)) = self.trap(o, "deleteProperty")? else {
            return Ok(self.delete(o, k));
        };
        let roots = [Value::Obj(t), Value::Obj(h)];
        self.in_proxy(&roots, |vm| {
            let Some(f) = f else {
                return vm.x_delete(t, k);
            };
            let r = vm.call_trap(&f, h, &[Value::Obj(t), k.to_value()])?;
            if !vm.truthy(&r) {
                return Ok(false);
            }
            let Some(td) = vm.x_get_own_property(t, k)? else {
                return Ok(true);
            };
            if td.configurable == Some(false) {
                return Err(vm.proxy_error(
                    "deleteProperty",
                    "trap returned truish for a non-configurable target property",
                ));
            }
            if !vm.x_is_extensible(t)? {
                return Err(vm.proxy_error(
                    "deleteProperty",
                    "trap returned truish for a property of a non-extensible target",
                ));
            }
            Ok(true)
        })
    }

    /// [[OwnPropertyKeys]] (10.1.11 / 10.5.11).
    pub fn x_own_property_keys(&mut self, o: ObjRef) -> Result<Vec<PKey>, Abrupt> {
        let Some((t, h, f)) = self.trap(o, "ownKeys")? else {
            return Ok(self.own_property_keys(o));
        };
        let roots = [Value::Obj(t), Value::Obj(h)];
        const T: &str = "ownKeys";
        self.in_proxy(&roots, |vm| {
            let Some(f) = f else {
                return vm.x_own_property_keys(t);
            };
            let arr = vm.call_trap(&f, h, &[Value::Obj(t)])?;
            vm.temp_roots.push(arr.clone());
            let Value::Obj(_) = arr else {
                return Err(vm.proxy_error(T, "trap result is not an object"));
            };
            let len = vm.get(&arr, &key("length"))?;
            let len = crate::builtins_array::to_length(vm, &len)?;
            let mut keys: Vec<PKey> = vec![];
            for i in 0..len as u64 {
                let v = vm.get(&arr, &key(&i.to_string()))?;
                let k = match v {
                    Value::Str(s) => PKey::S(s),
                    Value::Sym(s) => PKey::Y(s),
                    _ => {
                        return Err(
                            vm.proxy_error(T, "trap result element is not a string or symbol")
                        )
                    }
                };
                if keys.contains(&k) {
                    return Err(vm.proxy_error(T, "trap result contains duplicate entries"));
                }
                keys.push(k);
            }
            let ext = vm.x_is_extensible(t)?;
            let target_keys = vm.x_own_property_keys(t)?;
            let mut conf = vec![];
            let mut nonconf = vec![];
            for tk in target_keys {
                match vm.x_get_own_property(t, &tk)? {
                    Some(d) if d.configurable == Some(false) => nonconf.push(tk),
                    _ => conf.push(tk),
                }
            }
            if ext && nonconf.is_empty() {
                return Ok(keys);
            }
            let mut unchecked: Vec<Option<&PKey>> = keys.iter().map(Some).collect();
            let mut take = |k: &PKey| -> bool {
                match unchecked.iter_mut().find(|u| u.is_some_and(|x| x == k)) {
                    Some(slot) => {
                        *slot = None;
                        true
                    }
                    None => false,
                }
            };
            for k in &nonconf {
                if !take(k) {
                    let m = format!(
                        "trap result did not include the non-configurable key '{}'",
                        k.display()
                    );
                    return Err(vm.proxy_error(T, &m));
                }
            }
            if ext {
                return Ok(keys.clone());
            }
            for k in &conf {
                if !take(k) {
                    let m = format!(
                        "trap result did not include the key '{}' of the non-extensible target",
                        k.display()
                    );
                    return Err(vm.proxy_error(T, &m));
                }
            }
            if unchecked.iter().any(|u| u.is_some()) {
                return Err(vm.proxy_error(
                    T,
                    "trap returned extra keys but the proxy target is non-extensible",
                ));
            }
            Ok(keys.clone())
        })
    }

    /// Proxy [[Call]] (10.5.12).
    pub(crate) fn proxy_call(
        &mut self,
        o: ObjRef,
        this: Value,
        args: &[Value],
    ) -> Result<Value, Abrupt> {
        let Some((t, h, f)) = self.trap(o, "apply")? else {
            unreachable!()
        };
        let mut roots = vec![Value::Obj(t), Value::Obj(h), this.clone()];
        roots.extend_from_slice(args);
        self.in_proxy(&roots, |vm| {
            let Some(f) = f else {
                return vm.call(&Value::Obj(t), this, args);
            };
            let arr = vm.new_array(args.to_vec());
            vm.call_trap(&f, h, &[Value::Obj(t), this, Value::Obj(arr)])
        })
    }

    /// Proxy [[Construct]] (10.5.13).
    pub(crate) fn proxy_construct(
        &mut self,
        o: ObjRef,
        args: &[Value],
        nt: Value,
    ) -> Result<Value, Abrupt> {
        let Some((t, h, f)) = self.trap(o, "construct")? else {
            unreachable!()
        };
        let mut roots = vec![Value::Obj(t), Value::Obj(h), nt.clone()];
        roots.extend_from_slice(args);
        self.in_proxy(&roots, |vm| {
            let Some(f) = f else {
                return vm.construct_with(&Value::Obj(t), args, nt, "target");
            };
            let arr = vm.new_array(args.to_vec());
            let r = vm.call_trap(&f, h, &[Value::Obj(t), Value::Obj(arr), nt])?;
            if !matches!(r, Value::Obj(_)) {
                return Err(vm.proxy_error("construct", "trap returned non-object"));
            }
            Ok(r)
        })
    }

    /// IsArray (7.2.2): sees through proxies; TypeError for revoked proxies.
    pub fn x_is_array(&mut self, v: &Value) -> Result<bool, Abrupt> {
        let Value::Obj(mut o) = v else {
            return Ok(false);
        };
        loop {
            match &self.heap.get(o).kind {
                Kind::Array(_) => return Ok(true),
                Kind::Proxy { .. } => match self.proxy_parts(o)? {
                    Some((t, _)) => o = t,
                    None => unreachable!(),
                },
                _ => return Ok(false),
            }
        }
    }

    /// Own enumerable string keys through the internal methods (EnumerableOwnProperties key).
    pub fn x_own_enumerable_keys(&mut self, o: ObjRef) -> Result<Vec<PKey>, Abrupt> {
        if !self.is_proxy(o) {
            return Ok(self.own_keys(o).into_iter().map(PKey::S).collect());
        }
        let mut out = vec![];
        for k in self.x_own_property_keys(o)? {
            if k.as_str().is_none() {
                continue;
            }
            if self
                .x_get_own_property(o, &k)?
                .is_some_and(|d| d.enumerable == Some(true))
            {
                out.push(k);
            }
        }
        Ok(out)
    }
}

/// CompletePropertyDescriptor (6.2.6.6).
fn complete_descriptor(d: &mut PropDesc) {
    if !d.is_accessor() {
        d.value.get_or_insert(Value::Undefined);
        d.writable.get_or_insert(false);
    } else {
        d.get.get_or_insert(Value::Undefined);
        d.set.get_or_insert(Value::Undefined);
    }
    d.enumerable.get_or_insert(false);
    d.configurable.get_or_insert(false);
}

/// ProxyCreate (10.5.14).
fn proxy_create(vm: &mut Vm, target: &Value, handler: &Value) -> Result<ObjRef, Abrupt> {
    let (Value::Obj(t), Value::Obj(h)) = (target, handler) else {
        return Err(vm.error(
            "TypeError",
            "Cannot create proxy with a non-object as target or handler".into(),
        ));
    };
    let call = vm.is_callable(target);
    let ctor = vm.is_constructor(target);
    Ok(vm.alloc(
        None,
        Kind::Proxy {
            target: Some(*t),
            handler: Some(*h),
            call,
            ctor,
        },
    ))
}

fn revoke(vm: &mut Vm, _t: Value, _a: &[Value]) -> Result<Value, Abrupt> {
    let Some(me) = vm.native_callee else {
        return Ok(Value::Undefined);
    };
    let p = match &mut vm.heap.get_mut(me).kind {
        Kind::NativeClosure { slots, .. } => std::mem::replace(&mut slots[0], Value::Null),
        _ => Value::Null,
    };
    if let Value::Obj(p) = p {
        if let Kind::Proxy {
            target, handler, ..
        } = &mut vm.heap.get_mut(p).kind
        {
            *target = None;
            *handler = None;
        }
    }
    Ok(Value::Undefined)
}

pub fn install(vm: &mut Vm) {
    let c = vm.native(
        "Proxy",
        |vm, _, a| {
            if !vm.constructing {
                return Err(vm.error("TypeError", "Constructor Proxy requires 'new'".into()));
            }
            Ok(Value::Obj(proxy_create(vm, &arg(a, 0), &arg(a, 1))?))
        },
        2,
        true,
    );
    vm.define_native(
        c,
        "revocable",
        |vm, _, a| {
            let p = proxy_create(vm, &arg(a, 0), &arg(a, 1))?;
            vm.temp_roots.push(Value::Obj(p));
            let r = crate::builtins_promise::native_closure(vm, "", revoke, 0, vec![Value::Obj(p)]);
            vm.temp_roots.push(Value::Obj(r));
            let o = vm.new_object();
            vm.temp_roots.truncate(vm.temp_roots.len() - 2);
            let ob = vm.heap.get_mut(o);
            ob.props.set(key("proxy"), Value::Obj(p), DEFAULT_FLAGS);
            ob.props.set(key("revoke"), Value::Obj(r), DEFAULT_FLAGS);
            Ok(Value::Obj(o))
        },
        2,
    );
    let g = vm.global;
    vm.heap
        .get_mut(g)
        .props
        .define(key("Proxy"), Value::Obj(c), HIDDEN);
}
