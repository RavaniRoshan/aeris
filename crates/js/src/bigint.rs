//! Arbitrary-precision integers for the BigInt type (ECMA-262 6.1.6.2), written for this engine
//! (no third-party bignum code). Sign-magnitude with little-endian u32 limbs; zero is an empty
//! magnitude with a positive sign. Bitwise operators use infinite two's-complement semantics.
#![allow(clippy::needless_range_loop)] // limb arithmetic indexes several slices in lockstep
use std::cmp::Ordering;

/// Largest supported result in bits; larger results raise RangeError (explicit limit).
pub const MAX_BITS: u64 = 1 << 24;

#[derive(Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct BigInt {
    neg: bool,
    mag: Vec<u32>,
}

fn trim(v: &mut Vec<u32>) {
    while v.last() == Some(&0) {
        v.pop();
    }
}

fn cmp_mag(a: &[u32], b: &[u32]) -> Ordering {
    if a.len() != b.len() {
        return a.len().cmp(&b.len());
    }
    for i in (0..a.len()).rev() {
        if a[i] != b[i] {
            return a[i].cmp(&b[i]);
        }
    }
    Ordering::Equal
}

fn add_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    let (a, b) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    let mut out = Vec::with_capacity(a.len() + 1);
    let mut carry = 0u64;
    for i in 0..a.len() {
        let s = a[i] as u64 + *b.get(i).unwrap_or(&0) as u64 + carry;
        out.push(s as u32);
        carry = s >> 32;
    }
    if carry != 0 {
        out.push(carry as u32);
    }
    out
}

/// a - b where |a| >= |b|.
fn sub_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(a.len());
    let mut borrow = 0i64;
    for i in 0..a.len() {
        let mut d = a[i] as i64 - *b.get(i).unwrap_or(&0) as i64 - borrow;
        if d < 0 {
            d += 1 << 32;
            borrow = 1;
        } else {
            borrow = 0;
        }
        out.push(d as u32);
    }
    trim(&mut out);
    out
}

fn mul_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    if a.is_empty() || b.is_empty() {
        return vec![];
    }
    let mut out = vec![0u32; a.len() + b.len()];
    for (i, &x) in a.iter().enumerate() {
        let mut carry = 0u64;
        for (j, &y) in b.iter().enumerate() {
            let t = x as u64 * y as u64 + out[i + j] as u64 + carry;
            out[i + j] = t as u32;
            carry = t >> 32;
        }
        let mut k = i + b.len();
        while carry != 0 {
            let t = out[k] as u64 + carry;
            out[k] = t as u32;
            carry = t >> 32;
            k += 1;
        }
    }
    trim(&mut out);
    out
}

/// Division of a magnitude by a single limb: (quotient, remainder).
fn divrem_small(a: &[u32], d: u32) -> (Vec<u32>, u32) {
    let mut q = vec![0u32; a.len()];
    let mut r = 0u64;
    for i in (0..a.len()).rev() {
        let cur = (r << 32) | a[i] as u64;
        q[i] = (cur / d as u64) as u32;
        r = cur % d as u64;
    }
    trim(&mut q);
    (q, r as u32)
}

fn shl_mag(a: &[u32], n: u64) -> Vec<u32> {
    if a.is_empty() {
        return vec![];
    }
    let limbs = (n / 32) as usize;
    let bits = (n % 32) as u32;
    let mut out = vec![0u32; limbs];
    if bits == 0 {
        out.extend_from_slice(a);
    } else {
        let mut carry = 0u32;
        for &x in a {
            out.push((x << bits) | carry);
            carry = x >> (32 - bits);
        }
        if carry != 0 {
            out.push(carry);
        }
    }
    out
}

fn shr_mag(a: &[u32], n: u64) -> Vec<u32> {
    let limbs = (n / 32) as usize;
    if limbs >= a.len() {
        return vec![];
    }
    let bits = (n % 32) as u32;
    let src = &a[limbs..];
    let mut out = Vec::with_capacity(src.len());
    if bits == 0 {
        out.extend_from_slice(src);
    } else {
        for i in 0..src.len() {
            let hi = src.get(i + 1).map(|h| h << (32 - bits)).unwrap_or(0);
            out.push((src[i] >> bits) | hi);
        }
    }
    trim(&mut out);
    out
}

/// Knuth algorithm D (TAOCP 4.3.1): (quotient, remainder) of magnitudes, b non-empty.
fn divrem_mag(a: &[u32], b: &[u32]) -> (Vec<u32>, Vec<u32>) {
    if cmp_mag(a, b) == Ordering::Less {
        return (vec![], a.to_vec());
    }
    if b.len() == 1 {
        let (q, r) = divrem_small(a, b[0]);
        let r = if r == 0 { vec![] } else { vec![r] };
        return (q, r);
    }
    let s = b[b.len() - 1].leading_zeros() as u64;
    let v = shl_mag(b, s);
    let mut u = shl_mag(a, s);
    if u.len() == a.len() {
        u.push(0);
    }
    let n = v.len();
    let m = u.len() - n;
    let mut q = vec![0u32; m];
    let b32 = 1u64 << 32;
    for j in (0..m).rev() {
        let num = ((u[j + n] as u64) << 32) | u[j + n - 1] as u64;
        let mut qhat = num / v[n - 1] as u64;
        let mut rhat = num % v[n - 1] as u64;
        while qhat >= b32 || qhat * v[n - 2] as u64 > ((rhat << 32) | u[j + n - 2] as u64) {
            qhat -= 1;
            rhat += v[n - 1] as u64;
            if rhat >= b32 {
                break;
            }
        }
        // Multiply and subtract.
        let mut borrow = 0i64;
        let mut carry = 0u64;
        for i in 0..n {
            let p = qhat * v[i] as u64 + carry;
            carry = p >> 32;
            let t = u[i + j] as i64 - borrow - (p & 0xffff_ffff) as i64;
            u[i + j] = t as u32;
            borrow = if t < 0 { 1 } else { 0 };
        }
        let t = u[j + n] as i64 - borrow - carry as i64;
        u[j + n] = t as u32;
        if t < 0 {
            // Add back.
            qhat -= 1;
            let mut c = 0u64;
            for i in 0..n {
                let s2 = u[i + j] as u64 + v[i] as u64 + c;
                u[i + j] = s2 as u32;
                c = s2 >> 32;
            }
            u[j + n] = u[j + n].wrapping_add(c as u32);
        }
        q[j] = qhat as u32;
    }
    trim(&mut q);
    u.truncate(n);
    let mut r = shr_mag(&u, s);
    trim(&mut r);
    (q, r)
}

impl BigInt {
    pub fn zero() -> BigInt {
        BigInt::default()
    }
    fn from_parts(neg: bool, mut mag: Vec<u32>) -> BigInt {
        trim(&mut mag);
        let neg = neg && !mag.is_empty();
        BigInt { neg, mag }
    }
    pub fn from_u64(v: u64) -> BigInt {
        BigInt::from_parts(false, vec![v as u32, (v >> 32) as u32])
    }
    pub fn from_i64(v: i64) -> BigInt {
        let m = BigInt::from_u64(v.unsigned_abs());
        if v < 0 {
            m.neg()
        } else {
            m
        }
    }
    pub fn is_zero(&self) -> bool {
        self.mag.is_empty()
    }
    pub fn is_negative(&self) -> bool {
        self.neg
    }
    pub fn bit_len(&self) -> u64 {
        match self.mag.last() {
            None => 0,
            Some(t) => (self.mag.len() as u64 - 1) * 32 + (32 - t.leading_zeros() as u64),
        }
    }
    fn check(r: BigInt) -> Result<BigInt, &'static str> {
        if r.bit_len() > MAX_BITS {
            Err("Maximum BigInt size exceeded")
        } else {
            Ok(r)
        }
    }

    /// Exact conversion of an integral finite f64.
    pub fn from_f64(f: f64) -> BigInt {
        debug_assert!(f.is_finite() && f.fract() == 0.0);
        if f == 0.0 {
            return BigInt::zero();
        }
        let bits = f.to_bits();
        let neg = bits >> 63 != 0;
        let exp = ((bits >> 52) & 0x7ff) as i64;
        let mant = if exp == 0 {
            (bits & ((1 << 52) - 1)) << 1
        } else {
            (bits & ((1 << 52) - 1)) | (1 << 52)
        };
        let e = exp - 1075;
        let m = BigInt::from_u64(mant);
        let r = if e >= 0 {
            m.shl_bits(e as u64)
        } else {
            BigInt::from_parts(false, shr_mag(&m.mag, (-e) as u64))
        };
        if neg {
            r.neg()
        } else {
            r
        }
    }

    /// Number(bigint): round to nearest, ties to even.
    pub fn to_f64(&self) -> f64 {
        let l = self.bit_len();
        let v = if l <= 64 {
            let mut m = 0u64;
            for (i, &x) in self.mag.iter().enumerate() {
                m |= (x as u64) << (32 * i);
            }
            m as f64
        } else {
            let shift = l - 64;
            let top = shr_mag(&self.mag, shift);
            let mut m = top[0] as u64 | ((*top.get(1).unwrap_or(&0) as u64) << 32);
            // Sticky bit: any discarded one bit makes ties round away correctly.
            let sticky = {
                let limbs = (shift / 32) as usize;
                self.mag[..limbs].iter().any(|&x| x != 0)
                    || (!shift.is_multiple_of(32)
                        && self.mag[limbs] & ((1u32 << (shift % 32)) - 1) != 0)
            };
            if sticky {
                m |= 1;
            }
            if shift > 2000 {
                f64::INFINITY
            } else {
                (m as f64) * 2f64.powi(shift as i32)
            }
        };
        if self.neg {
            -v
        } else {
            v
        }
    }

    pub fn neg(&self) -> BigInt {
        BigInt::from_parts(!self.neg, self.mag.clone())
    }

    pub fn add(&self, o: &BigInt) -> Result<BigInt, &'static str> {
        let r = if self.neg == o.neg {
            BigInt::from_parts(self.neg, add_mag(&self.mag, &o.mag))
        } else {
            match cmp_mag(&self.mag, &o.mag) {
                Ordering::Equal => BigInt::zero(),
                Ordering::Greater => BigInt::from_parts(self.neg, sub_mag(&self.mag, &o.mag)),
                Ordering::Less => BigInt::from_parts(o.neg, sub_mag(&o.mag, &self.mag)),
            }
        };
        BigInt::check(r)
    }
    pub fn sub(&self, o: &BigInt) -> Result<BigInt, &'static str> {
        self.add(&o.neg())
    }
    pub fn mul(&self, o: &BigInt) -> Result<BigInt, &'static str> {
        if self.bit_len() + o.bit_len() > MAX_BITS + 1 {
            return Err("Maximum BigInt size exceeded");
        }
        BigInt::check(BigInt::from_parts(
            self.neg != o.neg,
            mul_mag(&self.mag, &o.mag),
        ))
    }
    /// Truncating division; None for division by zero.
    pub fn divrem(&self, o: &BigInt) -> Option<(BigInt, BigInt)> {
        if o.is_zero() {
            return None;
        }
        let (q, r) = divrem_mag(&self.mag, &o.mag);
        Some((
            BigInt::from_parts(self.neg != o.neg, q),
            BigInt::from_parts(self.neg, r),
        ))
    }
    pub fn pow(&self, e: &BigInt) -> Result<BigInt, &'static str> {
        if e.neg {
            return Err("Exponent must be non-negative");
        }
        if e.is_zero() {
            return Ok(BigInt::from_u64(1));
        }
        if self.is_zero() || (self.mag == [1] && !self.neg) {
            return Ok(self.clone());
        }
        if self.mag == [1] {
            // (-1)^e
            return Ok(if e.mag[0] & 1 == 0 {
                BigInt::from_u64(1)
            } else {
                self.clone()
            });
        }
        if e.bit_len() > 32 {
            return Err("Maximum BigInt size exceeded");
        }
        let mut n = e.mag[0] as u64;
        if (self.bit_len() - 1).saturating_mul(n) > MAX_BITS {
            return Err("Maximum BigInt size exceeded");
        }
        let mut base = self.clone();
        let mut acc = BigInt::from_u64(1);
        while n > 0 {
            if n & 1 == 1 {
                acc = acc.mul(&base)?;
            }
            n >>= 1;
            if n > 0 {
                base = base.mul(&base)?;
            }
        }
        Ok(acc)
    }
    fn shl_bits(&self, n: u64) -> BigInt {
        BigInt::from_parts(self.neg, shl_mag(&self.mag, n))
    }
    /// `self << n` for a signed shift count (negative shifts right, rounding toward -infinity).
    pub fn shift_left(&self, n: &BigInt) -> Result<BigInt, &'static str> {
        if n.is_zero() || self.is_zero() {
            return Ok(self.clone());
        }
        if !n.neg {
            if n.bit_len() > 40 || self.bit_len() + n.mag[0] as u64 > MAX_BITS {
                return Err("Maximum BigInt size exceeded");
            }
            let c = n.mag[0] as u64 | ((*n.mag.get(1).unwrap_or(&0) as u64) << 32);
            return Ok(self.shl_bits(c));
        }
        // Right shift by |n|.
        let c = if n.bit_len() > 40 {
            u64::MAX / 2
        } else {
            n.mag[0] as u64 | ((*n.mag.get(1).unwrap_or(&0) as u64) << 32)
        };
        if !self.neg {
            return Ok(BigInt::from_parts(false, shr_mag(&self.mag, c)));
        }
        // floor(-m / 2^c) = -((m - 1) >> c) - 1
        let m1 = sub_mag(&self.mag, &[1]);
        let q = BigInt::from_parts(false, shr_mag(&m1, c));
        Ok(q.add(&BigInt::from_u64(1))?.neg())
    }

    /// Two's-complement limbs of width `n` limbs.
    fn twos(&self, n: usize) -> Vec<u32> {
        let mut v = self.mag.clone();
        v.resize(n, 0);
        if self.neg {
            for x in v.iter_mut() {
                *x = !*x;
            }
            for x in v.iter_mut() {
                let (s, c) = x.overflowing_add(1);
                *x = s;
                if !c {
                    break;
                }
            }
        }
        v
    }
    fn from_twos(mut v: Vec<u32>) -> BigInt {
        let neg = v.last().is_some_and(|t| t >> 31 == 1);
        if neg {
            for x in v.iter_mut() {
                *x = !*x;
            }
            for x in v.iter_mut() {
                let (s, c) = x.overflowing_add(1);
                *x = s;
                if !c {
                    break;
                }
            }
        }
        BigInt::from_parts(neg, v)
    }
    pub fn bitop(&self, o: &BigInt, op: u8) -> BigInt {
        let n = self.mag.len().max(o.mag.len()) + 1;
        let (a, b) = (self.twos(n), o.twos(n));
        let v = a
            .iter()
            .zip(b.iter())
            .map(|(x, y)| match op {
                b'&' => x & y,
                b'|' => x | y,
                _ => x ^ y,
            })
            .collect();
        BigInt::from_twos(v)
    }
    pub fn not(&self) -> BigInt {
        // ~x = -x - 1
        self.neg()
            .add(&BigInt::from_i64(-1))
            .unwrap_or_else(|_| BigInt::zero())
    }

    /// BigInt.asUintN(bits, x): x modulo 2^bits.
    pub fn as_uint_n(&self, bits: u64) -> Result<BigInt, &'static str> {
        if !self.neg && self.bit_len() <= bits {
            return Ok(self.clone());
        }
        if bits == 0 {
            return Ok(BigInt::zero());
        }
        if bits > MAX_BITS {
            return Err("Maximum BigInt size exceeded");
        }
        let limbs = bits.div_ceil(32) as usize;
        let mut low = self.mag.clone();
        low.truncate(limbs);
        if !bits.is_multiple_of(32) && low.len() == limbs {
            low[limbs - 1] &= (1u32 << (bits % 32)) - 1;
        }
        let low = BigInt::from_parts(false, low);
        if self.neg && !low.is_zero() {
            let p = BigInt::from_u64(1).shl_bits(bits);
            return p.sub(&low);
        }
        Ok(low)
    }
    /// BigInt.asIntN(bits, x).
    pub fn as_int_n(&self, bits: u64) -> Result<BigInt, &'static str> {
        if bits == 0 {
            return Ok(BigInt::zero());
        }
        // Values whose two's complement fits in `bits` are unchanged.
        let fits = if self.neg {
            BigInt::from_parts(false, sub_mag(&self.mag, &[1])).bit_len() < bits
        } else {
            self.bit_len() < bits
        };
        if fits {
            return Ok(self.clone());
        }
        let u = self.as_uint_n(bits)?;
        if u.bit_len() == bits {
            u.sub(&BigInt::from_u64(1).shl_bits(bits))
        } else {
            Ok(u)
        }
    }

    pub fn to_u64_wrapping(&self) -> u64 {
        let u = self.as_uint_n(64).unwrap_or_default();
        u.mag.first().copied().unwrap_or(0) as u64 | ((*u.mag.get(1).unwrap_or(&0) as u64) << 32)
    }

    pub fn to_string_radix(&self, radix: u32) -> String {
        if self.is_zero() {
            return "0".into();
        }
        let mut digits = vec![];
        let mut cur = self.mag.clone();
        // Peel several digits per division.
        let mut chunk = radix;
        let mut per = 1;
        while (chunk as u64) * (radix as u64) <= u32::MAX as u64 {
            chunk *= radix;
            per += 1;
        }
        while !cur.is_empty() {
            let (q, mut r) = divrem_small(&cur, chunk);
            cur = q;
            for _ in 0..per {
                digits.push(std::char::from_digit(r % radix, radix).unwrap());
                r /= radix;
                if cur.is_empty() && r == 0 {
                    break;
                }
            }
        }
        while digits.len() > 1 && digits.last() == Some(&'0') {
            digits.pop();
        }
        if self.neg {
            digits.push('-');
        }
        digits.iter().rev().collect()
    }

    /// Parse digits in `radix` (no sign, no prefix, at least one digit).
    pub fn parse_digits(s: &str, radix: u32) -> Option<BigInt> {
        if s.is_empty() {
            return None;
        }
        let mut mag: Vec<u32> = vec![];
        for c in s.chars() {
            let d = c.to_digit(radix)?;
            // mag = mag * radix + d
            let mut carry = d as u64;
            for x in mag.iter_mut() {
                let t = *x as u64 * radix as u64 + carry;
                *x = t as u32;
                carry = t >> 32;
            }
            if carry != 0 {
                mag.push(carry as u32);
            }
            if mag.len() as u64 * 32 > MAX_BITS {
                return None;
            }
        }
        Some(BigInt::from_parts(false, mag))
    }

    /// StringToBigInt (7.1.14) on an already whitespace-trimmed string.
    pub fn parse_string_integer(s: &str) -> Option<BigInt> {
        if s.is_empty() {
            return Some(BigInt::zero());
        }
        let lower = s.get(..2).map(|p| p.to_ascii_lowercase());
        match lower.as_deref() {
            Some("0x") => return BigInt::parse_digits(&s[2..], 16),
            Some("0o") => return BigInt::parse_digits(&s[2..], 8),
            Some("0b") => return BigInt::parse_digits(&s[2..], 2),
            _ => {}
        }
        let (neg, digits) = match s.as_bytes()[0] {
            b'-' => (true, &s[1..]),
            b'+' => (false, &s[1..]),
            _ => (false, s),
        };
        let v = BigInt::parse_digits(digits, 10)?;
        Some(if neg { v.neg() } else { v })
    }

    pub fn cmp_big(&self, o: &BigInt) -> Ordering {
        match (self.neg, o.neg) {
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (false, false) => cmp_mag(&self.mag, &o.mag),
            (true, true) => cmp_mag(&o.mag, &self.mag),
        }
    }

    /// Compare with a Number; None when `f` is NaN.
    pub fn cmp_f64(&self, f: f64) -> Option<Ordering> {
        if f.is_nan() {
            return None;
        }
        if f == f64::INFINITY {
            return Some(Ordering::Less);
        }
        if f == f64::NEG_INFINITY {
            return Some(Ordering::Greater);
        }
        let fl = f.floor();
        let c = self.cmp_big(&BigInt::from_f64(fl));
        if fl == f || c == Ordering::Greater {
            return Some(c);
        }
        // self <= floor(f) < f
        Some(Ordering::Less)
    }
}

#[cfg(test)]
mod tests {
    use super::BigInt as B;
    fn p(s: &str) -> B {
        B::parse_string_integer(s).unwrap()
    }
    #[test]
    fn arithmetic_and_strings() {
        let a = p("123456789012345678901234567890");
        let b = p("-987654321098765432109876543210");
        assert_eq!(
            a.mul(&b).unwrap().to_string_radix(10),
            "-121932631137021795226185032733622923332237463801111263526900"
        );
        let (q, r) = b.divrem(&a).unwrap();
        assert_eq!(q.to_string_radix(10), "-8");
        assert_eq!(r.to_string_radix(10), "-9000000000900000000090");
        assert_eq!(
            a.add(&b).unwrap().to_string_radix(10),
            "-864197532086419753208641975320"
        );
        assert_eq!(p("255").to_string_radix(16), "ff");
        assert_eq!(p("0x1fffffffffffff").to_f64(), 9007199254740991.0);
        // 2^53 + 1 rounds to even.
        assert_eq!(p("9007199254740993").to_f64(), 9007199254740992.0);
        assert_eq!(p("9007199254740995").to_f64(), 9007199254740996.0);
        assert_eq!(
            p("-5").shift_left(&p("-1")).unwrap().to_string_radix(10),
            "-3"
        );
        assert_eq!(p("-5").bitop(&p("3"), b'&').to_string_radix(10), "3");
        assert_eq!(p("-1").as_uint_n(8).unwrap().to_string_radix(10), "255");
        assert_eq!(p("255").as_int_n(8).unwrap().to_string_radix(10), "-1");
        assert_eq!(p("128").as_int_n(8).unwrap().to_string_radix(10), "-128");
        assert_eq!(
            p("2").pow(&p("100")).unwrap().to_string_radix(10),
            "1267650600228229401496703205376"
        );
        let big = p("2").pow(&p("200")).unwrap();
        let (q, r) = big
            .divrem(&p("340282366920938463463374607431768211457"))
            .unwrap();
        assert_eq!(
            q.mul(&p("340282366920938463463374607431768211457"))
                .unwrap()
                .add(&r)
                .unwrap(),
            big
        );
        assert_eq!(
            B::from_f64(-1e20).to_string_radix(10),
            "-100000000000000000000"
        );
        assert_eq!(p("10").cmp_f64(10.5), Some(std::cmp::Ordering::Less));
        assert_eq!(p("11").cmp_f64(10.5), Some(std::cmp::Ordering::Greater));
        assert_eq!(p("-11").cmp_f64(-10.5), Some(std::cmp::Ordering::Less));
    }
}
