//! BigInt type operations (ECMA-262 6.1.6.2), numeric operator dispatch for Number/BigInt
//! (13.15.3 ApplyStringOrNumericBinaryOperator), equality/relational comparisons involving
//! BigInt, and the BigInt constructor and prototype (21.2).
use crate::bigint::BigInt;
use crate::compiler::Bin;
use crate::vm::*;
use std::cmp::Ordering;
use std::rc::Rc;

fn arg(a: &[Value], i: usize) -> Value {
    a.get(i).cloned().unwrap_or(Value::Undefined)
}

pub fn big(b: BigInt) -> Value {
    Value::Big(Rc::new(b))
}

/// StringToBigInt (7.1.14): None when the string is not a StringIntegerLiteral.
pub fn string_to_bigint(s: &[u16]) -> Option<BigInt> {
    let t = trim_js(s);
    let st = String::from_utf16(t).ok()?;
    BigInt::parse_string_integer(&st)
}

fn int32(n: f64) -> i32 {
    to_uint32(n) as i32
}

/// Number::exponentiate (6.1.6.1.3).
pub fn num_pow(x: f64, y: f64) -> f64 {
    if y.is_nan() || (x.abs() == 1.0 && y.is_infinite()) {
        f64::NAN
    } else {
        x.powf(y)
    }
}

fn num_op(op: Bin, x: f64, y: f64) -> Value {
    Value::Num(match op {
        Bin::Add => x + y,
        Bin::Sub => x - y,
        Bin::Mul => x * y,
        Bin::Div => x / y,
        Bin::Mod => x % y,
        Bin::Exp => num_pow(x, y),
        Bin::BitAnd => (int32(x) & int32(y)) as f64,
        Bin::BitOr => (int32(x) | int32(y)) as f64,
        Bin::BitXor => (int32(x) ^ int32(y)) as f64,
        Bin::Shl => int32(x).wrapping_shl(to_uint32(y) & 31) as f64,
        Bin::Shr => (int32(x) >> (to_uint32(y) & 31)) as f64,
        Bin::UShr => (to_uint32(x) >> (to_uint32(y) & 31)) as f64,
        _ => unreachable!("not a numeric operator"),
    })
}

impl Vm {
    /// ToNumeric (7.1.3): a Number or BigInt value.
    pub fn to_numeric(&mut self, v: &Value) -> Result<Value, Abrupt> {
        let p = match v {
            Value::Obj(_) => self.to_primitive_hint(v, Some(false))?,
            _ => v.clone(),
        };
        match p {
            Value::Big(_) => Ok(p),
            p => Ok(Value::Num(self.to_number(&p)?)),
        }
    }

    /// ToBigInt (7.1.13).
    pub fn to_bigint(&mut self, v: &Value) -> Result<Rc<BigInt>, Abrupt> {
        let p = match v {
            Value::Obj(_) => self.to_primitive_hint(v, Some(false))?,
            _ => v.clone(),
        };
        match p {
            Value::Big(b) => Ok(b),
            Value::Bool(b) => Ok(Rc::new(BigInt::from_u64(b as u64))),
            Value::Str(s) => match string_to_bigint(&s) {
                Some(b) => Ok(Rc::new(b)),
                None => throw!(
                    self,
                    SyntaxError,
                    "Cannot convert {} to a BigInt",
                    rust_string(&s)
                ),
            },
            Value::Num(n) => throw!(
                self,
                TypeError,
                "Cannot convert {} to a BigInt",
                crate::value::number_to_string(n)
            ),
            Value::Sym(_) => throw!(self, TypeError, "Cannot convert a Symbol value to a BigInt"),
            _ => throw!(
                self,
                TypeError,
                "Cannot convert {} to a BigInt",
                self.typeof_(&p)
            ),
        }
    }

    fn big_result(&mut self, r: Result<BigInt, &'static str>) -> Result<Value, Abrupt> {
        match r {
            Ok(b) => Ok(big(b)),
            Err(m) => Err(self.error("RangeError", m.into())),
        }
    }

    /// Arithmetic, bitwise and shift operators after ToNumeric on both operands (in order).
    pub fn numeric_op(&mut self, op: Bin, a: &Value, b: &Value) -> Result<Value, Abrupt> {
        let x = self.to_numeric(a)?;
        let y = self.to_numeric(b)?;
        match (&x, &y) {
            (Value::Num(x), Value::Num(y)) => Ok(num_op(op, *x, *y)),
            (Value::Big(x), Value::Big(y)) => {
                let (x, y) = (x.clone(), y.clone());
                self.big_op(op, &x, &y)
            }
            _ => throw!(
                self,
                TypeError,
                "Cannot mix BigInt and other types, use explicit conversions"
            ),
        }
    }

    fn big_op(&mut self, op: Bin, x: &BigInt, y: &BigInt) -> Result<Value, Abrupt> {
        let r = match op {
            Bin::Add => x.add(y),
            Bin::Sub => x.sub(y),
            Bin::Mul => x.mul(y),
            Bin::Div | Bin::Mod => {
                let Some((q, r)) = x.divrem(y) else {
                    throw!(self, RangeError, "Division by zero");
                };
                Ok(if op == Bin::Div { q } else { r })
            }
            Bin::Exp => x.pow(y),
            Bin::BitAnd => Ok(x.bitop(y, b'&')),
            Bin::BitOr => Ok(x.bitop(y, b'|')),
            Bin::BitXor => Ok(x.bitop(y, b'^')),
            Bin::Shl => x.shift_left(y),
            Bin::Shr => x.shift_left(&y.neg()),
            Bin::UShr => throw!(
                self,
                TypeError,
                "BigInts have no unsigned right shift, use >> instead"
            ),
            _ => unreachable!("not a numeric operator"),
        };
        self.big_result(r)
    }

    /// Unary minus.
    pub fn numeric_neg(&mut self, v: &Value) -> Result<Value, Abrupt> {
        Ok(match self.to_numeric(v)? {
            Value::Big(b) => big(b.neg()),
            Value::Num(n) => Value::Num(-n),
            _ => unreachable!(),
        })
    }

    /// Bitwise NOT.
    pub fn numeric_bitnot(&mut self, v: &Value) -> Result<Value, Abrupt> {
        Ok(match self.to_numeric(v)? {
            Value::Big(b) => big(b.not()),
            Value::Num(n) => Value::Num(!int32(n) as f64),
            _ => unreachable!(),
        })
    }

    /// ++/-- on an already ToNumeric'd value.
    pub fn numeric_inc(&mut self, v: &Value, up: bool) -> Result<Value, Abrupt> {
        match v {
            Value::Num(n) => Ok(Value::Num(if up { n + 1.0 } else { n - 1.0 })),
            Value::Big(b) => {
                let r = b.add(&BigInt::from_i64(if up { 1 } else { -1 }));
                self.big_result(r)
            }
            v => {
                let n = self.to_numeric(v)?;
                self.numeric_inc(&n, up)
            }
        }
    }
}

/// IsLooselyEqual steps for BigInt operands (7.2.14 steps 6-7, 13); None if no BigInt involved.
pub fn big_loose_eq(a: &Value, b: &Value) -> Option<bool> {
    match (a, b) {
        (Value::Big(x), Value::Big(y)) => Some(x == y),
        (Value::Big(x), Value::Num(n)) | (Value::Num(n), Value::Big(x)) => {
            Some(x.cmp_f64(*n) == Some(Ordering::Equal))
        }
        (Value::Big(x), Value::Str(s)) | (Value::Str(s), Value::Big(x)) => {
            Some(string_to_bigint(s).is_some_and(|y| y == **x))
        }
        _ => None,
    }
}

/// IsLessThan (7.2.13) on primitives when a BigInt is involved: Some(None) = undefined.
pub fn big_less_than(vm: &mut Vm, x: &Value, y: &Value) -> Result<Option<Option<bool>>, Abrupt> {
    let lt = |o: Option<Ordering>| o.map(|o| o == Ordering::Less);
    Ok(Some(match (x, y) {
        (Value::Big(a), Value::Str(s)) => lt(string_to_bigint(s).map(|b| a.cmp_big(&b))),
        (Value::Str(s), Value::Big(b)) => lt(string_to_bigint(s).map(|a| a.cmp_big(b))),
        (Value::Big(_), _) | (_, Value::Big(_)) => {
            let nx = vm.to_numeric(x)?;
            let ny = vm.to_numeric(y)?;
            match (&nx, &ny) {
                (Value::Big(a), Value::Big(b)) => Some(a.cmp_big(b) == Ordering::Less),
                (Value::Big(a), Value::Num(n)) => lt(a.cmp_f64(*n)),
                (Value::Num(n), Value::Big(b)) => lt(b.cmp_f64(*n).map(|o| o.reverse())),
                (Value::Num(a), Value::Num(b)) => {
                    if a.is_nan() || b.is_nan() {
                        None
                    } else {
                        Some(a < b)
                    }
                }
                _ => unreachable!(),
            }
        }
        _ => return Ok(None),
    }))
}

/// thisBigIntValue (21.2.3.4.1).
fn this_bigint(vm: &mut Vm, t: &Value, name: &str) -> Result<Rc<BigInt>, Abrupt> {
    match t {
        Value::Big(b) => return Ok(b.clone()),
        Value::Obj(o) => {
            if let Kind::Primitive(Value::Big(b)) = &vm.heap.get(*o).kind {
                return Ok(b.clone());
            }
        }
        _ => {}
    }
    Err(vm.error(
        "TypeError",
        format!("BigInt.prototype.{name} requires that 'this' be a BigInt"),
    ))
}

/// ToIndex (7.1.22) as u64.
fn to_index(vm: &mut Vm, v: &Value) -> Result<u64, Abrupt> {
    if matches!(v, Value::Undefined) {
        return Ok(0);
    }
    let n = crate::builtins_array::to_integer_or_infinity(vm, v)?;
    if !(0.0..=9007199254740991.0).contains(&n) {
        throw!(vm, RangeError, "Invalid index");
    }
    Ok(n as u64)
}

pub fn install(vm: &mut Vm) {
    let proto = vm.intr.bigint_proto;
    let c = vm.native(
        "BigInt",
        |vm, _, a| {
            if vm.constructing {
                throw!(vm, TypeError, "BigInt is not a constructor");
            }
            let v = arg(a, 0);
            let prim = match &v {
                Value::Obj(_) => vm.to_primitive_hint(&v, Some(false))?,
                _ => v.clone(),
            };
            if let Value::Num(n) = prim {
                // NumberToBigInt (21.2.1.1.1).
                if !n.is_finite() || n.fract() != 0.0 {
                    throw!(
                        vm,
                        RangeError,
                        "The number {} cannot be converted to a BigInt because it is not an integer",
                        crate::value::number_to_string(n)
                    );
                }
                return Ok(big(BigInt::from_f64(n)));
            }
            Ok(Value::Big(vm.to_bigint(&prim)?))
        },
        1,
        true,
    );
    // `new BigInt` must throw: the constructor flag only makes IsConstructor true (21.2.1).
    vm.heap
        .get_mut(c)
        .props
        .define(key("prototype"), Value::Obj(proto), 0);
    vm.heap
        .get_mut(proto)
        .props
        .define(key("constructor"), Value::Obj(c), HIDDEN);
    let tag = PKey::Y(vm.wks.to_string_tag.clone());
    vm.heap
        .get_mut(proto)
        .props
        .define(tag, js("BigInt"), CONFIGURABLE);
    let g = vm.global;
    vm.heap
        .get_mut(g)
        .props
        .define(key("BigInt"), Value::Obj(c), HIDDEN);

    vm.define_native(
        c,
        "asIntN",
        |vm, _, a| {
            let bits = to_index(vm, &arg(a, 0))?;
            let b = vm.to_bigint(&arg(a, 1))?;
            let r = b.as_int_n(bits);
            vm.big_result(r)
        },
        2,
    );
    vm.define_native(
        c,
        "asUintN",
        |vm, _, a| {
            let bits = to_index(vm, &arg(a, 0))?;
            let b = vm.to_bigint(&arg(a, 1))?;
            let r = b.as_uint_n(bits);
            vm.big_result(r)
        },
        2,
    );
    vm.define_native(
        proto,
        "toString",
        |vm, t, a| {
            let b = this_bigint(vm, &t, "toString")?;
            let r = arg(a, 0);
            let radix = if matches!(r, Value::Undefined) {
                10.0
            } else {
                crate::builtins_array::to_integer_or_infinity(vm, &r)?
            };
            if !(2.0..=36.0).contains(&radix) {
                throw!(vm, RangeError, "toString() radix must be between 2 and 36");
            }
            Ok(js(&b.to_string_radix(radix as u32)))
        },
        0,
    );
    vm.define_native(
        proto,
        "toLocaleString",
        |vm, t, _| {
            let b = this_bigint(vm, &t, "toLocaleString")?;
            Ok(js(&b.to_string_radix(10)))
        },
        0,
    );
    vm.define_native(
        proto,
        "valueOf",
        |vm, t, _| Ok(Value::Big(this_bigint(vm, &t, "valueOf")?)),
        0,
    );
}
