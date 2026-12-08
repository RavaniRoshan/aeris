//! Date (ECMA-262 21.4): time value arithmetic, constructor, Date.now/parse/UTC, all
//! prototype getters/setters, string formats (toString, toISOString, toUTCString, ...), and
//! Annex B getYear/setYear/toGMTString.
//!
//! Local time: `Vm::local_tz_offset` (embedder hook, milliseconds east of UTC for a UTC time
//! value). Without a hook local time is UTC; the renderer has no time zone data access, so
//! the browser process must provide it (documented deviation until then).
use crate::builtins_array::rooted;
use crate::vm::*;

const MS_PER_DAY: f64 = 86_400_000.0;

fn arg(a: &[Value], i: usize) -> Value {
    a.get(i).cloned().unwrap_or(Value::Undefined)
}

fn type_error(vm: &mut Vm, m: &str) -> Abrupt {
    vm.error("TypeError", m.into())
}

pub fn day(t: f64) -> f64 {
    (t / MS_PER_DAY).floor()
}
fn time_within_day(t: f64) -> f64 {
    t.rem_euclid(MS_PER_DAY)
}
fn days_in_year(y: f64) -> f64 {
    if y % 4.0 != 0.0 || (y % 100.0 == 0.0 && y % 400.0 != 0.0) {
        365.0
    } else {
        366.0
    }
}
fn day_from_year(y: f64) -> f64 {
    365.0 * (y - 1970.0) + ((y - 1969.0) / 4.0).floor() - ((y - 1901.0) / 100.0).floor()
        + ((y - 1601.0) / 400.0).floor()
}
fn time_from_year(y: f64) -> f64 {
    MS_PER_DAY * day_from_year(y)
}
pub fn year_from_time(t: f64) -> f64 {
    let mut y = (t / (MS_PER_DAY * 365.2425)).floor() + 1970.0;
    while time_from_year(y) > t {
        y -= 1.0;
    }
    while time_from_year(y + 1.0) <= t {
        y += 1.0;
    }
    y
}
fn in_leap_year(t: f64) -> bool {
    days_in_year(year_from_time(t)) == 366.0
}
fn day_within_year(t: f64) -> f64 {
    day(t) - day_from_year(year_from_time(t))
}
const CUM: [f64; 13] = [
    0.0, 31.0, 59.0, 90.0, 120.0, 151.0, 181.0, 212.0, 243.0, 273.0, 304.0, 334.0, 365.0,
];
fn month_start(m: usize, leap: bool) -> f64 {
    CUM[m] + if leap && m >= 2 { 1.0 } else { 0.0 }
}
pub fn month_from_time(t: f64) -> f64 {
    let d = day_within_year(t);
    let leap = in_leap_year(t);
    (0..12)
        .find(|&m| d < month_start(m + 1, leap))
        .unwrap_or(11) as f64
}
pub fn date_from_time(t: f64) -> f64 {
    let m = month_from_time(t) as usize;
    day_within_year(t) - month_start(m, in_leap_year(t)) + 1.0
}
pub fn week_day(t: f64) -> f64 {
    (day(t) + 4.0).rem_euclid(7.0)
}
fn hour_from_time(t: f64) -> f64 {
    (time_within_day(t) / 3_600_000.0).floor()
}
fn min_from_time(t: f64) -> f64 {
    (t / 60_000.0).floor().rem_euclid(60.0)
}
fn sec_from_time(t: f64) -> f64 {
    (t / 1000.0).floor().rem_euclid(60.0)
}
fn ms_from_time(t: f64) -> f64 {
    t.rem_euclid(1000.0)
}

fn to_int(n: f64) -> f64 {
    if n.is_nan() {
        0.0
    } else {
        n.trunc()
    }
}

/// MakeTime (21.4.1.27).
pub fn make_time(h: f64, m: f64, s: f64, ms: f64) -> f64 {
    if !(h.is_finite() && m.is_finite() && s.is_finite() && ms.is_finite()) {
        return f64::NAN;
    }
    to_int(h) * 3_600_000.0 + to_int(m) * 60_000.0 + to_int(s) * 1000.0 + to_int(ms)
}

/// MakeDay (21.4.1.28).
pub fn make_day(year: f64, month: f64, date: f64) -> f64 {
    if !(year.is_finite() && month.is_finite() && date.is_finite()) {
        return f64::NAN;
    }
    let (y, m, dt) = (to_int(year), to_int(month), to_int(date));
    let ym = y + (m / 12.0).floor();
    if ym.abs() > 400_000.0 {
        return f64::NAN;
    }
    let mn = m.rem_euclid(12.0) as usize;
    let leap = days_in_year(ym) == 366.0;
    day_from_year(ym) + month_start(mn, leap) + dt - 1.0
}

/// MakeDate (21.4.1.29).
pub fn make_date(day: f64, time: f64) -> f64 {
    if !(day.is_finite() && time.is_finite()) {
        return f64::NAN;
    }
    let tv = day * MS_PER_DAY + time;
    if !tv.is_finite() {
        return f64::NAN;
    }
    tv
}

/// TimeClip (21.4.1.31).
pub fn time_clip(t: f64) -> f64 {
    if !t.is_finite() || t.abs() > 8.64e15 {
        return f64::NAN;
    }
    to_int(t) + 0.0
}

fn offset(vm: &Vm, t_utc: f64) -> f64 {
    match &vm.local_tz_offset {
        Some(f) if t_utc.is_finite() => f(t_utc),
        _ => 0.0,
    }
}
fn local_time(vm: &Vm, t: f64) -> f64 {
    t + offset(vm, t)
}
/// UTC(t) (21.4.1.26): local time value to UTC.
fn utc(vm: &Vm, t: f64) -> f64 {
    if !t.is_finite() {
        return f64::NAN;
    }
    let guess = offset(vm, t);
    t - offset(vm, t - guess)
}

pub fn now_ms() -> f64 {
    match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_millis() as f64,
        Err(e) => -(e.duration().as_millis() as f64),
    }
}

fn this_tv(vm: &mut Vm, t: &Value, what: &str) -> Result<f64, Abrupt> {
    match t {
        Value::Obj(o) => match &vm.heap.get(*o).kind {
            Kind::Date(v) => Ok(*v),
            _ => Err(type_error(
                vm,
                &format!("Date.prototype.{what} called on incompatible receiver"),
            )),
        },
        _ => Err(type_error(
            vm,
            &format!("Date.prototype.{what} called on incompatible receiver"),
        )),
    }
}

fn set_tv(vm: &mut Vm, t: &Value, v: f64) {
    if let Value::Obj(o) = t {
        vm.heap.get_mut(*o).kind = Kind::Date(v);
    }
}

const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn year_str(y: f64) -> String {
    if y >= 0.0 {
        format!("{:04}", y as i64)
    } else {
        format!("-{:04}", (-y) as i64)
    }
}

fn date_string(t: f64) -> String {
    format!(
        "{} {} {:02} {}",
        DAYS[week_day(t) as usize],
        MONTHS[month_from_time(t) as usize],
        date_from_time(t) as i64,
        year_str(year_from_time(t))
    )
}

fn time_string(t: f64) -> String {
    format!(
        "{:02}:{:02}:{:02} GMT",
        hour_from_time(t) as i64,
        min_from_time(t) as i64,
        sec_from_time(t) as i64
    )
}

fn tz_string(vm: &Vm, tv: f64) -> String {
    let off = offset(vm, tv);
    let sign = if off >= 0.0 { '+' } else { '-' };
    let a = off.abs();
    let h = (a / 3_600_000.0).floor() as i64;
    let m = ((a / 60_000.0).floor() as i64) % 60;
    let name = if off == 0.0 && vm.local_tz_offset.is_none() {
        " (Coordinated Universal Time)"
    } else {
        ""
    };
    format!("{sign}{h:02}{m:02}{name}")
}

/// ToDateString (21.4.4.41.4).
pub fn to_date_string(vm: &Vm, tv: f64) -> String {
    if tv.is_nan() {
        return "Invalid Date".into();
    }
    let t = local_time(vm, tv);
    format!("{} {}{}", date_string(t), time_string(t), tz_string(vm, tv))
}

fn iso_string(tv: f64) -> String {
    let y = year_from_time(tv);
    let ys = if (0.0..=9999.0).contains(&y) {
        format!("{:04}", y as i64)
    } else if y < 0.0 {
        format!("-{:06}", (-y) as i64)
    } else {
        format!("+{:06}", y as i64)
    };
    format!(
        "{ys}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        month_from_time(tv) as i64 + 1,
        date_from_time(tv) as i64,
        hour_from_time(tv) as i64,
        min_from_time(tv) as i64,
        sec_from_time(tv) as i64,
        ms_from_time(tv) as i64
    )
}

fn utc_string(tv: f64) -> String {
    format!(
        "{}, {:02} {} {} {}",
        DAYS[week_day(tv) as usize],
        date_from_time(tv) as i64,
        MONTHS[month_from_time(tv) as usize],
        year_str(year_from_time(tv)),
        time_string(tv)
    )
}

// ---------- parsing ----------

/// Date Time String Format (21.4.1.32) and the formats produced by toString / toUTCString.
pub fn parse_date(vm: &Vm, s: &str) -> f64 {
    let s = s.trim();
    if let Some(v) = parse_iso(vm, s) {
        return v;
    }
    parse_fallback(vm, s).unwrap_or(f64::NAN)
}

fn parse_iso(vm: &Vm, s: &str) -> Option<f64> {
    let b = s.as_bytes();
    let mut i = 0;
    let num = |i: &mut usize, n: usize| -> Option<f64> {
        if *i + n > b.len() || !b[*i..*i + n].iter().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let v = std::str::from_utf8(&b[*i..*i + n])
            .ok()?
            .parse::<f64>()
            .ok()?;
        *i += n;
        Some(v)
    };
    let year = match b.first()? {
        b'+' | b'-' => {
            let neg = b[0] == b'-';
            i = 1;
            let y = num(&mut i, 6)?;
            if neg && y == 0.0 {
                return None;
            }
            if neg {
                -y
            } else {
                y
            }
        }
        _ => num(&mut i, 4)?,
    };
    let (mut month, mut dayv) = (1.0, 1.0);
    if i < b.len() && b[i] == b'-' {
        i += 1;
        month = num(&mut i, 2)?;
        if i < b.len() && b[i] == b'-' {
            i += 1;
            dayv = num(&mut i, 2)?;
        }
    }
    if !(1.0..=12.0).contains(&month) {
        return None;
    }
    let leap = days_in_year(year) == 366.0;
    let dim = month_start(month as usize, leap) - month_start(month as usize - 1, leap);
    if dayv < 1.0 || dayv > dim {
        return None;
    }
    let (mut h, mut mi, mut sec, mut ms) = (0.0, 0.0, 0.0, 0.0);
    let mut has_time = false;
    let mut off: Option<f64> = None;
    if i < b.len() && (b[i] == b'T' || b[i] == b't') {
        has_time = true;
        i += 1;
        h = num(&mut i, 2)?;
        if b.get(i) != Some(&b':') {
            return None;
        }
        i += 1;
        mi = num(&mut i, 2)?;
        if b.get(i) == Some(&b':') {
            i += 1;
            sec = num(&mut i, 2)?;
            if b.get(i) == Some(&b'.') {
                i += 1;
                let start = i;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
                if i == start {
                    return None;
                }
                let frac = &s[start..i.min(start + 3)];
                ms = format!("{frac:0<3}").parse::<f64>().ok()?;
            }
        }
        if h > 24.0 || mi > 59.0 || sec > 59.0 || (h == 24.0 && (mi > 0.0 || sec > 0.0 || ms > 0.0))
        {
            return None;
        }
        match b.get(i) {
            Some(b'Z') | Some(b'z') => {
                off = Some(0.0);
                i += 1;
            }
            Some(&c) if c == b'+' || c == b'-' => {
                i += 1;
                let oh = num(&mut i, 2)?;
                if b.get(i) != Some(&b':') {
                    return None;
                }
                i += 1;
                let om = num(&mut i, 2)?;
                if oh > 23.0 || om > 59.0 {
                    return None;
                }
                let v = (oh * 60.0 + om) * 60_000.0;
                off = Some(if c == b'+' { v } else { -v });
            }
            _ => {}
        }
    }
    if i != b.len() {
        return None;
    }
    let dayn = make_day(year, month - 1.0, dayv);
    let t = make_date(dayn, make_time(h, mi, sec, ms));
    let t = match off {
        Some(o) => t - o,
        None if has_time => utc(vm, t),
        None => t,
    };
    Some(time_clip(t))
}

/// Lenient parser for "Tue Mar 01 2022 10:00:00 GMT+0100 (...)", "Tue, 01 Mar 2022 10:00:00
/// GMT", "Mar 1, 2022", "2022/03/01 10:00" and similar forms browsers accept.
fn parse_fallback(vm: &Vm, s: &str) -> Option<f64> {
    let s = match s.find('(') {
        Some(p) => &s[..p],
        None => s,
    };
    let mut year = None;
    let mut month = None;
    let mut dayv = None;
    let mut time = None;
    let mut off: Option<f64> = None;
    let mut nums: Vec<f64> = vec![];
    for raw in s.split(|c: char| c.is_whitespace() || c == ',') {
        let tok = raw.trim();
        if tok.is_empty() {
            continue;
        }
        let lower = tok.to_ascii_lowercase();
        if let Some(m) = MONTHS
            .iter()
            .position(|m| lower.starts_with(&m.to_ascii_lowercase()))
        {
            month = Some(m as f64);
            continue;
        }
        if DAYS
            .iter()
            .any(|d| lower.starts_with(&d.to_ascii_lowercase()))
        {
            continue;
        }
        if lower == "am" || lower == "pm" {
            if let Some((h, m, sec)) = time {
                let h: f64 = h;
                let h = if lower == "pm" && h < 12.0 {
                    h + 12.0
                } else if lower == "am" && h == 12.0 {
                    0.0
                } else {
                    h
                };
                time = Some((h, m, sec));
            }
            continue;
        }
        if lower.starts_with("gmt") || lower.starts_with("utc") || lower == "z" {
            let rest = &tok[3.min(tok.len())..];
            off = Some(parse_offset(rest).unwrap_or(0.0));
            continue;
        }
        if tok.starts_with('+') || (tok.starts_with('-') && time.is_some()) {
            if let Some(o) = parse_offset(tok) {
                off = Some(o);
                continue;
            }
        }
        if tok.contains(':') {
            let parts: Vec<&str> = tok.split(':').collect();
            let h = parts.first()?.parse::<f64>().ok()?;
            let m = parts
                .get(1)
                .map(|p| p.parse::<f64>())
                .transpose()
                .ok()?
                .unwrap_or(0.0);
            let sec = parts
                .get(2)
                .map(|p| p.parse::<f64>())
                .transpose()
                .ok()?
                .unwrap_or(0.0);
            time = Some((h, m, sec));
            continue;
        }
        if tok.contains('/') || (tok.contains('-') && !tok.starts_with('-')) {
            let parts: Vec<f64> = tok
                .split(['/', '-'])
                .map(|p| p.parse::<f64>())
                .collect::<Result<_, _>>()
                .ok()?;
            match parts.as_slice() {
                [a, b2, c] if *a > 31.0 => {
                    year = Some(*a);
                    month = Some(b2 - 1.0);
                    dayv = Some(*c);
                }
                [a, b2, c] => {
                    month = Some(a - 1.0);
                    dayv = Some(*b2);
                    year = Some(*c);
                }
                _ => return None,
            }
            continue;
        }
        nums.push(tok.parse::<f64>().ok()?);
    }
    for n in nums {
        if dayv.is_none() && n <= 31.0 && month.is_some() {
            dayv = Some(n);
        } else if year.is_none() {
            year = Some(if n < 50.0 {
                n + 2000.0
            } else if n < 100.0 {
                n + 1900.0
            } else {
                n
            });
        } else {
            return None;
        }
    }
    let (year, month, dayv) = (year?, month?, dayv.unwrap_or(1.0));
    // Illegal element values make the string unrecognizable (21.4.3.2).
    if !(0.0..12.0).contains(&month) {
        return None;
    }
    let leap = days_in_year(year) == 366.0;
    let dim = month_start(month as usize + 1, leap) - month_start(month as usize, leap);
    if dayv < 1.0 || dayv > dim {
        return None;
    }
    let (h, m, sec) = time.unwrap_or((0.0, 0.0, 0.0));
    let t = make_date(make_day(year, month, dayv), make_time(h, m, sec, 0.0));
    let t = match off {
        Some(o) => t - o,
        None => utc(vm, t),
    };
    Some(time_clip(t))
}

fn parse_offset(s: &str) -> Option<f64> {
    let (sign, rest) = match s.as_bytes().first()? {
        b'+' => (1.0, &s[1..]),
        b'-' => (-1.0, &s[1..]),
        _ => return None,
    };
    let digits: String = rest.chars().filter(|c| c.is_ascii_digit()).collect();
    let (h, m) = match digits.len() {
        1 | 2 => (digits.parse::<f64>().ok()?, 0.0),
        4 => (
            digits[..2].parse::<f64>().ok()?,
            digits[2..].parse::<f64>().ok()?,
        ),
        _ => return None,
    };
    Some(sign * (h * 60.0 + m) * 60_000.0)
}

// ---------- builtins ----------

fn date_args(vm: &mut Vm, a: &[Value]) -> Result<f64, Abrupt> {
    let mut n = [f64::NAN, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
    for (i, v) in a.iter().take(7).enumerate() {
        n[i] = vm.to_number(v)?;
    }
    let mut y = n[0];
    if y.is_finite() {
        let yi = to_int(y);
        if (0.0..=99.0).contains(&yi) {
            y = 1900.0 + yi;
        }
    }
    Ok(make_date(
        make_day(y, n[1], n[2]),
        make_time(n[3], n[4], n[5], n[6]),
    ))
}

fn date_ctor(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    if !vm.constructing {
        let s = to_date_string(vm, now_ms());
        return Ok(js(&s));
    }
    let tv = match a.len() {
        0 => now_ms(),
        1 => {
            let v = &a[0];
            let tv = match v {
                Value::Obj(o) if matches!(vm.heap.get(*o).kind, Kind::Date(_)) => {
                    match vm.heap.get(*o).kind {
                        Kind::Date(x) => x,
                        _ => unreachable!(),
                    }
                }
                _ => {
                    let p = vm.to_primitive_hint(v, None)?;
                    if let Value::Str(s) = &p {
                        parse_date(vm, &String::from_utf16_lossy(s))
                    } else {
                        vm.to_number(&p)?
                    }
                }
            };
            time_clip(tv)
        }
        _ => {
            let fd = date_args(vm, a)?;
            time_clip(utc(vm, fd))
        }
    };
    let Value::Obj(o) = t else { unreachable!() };
    vm.heap.get_mut(o).kind = Kind::Date(tv);
    Ok(Value::Obj(o))
}

type Getter = fn(f64) -> f64;

fn install_getters(vm: &mut Vm, p: ObjRef) {
    // Natives cannot capture: each getter dispatches on its own name (getter_by_name).
    for n in [
        "getFullYear",
        "getUTCFullYear",
        "getMonth",
        "getUTCMonth",
        "getDate",
        "getUTCDate",
        "getDay",
        "getUTCDay",
        "getHours",
        "getUTCHours",
        "getMinutes",
        "getUTCMinutes",
        "getSeconds",
        "getUTCSeconds",
        "getMilliseconds",
        "getUTCMilliseconds",
    ] {
        vm.define_native(p, n, getter_dispatch, 0);
    }
}

fn getter_by_name(name: &str) -> Option<(Getter, bool)> {
    Some(match name {
        "getFullYear" => (year_from_time as Getter, true),
        "getUTCFullYear" => (year_from_time, false),
        "getMonth" => (month_from_time, true),
        "getUTCMonth" => (month_from_time, false),
        "getDate" => (date_from_time, true),
        "getUTCDate" => (date_from_time, false),
        "getDay" => (week_day, true),
        "getUTCDay" => (week_day, false),
        "getHours" => (hour_from_time, true),
        "getUTCHours" => (hour_from_time, false),
        "getMinutes" => (min_from_time, true),
        "getUTCMinutes" => (min_from_time, false),
        "getSeconds" => (sec_from_time, true),
        "getUTCSeconds" => (sec_from_time, false),
        "getMilliseconds" => (ms_from_time, true),
        "getUTCMilliseconds" => (ms_from_time, false),
        _ => return None,
    })
}

fn getter_dispatch(vm: &mut Vm, t: Value, _a: &[Value]) -> Result<Value, Abrupt> {
    let name = vm.native_name;
    let (f, local) = getter_by_name(name).unwrap();
    let tv = this_tv(vm, &t, name)?;
    if tv.is_nan() {
        return Ok(Value::Num(f64::NAN));
    }
    let t2 = if local { local_time(vm, tv) } else { tv };
    Ok(Value::Num(f(t2)))
}

/// Shared setter algorithm: `fields` selects which components the arguments replace.
/// kind: 0 ms, 1 seconds, 2 minutes, 3 hours, 4 date, 5 month, 6 full year.
fn setter(
    vm: &mut Vm,
    t: Value,
    a: &[Value],
    kind: u8,
    local: bool,
    name: &str,
) -> Result<Value, Abrupt> {
    let tv = this_tv(vm, &t, name)?;
    let mut args = vec![];
    let max_args = match kind {
        0 | 4 => 1,
        1 => 2,
        2 | 5 => 3 - (kind == 5) as usize,
        3 => 4,
        _ => 3,
    };
    for i in 0..a.len().clamp(1, max_args) {
        args.push(vm.to_number(&arg(a, i))?);
    }
    let base = if kind == 6 && tv.is_nan() {
        0.0
    } else {
        if tv.is_nan() {
            return Ok(Value::Num(f64::NAN));
        }
        if local {
            local_time(vm, tv)
        } else {
            tv
        }
    };
    let (mut y, mut mo, mut d) = (
        year_from_time(base),
        month_from_time(base),
        date_from_time(base),
    );
    let (mut h, mut mi, mut s, mut ms) = (
        hour_from_time(base),
        min_from_time(base),
        sec_from_time(base),
        ms_from_time(base),
    );
    let g = |i: usize, cur: f64| args.get(i).copied().unwrap_or(cur);
    match kind {
        0 => ms = g(0, ms),
        1 => {
            s = g(0, s);
            ms = g(1, ms);
        }
        2 => {
            mi = g(0, mi);
            s = g(1, s);
            ms = g(2, ms);
        }
        3 => {
            h = g(0, h);
            mi = g(1, mi);
            s = g(2, s);
            ms = g(3, ms);
        }
        4 => d = g(0, d),
        5 => {
            mo = g(0, mo);
            d = g(1, d);
        }
        _ => {
            y = g(0, y);
            mo = g(1, mo);
            d = g(2, d);
        }
    }
    let nd = make_date(make_day(y, mo, d), make_time(h, mi, s, ms));
    let u = time_clip(if local { utc(vm, nd) } else { nd });
    set_tv(vm, &t, u);
    Ok(Value::Num(u))
}

fn setter_dispatch(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let name = vm.native_name;
    let (kind, local) = match name {
        "setMilliseconds" => (0, true),
        "setUTCMilliseconds" => (0, false),
        "setSeconds" => (1, true),
        "setUTCSeconds" => (1, false),
        "setMinutes" => (2, true),
        "setUTCMinutes" => (2, false),
        "setHours" => (3, true),
        "setUTCHours" => (3, false),
        "setDate" => (4, true),
        "setUTCDate" => (4, false),
        "setMonth" => (5, true),
        "setUTCMonth" => (5, false),
        "setFullYear" => (6, true),
        _ => (6, false),
    };
    setter(vm, t, a, kind, local, name)
}

fn string_method(vm: &mut Vm, t: Value, _a: &[Value]) -> Result<Value, Abrupt> {
    let name = vm.native_name;
    let tv = this_tv(vm, &t, name)?;
    if tv.is_nan() {
        if name == "toISOString" {
            return Err(vm.error("RangeError", "Invalid time value".into()));
        }
        return Ok(js("Invalid Date"));
    }
    let lt = local_time(vm, tv);
    let s = match name {
        "toString" | "toLocaleString" => to_date_string(vm, tv),
        "toDateString" | "toLocaleDateString" => date_string(lt),
        "toTimeString" | "toLocaleTimeString" => {
            format!("{}{}", time_string(lt), tz_string(vm, tv))
        }
        "toISOString" => iso_string(tv),
        _ => utc_string(tv),
    };
    Ok(js(&s))
}

pub fn install(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let p = vm.alloc(Some(op), Kind::Ordinary);
    vm.host_roots.push(p);
    let c = vm.native("Date", date_ctor, 7, true);
    vm.heap
        .get_mut(c)
        .props
        .define(key("prototype"), Value::Obj(p), 0);
    vm.heap
        .get_mut(p)
        .props
        .define(key("constructor"), Value::Obj(c), HIDDEN);
    let g = vm.global;
    vm.heap
        .get_mut(g)
        .props
        .define(key("Date"), Value::Obj(c), HIDDEN);
    vm.define_native(c, "now", |_, _, _| Ok(Value::Num(now_ms())), 0);
    vm.define_native(
        c,
        "parse",
        |vm, _, a| {
            let s = vm.to_string(&arg(a, 0))?;
            Ok(Value::Num(parse_date(vm, &String::from_utf16_lossy(&s))))
        },
        1,
    );
    vm.define_native(
        c,
        "UTC",
        |vm, _, a| {
            let fd = date_args(vm, a)?;
            Ok(Value::Num(time_clip(fd)))
        },
        7,
    );
    install_getters(vm, p);
    for n in [
        "setMilliseconds",
        "setUTCMilliseconds",
        "setSeconds",
        "setUTCSeconds",
        "setMinutes",
        "setUTCMinutes",
        "setHours",
        "setUTCHours",
        "setDate",
        "setUTCDate",
        "setMonth",
        "setUTCMonth",
        "setFullYear",
        "setUTCFullYear",
    ] {
        let arity = match n {
            "setMilliseconds" | "setUTCMilliseconds" | "setDate" | "setUTCDate" => 1,
            "setSeconds" | "setUTCSeconds" | "setMonth" | "setUTCMonth" => 2,
            "setHours" | "setUTCHours" => 4,
            _ => 3,
        };
        vm.define_native(p, n, setter_dispatch, arity);
    }
    for n in [
        "toString",
        "toDateString",
        "toTimeString",
        "toISOString",
        "toUTCString",
        "toLocaleString",
        "toLocaleDateString",
        "toLocaleTimeString",
    ] {
        vm.define_native(p, n, string_method, 0);
    }
    let utcs = vm
        .heap
        .get(p)
        .props
        .get(&key("toUTCString"))
        .cloned()
        .unwrap();
    vm.heap
        .get_mut(p)
        .props
        .define(key("toGMTString"), utcs, HIDDEN);
    vm.define_native(
        p,
        "valueOf",
        |vm, t, _| Ok(Value::Num(this_tv(vm, &t, "valueOf")?)),
        0,
    );
    vm.define_native(
        p,
        "getTime",
        |vm, t, _| Ok(Value::Num(this_tv(vm, &t, "getTime")?)),
        0,
    );
    vm.define_native(
        p,
        "getTimezoneOffset",
        |vm, t, _| {
            let tv = this_tv(vm, &t, "getTimezoneOffset")?;
            if tv.is_nan() {
                return Ok(Value::Num(f64::NAN));
            }
            Ok(Value::Num((tv - local_time(vm, tv)) / 60_000.0))
        },
        0,
    );
    vm.define_native(
        p,
        "setTime",
        |vm, t, a| {
            this_tv(vm, &t, "setTime")?;
            let n = vm.to_number(&arg(a, 0))?;
            let v = time_clip(n);
            set_tv(vm, &t, v);
            Ok(Value::Num(v))
        },
        1,
    );
    vm.define_native(
        p,
        "getYear",
        |vm, t, _| {
            let tv = this_tv(vm, &t, "getYear")?;
            if tv.is_nan() {
                return Ok(Value::Num(f64::NAN));
            }
            Ok(Value::Num(year_from_time(local_time(vm, tv)) - 1900.0))
        },
        0,
    );
    vm.define_native(
        p,
        "setYear",
        |vm, t, a| {
            let tv = this_tv(vm, &t, "setYear")?;
            let y = vm.to_number(&arg(a, 0))?;
            if y.is_nan() {
                set_tv(vm, &t, f64::NAN);
                return Ok(Value::Num(f64::NAN));
            }
            let yi = to_int(y);
            let yyyy = if (0.0..=99.0).contains(&yi) {
                yi + 1900.0
            } else {
                y
            };
            let base = if tv.is_nan() { 0.0 } else { local_time(vm, tv) };
            let d = make_day(yyyy, month_from_time(base), date_from_time(base));
            let u = time_clip(utc(vm, make_date(d, time_within_day(base))));
            set_tv(vm, &t, u);
            Ok(Value::Num(u))
        },
        1,
    );
    vm.define_native(
        p,
        "toJSON",
        |vm, t, _| {
            let o = vm.to_object(&t)?;
            rooted(vm, &[Value::Obj(o)], |vm| {
                let tv = vm.to_primitive_hint(&Value::Obj(o), Some(false))?;
                if let Value::Num(n) = tv {
                    if !n.is_finite() {
                        return Ok(Value::Null);
                    }
                }
                let f = vm.get(&Value::Obj(o), &key("toISOString"))?;
                if !vm.is_callable(&f) {
                    return Err(type_error(vm, "toISOString is not a function"));
                }
                vm.call(&f, Value::Obj(o), &[])
            })
        },
        1,
    );
    let tp = vm.native(
        "[Symbol.toPrimitive]",
        |vm, t, a| {
            if !matches!(t, Value::Obj(_)) {
                return Err(type_error(
                    vm,
                    "Date.prototype[Symbol.toPrimitive] called on non-object",
                ));
            }
            let hint = match arg(a, 0) {
                Value::Str(s) => String::from_utf16_lossy(&s),
                _ => String::new(),
            };
            let order: [&str; 2] = match hint.as_str() {
                "string" | "default" => ["toString", "valueOf"],
                "number" => ["valueOf", "toString"],
                _ => return Err(type_error(vm, "Invalid hint")),
            };
            for m in order {
                let f = vm.get(&t, &key(m))?;
                if vm.is_callable(&f) {
                    let r = vm.call(&f, t.clone(), &[])?;
                    if !matches!(r, Value::Obj(_)) {
                        return Ok(r);
                    }
                }
            }
            Err(type_error(vm, "Cannot convert object to primitive value"))
        },
        1,
        false,
    );
    let k = PKey::Y(vm.wks.to_primitive.clone());
    vm.heap
        .get_mut(p)
        .props
        .define(k, Value::Obj(tp), CONFIGURABLE);
}
