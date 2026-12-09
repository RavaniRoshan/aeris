//! Interpreter, heap and object model.
//!
//! GC: precise, non-moving mark/sweep over a generational-handle arena. Collection runs only at
//! instruction boundaries of the interpreter loop (safe points). Roots: operand stack, frames,
//! intrinsics, the global object and `temp_roots` (native functions must push any object they
//! hold across a call back into JS).
use crate::compiler::{Bin, FuncCode, Op};
use crate::value::number_to_string;
use crate::JsStr;
use std::collections::HashMap;
use std::rc::Rc;

/// ECMAScript String value storage (UTF-16 code units).
pub type Key = Rc<[u16]>;

/// A Symbol value: identity is the allocation.
#[derive(Debug)]
pub struct SymData {
    pub description: Option<Key>,
    /// Registered via Symbol.for (global symbol registry).
    pub registered: bool,
    /// Private Name (class `#x`): never exposed as a value, skipped by reflection.
    pub private: bool,
}
#[derive(Debug, Clone)]
pub struct Sym(pub Rc<SymData>);
impl PartialEq for Sym {
    fn eq(&self, o: &Sym) -> bool {
        Rc::ptr_eq(&self.0, &o.0)
    }
}
impl Eq for Sym {}
impl std::hash::Hash for Sym {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        (Rc::as_ptr(&self.0) as usize).hash(h)
    }
}

/// Property key: a string or a symbol (ECMA-262 6.1.7).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PKey {
    S(Key),
    Y(Sym),
}
impl PKey {
    pub fn as_str(&self) -> Option<&[u16]> {
        match self {
            PKey::S(s) => Some(s),
            PKey::Y(_) => None,
        }
    }
    pub fn is_str(&self, s: &[u16]) -> bool {
        self.as_str() == Some(s)
    }
    /// Value form of the key (string or symbol).
    pub fn to_value(&self) -> Value {
        match self {
            PKey::S(s) => Value::Str(s.clone()),
            PKey::Y(y) => Value::Sym(y.clone()),
        }
    }
    /// Human-readable form for error messages.
    pub fn display(&self) -> String {
        match self {
            PKey::S(s) => rust_string(s),
            PKey::Y(y) => format!(
                "Symbol({})",
                y.0.description
                    .as_deref()
                    .map(rust_string)
                    .unwrap_or_default()
            ),
        }
    }
}
impl From<Key> for PKey {
    fn from(k: Key) -> PKey {
        PKey::S(k)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ObjRef {
    idx: u32,
    gen: u32,
}

#[derive(Debug, Clone)]
pub enum Value {
    Undefined,
    Null,
    Bool(bool),
    Num(f64),
    Str(Key),
    Sym(Sym),
    Obj(ObjRef),
    /// BigInt primitive (6.1.6.2).
    Big(Rc<crate::bigint::BigInt>),
    /// Internal: uninitialized binding (TDZ) or array hole. Never observable by scripts.
    Empty,
}

impl PartialEq for Value {
    fn eq(&self, o: &Value) -> bool {
        strict_equals(self, o)
    }
}

pub fn strict_equals(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Undefined, Value::Undefined) | (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Num(x), Value::Num(y)) => x == y,
        (Value::Str(x), Value::Str(y)) => x == y,
        (Value::Sym(x), Value::Sym(y)) => x == y,
        (Value::Obj(x), Value::Obj(y)) => x == y,
        (Value::Big(x), Value::Big(y)) => x == y,
        _ => false,
    }
}

pub fn js(s: &str) -> Value {
    Value::Str(s.encode_utf16().collect::<Vec<_>>().into())
}
/// Property key from a Rust string.
pub fn key(s: &str) -> PKey {
    PKey::S(jstr(s))
}
/// JS string from a Rust string.
pub fn jstr(s: &str) -> Key {
    s.encode_utf16().collect::<Vec<_>>().into()
}
/// "length" as UTF-16.
pub const LENGTH: &[u16] = &[108, 101, 110, 103, 116, 104];

pub fn rust_string(s: &[u16]) -> String {
    String::from_utf16_lossy(s)
}

pub type NativeFn = fn(&mut Vm, Value, &[Value]) -> Result<Value, Abrupt>;

#[derive(Debug, Clone)]
pub enum Abrupt {
    Throw(Value),
    /// Uncatchable termination (budget or heap limit).
    Terminate(String),
}

pub const ENUMERABLE: u8 = 1;
pub const WRITABLE: u8 = 2;
pub const CONFIGURABLE: u8 = 4;
pub const DEFAULT_FLAGS: u8 = ENUMERABLE | WRITABLE | CONFIGURABLE;
pub const HIDDEN: u8 = WRITABLE | CONFIGURABLE;
/// The property's value is a `Kind::Accessor` pair object.
pub const ACCESSOR: u8 = 8;

/// FxHash (rustc's hasher): fast, non-cryptographic. Property keys are engine-internal;
/// hash flooding by page scripts degrades to slower lookups, not memory unsafety.
#[derive(Default, Clone, Copy)]
pub struct FxHasher(u64);

impl std::hash::Hasher for FxHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut b = [0u8; 8];
            b[..chunk.len()].copy_from_slice(chunk);
            self.add(u64::from_le_bytes(b));
        }
    }
    fn write_u16(&mut self, n: u16) {
        self.add(n as u64);
    }
    fn write_u32(&mut self, n: u32) {
        self.add(n as u64);
    }
    fn write_u64(&mut self, n: u64) {
        self.add(n);
    }
    fn write_usize(&mut self, n: usize) {
        self.add(n as u64);
    }
}

impl FxHasher {
    #[inline]
    fn add(&mut self, w: u64) {
        self.0 = (self.0.rotate_left(5) ^ w).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

pub type FxBuild = std::hash::BuildHasherDefault<FxHasher>;

#[derive(Debug, Default)]
pub struct PropMap {
    entries: Vec<(PKey, Value, u8)>,
    index: Option<HashMap<PKey, usize, FxBuild>>,
}

impl PropMap {
    fn find(&self, k: &PKey) -> Option<usize> {
        match &self.index {
            Some(ix) => ix.get(k).copied(),
            None => self.entries.iter().position(|(e, _, _)| e == k),
        }
    }
    pub fn get(&self, k: &PKey) -> Option<&Value> {
        self.find(k).map(|i| &self.entries[i].1)
    }
        pub fn flags(&self, k: &PKey) -> Option<u8> {
        self.find(k).map(|i| self.entries[i].2)
    }
    /// Index of a property (for in-place access after one lookup).
    pub fn find_index(&self, k: &PKey) -> Option<usize> {
        self.find(k)
    }
    pub fn entry(&self, i: usize) -> (&Value, u8) {
        (&self.entries[i].1, self.entries[i].2)
    }
    pub fn set_value_at(&mut self, i: usize, v: Value) {
        self.entries[i].1 = v;
    }
    /// Define or replace a property including its flags.
    pub fn define(&mut self, k: PKey, v: Value, flags: u8) {
        if let Some(i) = self.find(&k) {
            self.entries[i].1 = v;
            self.entries[i].2 = flags;
            return;
        }
        self.set(k, v, flags);
    }
    pub fn set(&mut self, k: PKey, v: Value, flags: u8) {
        if let Some(i) = self.find(&k) {
            self.entries[i].1 = v;
            return;
        }
        self.entries.push((k.clone(), v, flags));
        if let Some(ix) = &mut self.index {
            ix.insert(k, self.entries.len() - 1);
        } else if self.entries.len() > 8 {
            self.index = Some(
                self.entries
                    .iter()
                    .enumerate()
                    .map(|(i, (k, _, _))| (k.clone(), i))
                    .collect(),
            );
        }
    }
    pub fn remove(&mut self, k: &PKey) -> bool {
        let Some(i) = self.find(k) else { return false };
        self.entries.remove(i);
        if self.index.is_some() {
            self.index = Some(
                self.entries
                    .iter()
                    .enumerate()
                    .map(|(i, (k, _, _))| (k.clone(), i))
                    .collect(),
            );
        }
        true
    }
    pub fn keys(&self) -> impl Iterator<Item = (&PKey, u8)> {
        self.entries.iter().map(|(k, _, f)| (k, *f))
    }
    fn values(&self) -> impl Iterator<Item = &Value> {
        self.entries.iter().map(|(_, v, _)| v)
    }
}

pub struct Closure {
    pub code: Rc<FuncCode>,
    pub env: ObjRef,
    pub this_val: Option<Value>,
    /// [[HomeObject]] for methods (and captured by arrows).
    pub home: Option<ObjRef>,
    /// Class constructors: the instance field initializer ([[Fields]] + private methods).
    pub fields: Option<ObjRef>,
    /// Arrows: new.target captured from the enclosing function.
    pub new_target: Option<Value>,
}

pub enum Kind {
    Ordinary,
    Array(Vec<Value>),
    Closure(Closure),
    Native {
        f: NativeFn,
        ctor: bool,
        name: &'static str,
    },
    Bound {
        target: ObjRef,
        this: Value,
        args: Vec<Value>,
    },
    Env {
        slots: Vec<Value>,
        parent: Option<ObjRef>,
        /// Bindings created at run time by sloppy direct eval (an ordinary object).
        dynamic: Option<ObjRef>,
    },
    Error,
    /// Primitive wrapper object (String/Number/Boolean/Symbol objects).
    Primitive(Value),
    /// Getter/setter pair stored as the value of an ACCESSOR property (never exposed).
    Accessor {
        get: Value,
        set: Value,
    },
    /// Built-in iterator instance: Array Iterator (mode 0 keys, 1 values, 2 entries) or
    /// String Iterator (mode 3). `target` becomes Undefined once exhausted.
    Iter {
        target: Value,
        index: u64,
        mode: u8,
    },
    /// Iterator Record on the operand stack (never exposed to scripts).
    IterRec {
        iter: Value,
        next: Value,
        done: bool,
        /// Value produced by the last for-of step.
        value: Value,
    },
    /// for-in enumeration state (14.7.5.9 EnumerateObjectProperties).
    ForIn {
        obj: Value,
        keys: Vec<Key>,
        pos: usize,
    },
    /// Object pattern source with a rest element: keys already destructured.
    PatSrc {
        src: Value,
        excl: Vec<PKey>,
    },
    /// Arguments exotic object (10.4.4). `map[i]` is the environment slot aliased by index i
    /// (mapped arguments) or None once unmapped / for unmapped arguments objects.
    Arguments {
        env: ObjRef,
        map: Vec<Option<u16>>,
    },
    /// Generator instance (27.5), also the internal state of async functions: suspended
    /// frame while not running. `async_slots` = [promise, resolve, reject] for async functions.
    Generator {
        status: GenStatus,
        saved: Option<Box<GenFrame>>,
        async_slots: Vec<Value>,
        /// AsyncGenerator instance (27.6): `async_slots` is the request queue, five values per
        /// request [mode, value, promise, resolve, reject].
        async_gen: bool,
    },
    /// Built-in function with internal slots (promise resolving functions, etc.).
    NativeClosure {
        f: NativeFn,
        name: &'static str,
        slots: Vec<Value>,
    },
    /// Promise instance (27.2.6).
    Promise(Box<PromiseState>),
    /// RegExp instance (22.2.3.1): [[OriginalSource]], [[OriginalFlags]], [[RegExpMatcher]].
    RegExp(Box<crate::builtins_regexp::RegExpState>),
    /// Map (false) or Set (true) instance.
    Coll(Box<crate::builtins_collections::MapData>, bool),
    /// Map/Set iterator: collection, next entry index, mode (0 keys, 1 values, 2 entries).
    CollIter {
        coll: ObjRef,
        pos: usize,
        mode: u8,
        done: bool,
    },
    /// WeakMap (false) / WeakSet (true): object keys are weak (ephemerons).
    WeakColl(Box<crate::builtins_collections::WeakData>, bool),
    /// ArrayBuffer instance (bytes; None when detached).
    ArrayBuffer(Box<crate::builtins_typed::BufData>),
    /// TypedArray instance (integer-indexed exotic object).
    TypedArray(crate::builtins_typed::TaView),
    /// DataView: buffer, byte offset, byte length (None = length-tracking).
    DataView(ObjRef, usize, Option<usize>),
    /// Date instance: [[DateValue]] (time value, NaN when invalid).
    Date(f64),
    /// WeakRef target (None once collected).
    WeakRef(Option<crate::builtins_collections::WeakTarget>),
    FinReg(Box<crate::builtins_collections::FinRegData>),
    /// %RegExpStringIteratorPrototype% instance (22.2.9).
    RegExpIter {
        rx: Value,
        s: Key,
        global: bool,
        unicode: bool,
        done: bool,
    },
    /// Proxy exotic object (10.5): target/handler are None once revoked; `call`/`ctor` record
    /// whether the target was callable/a constructor at creation.
    Proxy {
        target: Option<ObjRef>,
        handler: Option<ObjRef>,
        call: bool,
        ctor: bool,
    },
    /// Iterator helper / Iterator.from wrapper / Iterator.concat state (builtins_iterator).
    IterHelper(Box<crate::builtins_iterator::HelperState>),
    /// Host (embedder) object, e.g. a DOM wrapper. `slots` are traced by the GC.
    Host {
        tag: u32,
        data: u64,
        slots: Vec<Value>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PromiseStatus {
    Pending,
    Fulfilled,
    Rejected,
}

/// PromiseCapability Record (27.2.1.1).
#[derive(Clone)]
pub struct Capability {
    pub promise: Value,
    pub resolve: Value,
    pub reject: Value,
}

/// PromiseReaction Record (27.2.1.2). `capability` None for Await reactions.
#[derive(Clone)]
pub struct Reaction {
    pub capability: Option<Capability>,
    pub reject: bool,
    pub handler: Value,
}

pub struct PromiseState {
    pub status: PromiseStatus,
    pub result: Value,
    pub fulfill_reactions: Vec<Reaction>,
    pub reject_reactions: Vec<Reaction>,
    pub handled: bool,
}

/// Jobs for the ECMAScript job queue (9.5).
pub enum Job {
    Reaction(Reaction, Value),
    ResolveThenable {
        promise: ObjRef,
        thenable: Value,
        then: Value,
    },
    /// Host callback microtask (HTML queueMicrotask).
    Callback(Value),
    /// FinalizationRegistry cleanup: callback(heldValue).
    Cleanup(Value, Value),
}

/// How a resumed generator / async function stopped.
pub enum Resumed {
    Yield(Value, bool),
    Await(Value),
    Return(Value),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GenStatus {
    /// AsyncGenerator draining-queue state (27.6.2).
    DrainingQueue,
    SuspendedStart,
    SuspendedYield,
    Executing,
    Completed,
}

/// A suspended execution context: the frame and its operand stack segment. Handler stack
/// heights are stored relative to the segment start.
pub struct GenFrame {
    frame: Frame,
    stack: Vec<Value>,
}

pub struct Obj {
    pub proto: Option<ObjRef>,
    pub props: PropMap,
    pub kind: Kind,
    pub extensible: bool,
    /// Array exotic objects: `length` is non-writable.
    pub array_len_ro: bool,
}

struct Slot {
    gen: u32,
    obj: Option<Obj>,
    mark: bool,
}

pub struct Heap {
    slots: Vec<Slot>,
    free: Vec<u32>,
    pub live: usize,
    pub allocated_since_gc: usize,
    pub collections: usize,
    pub peak: usize,
}

impl Heap {
    fn alloc(&mut self, o: Obj) -> ObjRef {
        self.live += 1;
        self.allocated_since_gc += 1;
        self.peak = self.peak.max(self.live);
        if let Some(i) = self.free.pop() {
            let s = &mut self.slots[i as usize];
            s.obj = Some(o);
            ObjRef { idx: i, gen: s.gen }
        } else {
            self.slots.push(Slot {
                gen: 0,
                obj: Some(o),
                mark: false,
            });
            ObjRef {
                idx: (self.slots.len() - 1) as u32,
                gen: 0,
            }
        }
    }
    pub fn get(&self, r: ObjRef) -> &Obj {
        let s = &self.slots[r.idx as usize];
        assert_eq!(
            s.gen, r.gen,
            "stale object reference (GC invariant violated)"
        );
        s.obj
            .as_ref()
            .expect("dangling object reference (GC invariant violated)")
    }
    /// True if `r` still names a live object.
    pub fn is_live(&self, r: ObjRef) -> bool {
        self.slots
            .get(r.idx as usize)
            .is_some_and(|s| s.gen == r.gen && s.obj.is_some())
    }

    pub fn get_mut(&mut self, r: ObjRef) -> &mut Obj {
        let s = &mut self.slots[r.idx as usize];
        assert_eq!(
            s.gen, r.gen,
            "stale object reference (GC invariant violated)"
        );
        s.obj
            .as_mut()
            .expect("dangling object reference (GC invariant violated)")
    }
}

pub struct Intrinsics {
    /// %GeneratorFunction.prototype% and %GeneratorPrototype%.
    pub generator_function_proto: ObjRef,
    pub generator_proto: ObjRef,
    /// %ThrowTypeError% (10.2.4.1).
    pub throw_type_error: ObjRef,
    /// %IteratorPrototype%, %ArrayIteratorPrototype%, %StringIteratorPrototype%.
    pub iterator_proto: ObjRef,
    pub array_iter_proto: ObjRef,
    pub string_iter_proto: ObjRef,
    pub object_proto: ObjRef,
    pub function_proto: ObjRef,
    pub array_proto: ObjRef,
    pub string_proto: ObjRef,
    pub number_proto: ObjRef,
    pub boolean_proto: ObjRef,
    pub error_proto: ObjRef,
    pub type_error_proto: ObjRef,
    pub range_error_proto: ObjRef,
    pub reference_error_proto: ObjRef,
    pub syntax_error_proto: ObjRef,
    pub symbol_proto: ObjRef,
    pub bigint_proto: ObjRef,
}

struct Handler {
    pc: usize,
    stack: usize,
    env: ObjRef,
}

struct Frame {
    code: Rc<FuncCode>,
    pc: usize,
    env: ObjRef,
    this: Value,
    callee: Option<ObjRef>,
    construct: Option<ObjRef>,
    handlers: Vec<Handler>,
    stack_base: usize,
    new_target: Value,
    home: Option<ObjRef>,
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_steps: u64,
    pub max_heap_objects: usize,
    pub max_frames: usize,
    pub max_string_len: usize,
    /// Testing aid: force a full collection every N instructions (GC stress mode).
    pub gc_interval: Option<u64>,
    /// Wall-clock budget for one realm, checked every 65536 instructions.
    pub max_duration: Option<std::time::Duration>,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_steps: 2_000_000_000,
            max_heap_objects: 4_000_000,
            max_frames: 2000,
            max_string_len: 1 << 28,
            gc_interval: None,
            max_duration: None,
        }
    }
}

pub struct Vm {
    pub heap: Heap,
    pub global: ObjRef,
    pub intr: Intrinsics,
    stack: Vec<Value>,
    frames: Vec<Frame>,
    pub temp_roots: Vec<Value>,
    /// Objects kept alive by the embedder (e.g. DOM wrapper cache).
    pub host_roots: Vec<ObjRef>,
    /// Embedder state reachable from host natives (take it out while using it).
    pub host: Option<Box<dyn std::any::Any>>,
    pub limits: Limits,
    steps: u64,
    pub(crate) native_depth: usize,
    gc_threshold: usize,
    pub output: Vec<String>,
    pub rng: u64,
    /// True while a native function is invoked via `new` (read it before any nested call).
    pub constructing: bool,
    /// `name` of the native function currently being invoked (lets one native serve many
    /// accessors). Read it before any nested call.
    pub native_name: &'static str,
    started: std::time::Instant,
    /// Well-known symbols (ECMA-262 6.1.5.1).
    pub wks: WellKnown,
    /// Symbol.for registry (GlobalSymbolRegistry).
    pub sym_registry: HashMap<Key, Sym>,
    /// Error prototypes installed by builtins_core (EvalError, URIError).
    pub extra_error_protos: Vec<(&'static str, ObjRef)>,
    /// Generators currently executing (innermost last).
    gen_stack: Vec<ObjRef>,
    /// Set by Op::Yield / Op::Await for the resumer.
    yield_signal: Option<YieldSignal>,
    /// The ECMAScript job queue (promise jobs).
    pub jobs: std::collections::VecDeque<Job>,
    /// The NativeClosure currently being invoked (read before any nested call).
    pub native_callee: Option<ObjRef>,
    /// Module records (ECMA-262 16.2) and the host's loader.
    pub modules: crate::modules::Registry,
    pub module_host: Option<Box<dyn crate::modules::ModuleHost>>,
    /// Referrer for `import()` from classic scripts.
    pub module_base: String,
    /// %Promise% and %Promise.prototype% once installed.
    pub promise_ctor: Option<ObjRef>,
    pub promise_proto: Option<ObjRef>,
    /// %RegExp.prototype%, %RegExpStringIteratorPrototype% and compiled-pattern cache.
    pub regexp_proto: Option<ObjRef>,
    pub regexp_iter_proto: Option<ObjRef>,
    pub regexp_cache: HashMap<(Vec<u16>, Vec<u16>), Rc<crate::regexp::Program>>,
    pub map_proto: Option<ObjRef>,
    pub set_proto: Option<ObjRef>,
    pub map_iter_proto: Option<ObjRef>,
    pub set_iter_proto: Option<ObjRef>,
    /// [[KeptAlive]] (9.10): WeakRef targets observed during the current job.
    pub kept_alive: Vec<ObjRef>,
    pub array_buffer_proto: Option<ObjRef>,
    /// Prototypes of the concrete TypedArray constructors (builtins_typed::KINDS order).
    pub typed_protos: Vec<ObjRef>,
    /// Local time zone: offset in ms east of UTC for a UTC time value (None = UTC).
    pub local_tz_offset: Option<Box<dyn Fn(f64) -> f64>>,
    /// The realm's global lexical environment (top-level let/const/class): (value, const).
    pub global_lex: HashMap<Key, (Value, bool), FxBuild>,
    /// VarNames of the global environment record (declared by scripts / eval).
    pub global_var_names: std::collections::HashSet<Key, FxBuild>,
    /// %eval% (direct eval is recognized by comparing the callee with it).
    pub eval_fn: Option<ObjRef>,
    /// %AsyncFunction.prototype%.
    pub async_function_proto: Option<ObjRef>,
    /// %AsyncIteratorPrototype%, %AsyncGeneratorPrototype%, %AsyncGeneratorFunction.prototype%,
    /// %AsyncFromSyncIteratorPrototype% (installed by builtins_asyncgen).
    pub async_iterator_proto: Option<ObjRef>,
    pub async_generator_proto: Option<ObjRef>,
    pub async_generator_function_proto: Option<ObjRef>,
    pub async_from_sync_proto: Option<ObjRef>,
    pub iterator_helper_proto: Option<ObjRef>,
    pub wrap_for_valid_iterator_proto: Option<ObjRef>,
    /// NewTarget of the native constructor currently running (Undefined otherwise).
    pub native_new_target: Value,
    /// [[TemplateMap]]: template objects by site identity (the Rc keeps the key alive).
    template_cache: HashMap<usize, (Rc<crate::ast::TemplateSite>, ObjRef)>,
}

#[derive(Clone, Copy)]
enum YieldSignal {
    Yield(bool),
    Await,
}

pub struct WellKnown {
    pub iterator: Sym,
    pub async_iterator: Sym,
    pub has_instance: Sym,
    pub to_primitive: Sym,
    pub to_string_tag: Sym,
    pub species: Sym,
    pub is_concat_spreadable: Sym,
    pub unscopables: Sym,
    pub match_: Sym,
    pub match_all: Sym,
    pub replace: Sym,
    pub search: Sym,
    pub split: Sym,
}

pub fn new_symbol(desc: Option<Key>) -> Sym {
    Sym(Rc::new(SymData {
        description: desc,
        registered: false,
        private: false,
    }))
}

impl WellKnown {
    fn new() -> Self {
        let s = |n: &str| new_symbol(Some(jstr(&format!("Symbol.{n}"))));
        WellKnown {
            iterator: s("iterator"),
            async_iterator: s("asyncIterator"),
            has_instance: s("hasInstance"),
            to_primitive: s("toPrimitive"),
            to_string_tag: s("toStringTag"),
            species: s("species"),
            is_concat_spreadable: s("isConcatSpreadable"),
            unscopables: s("unscopables"),
            match_: s("match"),
            match_all: s("matchAll"),
            replace: s("replace"),
            search: s("search"),
            split: s("split"),
        }
    }
}

macro_rules! throw {
    ($vm:expr, $proto:ident, $($arg:tt)*) => {
        return Err($vm.error(stringify!($proto), format!($($arg)*)))
    };
}
pub(crate) use throw;

impl Vm {
    pub fn new(limits: Limits) -> Vm {
        let mut heap = Heap {
            slots: vec![],
            free: vec![],
            live: 0,
            allocated_since_gc: 0,
            collections: 0,
            peak: 0,
        };
        let mut mk = |proto: Option<ObjRef>, kind: Kind| {
            heap.alloc(Obj {
                proto,
                props: PropMap::default(),
                kind,
                extensible: true,
                array_len_ro: false,
            })
        };
        let object_proto = mk(None, Kind::Ordinary);
        let function_proto = mk(
            Some(object_proto),
            Kind::Native {
                f: |_, _, _| Ok(Value::Undefined),
                ctor: false,
                name: "",
            },
        );
        let array_proto = mk(Some(object_proto), Kind::Array(vec![]));
        let string_proto = mk(Some(object_proto), Kind::Ordinary);
        let number_proto = mk(Some(object_proto), Kind::Ordinary);
        let boolean_proto = mk(Some(object_proto), Kind::Ordinary);
        let symbol_proto = mk(Some(object_proto), Kind::Ordinary);
        let bigint_proto = mk(Some(object_proto), Kind::Ordinary);
        let error_proto = mk(Some(object_proto), Kind::Ordinary);
        let type_error_proto = mk(Some(error_proto), Kind::Ordinary);
        let range_error_proto = mk(Some(error_proto), Kind::Ordinary);
        let reference_error_proto = mk(Some(error_proto), Kind::Ordinary);
        let syntax_error_proto = mk(Some(error_proto), Kind::Ordinary);
        let global = mk(Some(object_proto), Kind::Ordinary);
        let iterator_proto = mk(Some(object_proto), Kind::Ordinary);
        let array_iter_proto = mk(Some(iterator_proto), Kind::Ordinary);
        let string_iter_proto = mk(Some(iterator_proto), Kind::Ordinary);
        let throw_type_error = mk(
            Some(function_proto),
            Kind::Native {
                f: |vm, _, _| {
                    Err(vm.error(
                        "TypeError",
                        "'caller', 'callee', and 'arguments' properties may not be accessed on strict mode functions or the arguments objects for calls to them".into(),
                    ))
                },
                ctor: false,
                name: "",
            },
        );
        let generator_function_proto = mk(Some(function_proto), Kind::Ordinary);
        let generator_proto = mk(Some(iterator_proto), Kind::Ordinary);
        let intr = Intrinsics {
            generator_function_proto,
            generator_proto,
            throw_type_error,
            iterator_proto,
            array_iter_proto,
            string_iter_proto,
            object_proto,
            function_proto,
            array_proto,
            string_proto,
            number_proto,
            boolean_proto,
            symbol_proto,
            bigint_proto,
            error_proto,
            type_error_proto,
            range_error_proto,
            reference_error_proto,
            syntax_error_proto,
        };
        let seed = {
            use std::hash::{BuildHasher, Hasher};
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u64(0x9e37_79b9_7f4a_7c15);
            h.finish() | 1
        };
        let mut vm = Vm {
            heap,
            global,
            intr,
            stack: vec![],
            frames: vec![],
            temp_roots: vec![],
            host_roots: vec![],
            host: None,
            limits,
            steps: 0,
            native_depth: 0,
            gc_threshold: 10_000,
            output: vec![],
            rng: seed,
            constructing: false,
            native_name: "",
            started: std::time::Instant::now(),
            wks: WellKnown::new(),
            sym_registry: HashMap::new(),
            extra_error_protos: vec![],
            gen_stack: vec![],
            yield_signal: None,
            jobs: std::collections::VecDeque::new(),
            native_callee: None,
            modules: Default::default(),
            module_host: None,
            module_base: String::new(),
            promise_ctor: None,
            promise_proto: None,
            regexp_proto: None,
            regexp_iter_proto: None,
            regexp_cache: HashMap::new(),
            map_proto: None,
            set_proto: None,
            map_iter_proto: None,
            set_iter_proto: None,
            kept_alive: vec![],
            local_tz_offset: None,
            array_buffer_proto: None,
            typed_protos: vec![],
            global_lex: HashMap::default(),
            global_var_names: Default::default(),
            eval_fn: None,
            async_function_proto: None,
            async_iterator_proto: None,
            async_generator_proto: None,
            async_generator_function_proto: None,
            async_from_sync_proto: None,
            template_cache: HashMap::new(),
            iterator_helper_proto: None,
            wrap_for_valid_iterator_proto: None,
            native_new_target: Value::Undefined,
        };
        crate::builtins::install(&mut vm);
        crate::builtins_core::install(&mut vm);
        crate::builtins_array::install(&mut vm);
        crate::builtins_gen::install(&mut vm);
        crate::builtins_promise::install(&mut vm);
        crate::modules::install(&mut vm);
        crate::builtins_regexp::install(&mut vm);
        crate::builtins_json::install(&mut vm);
        crate::builtins_collections::install(&mut vm);
        crate::builtins_date::install(&mut vm);
        crate::builtins_asyncgen::install(&mut vm);
        crate::builtins_iterator::install(&mut vm);
        crate::builtins_function::install(&mut vm);
        crate::builtins_typed::install(&mut vm);
        crate::builtins_proxy::install(&mut vm);
        crate::builtins_bigint::install(&mut vm);
        vm
    }

    // ----- allocation helpers -----
    pub fn alloc(&mut self, proto: Option<ObjRef>, kind: Kind) -> ObjRef {
        self.heap.alloc(Obj {
            proto,
            props: PropMap::default(),
            kind,
            extensible: true,
            array_len_ro: false,
        })
    }
    pub fn new_object(&mut self) -> ObjRef {
        let p = self.intr.object_proto;
        self.alloc(Some(p), Kind::Ordinary)
    }
    pub fn new_array(&mut self, items: Vec<Value>) -> ObjRef {
        let p = self.intr.array_proto;
        self.alloc(Some(p), Kind::Array(items))
    }
    pub fn native(&mut self, name: &'static str, f: NativeFn, arity: u32, ctor: bool) -> ObjRef {
        let p = self.intr.function_proto;
        let o = self.alloc(Some(p), Kind::Native { f, ctor, name });
        // Built-in functions define `length` before `name` (ECMA-262 10.3.4 CreateBuiltinFunction).
        self.heap
            .get_mut(o)
            .props
            .set(key("length"), Value::Num(arity as f64), CONFIGURABLE);
        self.heap
            .get_mut(o)
            .props
            .set(key("name"), js(name), CONFIGURABLE);
        o
    }
    pub fn define_native(
        &mut self,
        target: ObjRef,
        name: &'static str,
        f: NativeFn,
        arity: u32,
    ) -> ObjRef {
        let n = self.native(name, f, arity, false);
        self.heap
            .get_mut(target)
            .props
            .set(key(name), Value::Obj(n), HIDDEN);
        n
    }

    pub fn error(&mut self, kind: &str, msg: String) -> Abrupt {
        let proto = match kind {
            "TypeError" => self.intr.type_error_proto,
            "RangeError" => self.intr.range_error_proto,
            "ReferenceError" => self.intr.reference_error_proto,
            "SyntaxError" => self.intr.syntax_error_proto,
            _ => self.intr.error_proto,
        };
        let e = self.alloc(Some(proto), Kind::Error);
        let m: Value = Value::Str(msg.encode_utf16().collect::<Vec<_>>().into());
        self.heap.get_mut(e).props.set(key("message"), m, HIDDEN);
        Abrupt::Throw(Value::Obj(e))
    }

    pub fn make_str(&mut self, s: JsStr) -> Result<Value, Abrupt> {
        if s.len() > self.limits.max_string_len {
            throw!(self, RangeError, "Invalid string length");
        }
        Ok(Value::Str(s.into()))
    }

    /// CreateMappedArgumentsObject / CreateUnmappedArgumentsObject (10.4.4.6-7).
    fn create_arguments(
        &mut self,
        callee: ObjRef,
        env: ObjRef,
        args: &[Value],
        map: Option<&[u16]>,
    ) -> ObjRef {
        let mut m: Vec<Option<u16>> = vec![None; args.len()];
        if let Some(map) = map {
            // Later parameters with the same name win (only the last index maps).
            let mut seen = std::collections::HashSet::new();
            for (i, slot) in map.iter().enumerate().rev() {
                if i < args.len() && seen.insert(*slot) {
                    m[i] = Some(*slot);
                }
            }
        }
        let p = self.intr.object_proto;
        let o = self.alloc(Some(p), Kind::Arguments { env, map: m });
        let iter = self
            .heap
            .get(self.intr.array_proto)
            .props
            .get(&key("values"))
            .cloned()
            .unwrap_or(Value::Undefined);
        let obj = self.heap.get_mut(o);
        for (i, a) in args.iter().enumerate() {
            obj.props.set(key(&i.to_string()), a.clone(), DEFAULT_FLAGS);
        }
        obj.props
            .set(key("length"), Value::Num(args.len() as f64), HIDDEN);
        let it = PKey::Y(self.wks.iterator.clone());
        self.heap.get_mut(o).props.set(it, iter, HIDDEN);
        if map.is_some() {
            self.heap
                .get_mut(o)
                .props
                .set(key("callee"), Value::Obj(callee), HIDDEN);
        } else {
            let tte = self.intr.throw_type_error;
            let pair = self.alloc(
                None,
                Kind::Accessor {
                    get: Value::Obj(tte),
                    set: Value::Obj(tte),
                },
            );
            self.heap
                .get_mut(o)
                .props
                .set(key("callee"), Value::Obj(pair), ACCESSOR);
        }
        o
    }

    // ----- GC -----
    pub fn collect_garbage(&mut self) {
        let mut work: Vec<ObjRef> = vec![self.global];
        let i = &self.intr;
        work.extend([
            i.object_proto,
            i.function_proto,
            i.array_proto,
            i.string_proto,
            i.number_proto,
            i.boolean_proto,
            i.error_proto,
            i.type_error_proto,
            i.range_error_proto,
            i.reference_error_proto,
            i.syntax_error_proto,
            i.symbol_proto,
            i.bigint_proto,
            i.iterator_proto,
            i.generator_function_proto,
            i.generator_proto,
            i.throw_type_error,
            i.array_iter_proto,
            i.string_iter_proto,
        ]);
        let push_val = |v: &Value, w: &mut Vec<ObjRef>| {
            if let Value::Obj(o) = v {
                w.push(*o);
            }
        };
        work.extend(self.host_roots.iter().copied());
        work.extend(self.template_cache.values().map(|(_, o)| *o));
        work.extend(self.gen_stack.iter().copied());
        work.extend(self.kept_alive.iter().copied());
        for (v, _) in self.global_lex.values() {
            push_val(v, &mut work);
        }
        fn push_reaction(r: &Reaction, w: &mut Vec<ObjRef>) {
            for v in [&r.handler].into_iter().chain(
                r.capability
                    .iter()
                    .flat_map(|c| [&c.promise, &c.resolve, &c.reject]),
            ) {
                if let Value::Obj(o) = v {
                    w.push(*o);
                }
            }
        }
        for j in &self.jobs {
            match j {
                Job::Reaction(r, v) => {
                    push_reaction(r, &mut work);
                    push_val(v, &mut work);
                }
                Job::ResolveThenable {
                    promise,
                    thenable,
                    then,
                } => {
                    work.push(*promise);
                    push_val(thenable, &mut work);
                    push_val(then, &mut work);
                }
                Job::Callback(f) => push_val(f, &mut work),
                Job::Cleanup(f, h) => {
                    push_val(f, &mut work);
                    push_val(h, &mut work);
                }
            }
        }
        for v in self.stack.iter().chain(self.temp_roots.iter()) {
            push_val(v, &mut work);
        }
        for f in &self.frames {
            work.push(f.env);
            push_val(&f.this, &mut work);
            push_val(&f.new_target, &mut work);
            work.extend(f.home);
            work.extend(f.callee);
            work.extend(f.construct);
            work.extend(f.handlers.iter().map(|h| h.env));
        }
        // Ephemeron tracing: after the first pass, values of weak entries whose key is not yet
        // marked wait in `pending` and are released when the key gets marked (linear time).
        let mut pending: HashMap<ObjRef, Vec<ObjRef>> = HashMap::new();
        let mut phase2 = false;
        loop {
            while let Some(r) = work.pop() {
                let s = &mut self.heap.slots[r.idx as usize];
                if s.mark || s.gen != r.gen {
                    continue;
                }
                s.mark = true;
                if phase2 {
                    if let Some(vs) = pending.remove(&r) {
                        work.extend(vs);
                    }
                    if let Some(Obj {
                        kind: Kind::WeakColl(d, _),
                        ..
                    }) = &s.obj
                    {
                        let entries: Vec<(ObjRef, ObjRef)> = d
                            .objs
                            .iter()
                            .filter_map(|(k, v)| match v {
                                Value::Obj(vo) => Some((*k, *vo)),
                                _ => None,
                            })
                            .collect();
                        for (k, vo) in entries {
                            let ks = &self.heap.slots[k.idx as usize];
                            if ks.mark && ks.gen == k.gen {
                                work.push(vo);
                            } else {
                                pending.entry(k).or_default().push(vo);
                            }
                        }
                    }
                }
                let s = &self.heap.slots[r.idx as usize];
                let o = s.obj.as_ref().unwrap();
                work.extend(o.proto);
                for v in o.props.values() {
                    push_val(v, &mut work);
                }
                match &o.kind {
                    Kind::Array(items) => items.iter().for_each(|v| push_val(v, &mut work)),
                    Kind::Closure(c) => {
                        work.push(c.env);
                        if let Some(t) = &c.this_val {
                            push_val(t, &mut work);
                        }
                        work.extend(c.home);
                        work.extend(c.fields);
                        if let Some(t) = &c.new_target {
                            push_val(t, &mut work);
                        }
                    }
                    Kind::Bound { target, this, args } => {
                        work.push(*target);
                        push_val(this, &mut work);
                        args.iter().for_each(|v| push_val(v, &mut work));
                    }
                    Kind::Accessor { get, set } => {
                        push_val(get, &mut work);
                        push_val(set, &mut work);
                    }
                    Kind::Host { slots, .. } => slots.iter().for_each(|v| push_val(v, &mut work)),
                    Kind::Iter { target, .. } => push_val(target, &mut work),
                    Kind::IterRec {
                        iter, next, value, ..
                    } => {
                        push_val(iter, &mut work);
                        push_val(next, &mut work);
                        push_val(value, &mut work);
                    }
                    Kind::ForIn { obj, .. } => push_val(obj, &mut work),
                    Kind::IterHelper(h) => h.values().for_each(|v| push_val(v, &mut work)),
                    Kind::Proxy {
                        target, handler, ..
                    } => {
                        work.extend(*target);
                        work.extend(*handler);
                    }
                    Kind::Arguments { env, .. } => work.push(*env),
                    Kind::RegExpIter { rx, .. } => push_val(rx, &mut work),
                    Kind::TypedArray(v) => work.push(v.buffer),
                    Kind::DataView(b, _, _) => work.push(*b),
                    Kind::Coll(d, _) => {
                        for (k, v) in d.entries.iter().flatten() {
                            push_val(k, &mut work);
                            push_val(v, &mut work);
                        }
                    }
                    Kind::CollIter { coll, .. } => work.push(*coll),
                    Kind::WeakColl(d, _) => d.syms.iter().for_each(|(_, v)| push_val(v, &mut work)),
                    Kind::FinReg(d) => {
                        push_val(&d.cleanup, &mut work);
                        d.cells.iter().for_each(|(_, h, _)| push_val(h, &mut work));
                    }
                    Kind::NativeClosure { slots, .. } => {
                        slots.iter().for_each(|v| push_val(v, &mut work))
                    }
                    Kind::Promise(p) => {
                        push_val(&p.result, &mut work);
                        for r in p.fulfill_reactions.iter().chain(p.reject_reactions.iter()) {
                            push_reaction(r, &mut work);
                        }
                    }
                    Kind::Generator {
                        saved: None,
                        async_slots,
                        ..
                    } => async_slots.iter().for_each(|v| push_val(v, &mut work)),
                    Kind::Generator {
                        saved: Some(g),
                        async_slots,
                        ..
                    } => {
                        async_slots.iter().for_each(|v| push_val(v, &mut work));
                        let f = &g.frame;
                        work.push(f.env);
                        push_val(&f.this, &mut work);
                        push_val(&f.new_target, &mut work);
                        work.extend(f.home);
                        work.extend(f.callee);
                        work.extend(f.construct);
                        work.extend(f.handlers.iter().map(|h| h.env));
                        g.stack.iter().for_each(|v| push_val(v, &mut work));
                    }
                    Kind::PatSrc { src, .. } => push_val(src, &mut work),
                    Kind::Env {
                        slots,
                        parent,
                        dynamic,
                    } => {
                        work.extend(*dynamic);
                        slots.iter().for_each(|v| push_val(v, &mut work));
                        work.extend(*parent);
                    }
                    _ => {}
                }
            }
            if phase2 {
                break;
            }
            phase2 = true;
            // Ephemerons: a weak collection's value is live when its key is live.
            for idx in 0..self.heap.slots.len() {
                let s = &self.heap.slots[idx];
                if !s.mark {
                    continue;
                }
                if let Some(Obj {
                    kind: Kind::WeakColl(d, _),
                    ..
                }) = &s.obj
                {
                    for (k, v) in &d.objs {
                        let Value::Obj(vo) = v else { continue };
                        let ks = &self.heap.slots[k.idx as usize];
                        if ks.mark && ks.gen == k.gen {
                            work.push(*vo);
                        } else {
                            pending.entry(*k).or_default().push(*vo);
                        }
                    }
                }
            }
        }
        self.clear_dead_weak_refs();
        let mut live = 0;
        for (i, s) in self.heap.slots.iter_mut().enumerate() {
            if s.obj.is_none() {
                continue;
            }
            if s.mark {
                s.mark = false;
                live += 1;
            } else {
                s.obj = None;
                s.gen = s.gen.wrapping_add(1);
                self.heap.free.push(i as u32);
            }
        }
        self.heap.live = live;
        self.heap.allocated_since_gc = 0;
        self.heap.collections += 1;
        // Grow the threshold with the live set (factor 1x) to bound GC cost.
        self.gc_threshold = (live).max(10_000);
    }

    #[inline(always)]
    fn safepoint(&mut self) -> Result<(), Abrupt> {
        self.steps += 1;
        // Budget and collection checks run every 64 instructions (GC stress mode: every one).
        if self.steps & 0x3f != 0 && self.limits.gc_interval.is_none() {
            return Ok(());
        }
        self.safepoint_slow()
    }

    #[inline(never)]
    fn safepoint_slow(&mut self) -> Result<(), Abrupt> {
        if self.steps > self.limits.max_steps {
            return Err(Abrupt::Terminate("execution budget exhausted".into()));
        }
        if self.steps & 0xffc0 == 0 {
            if let Some(d) = self.limits.max_duration {
                if self.started.elapsed() > d {
                    return Err(Abrupt::Terminate(
                        "execution budget exhausted (time limit)".into(),
                    ));
                }
            }
        }
        let stress = self
            .limits
            .gc_interval
            .is_some_and(|n| self.steps.is_multiple_of(n));
        if stress
            || self.heap.allocated_since_gc > self.gc_threshold
            || self.heap.live > self.limits.max_heap_objects
        {
            self.collect_garbage();
            if self.heap.live > self.limits.max_heap_objects {
                return Err(Abrupt::Terminate("heap limit exceeded".into()));
            }
        }
        Ok(())
    }

    // ----- type conversion (ECMA-262 7.1) -----
    pub fn truthy(&self, v: &Value) -> bool {
        match v {
            Value::Undefined | Value::Null | Value::Empty => false,
            Value::Bool(b) => *b,
            Value::Num(n) => *n != 0.0 && !n.is_nan(),
            Value::Str(s) => !s.is_empty(),
            Value::Big(b) => !b.is_zero(),
            Value::Sym(_) | Value::Obj(_) => true,
        }
    }

    pub fn is_callable(&self, v: &Value) -> bool {
        matches!(v, Value::Obj(o) if matches!(self.heap.get(*o).kind, Kind::Closure(_) | Kind::Native { .. } | Kind::NativeClosure { .. } | Kind::Bound { .. } | Kind::Proxy { call: true, .. }))
    }

    /// ToPrimitive (7.1.1) including @@toPrimitive. `hint_string`: Some(true) string,
    /// Some(false) number, None default.
    pub fn to_primitive_hint(&mut self, v: &Value, hint: Option<bool>) -> Result<Value, Abrupt> {
        let Value::Obj(o) = v else {
            return Ok(v.clone());
        };
        let exotic = self.get(v, &PKey::Y(self.wks.to_primitive.clone()))?;
        if !matches!(exotic, Value::Undefined | Value::Null) {
            if !self.is_callable(&exotic) {
                throw!(self, TypeError, "Symbol.toPrimitive is not a function");
            }
            let h = js(match hint {
                Some(true) => "string",
                Some(false) => "number",
                None => "default",
            });
            let r = self.call(&exotic, v.clone(), &[h])?;
            if matches!(r, Value::Obj(_)) {
                throw!(self, TypeError, "Cannot convert object to primitive value");
            }
            return Ok(r);
        }
        let order = if hint == Some(true) {
            ["toString", "valueOf"]
        } else {
            ["valueOf", "toString"]
        };
        for m in order {
            let f = self.get(v, &key(m))?;
            if self.is_callable(&f) {
                let r = self.call(&f, Value::Obj(*o), &[])?;
                if !matches!(r, Value::Obj(_)) {
                    return Ok(r);
                }
            }
        }
        throw!(self, TypeError, "Cannot convert object to primitive value")
    }

    pub fn to_primitive(&mut self, v: &Value, hint_string: bool) -> Result<Value, Abrupt> {
        self.to_primitive_hint(v, if hint_string { Some(true) } else { None })
    }

    pub fn to_number(&mut self, v: &Value) -> Result<f64, Abrupt> {
        Ok(match v {
            Value::Undefined | Value::Empty => f64::NAN,
            Value::Null => 0.0,
            Value::Bool(b) => *b as u8 as f64,
            Value::Num(n) => *n,
            Value::Str(s) => string_to_number(s),
            Value::Sym(_) => throw!(self, TypeError, "Cannot convert a Symbol value to a number"),
            Value::Big(_) => throw!(self, TypeError, "Cannot convert a BigInt value to a number"),
            Value::Obj(_) => {
                let p = self.to_primitive_hint(v, Some(false))?;
                self.to_number(&p)?
            }
        })
    }

    pub fn to_string(&mut self, v: &Value) -> Result<Key, Abrupt> {
        Ok(match v {
            Value::Undefined | Value::Empty => jstr("undefined"),
            Value::Null => jstr("null"),
            Value::Bool(b) => jstr(if *b { "true" } else { "false" }),
            Value::Num(n) => jstr(&number_to_string(*n)),
            Value::Str(s) => s.clone(),
            Value::Sym(_) => throw!(self, TypeError, "Cannot convert a Symbol value to a string"),
            Value::Big(b) => jstr(&b.to_string_radix(10)),
            Value::Obj(_) => {
                let p = self.to_primitive(v, true)?;
                self.to_string(&p)?
            }
        })
    }

    /// ToObject (7.1.18): primitives become wrapper objects.
    pub fn to_object(&mut self, v: &Value) -> Result<ObjRef, Abrupt> {
        let proto = match v {
            Value::Obj(o) => return Ok(*o),
            Value::Undefined | Value::Null | Value::Empty => throw!(
                self,
                TypeError,
                "Cannot convert undefined or null to object"
            ),
            Value::Str(_) => self.intr.string_proto,
            Value::Num(_) => self.intr.number_proto,
            Value::Bool(_) => self.intr.boolean_proto,
            Value::Sym(_) => self.intr.symbol_proto,
            Value::Big(_) => self.intr.bigint_proto,
        };
        Ok(self.alloc(Some(proto), Kind::Primitive(v.clone())))
    }

    pub fn to_int32(&mut self, v: &Value) -> Result<i32, Abrupt> {
        let n = self.to_number(v)?;
        Ok(to_uint32(n) as i32)
    }

    /// ToPropertyKey (7.1.19).
    pub fn to_key(&mut self, v: &Value) -> Result<PKey, Abrupt> {
        let p = match v {
            Value::Obj(_) => self.to_primitive(v, true)?,
            v => v.clone(),
        };
        match p {
            Value::Sym(s) => Ok(PKey::Y(s)),
            p => Ok(PKey::S(self.to_string(&p)?)),
        }
    }

    pub fn typeof_(&self, v: &Value) -> &'static str {
        match v {
            Value::Undefined | Value::Empty => "undefined",
            Value::Null => "object",
            Value::Bool(_) => "boolean",
            Value::Num(_) => "number",
            Value::Str(_) => "string",
            Value::Sym(_) => "symbol",
            Value::Big(_) => "bigint",
            Value::Obj(_) => {
                if self.is_callable(v) {
                    "function"
                } else {
                    "object"
                }
            }
        }
    }

    // ----- property access -----
    fn proto_of_primitive(&self, v: &Value) -> Option<ObjRef> {
        match v {
            Value::Str(_) => Some(self.intr.string_proto),
            Value::Num(_) => Some(self.intr.number_proto),
            Value::Bool(_) => Some(self.intr.boolean_proto),
            Value::Sym(_) => Some(self.intr.symbol_proto),
            Value::Big(_) => Some(self.intr.bigint_proto),
            _ => None,
        }
    }

    /// Own property value (data value, or the accessor pair object) without invoking getters.
    fn own_get(&self, o: ObjRef, k: &PKey) -> Option<Value> {
        let obj = self.heap.get(o);
        if let Kind::TypedArray(v) = &obj.kind {
            if let Some(n) = crate::builtins_typed::canonical_numeric(k) {
                let i = crate::builtins_typed::valid_index(self, o, n)?;
                return crate::builtins_typed::get_el(self, v, i)
                    .map(|x| crate::builtins_typed::el_to_value(v.kind, x));
            }
        }
        if let PKey::S(s) = k {
            match &obj.kind {
                Kind::Array(items) => {
                    if **s == *LENGTH {
                        return Some(Value::Num(items.len() as f64));
                    }
                    if let Some(i) = array_index(s) {
                        match items.get(i as usize) {
                            Some(Value::Empty) | None => {}
                            Some(v) => return Some(v.clone()),
                        }
                    }
                }
                Kind::Primitive(Value::Str(st)) => {
                    if **s == *LENGTH {
                        return Some(Value::Num(st.len() as f64));
                    }
                    if let Some(i) = array_index(s) {
                        if let Some(u) = st.get(i as usize) {
                            return Some(Value::Str(vec![*u].into()));
                        }
                    }
                }
                Kind::Arguments { .. } => {
                    if let Some(v) = self.mapped_arg(o, k) {
                        return Some(v);
                    }
                }
                _ => {}
            }
        }
        obj.props.get(k).cloned()
    }

    /// Slot aliased by a mapped arguments index (only while the property exists).
    pub(crate) fn mapped_slot(&self, o: ObjRef, k: &PKey) -> Option<(ObjRef, u16)> {
        let obj = self.heap.get(o);
        let (Kind::Arguments { env, map }, PKey::S(s)) = (&obj.kind, k) else {
            return None;
        };
        let i = array_index(s)? as usize;
        let slot = (*map.get(i)?)?;
        obj.props.flags(k)?;
        Some((*env, slot))
    }

    fn mapped_arg(&self, o: ObjRef, k: &PKey) -> Option<Value> {
        let (env, slot) = self.mapped_slot(o, k)?;
        match &self.heap.get(env).kind {
            Kind::Env { slots, .. } => Some(slots[slot as usize].clone()),
            _ => None,
        }
    }

    pub(crate) fn write_mapped(&mut self, env: ObjRef, slot: u16, v: Value) {
        if let Kind::Env { slots, .. } = &mut self.heap.get_mut(env).kind {
            slots[slot as usize] = v;
        }
    }

    pub(crate) fn unmap_arg(&mut self, o: ObjRef, k: &PKey) {
        if let (Kind::Arguments { map, .. }, PKey::S(s)) = (&mut self.heap.get_mut(o).kind, k) {
            if let Some(i) = array_index(s) {
                if let Some(m) = map.get_mut(i as usize) {
                    *m = None;
                }
            }
        }
    }

    pub fn has_own(&self, o: ObjRef, k: &PKey) -> bool {
        self.own_get(o, k).is_some()
    }

    /// Own property flags including virtual array/string-wrapper properties.
    pub fn own_flags(&self, o: ObjRef, k: &PKey) -> Option<u8> {
        let obj = self.heap.get(o);
        if matches!(obj.kind, Kind::TypedArray(_)) {
            if let Some(n) = crate::builtins_typed::canonical_numeric(k) {
                return crate::builtins_typed::valid_index(self, o, n).map(|_| DEFAULT_FLAGS);
            }
        }
        if let PKey::S(s) = k {
            match &obj.kind {
                Kind::Array(_) if **s == *LENGTH => {
                    return Some(if obj.array_len_ro { 0 } else { WRITABLE })
                }
                Kind::Array(items)
                    if array_index(s).is_some_and(|i| {
                        items
                            .get(i as usize)
                            .is_some_and(|v| !matches!(v, Value::Empty))
                    }) =>
                {
                    return Some(DEFAULT_FLAGS)
                }
                Kind::Primitive(Value::Str(_)) if **s == *LENGTH => return Some(0),
                Kind::Primitive(Value::Str(st))
                    if array_index(s).is_some_and(|i| (i as usize) < st.len()) =>
                {
                    return Some(ENUMERABLE)
                }
                _ => {}
            }
        }
        obj.props.flags(k)
    }

    pub fn get(&mut self, v: &Value, k: &PKey) -> Result<Value, Abrupt> {
        let mut cur = match v {
            Value::Obj(o) => Some(*o),
            Value::Str(s) => {
                if let PKey::S(ks) = k {
                    if **ks == *LENGTH {
                        return Ok(Value::Num(s.len() as f64));
                    }
                    if let Some(i) = array_index(ks) {
                        if let Some(u) = s.get(i as usize) {
                            return Ok(Value::Str(vec![*u].into()));
                        }
                    }
                }
                self.proto_of_primitive(v)
            }
            Value::Undefined | Value::Null | Value::Empty => {
                let what = if matches!(v, Value::Null) {
                    "null"
                } else {
                    "undefined"
                };
                throw!(
                    self,
                    TypeError,
                    "Cannot read properties of {what} (reading '{}')",
                    k.display()
                )
            }
            _ => self.proto_of_primitive(v),
        };
        while let Some(o) = cur {
            if self.is_proxy(o) {
                return self.proxy_get(o, k, v);
            }
            // Integer-indexed exotic objects answer numeric keys without the prototype chain.
            if matches!(self.heap.get(o).kind, Kind::TypedArray(_))
                && crate::builtins_typed::canonical_numeric(k).is_some()
            {
                return Ok(self.own_get(o, k).unwrap_or(Value::Undefined));
            }
            if self
                .heap
                .get(o)
                .props
                .flags(k)
                .is_some_and(|f| f & ACCESSOR != 0)
            {
                let getter = self.accessor_part(o, k, true);
                return if matches!(getter, Value::Undefined) {
                    Ok(Value::Undefined)
                } else {
                    self.call(&getter, v.clone(), &[])
                };
            }
            if let Some(val) = self.own_get(o, k) {
                return Ok(val);
            }
            cur = self.heap.get(o).proto;
        }
        Ok(Value::Undefined)
    }

    /// Getter (or setter) of the accessor property `k` on `o`.
    pub fn accessor_part(&self, o: ObjRef, k: &PKey, getter: bool) -> Value {
        match self.heap.get(o).props.get(k) {
            Some(Value::Obj(p)) => match &self.heap.get(*p).kind {
                Kind::Accessor { get, set } => {
                    if getter {
                        get.clone()
                    } else {
                        set.clone()
                    }
                }
                _ => Value::Undefined,
            },
            _ => Value::Undefined,
        }
    }

    /// Define/merge an accessor half on `o` (object literals, defineProperty).
    pub fn define_accessor(&mut self, o: ObjRef, k: PKey, f: Value, getter: bool, flags: u8) {
        let existing = match self.heap.get(o).props.get(&k) {
            Some(Value::Obj(p))
                if self
                    .heap
                    .get(o)
                    .props
                    .flags(&k)
                    .is_some_and(|fl| fl & ACCESSOR != 0) =>
            {
                Some(*p)
            }
            _ => None,
        };
        let pair = existing.unwrap_or_else(|| {
            self.alloc(
                None,
                Kind::Accessor {
                    get: Value::Undefined,
                    set: Value::Undefined,
                },
            )
        });
        if let Kind::Accessor { get, set } = &mut self.heap.get_mut(pair).kind {
            if getter {
                *get = f;
            } else {
                *set = f;
            }
        }
        self.heap
            .get_mut(o)
            .props
            .define(k, Value::Obj(pair), flags | ACCESSOR);
    }

    /// [[Set]] for ordinary objects (sloppy semantics: failures return Ok(false)).
    pub fn set_ret(&mut self, target: &Value, k: PKey, val: Value) -> Result<bool, Abrupt> {
        let o = match target {
            Value::Obj(o) => *o,
            Value::Undefined | Value::Null | Value::Empty => {
                let what = if matches!(target, Value::Null) {
                    "null"
                } else {
                    "undefined"
                };
                throw!(
                    self,
                    TypeError,
                    "Cannot set properties of {what} (setting '{}')",
                    k.display()
                )
            }
            // Primitive receivers: setters on the prototype chain still run.
            _ => {
                let mut cur = self.proto_of_primitive(target);
                while let Some(c) = cur {
                    if self.is_proxy(c) {
                        return self.proxy_set(c, k, val, target);
                    }

                    if let Some(f) = self.heap.get(c).props.flags(&k) {
                        if f & ACCESSOR != 0 {
                            let setter = self.accessor_part(c, &k, false);
                            if !matches!(setter, Value::Undefined) {
                                self.call(&setter, target.clone(), &[val])?;
                                return Ok(true);
                            }
                        }
                        break;
                    }
                    cur = self.heap.get(c).proto;
                }
                return Ok(false);
            }
        };
        if let Kind::TypedArray(v) = self.heap.get(o).kind {
            if let Some(n) = crate::builtins_typed::canonical_numeric(&k) {
                // TypedArraySetElement: convert first, then store if the index is valid.
                let num = crate::builtins_typed::to_el(self, v.kind, &val)?;
                if let Some(i) = crate::builtins_typed::valid_index(self, o, n) {
                    crate::builtins_typed::put_el(self, &v, i, num);
                }
                return Ok(true);
            }
        }
        // Non-writable or accessor properties on the chain.
        let mut cur = Some(o);
        while let Some(c) = cur {
            if self.is_proxy(c) {
                return self.proxy_set(c, k, val, target);
            }

            if let Some(f) = self.own_flags(c, &k) {
                if f & ACCESSOR != 0 {
                    let setter = self.accessor_part(c, &k, false);
                    if !matches!(setter, Value::Undefined) {
                        self.call(&setter, target.clone(), &[val])?;
                        return Ok(true);
                    }
                    return Ok(false);
                }
                if f & WRITABLE == 0 {
                    return Ok(false);
                }
                break;
            }
            cur = self.heap.get(c).proto;
        }
        let max_len = self.limits.max_heap_objects.max(1 << 24);
        let extensible = self.heap.get(o).extensible;
        if let (Kind::Array(items), PKey::S(ks)) = (&self.heap.get(o).kind, &k) {
            if **ks == *LENGTH
                && (!matches!(val, Value::Num(_)) || val_len_shrinks(items.len(), &val))
            {
                let d = crate::props::PropDesc {
                    value: Some(val),
                    ..Default::default()
                };
                return self.define_own_property(o, k, d);
            }
        }
        let len_ro = self.heap.get(o).array_len_ro;
        let in_props = self.heap.get(o).props.flags(&k).is_some();
        let obj = self.heap.get_mut(o);
        if let (Kind::Array(items), PKey::S(ks), false) = (&mut obj.kind, &k, in_props) {
            if **ks == *LENGTH {
                if len_ro {
                    return Ok(false);
                }
                let n = match val {
                    Value::Num(n) if n >= 0.0 && n.fract() == 0.0 && n <= u32::MAX as f64 => {
                        n as usize
                    }
                    _ => throw!(self, RangeError, "Invalid array length"),
                };
                if n > max_len {
                    throw!(
                        self,
                        RangeError,
                        "unsupported: array length {n} exceeds dense array limit"
                    );
                }
                items.resize(n, Value::Empty);
                return Ok(true);
            }
            if let Some(i) = array_index(ks) {
                let i = i as usize;
                if i >= items.len() {
                    if !extensible || len_ro {
                        return Ok(false);
                    }
                    if i >= max_len {
                        throw!(
                            self,
                            RangeError,
                            "unsupported: sparse array index {i} exceeds dense array limit"
                        );
                    }
                    items.resize(i + 1, Value::Empty);
                } else if matches!(items[i], Value::Empty) && !extensible {
                    return Ok(false);
                }
                items[i] = val;
                return Ok(true);
            }
        }
        if obj.props.get(&k).is_none() && !extensible {
            return Ok(false);
        }
        if let Some((env, slot)) = self.mapped_slot(o, &k) {
            self.write_mapped(env, slot, val.clone());
        }
        self.heap.get_mut(o).props.set(k, val, DEFAULT_FLAGS);
        Ok(true)
    }

    pub fn set(&mut self, target: &Value, k: PKey, val: Value) -> Result<(), Abrupt> {
        self.set_ret(target, k, val).map(|_| ())
    }

    /// Strict-mode [[Set]]: failure throws TypeError.
    pub fn set_strict(&mut self, target: &Value, k: PKey, val: Value) -> Result<(), Abrupt> {
        let d = k.display();
        if !self.set_ret(target, k, val)? {
            throw!(
                self,
                TypeError,
                "Cannot assign to read only property '{d}' of object"
            );
        }
        Ok(())
    }

    pub fn delete(&mut self, o: ObjRef, k: &PKey) -> bool {
        if matches!(self.heap.get(o).kind, Kind::TypedArray(_)) {
            if let Some(n) = crate::builtins_typed::canonical_numeric(k) {
                return crate::builtins_typed::valid_index(self, o, n).is_none();
            }
        }
        if self.mapped_slot(o, k).is_some()
            && self
                .heap
                .get(o)
                .props
                .flags(k)
                .is_some_and(|f| f & CONFIGURABLE != 0)
        {
            self.unmap_arg(o, k);
        }
        let obj = self.heap.get_mut(o);
        if let PKey::S(ks) = k {
            match &mut obj.kind {
                Kind::Array(items) => {
                    if **ks == *LENGTH {
                        return false;
                    }
                    if let Some(i) = array_index(ks) {
                        if let Some(slot) = items.get_mut(i as usize) {
                            if !matches!(slot, Value::Empty) {
                                *slot = Value::Empty;
                                return true;
                            }
                        }
                    }
                }
                Kind::Primitive(Value::Str(st))
                    if **ks == *LENGTH
                        || array_index(ks).is_some_and(|i| (i as usize) < st.len()) =>
                {
                    return false;
                }
                _ => {}
            }
        }
        match obj.props.flags(k) {
            Some(f) if f & CONFIGURABLE == 0 => false,
            _ => {
                obj.props.remove(k);
                true
            }
        }
    }

    /// OrdinaryOwnPropertyKeys (10.1.11.1): integer indices ascending, then strings, then symbols.
    pub fn own_property_keys(&self, o: ObjRef) -> Vec<PKey> {
        let obj = self.heap.get(o);
        let mut ints: Vec<(u32, PKey)> = vec![];
        let mut strs = vec![];
        let mut syms = vec![];
        match &obj.kind {
            Kind::TypedArray(v) => {
                let len = crate::builtins_typed::ta_length(self, v).unwrap_or(0);
                for i in 0..len {
                    ints.push((i as u32, PKey::S(jstr(&i.to_string()))));
                }
            }
            Kind::Array(items) => {
                for (i, v) in items.iter().enumerate() {
                    if !matches!(v, Value::Empty) {
                        ints.push((i as u32, PKey::S(jstr(&i.to_string()))));
                    }
                }
                strs.push(key("length"));
            }
            Kind::Primitive(Value::Str(st)) => {
                for i in 0..st.len() {
                    ints.push((i as u32, PKey::S(jstr(&i.to_string()))));
                }
                strs.push(key("length"));
            }
            _ => {}
        }
        for (k, _) in obj.props.keys() {
            match k {
                PKey::S(s) => match array_index(s) {
                    Some(i) => ints.push((i, k.clone())),
                    None => strs.push(k.clone()),
                },
                PKey::Y(_) => syms.push(k.clone()),
            }
        }
        ints.sort_by_key(|(i, _)| *i);
        ints.into_iter()
            .map(|(_, k)| k)
            .chain(strs)
            .chain(syms)
            .collect()
    }

    /// Own enumerable string keys (EnumerableOwnProperties "key").
    pub fn own_keys(&self, o: ObjRef) -> Vec<Key> {
        self.own_property_keys(o)
            .into_iter()
            .filter_map(|k| match &k {
                PKey::S(s) if self.own_flags(o, &k).is_some_and(|f| f & ENUMERABLE != 0) => {
                    Some(s.clone())
                }
                _ => None,
            })
            .collect()
    }

    pub fn instance_of(&mut self, v: &Value, ctor: &Value) -> Result<bool, Abrupt> {
        if !matches!(ctor, Value::Obj(_)) {
            throw!(
                self,
                TypeError,
                "Right-hand side of 'instanceof' is not an object"
            );
        }
        let h = self.get(ctor, &PKey::Y(self.wks.has_instance.clone()))?;
        if !matches!(h, Value::Undefined | Value::Null) {
            let r = self.call(&h, ctor.clone(), std::slice::from_ref(v))?;
            return Ok(self.truthy(&r));
        }
        if !self.is_callable(ctor) {
            throw!(
                self,
                TypeError,
                "Right-hand side of 'instanceof' is not callable"
            );
        }
        self.ordinary_has_instance(ctor, v)
    }

    /// OrdinaryHasInstance (7.3.21).
    pub fn ordinary_has_instance(&mut self, ctor: &Value, v: &Value) -> Result<bool, Abrupt> {
        if !self.is_callable(ctor) {
            return Ok(false);
        }
        if let Value::Obj(c) = ctor {
            if let Kind::Bound { target, .. } = self.heap.get(*c).kind {
                return self.instance_of(v, &Value::Obj(target));
            }
        }
        let Value::Obj(o) = v else { return Ok(false) };
        let proto = self.get(ctor, &key("prototype"))?;
        let Value::Obj(p) = proto else {
            throw!(
                self,
                TypeError,
                "Function has non-object prototype in instanceof check"
            )
        };
        let mut cur = self.x_get_prototype_of(*o)?;
        while let Some(c) = cur {
            if c == p {
                return Ok(true);
            }
            cur = self.x_get_prototype_of(c)?;
        }
        Ok(false)
    }

    // ----- operators -----
    pub fn loose_equals(&mut self, a: &Value, b: &Value) -> Result<bool, Abrupt> {
        use Value::*;
        // IsLooselyEqual (7.2.14), steps in specification order.
        Ok(match (a, b) {
            (Undefined | Null | Empty, Undefined | Null | Empty) => true,
            (Num(_), Num(_))
            | (Str(_), Str(_))
            | (Bool(_), Bool(_))
            | (Sym(_), Sym(_))
            | (Obj(_), Obj(_))
            | (Big(_), Big(_)) => strict_equals(a, b),
            (Undefined | Null | Empty, _) | (_, Undefined | Null | Empty) => false,
            (Num(x), Str(_)) => *x == self.to_number(b)?,
            (Str(_), Num(y)) => self.to_number(a)? == *y,
            (Big(_), Str(_)) | (Str(_), Big(_)) => {
                crate::builtins_bigint::big_loose_eq(a, b).unwrap_or(false)
            }
            (Bool(x), _) => self.loose_equals(&Num(*x as u8 as f64), b)?,
            (_, Bool(y)) => self.loose_equals(a, &Num(*y as u8 as f64))?,
            (Obj(_), _) => {
                let p = self.to_primitive(a, false)?;
                self.loose_equals(&p, b)?
            }
            (_, Obj(_)) => {
                let p = self.to_primitive(b, false)?;
                self.loose_equals(a, &p)?
            }
            (Big(_), Num(_)) | (Num(_), Big(_)) => {
                crate::builtins_bigint::big_loose_eq(a, b).unwrap_or(false)
            }
            _ => false,
        })
    }

    fn compare(&mut self, a: &Value, b: &Value) -> Result<Option<bool>, Abrupt> {
        // IsLessThan(a, b): None means undefined (NaN involved).
        let pa = self.to_primitive_hint(a, Some(false))?;
        let pb = self.to_primitive_hint(b, Some(false))?;
        if let (Value::Str(x), Value::Str(y)) = (&pa, &pb) {
            return Ok(Some(x < y));
        }
        if let Some(r) = crate::builtins_bigint::big_less_than(self, &pa, &pb)? {
            return Ok(r);
        }
        let (x, y) = (self.to_number(&pa)?, self.to_number(&pb)?);
        if x.is_nan() || y.is_nan() {
            return Ok(None);
        }
        Ok(Some(x < y))
    }

    pub fn binary(&mut self, op: Bin, a: &Value, b: &Value) -> Result<Value, Abrupt> {
        Ok(match op {
            Bin::Add => {
                let pa = self.to_primitive(a, false)?;
                let pb = self.to_primitive(b, false)?;
                if matches!(pa, Value::Str(_)) || matches!(pb, Value::Str(_)) {
                    let x = self.to_string(&pa)?;
                    let y = self.to_string(&pb)?;
                    // Check the limit before allocating the result.
                    if x.len() + y.len() > self.limits.max_string_len {
                        throw!(self, RangeError, "Invalid string length");
                    }
                    let mut s = Vec::with_capacity(x.len() + y.len());
                    s.extend_from_slice(&x);
                    s.extend_from_slice(&y);
                    return self.make_str(s);
                }
                self.numeric_op(Bin::Add, &pa, &pb)?
            }
            Bin::Sub
            | Bin::Mul
            | Bin::Div
            | Bin::Mod
            | Bin::Exp
            | Bin::BitAnd
            | Bin::BitOr
            | Bin::BitXor
            | Bin::Shl
            | Bin::Shr
            | Bin::UShr => self.numeric_op(op, a, b)?,
            Bin::Eq => Value::Bool(self.loose_equals(a, b)?),
            Bin::Ne => Value::Bool(!self.loose_equals(a, b)?),
            Bin::StrictEq => Value::Bool(strict_equals(a, b)),
            Bin::StrictNe => Value::Bool(!strict_equals(a, b)),
            Bin::Lt => Value::Bool(self.compare(a, b)? == Some(true)),
            Bin::Gt => Value::Bool(self.compare(b, a)? == Some(true)),
            Bin::Le => Value::Bool(self.compare(b, a)? == Some(false)),
            Bin::Ge => Value::Bool(self.compare(a, b)? == Some(false)),
            Bin::InstanceOf => Value::Bool(self.instance_of(a, b)?),
            Bin::In => {
                let Value::Obj(o) = b else {
                    throw!(
                        self,
                        TypeError,
                        "Cannot use 'in' operator to search for a key in a non-object"
                    )
                };
                let o = *o;
                let k = self.to_key(a)?;
                Value::Bool(self.x_has_property(o, &k)?)
            }
        })
    }

    // ----- calls -----
    pub fn call(&mut self, f: &Value, this: Value, args: &[Value]) -> Result<Value, Abrupt> {
        self.call_inner(f, this, args, None, "function")
    }

    fn call_inner(
        &mut self,
        f: &Value,
        this: Value,
        args: &[Value],
        construct: Option<ObjRef>,
        desc: &str,
    ) -> Result<Value, Abrupt> {
        let Value::Obj(fo) = f else {
            throw!(self, TypeError, "{desc} is not a function")
        };
        let fo = *fo;
        match &self.heap.get(fo).kind {
            Kind::NativeClosure { f: nf, name, .. } => {
                let nf = *nf;
                self.native_name = name;
                self.native_callee = Some(fo);
                self.native_depth += 1;
                if self.native_depth > 200 {
                    self.native_depth -= 1;
                    throw!(self, RangeError, "Maximum call stack size exceeded");
                }
                self.constructing = false;
                let r = nf(self, this, args);
                self.native_depth -= 1;
                r
            }
            Kind::Native { f: nf, name, .. } => {
                let nf = *nf;
                self.native_name = name;
                self.native_depth += 1;
                if self.native_depth > 200 {
                    self.native_depth -= 1;
                    throw!(self, RangeError, "Maximum call stack size exceeded");
                }
                let this = construct.map(Value::Obj).unwrap_or(this);
                self.constructing = construct.is_some();
                let r = nf(self, this, args);
                self.constructing = false;
                self.native_depth -= 1;
                r
            }
            Kind::Bound {
                target,
                this: bt,
                args: ba,
            } => {
                let (t, bt) = (*target, bt.clone());
                let mut all = ba.clone();
                all.extend_from_slice(args);
                self.call_inner(&Value::Obj(t), bt, &all, construct, desc)
            }
            Kind::Proxy { call: true, .. } => self.proxy_call(fo, this, args),
            Kind::Closure(_) => {
                let depth = self.frames.len();
                let nt = construct.map(|_| f.clone()).unwrap_or(Value::Undefined);
                self.push_frame(fo, this, args, construct, nt)?;
                self.native_depth += 1;
                let r = if self.native_depth > 200 {
                    Err(self.error("RangeError", "Maximum call stack size exceeded".into()))
                } else {
                    self.run(depth)
                };
                self.native_depth -= 1;
                r
            }
            _ => throw!(self, TypeError, "{desc} is not a function"),
        }
    }

    /// IsConstructor (7.2.4).
    pub fn is_constructor(&self, f: &Value) -> bool {
        match f {
            Value::Obj(o) => match &self.heap.get(*o).kind {
                Kind::Closure(c) => c.code.constructable,
                Kind::Native { ctor, .. } => *ctor,
                Kind::Bound { target, .. } => self.is_constructor(&Value::Obj(*target)),
                Kind::Proxy { ctor, .. } => *ctor,
                _ => false,
            },
            _ => false,
        }
    }

    pub fn construct(&mut self, f: &Value, args: &[Value], desc: &str) -> Result<Value, Abrupt> {
        self.construct_with(f, args, f.clone(), desc)
    }

    /// GetPrototypeFromConstructor (10.1.14).
    pub fn proto_from_ctor(&mut self, nt: &Value, default: ObjRef) -> Result<ObjRef, Abrupt> {
        Ok(match self.get(nt, &key("prototype"))? {
            Value::Obj(p) => p,
            _ => default,
        })
    }

    /// [[Construct]](args, newTarget) (10.2.2, 10.3.2, 10.4.1.2).
    pub fn construct_with(
        &mut self,
        f: &Value,
        args: &[Value],
        nt: Value,
        desc: &str,
    ) -> Result<Value, Abrupt> {
        if !self.is_constructor(f) {
            throw!(self, TypeError, "{desc} is not a constructor");
        }
        let Value::Obj(fo) = f else { unreachable!() };
        let fo = *fo;
        let base = self.temp_roots.len();
        self.temp_roots.push(f.clone());
        self.temp_roots.push(nt.clone());
        let r = (|| match &self.heap.get(fo).kind {
            Kind::Bound {
                target, args: ba, ..
            } => {
                let target = *target;
                let mut all = ba.clone();
                all.extend_from_slice(args);
                let nt = if nt == *f {
                    Value::Obj(target)
                } else {
                    nt.clone()
                };
                self.construct_with(&Value::Obj(target), &all, nt, desc)
            }
            Kind::Proxy { .. } => self.proxy_construct(fo, args, nt.clone()),
            Kind::Closure(c) => {
                let derived = c.code.derived;
                let (this, obj) = if derived {
                    (Value::Undefined, None)
                } else {
                    let op = self.intr.object_proto;
                    let proto = self.proto_from_ctor(&nt, op)?;
                    let obj = self.alloc(Some(proto), Kind::Ordinary);
                    self.temp_roots.push(Value::Obj(obj));
                    (Value::Obj(obj), Some(obj))
                };
                let depth = self.frames.len();
                self.push_frame(fo, this, args, obj, nt.clone())?;
                self.native_depth += 1;
                let r = if self.native_depth > 200 {
                    Err(self.error("RangeError", "Maximum call stack size exceeded".into()))
                } else {
                    self.run(depth)
                };
                self.native_depth -= 1;
                r
            }
            _ => {
                let op = self.intr.object_proto;
                let default = match self.get(f, &key("prototype"))? {
                    Value::Obj(p) => p,
                    _ => op,
                };
                // Built-ins validate their arguments before OrdinaryCreateFromConstructor, so the
                // newTarget prototype lookup happens after the built-in ran (observable only
                // through a throwing `prototype` getter).
                let obj = self.alloc(Some(default), Kind::Ordinary);
                self.temp_roots.push(Value::Obj(obj));
                let saved_nt = std::mem::replace(&mut self.native_new_target, nt.clone());
                let r = self.call_inner(f, Value::Obj(obj), args, Some(obj), desc);
                self.native_new_target = saved_nt;
                let r = r?;
                let r = match r {
                    Value::Obj(_) => r,
                    _ => Value::Obj(obj),
                };
                if nt != *f {
                    self.temp_roots.push(r.clone());
                    let proto = self.proto_from_ctor(&nt, default)?;
                    if let Value::Obj(ro) = r {
                        self.heap.get_mut(ro).proto = Some(proto);
                    }
                }
                Ok(r)
            }
        })();
        self.temp_roots.truncate(base);
        r
    }

    fn push_frame(
        &mut self,
        fo: ObjRef,
        this: Value,
        args: &[Value],
        construct: Option<ObjRef>,
        new_target: Value,
    ) -> Result<(), Abrupt> {
        if self.frames.len() >= self.limits.max_frames {
            throw!(self, RangeError, "Maximum call stack size exceeded");
        }
        let (code, env, this_val, home, captured_nt) = match &self.heap.get(fo).kind {
            Kind::Closure(c) => (
                c.code.clone(),
                c.env,
                c.this_val.clone(),
                c.home,
                c.new_target.clone(),
            ),
            _ => unreachable!(),
        };
        if code.class_ctor && matches!(new_target, Value::Undefined) {
            let n = code.name.clone();
            throw!(
                self,
                TypeError,
                "Class constructor {n} cannot be invoked without 'new'"
            );
        }
        let new_target = captured_nt.unwrap_or(new_target);
        let mut slots = vec![Value::Undefined; code.nslots];
        for (i, a) in args.iter().take(code.nparams).enumerate() {
            slots[i] = a.clone();
        }
        if let Some(r) = code.rest_slot {
            let rest: Vec<Value> = args.iter().skip(code.nparams).cloned().collect();
            let p = self.intr.array_proto;
            slots[r as usize] = Value::Obj(self.alloc(Some(p), Kind::Array(rest)));
        }
        for s in &code.tdz_slots {
            slots[*s as usize] = Value::Empty;
        }
        if let Some(s) = code.self_slot {
            slots[s] = Value::Obj(fo);
        }
        let env = self.alloc(
            None,
            Kind::Env {
                slots,
                parent: Some(env),
                dynamic: None,
            },
        );
        if let Some(slot) = code.arguments_slot {
            let ao = self.create_arguments(fo, env, args, code.arguments_map.as_deref());
            self.write_mapped(env, slot, Value::Obj(ao));
        }
        let this = match this_val {
            Some(t) => t,
            None if code.strict => this,
            None => match this {
                Value::Undefined | Value::Null => Value::Obj(self.global),
                Value::Obj(o) => Value::Obj(o),
                t => Value::Obj(self.to_object(&t)?),
            },
        };
        let stack_base = self.stack.len();
        self.frames.push(Frame {
            code,
            pc: 0,
            env,
            this,
            callee: Some(fo),
            construct,
            handlers: vec![],
            stack_base,
            new_target,
            home,
        });
        Ok(())
    }

    pub fn run_script(&mut self, code: Rc<FuncCode>) -> Result<Value, Abrupt> {
        let slots = vec![Value::Empty; code.nslots];
        let env = self.alloc(
            None,
            Kind::Env {
                slots,
                parent: None,
                dynamic: None,
            },
        );
        let stack_base = self.stack.len();
        let g = self.global;
        let base = self.frames.len();
        self.frames.push(Frame {
            code,
            pc: 0,
            env,
            this: Value::Obj(g),
            callee: None,
            construct: None,
            handlers: vec![],
            stack_base,
            new_target: Value::Undefined,
            home: None,
        });
        self.run(base)
    }

    fn env_at(&self, mut env: ObjRef, depth: u16) -> ObjRef {
        for _ in 0..depth {
            env = match &self.heap.get(env).kind {
                Kind::Env {
                    parent: Some(p), ..
                } => *p,
                _ => unreachable!("compiler-resolved env depth"),
            };
        }
        env
    }

    fn make_closure(
        &mut self,
        code: Rc<FuncCode>,
        env: ObjRef,
        this: &Value,
        nt: &Value,
        home: Option<ObjRef>,
    ) -> ObjRef {
        let arrow = code.arrow;
        let name = js(&code.name);
        let nparams = code.length as f64;
        let generator = code.generator;
        let constructable = code.constructable;
        let async_gen = generator && code.is_async;
        let fp = if async_gen {
            self.async_generator_function_proto
                .unwrap_or(self.intr.function_proto)
        } else if generator {
            self.intr.generator_function_proto
        } else if code.is_async {
            self.async_function_proto
                .unwrap_or(self.intr.function_proto)
        } else {
            self.intr.function_proto
        };
        let f = self.alloc(
            Some(fp),
            Kind::Closure(Closure {
                code,
                env,
                this_val: if arrow { Some(this.clone()) } else { None },
                home: if arrow { home } else { None },
                fields: None,
                new_target: if arrow { Some(nt.clone()) } else { None },
            }),
        );
        self.heap
            .get_mut(f)
            .props
            .set(key("name"), name, CONFIGURABLE);
        self.heap
            .get_mut(f)
            .props
            .set(key("length"), Value::Num(nparams), CONFIGURABLE);
        if generator {
            let gp = if async_gen {
                self.async_generator_proto.unwrap_or(self.intr.object_proto)
            } else {
                self.intr.generator_proto
            };
            let p = self.alloc(Some(gp), Kind::Ordinary);
            self.heap
                .get_mut(f)
                .props
                .set(key("prototype"), Value::Obj(p), WRITABLE);
        } else if constructable {
            let p = self.new_object();
            self.heap
                .get_mut(p)
                .props
                .set(key("constructor"), Value::Obj(f), HIDDEN);
            self.heap
                .get_mut(f)
                .props
                .set(key("prototype"), Value::Obj(p), WRITABLE);
        }
        f
    }

    /// Detach the current frame (and its operand stack segment) for later resumption.
    fn suspend_frame(&mut self) -> GenFrame {
        let mut frame = self.frames.pop().unwrap();
        let stack: Vec<Value> = self.stack.drain(frame.stack_base..).collect();
        for h in &mut frame.handlers {
            h.stack -= frame.stack_base;
        }
        frame.stack_base = 0;
        GenFrame { frame, stack }
    }

    /// GeneratorResume / GeneratorResumeAbrupt (27.5.3.3-4). mode: 0 next, 1 throw, 2 return.
    pub fn generator_resume(&mut self, g: ObjRef, v: Value, mode: u8) -> Result<Value, Abrupt> {
        match self.resume_frame(g, v, mode)? {
            Resumed::Yield(v, true) => Ok(v),
            Resumed::Yield(v, false) => Ok(crate::builtins_array::iter_result(self, v, false)),
            Resumed::Return(v) => Ok(crate::builtins_array::iter_result(self, v, true)),
            Resumed::Await(_) => throw!(self, TypeError, "unsupported: await inside a generator"),
        }
    }

    /// Resume a suspended frame; reports how it stopped.
    pub fn resume_frame(&mut self, g: ObjRef, v: Value, mode: u8) -> Result<Resumed, Abrupt> {
        let status = match &self.heap.get(g).kind {
            Kind::Generator { status, .. } => *status,
            _ => throw!(self, TypeError, "not a generator object"),
        };
        let set_status = |vm: &mut Vm, s: GenStatus| {
            if let Kind::Generator { status, saved, .. } = &mut vm.heap.get_mut(g).kind {
                *status = s;
                if s == GenStatus::Completed {
                    *saved = None;
                }
            }
        };
        match status {
            GenStatus::Executing => throw!(self, TypeError, "Generator is already running"),
            GenStatus::Completed => {
                return match mode {
                    1 => Err(Abrupt::Throw(v)),
                    2 => Ok(Resumed::Return(v)),
                    _ => Ok(Resumed::Return(Value::Undefined)),
                }
            }
            GenStatus::SuspendedStart if mode != 0 => {
                set_status(self, GenStatus::Completed);
                return if mode == 1 {
                    Err(Abrupt::Throw(v))
                } else {
                    Ok(Resumed::Return(v))
                };
            }
            _ => {}
        }
        let saved = match &mut self.heap.get_mut(g).kind {
            Kind::Generator { saved, status, .. } => {
                *status = GenStatus::Executing;
                saved.take().expect("suspended generator has a frame")
            }
            _ => unreachable!(),
        };
        if self.frames.len() >= self.limits.max_frames || self.native_depth > 200 {
            if let Kind::Generator {
                saved: s, status, ..
            } = &mut self.heap.get_mut(g).kind
            {
                *s = Some(saved);
                *status = GenStatus::SuspendedYield;
            }
            throw!(self, RangeError, "Maximum call stack size exceeded");
        }
        let GenFrame { mut frame, stack } = *saved;
        let base = self.frames.len();
        let sb = self.stack.len();
        frame.stack_base = sb;
        for h in &mut frame.handlers {
            h.stack += sb;
        }
        self.stack.extend(stack);
        self.stack.push(v);
        self.stack.push(Value::Num(mode as f64));
        self.frames.push(frame);
        self.gen_stack.push(g);
        self.native_depth += 1;
        let r = self.run(base);
        self.native_depth -= 1;
        self.gen_stack.pop();
        match r {
            Ok(v) => match self.yield_signal.take() {
                Some(YieldSignal::Yield(raw)) => {
                    set_status(self, GenStatus::SuspendedYield);
                    Ok(Resumed::Yield(v, raw))
                }
                Some(YieldSignal::Await) => {
                    set_status(self, GenStatus::SuspendedYield);
                    Ok(Resumed::Await(v))
                }
                None => {
                    set_status(self, GenStatus::Completed);
                    Ok(Resumed::Return(v))
                }
            },
            Err(e) => {
                self.yield_signal = None;
                set_status(self, GenStatus::Completed);
                Err(e)
            }
        }
    }

    fn pop(&mut self) -> Value {
        self.stack
            .pop()
            .expect("operand stack underflow (compiler bug)")
    }

    /// Execute until the frame count drops to `base` (returning that frame's value).
    fn run(&mut self, base: usize) -> Result<Value, Abrupt> {
        loop {
            match self.step() {
                Ok(Some(v)) => {
                    if self.frames.len() == base {
                        return Ok(v);
                    }
                    self.stack.push(v);
                }
                Ok(None) => {}
                Err(Abrupt::Throw(exc)) => {
                    // Find a handler in frames above `base`.
                    loop {
                        if self.frames.len() <= base {
                            return Err(Abrupt::Throw(exc));
                        }
                        let f = self.frames.last_mut().unwrap();
                        if let Some(h) = f.handlers.pop() {
                            f.pc = h.pc;
                            f.env = h.env;
                            self.stack.truncate(h.stack);
                            self.stack.push(exc);
                            break;
                        }
                        let f = self.frames.pop().unwrap();
                        self.stack.truncate(f.stack_base);
                    }
                }
                Err(t @ Abrupt::Terminate(_)) => {
                    while self.frames.len() > base {
                        let f = self.frames.pop().unwrap();
                        self.stack.truncate(f.stack_base);
                    }
                    return Err(t);
                }
            }
        }
    }

    /// Execute one instruction. Returns Some(value) when a frame returns.
    fn step(&mut self) -> Result<Option<Value>, Abrupt> {
        // Dispatch loop: returns only when a frame returns/suspends or on an abrupt
        // completion (one call per run of instructions keeps per-op overhead low).
        loop {
            self.safepoint()?;
            let fi = self.frames.len() - 1;
            let pc = self.frames[fi].pc;
            let op = self.frames[fi].code.code.ops[pc];
            self.frames[fi].pc += 1;
            macro_rules! frame {
                () => {
                    self.frames[fi]
                };
            }
            match op {
                Op::Const(k) => {
                    let c = &frame!().code.code;
                    let v = if k & 0x8000_0000 != 0 {
                        Value::Num(c.nums[(k & 0x7fff_ffff) as usize])
                    } else {
                        Value::Str(c.consts[k as usize].clone())
                    };
                    self.stack.push(v);
                }
                Op::Undef => self.stack.push(Value::Undefined),
                Op::Null => self.stack.push(Value::Null),
                Op::Bool(b) => self.stack.push(Value::Bool(b)),
                Op::Hole => self.stack.push(Value::Empty),
                Op::Pop => {
                    self.pop();
                }
                Op::Dup => {
                    let v = self.stack.last().unwrap().clone();
                    self.stack.push(v);
                }
                Op::Dup2 => {
                    let n = self.stack.len();
                    let (a, b) = (self.stack[n - 2].clone(), self.stack[n - 1].clone());
                    self.stack.push(a);
                    self.stack.push(b);
                }
                Op::Swap => {
                    let n = self.stack.len();
                    self.stack.swap(n - 1, n - 2);
                }
                Op::Rot3 => {
                    let v = self.pop();
                    let n = self.stack.len();
                    self.stack.insert(n - 2, v);
                }
                Op::Rot4 => {
                    let v = self.pop();
                    let n = self.stack.len();
                    self.stack.insert(n - 3, v);
                }
                Op::GetEnv(d, s) => {
                    let e = self.env_at(frame!().env, d);
                    let Kind::Env { slots, .. } = &self.heap.get(e).kind else {
                        unreachable!()
                    };
                    let v = slots[s as usize].clone();
                    if matches!(v, Value::Empty) {
                        let name = self.slot_name(d, s);
                        throw!(
                            self,
                            ReferenceError,
                            "Cannot access '{name}' before initialization"
                        );
                    }
                    self.stack.push(v);
                }
                Op::SetEnv(d, s) | Op::InitEnv(d, s) => {
                    let init = matches!(op, Op::InitEnv(..));
                    let v = if init {
                        self.pop()
                    } else {
                        self.stack.last().unwrap().clone()
                    };
                    let e = self.env_at(frame!().env, d);
                    let empty = matches!(&self.heap.get(e).kind, Kind::Env { slots, .. } if matches!(slots[s as usize], Value::Empty));
                    if !init && empty {
                        let name = self.slot_name(d, s);
                        throw!(
                            self,
                            ReferenceError,
                            "Cannot access '{name}' before initialization"
                        );
                    }
                    let Kind::Env { slots, .. } = &mut self.heap.get_mut(e).kind else {
                        unreachable!()
                    };
                    slots[s as usize] = v;
                }
                Op::GetGlobal(k) => {
                    let kk = frame!().code.code.consts[k as usize].clone();
                    if let Some((v, _)) = self.global_lex.get(&kk) {
                        if matches!(v, Value::Empty) {
                            throw!(
                                self,
                                ReferenceError,
                                "Cannot access '{}' before initialization",
                                rust_string(&kk)
                            );
                        }
                        let v = v.clone();
                        self.stack.push(v);
                        continue;
                    }
                                        let name = PKey::S(kk);
                    let g = self.global;
                    // Fast path: own data property of the (ordinary) global object.
                    let gp = &self.heap.get(g).props;
                    if let Some(i) = gp.find_index(&name) {
                        let (v, f) = gp.entry(i);
                        if f & ACCESSOR == 0 {
                            let v = v.clone();
                            self.stack.push(v);
                            continue;
                        }
                    }
                    if !self.x_has_property(g, &name)? {
                        throw!(self, ReferenceError, "{} is not defined", name.display());
                    }
                    let g = Value::Obj(self.global);
                    let v = self.get(&g, &name)?;
                    self.stack.push(v);
                }
                Op::TypeofGlobal(k) => {
                    let kk = frame!().code.code.consts[k as usize].clone();
                    if let Some((v, _)) = self.global_lex.get(&kk) {
                        if matches!(v, Value::Empty) {
                            throw!(
                                self,
                                ReferenceError,
                                "Cannot access '{}' before initialization",
                                rust_string(&kk)
                            );
                        }
                        let t = self.typeof_(&v.clone());
                        self.stack.push(js(t));
                        continue;
                    }
                    let name = PKey::S(kk);
                    let g = Value::Obj(self.global);
                    let v = self.get(&g, &name)?;
                    let t = self.typeof_(&v);
                    self.stack.push(js(t));
                }
                Op::SetGlobal(k) => {
                    let kk = frame!().code.code.consts[k as usize].clone();
                    let v = self.stack.last().unwrap().clone();
                    if let Some((cur, is_const)) = self.global_lex.get_mut(&kk) {
                        if matches!(cur, Value::Empty) {
                            throw!(
                                self,
                                ReferenceError,
                                "Cannot access '{}' before initialization",
                                rust_string(&kk)
                            );
                        }
                        if *is_const {
                            throw!(
                                self,
                                TypeError,
                                "Assignment to constant variable '{}'",
                                rust_string(&kk)
                            );
                        }
                        *cur = v;
                        continue;
                    }
                                        let name = PKey::S(kk);
                    // Fast path: writable own data property of the global object.
                    let gref = self.global;
                    if let Some(i) = self.heap.get(gref).props.find_index(&name) {
                        let (_, f) = self.heap.get(gref).props.entry(i);
                        if f & ACCESSOR == 0 && f & WRITABLE != 0 {
                            self.heap.get_mut(gref).props.set_value_at(i, v);
                            continue;
                        }
                    }
                    if frame!().code.strict && !self.x_has(&Value::Obj(self.global), &name)? {
                        throw!(self, ReferenceError, "{} is not defined", name.display());
                    }
                    let g = Value::Obj(self.global);
                    if frame!().code.strict {
                        self.set_strict(&g, name, v)?;
                    } else {
                        self.set(&g, name, v)?;
                    }
                }
                Op::CallEval(argc, desc, idx) => {
                    let n = self.stack.len();
                    let f = self.stack[n - argc as usize - 2].clone();
                    let is_eval = matches!(&f, Value::Obj(o) if Some(*o) == self.eval_fn);
                    if !is_eval {
                        // An ordinary call of whatever `eval` is bound to.
                        let args: Vec<Value> = self.stack.drain(n - argc as usize..).collect();
                        let this = self.pop();
                        let f = self.pop();
                        let desc = rust_string(&frame!().code.code.consts[desc as usize]);
                        let base = self.temp_roots.len();
                        self.temp_roots.extend(args.iter().cloned());
                        self.temp_roots.push(f.clone());
                        let r = self.call_inner(&f, this, &args, None, &desc);
                        self.temp_roots.truncate(base);
                        self.stack.push(r?);
                        continue;
                    }
                    let x = if argc > 0 {
                        self.stack[n - argc as usize].clone()
                    } else {
                        Value::Undefined
                    };
                    self.stack.truncate(n - argc as usize - 2);
                    let Value::Str(src) = x else {
                        self.stack.push(x);
                        continue;
                    };
                    let cap = frame!().code.code.eval_scopes[idx as usize].clone();
                    let r = self.direct_eval(&src, &cap)?;
                    self.stack.push(r);
                }
                Op::DynGet(k) | Op::DynTypeof(k) => {
                    let kk = frame!().code.code.consts[k as usize].clone();
                    let env = frame!().env;
                    let v = match self.dyn_holder(env, &kk) {
                        Some(o) => Some(self.get(&Value::Obj(o), &PKey::S(kk.clone()))?),
                        None => None,
                    };
                    let typeof_ = matches!(op, Op::DynTypeof(_));
                    let v = match v {
                        Some(v) => v,
                        None => match self.global_lex.get(&kk) {
                            Some((Value::Empty, _)) => {
                                throw!(
                                    self,
                                    ReferenceError,
                                    "Cannot access '{}' before initialization",
                                    rust_string(&kk)
                                )
                            }
                            Some((v, _)) => v.clone(),
                            None => {
                                let g = Value::Obj(self.global);
                                let name = PKey::S(kk.clone());
                                if !self.x_has(&g, &name)? {
                                    if typeof_ {
                                        self.stack.push(js("undefined"));
                                        continue;
                                    }
                                    throw!(
                                        self,
                                        ReferenceError,
                                        "{} is not defined",
                                        rust_string(&kk)
                                    );
                                }
                                self.get(&g, &name)?
                            }
                        },
                    };
                    if typeof_ {
                        let t = self.typeof_(&v);
                        self.stack.push(js(t));
                    } else {
                        self.stack.push(v);
                    }
                }
                Op::DynSet(k) => {
                    let kk = frame!().code.code.consts[k as usize].clone();
                    let env = frame!().env;
                    let v = self.stack.last().unwrap().clone();
                    let strict = frame!().code.strict;
                    if let Some(o) = self.dyn_holder(env, &kk) {
                        self.set(&Value::Obj(o), PKey::S(kk), v)?;
                        continue;
                    }
                    if let Some((cur, is_const)) = self.global_lex.get_mut(&kk) {
                        if matches!(cur, Value::Empty) {
                            throw!(
                                self,
                                ReferenceError,
                                "Cannot access '{}' before initialization",
                                rust_string(&kk)
                            );
                        }
                        if *is_const {
                            throw!(
                                self,
                                TypeError,
                                "Assignment to constant variable '{}'",
                                rust_string(&kk)
                            );
                        }
                        *cur = v;
                        continue;
                    }
                    let g = Value::Obj(self.global);
                    let name = PKey::S(kk);
                    if strict {
                        if !self.x_has(&g, &name)? {
                            throw!(self, ReferenceError, "{} is not defined", name.display());
                        }
                        self.set_strict(&g, name, v)?;
                    } else {
                        self.set(&g, name, v)?;
                    }
                }
                Op::DeclareDynVar(k, depth) => {
                    let kk = frame!().code.code.consts[k as usize].clone();
                    let env = self.env_at(frame!().env, depth);
                    let existing = match &self.heap.get(env).kind {
                        Kind::Env { dynamic, .. } => *dynamic,
                        _ => None,
                    };
                    let holder = match existing {
                        Some(h) => h,
                        None => {
                            let h = self.alloc(None, Kind::Ordinary);
                            if let Kind::Env { dynamic, .. } = &mut self.heap.get_mut(env).kind {
                                *dynamic = Some(h);
                            }
                            h
                        }
                    };
                    let pk = PKey::S(kk);
                    if self.heap.get(holder).props.flags(&pk).is_none() {
                        self.heap
                            .get_mut(holder)
                            .props
                            .set(pk, Value::Undefined, DEFAULT_FLAGS);
                    }
                }
                Op::GlobalDeclare(i) => {
                    let code = frame!().code.clone();
                    self.global_declaration_instantiation(&code.code.global_decls[i as usize])?;
                }
                Op::InitGlobalLex(k) => {
                    let kk = frame!().code.code.consts[k as usize].clone();
                    let v = self.pop();
                    if let Some((cur, _)) = self.global_lex.get_mut(&kk) {
                        *cur = v;
                    }
                }
                Op::DefineGlobalFunction(k, deletable) => {
                    let kk = frame!().code.code.consts[k as usize].clone();
                    let f = self.pop();
                    self.create_global_function_binding(kk, f, deletable)?;
                }
                Op::DeclareGlobalVar(k) => {
                    let name = PKey::S(frame!().code.code.consts[k as usize].clone());
                    if !self.has_own(self.global, &name) {
                        let g = self.global;
                        self.heap.get_mut(g).props.set(
                            name,
                            Value::Undefined,
                            ENUMERABLE | WRITABLE,
                        );
                    }
                }
                Op::PushEnv(n) => {
                    let parent = frame!().env;
                    let e = self.alloc(
                        None,
                        Kind::Env {
                            slots: vec![Value::Empty; n as usize],
                            parent: Some(parent),
                            dynamic: None,
                        },
                    );
                    frame!().env = e;
                }
                Op::PopEnv => {
                    let e = frame!().env;
                    let Kind::Env { parent, .. } = &self.heap.get(e).kind else {
                        unreachable!()
                    };
                    frame!().env = parent.expect("PopEnv at function scope (compiler bug)");
                }
                Op::CopyEnv => {
                    let e = frame!().env;
                    let Kind::Env {
                        slots,
                        parent,
                        dynamic,
                    } = &self.heap.get(e).kind
                    else {
                        unreachable!()
                    };
                    let (slots, parent, dynamic) = (slots.clone(), *parent, *dynamic);
                    let n = self.alloc(
                        None,
                        Kind::Env {
                            slots,
                            parent,
                            dynamic,
                        },
                    );
                    frame!().env = n;
                }
                Op::GetProp(k) => {
                    let name = PKey::S(frame!().code.code.consts[k as usize].clone());
                    let o = self.pop();
                    let v = self.get(&o, &name)?;
                    self.stack.push(v);
                }
                Op::SetProp(k) => {
                    let name = PKey::S(frame!().code.code.consts[k as usize].clone());
                    let v = self.pop();
                    let o = self.pop();
                    if frame!().code.strict {
                        self.set_strict(&o, name, v.clone())?;
                    } else {
                        self.set(&o, name, v.clone())?;
                    }
                    self.stack.push(v);
                }
                Op::GetIndex => {
                    let k = self.pop();
                    let o = self.pop();
                    let v = match (&o, &k) {
                        (Value::Obj(r), Value::Num(n))
                            if *n >= 0.0 && n.fract() == 0.0 && *n < u32::MAX as f64 =>
                        {
                            match &self.heap.get(*r).kind {
                                Kind::Array(items)
                                    if (*n as usize) < items.len()
                                        && !matches!(items[*n as usize], Value::Empty) =>
                                {
                                    items[*n as usize].clone()
                                }
                                _ => {
                                    let k = self.to_key(&k)?;
                                    self.get(&o, &k)?
                                }
                            }
                        }
                        _ => {
                            if matches!(o, Value::Undefined | Value::Null) {
                                let k = self.to_key(&k)?;
                                return self.get(&o, &k).map(|_| None);
                            }
                            let k = self.to_key(&k)?;
                            self.get(&o, &k)?
                        }
                    };
                    self.stack.push(v);
                }
                Op::SetIndex => {
                    let v = self.pop();
                    let k = self.pop();
                    let o = self.pop();
                    let k = self.to_key(&k)?;
                    if frame!().code.strict {
                        self.set_strict(&o, k, v.clone())?;
                    } else {
                        self.set(&o, k, v.clone())?;
                    }
                    self.stack.push(v);
                }
                Op::DeleteProp(k) => {
                    let name = PKey::S(frame!().code.code.consts[k as usize].clone());
                    let o = self.pop();
                    let r = match o {
                        Value::Obj(o) => self.x_delete(o, &name)?,
                        Value::Undefined | Value::Null => throw!(
                            self,
                            TypeError,
                            "Cannot convert undefined or null to object"
                        ),
                        ref p => {
                            let po = self.to_object(p)?;
                            self.delete(po, &name)
                        }
                    };
                    if !r && frame!().code.strict {
                        throw!(
                            self,
                            TypeError,
                            "Cannot delete property '{}'",
                            name.display()
                        );
                    }
                    self.stack.push(Value::Bool(r));
                }
                Op::DeleteIndex => {
                    let k = self.pop();
                    let o = self.pop();
                    let k = self.to_key(&k)?;
                    let r = match o {
                        Value::Obj(o) => self.x_delete(o, &k)?,
                        Value::Undefined | Value::Null => throw!(
                            self,
                            TypeError,
                            "Cannot convert undefined or null to object"
                        ),
                        ref p => {
                            let po = self.to_object(p)?;
                            self.delete(po, &k)
                        }
                    };
                    if !r && frame!().code.strict {
                        throw!(self, TypeError, "Cannot delete property '{}'", k.display());
                    }
                    self.stack.push(Value::Bool(r));
                }
                Op::Bin(b) => {
                    let n = self.stack.len();
                    // Fast path: both operands are Numbers (no conversions are observable).
                    if let (Value::Num(x), Value::Num(y)) = (&self.stack[n - 2], &self.stack[n - 1])
                    {
                        let (x, y) = (*x, *y);
                        let r = match b {
                            Bin::Add => Some(Value::Num(x + y)),
                            Bin::Sub => Some(Value::Num(x - y)),
                            Bin::Mul => Some(Value::Num(x * y)),
                            Bin::Div => Some(Value::Num(x / y)),
                            Bin::Mod => Some(Value::Num(x % y)),
                            Bin::Lt => Some(Value::Bool(x < y)),
                            Bin::Gt => Some(Value::Bool(x > y)),
                            Bin::Le => Some(Value::Bool(x <= y)),
                            Bin::Ge => Some(Value::Bool(x >= y)),
                            Bin::Eq | Bin::StrictEq => Some(Value::Bool(x == y)),
                            Bin::Ne | Bin::StrictNe => Some(Value::Bool(x != y)),
                            _ => None,
                        };
                        if let Some(r) = r {
                            self.stack.truncate(n - 2);
                            self.stack.push(r);
                            continue;
                        }
                    }
                    let y = self.pop();
                    let x = self.pop();
                    let r = self.binary(b, &x, &y)?;
                    self.stack.push(r);
                }
                Op::Neg => {
                    let v = self.pop();
                    let r = self.numeric_neg(&v)?;
                    self.stack.push(r);
                }
                Op::Plus => {
                    let v = self.pop();
                    let n = self.to_number(&v)?;
                    self.stack.push(Value::Num(n));
                }
                Op::ToNumeric => {
                    let v = self.pop();
                    let r = self.to_numeric(&v)?;
                    self.stack.push(r);
                }
                Op::Inc(up) => {
                    let v = self.pop();
                    let r = self.numeric_inc(&v, up)?;
                    self.stack.push(r);
                }
                Op::BigConst(k) => {
                    let b = frame!().code.code.bigs[k as usize].clone();
                    self.stack.push(Value::Big(b));
                }
                Op::Not => {
                    let v = self.pop();
                    let b = self.truthy(&v);
                    self.stack.push(Value::Bool(!b));
                }
                Op::BitNot => {
                    let v = self.pop();
                    let r = self.numeric_bitnot(&v)?;
                    self.stack.push(r);
                }
                Op::Typeof => {
                    let v = self.pop();
                    let t = self.typeof_(&v);
                    self.stack.push(js(t));
                }
                Op::ToStr => {
                    let v = self.pop();
                    let s = self.to_string(&v)?;
                    self.stack.push(Value::Str(s));
                }
                Op::ToKey => {
                    let v = self.pop();
                    let k = self.to_key(&v)?;
                    self.stack.push(k.to_value());
                }
                Op::Jump(t) => frame!().pc = t as usize,
                Op::JumpIfFalse(t) | Op::JumpIfTrue(t) => {
                    let v = self.pop();
                    if self.truthy(&v) == matches!(op, Op::JumpIfTrue(_)) {
                        frame!().pc = t as usize;
                    }
                }
                Op::JumpIfFalseKeep(t) | Op::JumpIfTrueKeep(t) => {
                    let b = self.truthy(self.stack.last().unwrap());
                    if b == matches!(op, Op::JumpIfTrueKeep(_)) {
                        frame!().pc = t as usize;
                    } else {
                        self.pop();
                    }
                }
                Op::JumpIfNotNullishKeep(t) => {
                    if matches!(self.stack.last().unwrap(), Value::Undefined | Value::Null) {
                        self.pop();
                    } else {
                        frame!().pc = t as usize;
                    }
                }
                Op::Call(argc, desc) | Op::New(argc, desc) => {
                    let n = self.stack.len();
                    let args: Vec<Value> = self.stack.drain(n - argc as usize..).collect();
                    let desc = rust_string(&frame!().code.code.consts[desc as usize]);
                    if let Op::New(..) = op {
                        let f = self.pop();
                        let r = self.construct(&f, &args, &desc)?;
                        self.stack.push(r);
                    } else {
                        let this = self.pop();
                        let f = self.pop();
                        // Fast path: JS closures run in this loop without native recursion.
                        let is_closure = matches!(&f, Value::Obj(o) if matches!(self.heap.get(*o).kind, Kind::Closure(_)));
                        if is_closure {
                            let Value::Obj(fo) = f else { unreachable!() };
                            self.push_frame(fo, this, &args, None, Value::Undefined)?;
                        } else {
                            let base = self.temp_roots.len();
                            self.temp_roots.extend(args.iter().cloned());
                            self.temp_roots.push(f.clone());
                            self.temp_roots.push(this.clone());
                            let r = self.call_inner(&f, this, &args, None, &desc);
                            self.temp_roots.truncate(base);
                            self.stack.push(r?);
                        }
                    }
                }
                Op::CallArray(desc) | Op::NewArray(desc) => {
                    let desc = rust_string(&frame!().code.code.consts[desc as usize]);
                    let Value::Obj(arr) = self.pop() else {
                        unreachable!()
                    };
                    let args: Vec<Value> = match &self.heap.get(arr).kind {
                        Kind::Array(items) => items
                            .iter()
                            .map(|v| {
                                if matches!(v, Value::Empty) {
                                    Value::Undefined
                                } else {
                                    v.clone()
                                }
                            })
                            .collect(),
                        _ => unreachable!(),
                    };
                    let base = self.temp_roots.len();
                    self.temp_roots.push(Value::Obj(arr));
                    let r = if let Op::NewArray(_) = op {
                        let f = self.pop();
                        self.temp_roots.push(f.clone());
                        self.construct(&f, &args, &desc)
                    } else {
                        let this = self.pop();
                        let f = self.pop();
                        self.temp_roots.push(f.clone());
                        self.temp_roots.push(this.clone());
                        self.call_inner(&f, this, &args, None, &desc)
                    };
                    self.temp_roots.truncate(base);
                    self.stack.push(r?);
                }
                Op::Return => {
                    let v = self.pop();
                    let f = self.frames.pop().unwrap();
                    self.stack.truncate(f.stack_base);
                    let v = match (f.construct, &v) {
                        (Some(o), v) if !matches!(v, Value::Obj(_)) => Value::Obj(o),
                        _ => v,
                    };
                    return Ok(Some(v));
                }
                Op::Throw => {
                    let v = self.pop();
                    return Err(Abrupt::Throw(v));
                }
                Op::EnterTry(t) => {
                    let h = Handler {
                        pc: t as usize,
                        stack: self.stack.len(),
                        env: frame!().env,
                    };
                    frame!().handlers.push(h);
                }
                Op::LeaveTry => {
                    frame!().handlers.pop();
                }
                Op::Closure(i) => {
                    let code = frame!().code.code.functions[i as usize].clone();
                    let env = frame!().env;
                    let this = frame!().this.clone();
                    let nt = frame!().new_target.clone();
                    let home = frame!().home;
                    let f = self.make_closure(code, env, &this, &nt, home);
                    self.stack.push(Value::Obj(f));
                }
                Op::Array(n) => {
                    let len = self.stack.len();
                    let items: Vec<Value> = self.stack.drain(len - n as usize..).collect();
                    let a = self.new_array(items);
                    self.stack.push(Value::Obj(a));
                }
                Op::Object => {
                    let o = self.new_object();
                    self.stack.push(Value::Obj(o));
                }
                Op::DefineField(k) => {
                    let name = PKey::S(frame!().code.code.consts[k as usize].clone());
                    let v = self.pop();
                    let Value::Obj(o) = self.stack.last().unwrap().clone() else {
                        unreachable!()
                    };
                    self.heap.get_mut(o).props.define(name, v, DEFAULT_FLAGS);
                }
                Op::DefineIndexed => {
                    let v = self.pop();
                    let k = self.pop();
                    let k = key_of_value(k);
                    let Value::Obj(o) = self.stack.last().unwrap().clone() else {
                        unreachable!()
                    };
                    self.heap.get_mut(o).props.define(k, v, DEFAULT_FLAGS);
                }
                Op::DefineAccessor(k, getter) => {
                    let name = PKey::S(frame!().code.code.consts[k as usize].clone());
                    let f = self.pop();
                    let Value::Obj(o) = self.stack.last().unwrap().clone() else {
                        unreachable!()
                    };
                    self.define_accessor(o, name, f, getter, ENUMERABLE | CONFIGURABLE);
                }
                Op::DefineAccessorIndexed(getter) => {
                    let f = self.pop();
                    let k = key_of_value(self.pop());
                    let Value::Obj(o) = self.stack.last().unwrap().clone() else {
                        unreachable!()
                    };
                    self.define_accessor(o, k, f, getter, ENUMERABLE | CONFIGURABLE);
                }
                Op::This => {
                    let t = frame!().this.clone();
                    self.stack.push(t);
                }
                Op::Callee => {
                    let c = frame!().callee.map(Value::Obj).unwrap_or(Value::Undefined);
                    self.stack.push(c);
                }
                Op::ThrowConstAssign(k) => {
                    let name = rust_string(&frame!().code.code.consts[k as usize]);
                    throw!(self, TypeError, "Assignment to constant variable '{name}'");
                }
                Op::Pick(n) => {
                    let v = self.stack[self.stack.len() - 1 - n as usize].clone();
                    self.stack.push(v);
                }
                Op::GetIter => {
                    let v = self.stack.last().unwrap().clone();
                    let rec = crate::builtins_array::get_iterator(self, &v)?;
                    let r = self.alloc(
                        None,
                        Kind::IterRec {
                            iter: rec.iterator,
                            next: rec.next,
                            done: false,
                            value: Value::Undefined,
                        },
                    );
                    *self.stack.last_mut().unwrap() = Value::Obj(r);
                }
                Op::IterNextValue => {
                    let Value::Obj(r) = self.stack.last().unwrap().clone() else {
                        unreachable!()
                    };
                    let v = self.iter_rec_step(r)?.unwrap_or(Value::Undefined);
                    *self.stack.last_mut().unwrap() = v;
                }
                Op::IterRest => {
                    let Value::Obj(r) = self.stack.last().unwrap().clone() else {
                        unreachable!()
                    };
                    let arr = self.new_array(vec![]);
                    self.stack.push(Value::Obj(arr));
                    while let Some(v) = self.iter_rec_step(r)? {
                        if let Kind::Array(items) = &mut self.heap.get_mut(arr).kind {
                            items.push(v);
                        }
                    }
                    self.stack.pop();
                    *self.stack.last_mut().unwrap() = Value::Obj(arr);
                }
                Op::IterClose => {
                    let Value::Obj(r) = self.stack.last().unwrap().clone() else {
                        unreachable!()
                    };
                    if let Some(rec) = self.iter_rec_open(r) {
                        crate::builtins_array::iterator_close(self, &rec)?;
                    }
                    self.stack.pop();
                }
                Op::IterCloseThrow => {
                    let exc = self.pop();
                    let Value::Obj(r) = self.stack.last().unwrap().clone() else {
                        unreachable!()
                    };
                    self.temp_roots.push(exc.clone());
                    let e = match self.iter_rec_open(r) {
                        Some(rec) => crate::builtins_array::iterator_close_on_error(
                            self,
                            &rec,
                            Abrupt::Throw(exc),
                        ),
                        None => Abrupt::Throw(exc),
                    };
                    self.temp_roots.pop();
                    self.stack.pop();
                    return Err(e);
                }
                Op::ForOfStep(t) => {
                    let Value::Obj(r) = self.stack.last().unwrap().clone() else {
                        unreachable!()
                    };
                    match self.iter_rec_step(r)? {
                        Some(v) => {
                            if let Kind::IterRec { value, .. } = &mut self.heap.get_mut(r).kind {
                                *value = v;
                            }
                        }
                        None => frame!().pc = t as usize,
                    }
                }
                Op::GetAsyncIter => {
                    let v = self.stack.last().unwrap().clone();
                    let rec = crate::builtins_asyncgen::get_async_iterator(self, &v)?;
                    let r = self.alloc(
                        None,
                        Kind::IterRec {
                            iter: rec.iterator,
                            next: rec.next,
                            done: false,
                            value: Value::Undefined,
                        },
                    );
                    *self.stack.last_mut().unwrap() = Value::Obj(r);
                }
                Op::AsyncIterNext => {
                    let Value::Obj(r) = self.stack.last().unwrap().clone() else {
                        unreachable!()
                    };
                    let (iter, next) = match &self.heap.get(r).kind {
                        Kind::IterRec { iter, next, .. } => (iter.clone(), next.clone()),
                        _ => unreachable!(),
                    };
                    let res = self.call(&next, iter, &[])?;
                    self.stack.push(res);
                }
                Op::AsyncIterStep(t) => {
                    let res = self.pop();
                    let Value::Obj(r) = self.stack.last().unwrap().clone() else {
                        unreachable!()
                    };
                    if !matches!(res, Value::Obj(_)) {
                        throw!(self, TypeError, "Iterator result is not an object");
                    }
                    self.temp_roots.push(res.clone());
                    let done = self.get(&res, &key("done"));
                    let out = match done {
                        Ok(d) if self.truthy(&d) => Ok(None),
                        Ok(_) => self.get(&res, &key("value")).map(Some),
                        Err(e) => Err(e),
                    };
                    self.temp_roots.pop();
                    match out? {
                        None => {
                            if let Kind::IterRec { done, .. } = &mut self.heap.get_mut(r).kind {
                                *done = true;
                            }
                            frame!().pc = t as usize;
                        }
                        Some(v) => {
                            if let Kind::IterRec { value, .. } = &mut self.heap.get_mut(r).kind {
                                *value = v;
                            }
                        }
                    }
                }
                Op::AsyncIterCloseCall(t) => {
                    let Value::Obj(r) = self.pop() else {
                        unreachable!()
                    };
                    let iter = match &self.heap.get(r).kind {
                        Kind::IterRec { iter, .. } => iter.clone(),
                        _ => unreachable!(),
                    };
                    self.temp_roots.push(iter.clone());
                    let m = crate::builtins_array::get_method(self, &iter, &key("return"));
                    let res = match m {
                        Ok(Some(f)) => self.call(&f, iter, &[]).map(Some),
                        Ok(None) => Ok(None),
                        Err(e) => Err(e),
                    };
                    self.temp_roots.pop();
                    match res? {
                        Some(v) => self.stack.push(v),
                        None => frame!().pc = t as usize,
                    }
                }
                Op::AsyncIterCloseCheck => {
                    let v = self.pop();
                    if !matches!(v, Value::Obj(_)) {
                        throw!(
                            self,
                            TypeError,
                            "iterator.return() did not return an object"
                        );
                    }
                }
                Op::AsyncCloseOnThrow(t) => {
                    let exc = self.pop();
                    let Value::Obj(r) = self.pop() else {
                        unreachable!()
                    };
                    let iter = match &self.heap.get(r).kind {
                        Kind::IterRec { iter, .. } => iter.clone(),
                        _ => unreachable!(),
                    };
                    self.stack.push(exc);
                    self.temp_roots.push(iter.clone());
                    let res = match crate::builtins_array::get_method(self, &iter, &key("return")) {
                        Ok(Some(f)) => self.call(&f, iter, &[]).map(Some),
                        Ok(None) => Ok(None),
                        Err(e) => Err(e),
                    };
                    self.temp_roots.pop();
                    match res {
                        Ok(Some(v)) => self.stack.push(v),
                        Ok(None) | Err(Abrupt::Throw(_)) => frame!().pc = t as usize,
                        Err(e) => return Err(e),
                    }
                }
                Op::AsyncYieldStarCall(no_throw_t, ret_await_t) => {
                    let mode = match self.pop() {
                        Value::Num(n) => n as u8,
                        _ => unreachable!(),
                    };
                    let received = self.pop();
                    let Value::Obj(r) = self.stack.last().unwrap().clone() else {
                        unreachable!()
                    };
                    let (iter, next) = match &self.heap.get(r).kind {
                        Kind::IterRec { iter, next, .. } => (iter.clone(), next.clone()),
                        _ => unreachable!(),
                    };
                    let inner = match mode {
                        0 => self.call(&next, iter, &[received])?,
                        1 => match crate::builtins_array::get_method(self, &iter, &key("throw"))? {
                            Some(f) => self.call(&f, iter, &[received])?,
                            None => {
                                frame!().pc = no_throw_t as usize;
                                continue;
                            }
                        },
                        _ => {
                            match crate::builtins_array::get_method(self, &iter, &key("return"))? {
                                Some(f) => self.call(&f, iter, &[received])?,
                                None => {
                                    self.stack.pop();
                                    self.stack.push(received);
                                    frame!().pc = ret_await_t as usize;
                                    continue;
                                }
                            }
                        }
                    };
                    self.stack.push(Value::Num(mode as f64));
                    self.stack.push(inner);
                }
                Op::AsyncYieldStarCheck(done_t, ret_t) => {
                    let inner = self.pop();
                    let mode = match self.pop() {
                        Value::Num(n) => n as u8,
                        _ => unreachable!(),
                    };
                    if !matches!(inner, Value::Obj(_)) {
                        throw!(self, TypeError, "iterator result is not an object");
                    }
                    self.temp_roots.push(inner.clone());
                    let r = (|| {
                        let done = self.get(&inner, &key("done"))?;
                        let done = self.truthy(&done);
                        Ok((done, self.get(&inner, &key("value"))?))
                    })();
                    self.temp_roots.pop();
                    let (done, value) = r?;
                    if done {
                        self.stack.pop();
                        self.stack.push(value);
                        frame!().pc = if mode == 2 { ret_t } else { done_t } as usize;
                    } else {
                        self.stack.push(value);
                    }
                }
                Op::AwaitResume => {
                    let mode = match self.pop() {
                        Value::Num(n) => n as u8,
                        _ => unreachable!(),
                    };
                    if mode == 1 {
                        let v = self.pop();
                        return Err(Abrupt::Throw(v));
                    }
                }
                Op::JumpIfNullish(t, d) => {
                    let n = self.stack.len();
                    if matches!(
                        self.stack[n - 1 - d as usize],
                        Value::Undefined | Value::Null
                    ) {
                        frame!().pc = t as usize;
                    }
                }
                Op::TemplateObject(k) => {
                    let site = frame!().code.code.templates[k as usize].clone();
                    let v = self.template_object(site)?;
                    self.stack.push(v);
                }
                Op::ThrowTypeError(k) => {
                    let m = rust_string(&frame!().code.code.consts[k as usize]);
                    throw!(self, TypeError, "{m}");
                }
                Op::IterCurrent => {
                    let Value::Obj(r) = self.stack.last().unwrap().clone() else {
                        unreachable!()
                    };
                    let v = match &mut self.heap.get_mut(r).kind {
                        Kind::IterRec { value, .. } => std::mem::replace(value, Value::Undefined),
                        _ => unreachable!(),
                    };
                    self.stack.push(v);
                }
                Op::ForInPrep => {
                    let v = self.stack.last().unwrap().clone();
                    let (obj, keys) = if matches!(v, Value::Undefined | Value::Null) {
                        (Value::Undefined, vec![])
                    } else {
                        let o = self.to_object(&v)?;
                        self.temp_roots.push(Value::Obj(o));
                        let keys = self.for_in_keys(o);
                        self.temp_roots.pop();
                        (Value::Obj(o), keys?)
                    };
                    let st = self.alloc(None, Kind::ForIn { obj, keys, pos: 0 });
                    *self.stack.last_mut().unwrap() = Value::Obj(st);
                }
                Op::ForInStep(t) => {
                    let Value::Obj(st) = self.stack.last().unwrap().clone() else {
                        unreachable!()
                    };
                    loop {
                        let next = match &mut self.heap.get_mut(st).kind {
                            Kind::ForIn { obj, keys, pos } => {
                                if *pos >= keys.len() {
                                    None
                                } else {
                                    *pos += 1;
                                    Some((obj.clone(), keys[*pos - 1].clone()))
                                }
                            }
                            _ => unreachable!(),
                        };
                        let Some((obj, k)) = next else {
                            frame!().pc = t as usize;
                            break;
                        };
                        // Properties deleted before being visited are skipped.
                        if self.x_has(&obj, &PKey::S(k.clone()))? {
                            self.stack.push(Value::Str(k));
                            break;
                        }
                    }
                }
                Op::RequireObjCoercible => {
                    if matches!(self.stack.last(), Some(Value::Undefined | Value::Null)) {
                        let d = if matches!(self.stack.last(), Some(Value::Null)) {
                            "null"
                        } else {
                            "undefined"
                        };
                        throw!(self, TypeError, "Cannot destructure '{d}' as it is {d}");
                    }
                }
                Op::PatHolder => {
                    let src = self.stack.last().unwrap().clone();
                    let h = self.alloc(None, Kind::PatSrc { src, excl: vec![] });
                    *self.stack.last_mut().unwrap() = Value::Obj(h);
                }
                Op::PatGet => {
                    let k = key_of_value(self.pop());
                    let Value::Obj(h) = self.stack.last().unwrap().clone() else {
                        unreachable!()
                    };
                    let src = match &mut self.heap.get_mut(h).kind {
                        Kind::PatSrc { src, excl } => {
                            excl.push(k.clone());
                            src.clone()
                        }
                        _ => unreachable!(),
                    };
                    let v = self.get(&src, &k)?;
                    *self.stack.last_mut().unwrap() = v;
                }
                Op::ObjRest => {
                    let Value::Obj(h) = self.stack.last().unwrap().clone() else {
                        unreachable!()
                    };
                    let (src, excl) = match &self.heap.get(h).kind {
                        Kind::PatSrc { src, excl } => (src.clone(), excl.clone()),
                        _ => unreachable!(),
                    };
                    let o = self.new_object();
                    self.stack.push(Value::Obj(o));
                    self.copy_data_properties(o, &src, &excl)?;
                    self.stack.pop();
                    *self.stack.last_mut().unwrap() = Value::Obj(o);
                }
                Op::ArrayPush => {
                    let v = self.pop();
                    let Some(Value::Obj(a)) = self.stack.last() else {
                        unreachable!()
                    };
                    if let Kind::Array(items) = &mut self.heap.get_mut(*a).kind {
                        items.push(v);
                    }
                }
                Op::ArrayHole => {
                    let Some(Value::Obj(a)) = self.stack.last() else {
                        unreachable!()
                    };
                    if let Kind::Array(items) = &mut self.heap.get_mut(*a).kind {
                        items.push(Value::Empty);
                    }
                }
                Op::ArraySpread => {
                    let src = self.stack.last().unwrap().clone();
                    let n = self.stack.len();
                    let Value::Obj(a) = self.stack[n - 2].clone() else {
                        unreachable!()
                    };
                    let rec = crate::builtins_array::get_iterator(self, &src)?;
                    self.temp_roots.push(rec.iterator.clone());
                    self.temp_roots.push(rec.next.clone());
                    let r = (|| {
                        while let Some(v) = crate::builtins_array::iterator_step_value(self, &rec)?
                        {
                            if let Kind::Array(items) = &mut self.heap.get_mut(a).kind {
                                items.push(v);
                                if items.len() > 1 << 24 {
                                    return Err(self.error(
                                        "RangeError",
                                        "unsupported: array length exceeds dense array limit"
                                            .into(),
                                    ));
                                }
                            }
                        }
                        Ok(())
                    })();
                    self.temp_roots.truncate(self.temp_roots.len() - 2);
                    r?;
                    self.stack.pop();
                }
                Op::CopyDataProps => {
                    let src = self.stack.last().unwrap().clone();
                    let n = self.stack.len();
                    let Value::Obj(o) = self.stack[n - 2].clone() else {
                        unreachable!()
                    };
                    self.copy_data_properties(o, &src, &[])?;
                    self.stack.pop();
                }
                Op::SetPropRev(k) => {
                    let name = PKey::S(frame!().code.code.consts[k as usize].clone());
                    let o = self.stack.last().unwrap().clone();
                    let v = self.stack[self.stack.len() - 2].clone();
                    if frame!().code.strict {
                        self.set_strict(&o, name, v)?;
                    } else {
                        self.set(&o, name, v)?;
                    }
                    self.stack.pop();
                }
                Op::InitialYield if frame!().code.is_async && !frame!().code.generator => {
                    // AsyncFunctionStart (27.7.5.1): run until the first await, return the promise.
                    let saved = self.suspend_frame();
                    let g = self.alloc(
                        None,
                        Kind::Generator {
                            status: GenStatus::SuspendedStart,
                            saved: Some(Box::new(saved)),
                            async_slots: vec![],
                            async_gen: false,
                        },
                    );
                    self.temp_roots.push(Value::Obj(g));
                    let r = crate::builtins_promise::async_function_start(self, g);
                    self.temp_roots.pop();
                    return Ok(Some(r?));
                }
                Op::InitialYield => {
                    let callee = frame!().callee.map(Value::Obj).unwrap_or(Value::Undefined);
                    let async_gen = frame!().code.is_async;
                    let proto = match self.get(&callee, &key("prototype"))? {
                        Value::Obj(p) => p,
                        _ if async_gen => {
                            self.async_generator_proto.unwrap_or(self.intr.object_proto)
                        }
                        _ => self.intr.generator_proto,
                    };
                    let saved = self.suspend_frame();
                    let g = self.alloc(
                        Some(proto),
                        Kind::Generator {
                            status: GenStatus::SuspendedStart,
                            saved: Some(Box::new(saved)),
                            async_slots: vec![],
                            async_gen,
                        },
                    );
                    return Ok(Some(Value::Obj(g)));
                }
                Op::Yield(raw) => {
                    let v = self.pop();
                    let g = *self
                        .gen_stack
                        .last()
                        .expect("yield outside a running generator");
                    let saved = self.suspend_frame();
                    if let Kind::Generator { saved: s, .. } = &mut self.heap.get_mut(g).kind {
                        *s = Some(Box::new(saved));
                    }
                    self.yield_signal = Some(YieldSignal::Yield(raw));
                    return Ok(Some(v));
                }
                Op::Await => {
                    let v = self.pop();
                    let g = *self
                        .gen_stack
                        .last()
                        .expect("await outside a running async function");
                    let saved = self.suspend_frame();
                    if let Kind::Generator { saved: s, .. } = &mut self.heap.get_mut(g).kind {
                        *s = Some(Box::new(saved));
                    }
                    self.yield_signal = Some(YieldSignal::Await);
                    return Ok(Some(v));
                }
                Op::ResumeDispatch(t) => {
                    let mode = match self.pop() {
                        Value::Num(n) => n as u8,
                        _ => unreachable!(),
                    };
                    match mode {
                        0 => {}
                        1 => {
                            let v = self.pop();
                            return Err(Abrupt::Throw(v));
                        }
                        _ => frame!().pc = t as usize,
                    }
                }
                Op::YieldStarStep(done_t, ret_t) => {
                    let mode = match self.pop() {
                        Value::Num(n) => n as u8,
                        _ => unreachable!(),
                    };
                    let received = self.stack.last().unwrap().clone();
                    let n = self.stack.len();
                    let Value::Obj(r) = self.stack[n - 2].clone() else {
                        unreachable!()
                    };
                    let (iter, next) = match &self.heap.get(r).kind {
                        Kind::IterRec { iter, next, .. } => (iter.clone(), next.clone()),
                        _ => unreachable!(),
                    };
                    let inner = match mode {
                        0 => self.call(&next, iter.clone(), &[received])?,
                        1 => match crate::builtins_array::get_method(self, &iter, &key("throw"))? {
                            Some(t) => self.call(&t, iter.clone(), &[received])?,
                            None => {
                                let rec = crate::builtins_array::IterRecord {
                                    iterator: iter.clone(),
                                    next,
                                };
                                crate::builtins_array::iterator_close(self, &rec)?;
                                throw!(
                                    self,
                                    TypeError,
                                    "The iterator does not provide a 'throw' method"
                                );
                            }
                        },
                        _ => {
                            match crate::builtins_array::get_method(self, &iter, &key("return"))? {
                                None => {
                                    self.stack.truncate(n - 2);
                                    self.stack.push(received);
                                    frame!().pc = ret_t as usize;
                                    continue;
                                }
                                Some(f) => self.call(&f, iter.clone(), &[received])?,
                            }
                        }
                    };
                    if !matches!(inner, Value::Obj(_)) {
                        throw!(self, TypeError, "iterator result is not an object");
                    }
                    *self.stack.last_mut().unwrap() = inner.clone();
                    let done = self.get(&inner, &key("done"))?;
                    if self.truthy(&done) {
                        let value = self.get(&inner, &key("value"))?;
                        self.stack.truncate(n - 2);
                        self.stack.push(value);
                        frame!().pc = if mode == 2 { ret_t } else { done_t } as usize;
                    } else {
                        // [rec innerResult]: the next instruction yields it as-is.
                        self.stack.truncate(n - 1);
                        self.stack.push(inner);
                    }
                }
                Op::Roll(n) => {
                    let i = self.stack.len() - 1 - n as usize;
                    let v = self.stack.remove(i);
                    self.stack.push(v);
                }
                Op::MakeClass => {
                    let Value::Obj(ctor) = self.pop() else {
                        unreachable!()
                    };
                    let h = self.pop();
                    self.temp_roots.push(Value::Obj(ctor));
                    self.temp_roots.push(h.clone());
                    let r = self.make_class(ctor, h);
                    self.temp_roots.truncate(self.temp_roots.len() - 2);
                    let proto = r?;
                    self.stack.push(Value::Obj(ctor));
                    self.stack.push(Value::Obj(proto));
                }
                Op::DefineMethod(kind, enumerable) => {
                    let n = self.stack.len();
                    let Value::Obj(f) = self.stack[n - 1].clone() else {
                        unreachable!()
                    };
                    let k = key_of_value(self.stack[n - 2].clone());
                    let Value::Obj(target) = self.stack[n - 3].clone() else {
                        unreachable!()
                    };
                    self.set_home(f, target);
                    let prefix = match kind {
                        1 => "get ",
                        2 => "set ",
                        _ => "",
                    };
                    self.set_function_name(f, &k, prefix);
                    let base = if enumerable { ENUMERABLE } else { 0 };
                    let d = match kind {
                        0 => crate::props::PropDesc::data(
                            Value::Obj(f),
                            base | WRITABLE | CONFIGURABLE,
                        ),
                        _ => crate::props::PropDesc {
                            get: (kind == 1).then_some(Value::Obj(f)),
                            set: (kind == 2).then_some(Value::Obj(f)),
                            enumerable: Some(enumerable),
                            configurable: Some(true),
                            ..Default::default()
                        },
                    };
                    if !self.define_own_property(target, k.clone(), d)? {
                        throw!(self, TypeError, "Cannot redefine property: {}", k.display());
                    }
                    self.stack.truncate(n - 2);
                }
                Op::SetHome => {
                    let Value::Obj(f) = self.pop() else {
                        unreachable!()
                    };
                    let Value::Obj(h) = self.pop() else {
                        unreachable!()
                    };
                    self.set_home(f, h);
                    self.stack.push(Value::Obj(f));
                }
                Op::AttachFields => {
                    let Value::Obj(init) = self.pop() else {
                        unreachable!()
                    };
                    let n = self.stack.len();
                    let Value::Obj(proto) = self.stack[n - 1].clone() else {
                        unreachable!()
                    };
                    let Value::Obj(ctor) = self.stack[n - 2].clone() else {
                        unreachable!()
                    };
                    self.set_home(init, proto);
                    if let Kind::Closure(c) = &mut self.heap.get_mut(ctor).kind {
                        c.fields = Some(init);
                    }
                }
                Op::RunStaticInit => {
                    let init = self.stack.last().unwrap().clone();
                    let n = self.stack.len();
                    let ctor = self.stack[n - 2].clone();
                    let (Value::Obj(i), Value::Obj(c)) = (&init, &ctor) else {
                        unreachable!()
                    };
                    self.set_home(*i, *c);
                    self.call(&init, ctor, &[])?;
                    self.stack.pop();
                }
                Op::NewPrivateName(k) => {
                    let d = frame!().code.code.consts[k as usize].clone();
                    let s = Sym(Rc::new(SymData {
                        description: Some(d),
                        registered: false,
                        private: true,
                    }));
                    self.stack.push(Value::Sym(s));
                }
                Op::GetPrivate => {
                    let Value::Sym(s) = self.pop() else {
                        unreachable!()
                    };
                    let o = self.pop();
                    let v = self.private_get(&o, s)?;
                    self.stack.push(v);
                }
                Op::SetPrivate => {
                    let v = self.pop();
                    let Value::Sym(s) = self.pop() else {
                        unreachable!()
                    };
                    let o = self.pop();
                    self.stack.push(v.clone());
                    self.private_set(&o, s, v)?;
                }
                Op::PrivateIn => {
                    let o = self.pop();
                    let Value::Sym(s) = self.pop() else {
                        unreachable!()
                    };
                    let Value::Obj(o) = o else {
                        throw!(
                        self,
                        TypeError,
                        "Cannot use 'in' operator to search for a private field in a non-object"
                    );
                    };
                    let has = self.heap.get(o).props.flags(&PKey::Y(s)).is_some();
                    self.stack.push(Value::Bool(has));
                }
                Op::PrivateDefineField | Op::PrivateAddMethod => {
                    let v = self.pop();
                    let Value::Sym(s) = self.pop() else {
                        unreachable!()
                    };
                    let o = self.pop();
                    let flags = if let Op::PrivateDefineField = op {
                        WRITABLE
                    } else {
                        0
                    };
                    self.private_add(&o, s, v, flags)?;
                }
                Op::PrivateAddAccessor => {
                    let set = self.pop();
                    let get = self.pop();
                    let Value::Sym(s) = self.pop() else {
                        unreachable!()
                    };
                    let o = self.pop();
                    let pair = self.alloc(None, Kind::Accessor { get, set });
                    self.private_add(&o, s, Value::Obj(pair), ACCESSOR)?;
                }
                Op::DefineFieldIndexed => {
                    let v = self.pop();
                    let k = key_of_value(self.pop());
                    let Value::Obj(o) = self.pop() else {
                        unreachable!()
                    };
                    self.stack.push(Value::Obj(o));
                    let ok = self.define_own_property(
                        o,
                        k.clone(),
                        crate::props::PropDesc::data(v, DEFAULT_FLAGS),
                    )?;
                    self.stack.pop();
                    if !ok {
                        throw!(
                            self,
                            TypeError,
                            "Cannot define property {}, object is not extensible",
                            k.display()
                        );
                    }
                }
                Op::SuperBase => {
                    let home = frame!().home;
                    let v = match home.and_then(|h| self.heap.get(h).proto) {
                        Some(p) => Value::Obj(p),
                        None if home.is_some() => Value::Null,
                        None => Value::Undefined,
                    };
                    self.stack.push(v);
                }
                Op::SuperGet => {
                    let base = self.pop();
                    let k = key_of_value(self.pop());
                    let this = self.pop();
                    let Value::Obj(b) = base else {
                        throw!(
                            self,
                            TypeError,
                            "Cannot read properties of null (reading '{}') via super",
                            k.display()
                        );
                    };
                    self.stack.push(this.clone());
                    let v = self.get_with_receiver(b, &k, &this);
                    self.stack.pop();
                    self.stack.push(v?);
                }
                Op::SuperSet => {
                    let v = self.pop();
                    let base = self.pop();
                    let k = key_of_value(self.pop());
                    let this = self.pop();
                    self.stack.push(v.clone());
                    let Value::Obj(b) = base else {
                        throw!(
                            self,
                            TypeError,
                            "Cannot set properties of null (setting '{}') via super",
                            k.display()
                        );
                    };
                    self.temp_roots.push(this.clone());
                    let r = self.set_with_receiver(b, k.clone(), v, &this);
                    self.temp_roots.pop();
                    if !r? && frame!().code.strict {
                        throw!(
                            self,
                            TypeError,
                            "Cannot assign to read only property '{}' of object",
                            k.display()
                        );
                    }
                }
                Op::GetSuperCtor => {
                    let Value::Obj(f) = self.pop() else {
                        unreachable!()
                    };
                    let p = self
                        .heap
                        .get(f)
                        .proto
                        .map(Value::Obj)
                        .unwrap_or(Value::Null);
                    self.stack.push(p);
                }
                Op::SuperCall => {
                    let n = self.stack.len();
                    let nt = self.stack[n - 1].clone();
                    let Value::Obj(arr) = self.stack[n - 2].clone() else {
                        unreachable!()
                    };
                    let parent = self.stack[n - 3].clone();
                    if !self.is_constructor(&parent) {
                        throw!(self, TypeError, "Super constructor is not a constructor");
                    }
                    let args: Vec<Value> = match &self.heap.get(arr).kind {
                        Kind::Array(items) => items
                            .iter()
                            .map(|v| {
                                if matches!(v, Value::Empty) {
                                    Value::Undefined
                                } else {
                                    v.clone()
                                }
                            })
                            .collect(),
                        _ => unreachable!(),
                    };
                    let r = self.construct_with(&parent, &args, nt, "super constructor")?;
                    self.stack.truncate(n - 3);
                    self.stack.push(r);
                }
                Op::InitFields => {
                    let o = self.pop();
                    let f = self.pop();
                    self.stack.push(o.clone());
                    self.init_fields(&f, &o)?;
                }
                Op::InitFieldsSelf => {
                    let f = frame!().callee.map(Value::Obj).unwrap_or(Value::Undefined);
                    let this = frame!().this.clone();
                    self.init_fields(&f, &this)?;
                }
                Op::NewTarget => {
                    let v = frame!().new_target.clone();
                    self.stack.push(v);
                }
                Op::InitThis(d, s) => {
                    let v = self.pop();
                    let env = self.env_at(frame!().env, d);
                    if let Kind::Env { slots, .. } = &mut self.heap.get_mut(env).kind {
                        if !matches!(slots[s as usize], Value::Empty) {
                            throw!(
                                self,
                                ReferenceError,
                                "Super constructor may only be called once"
                            );
                        }
                        slots[s as usize] = v;
                    }
                }
                Op::CheckObject => {
                    if !matches!(self.stack.last(), Some(Value::Obj(_))) {
                        throw!(
                            self,
                            TypeError,
                            "Derived constructors may only return object or undefined"
                        );
                    }
                }
                Op::ThrowRef(k) => {
                    let m = rust_string(&frame!().code.code.consts[k as usize]);
                    throw!(self, ReferenceError, "{m}");
                }
                Op::RegExp(p, f) => {
                    let c = &frame!().code.code;
                    let (p, f) = (c.consts[p as usize].clone(), c.consts[f as usize].clone());
                    let r = crate::builtins_regexp::regexp_literal(self, &p, &f)?;
                    self.stack.push(r);
                }
                Op::SetProtoLiteral => {
                    let v = self.pop();
                    let Some(Value::Obj(o)) = self.stack.last().cloned() else {
                        unreachable!()
                    };
                    match v {
                        Value::Obj(p) => self.heap.get_mut(o).proto = Some(p),
                        Value::Null => self.heap.get_mut(o).proto = None,
                        _ => {}
                    }
                }
                Op::SetFunctionNameFromKey => {
                    let f = self.pop();
                    let k = key_of_value(self.pop());
                    if let Value::Obj(fo) = f {
                        self.set_function_name(fo, &k, "");
                    }
                    self.stack.push(f);
                }
                Op::SetIndexRev => {
                    let n = self.stack.len();
                    let k = key_of_value(self.stack[n - 1].clone());
                    let o = self.stack[n - 2].clone();
                    let v = self.stack[n - 3].clone();
                    if frame!().code.strict {
                        self.set_strict(&o, k, v)?;
                    } else {
                        self.set(&o, k, v)?;
                    }
                    self.stack.truncate(n - 2);
                }
            }
        }
    }

    fn set_home(&mut self, f: ObjRef, home: ObjRef) {
        if let Kind::Closure(c) = &mut self.heap.get_mut(f).kind {
            c.home = Some(home);
        }
    }

    /// SetFunctionName (10.2.9) on a freshly created function.
    pub fn set_function_name(&mut self, f: ObjRef, k: &PKey, prefix: &str) {
        let mut name: Vec<u16> = prefix.encode_utf16().collect();
        match k {
            PKey::S(s) => name.extend_from_slice(s),
            PKey::Y(y) => {
                if let Some(d) = &y.0.description {
                    if !y.0.private {
                        name.push(b'[' as u16);
                    }
                    name.extend_from_slice(d);
                    if !y.0.private {
                        name.push(b']' as u16);
                    }
                }
            }
        }
        self.heap
            .get_mut(f)
            .props
            .define(key("name"), Value::Str(name.into()), CONFIGURABLE);
    }

    /// ClassDefinitionEvaluation steps 8-16: link constructor and prototype to the heritage.
    fn make_class(&mut self, ctor: ObjRef, heritage: Value) -> Result<ObjRef, Abrupt> {
        let (proto_parent, ctor_parent) = match heritage {
            Value::Empty => (Some(self.intr.object_proto), self.intr.function_proto),
            Value::Null => (None, self.intr.function_proto),
            h => {
                if !self.is_constructor(&h) {
                    let d = crate::inspect(self, &h);
                    throw!(
                        self,
                        TypeError,
                        "Class extends value {d} is not a constructor or null"
                    );
                }
                let pp = match self.get(&h, &key("prototype"))? {
                    Value::Obj(p) => Some(p),
                    Value::Null => None,
                    _ => throw!(
                        self,
                        TypeError,
                        "Class extends value does not have valid prototype property"
                    ),
                };
                let Value::Obj(hc) = h else { unreachable!() };
                (pp, hc)
            }
        };
        let proto = self.alloc(proto_parent, Kind::Ordinary);
        self.heap.get_mut(ctor).proto = Some(ctor_parent);
        self.set_home(ctor, proto);
        self.heap
            .get_mut(ctor)
            .props
            .define(key("prototype"), Value::Obj(proto), 0);
        self.heap
            .get_mut(proto)
            .props
            .define(key("constructor"), Value::Obj(ctor), HIDDEN);
        Ok(proto)
    }

    /// InitializeInstanceElements (7.3.34): run the constructor's field initializer.
    fn init_fields(&mut self, f: &Value, o: &Value) -> Result<(), Abrupt> {
        let init = match f {
            Value::Obj(fo) => match &self.heap.get(*fo).kind {
                Kind::Closure(c) => c.fields,
                _ => None,
            },
            _ => None,
        };
        if let Some(i) = init {
            self.call(&Value::Obj(i), o.clone(), &[])?;
        }
        Ok(())
    }

    fn private_desc(
        &mut self,
        o: &Value,
        s: &Sym,
        what: &str,
    ) -> Result<(ObjRef, u8, Value), Abrupt> {
        let k = PKey::Y(s.clone());
        let name =
            s.0.description
                .as_deref()
                .map(rust_string)
                .unwrap_or_default();
        let Value::Obj(ob) = o else {
            throw!(
                self,
                TypeError,
                "Cannot {what} private member {name} from a non-object"
            );
        };
        match self.heap.get(*ob).props.flags(&k) {
            Some(f) => {
                let v = self.heap.get(*ob).props.get(&k).cloned().unwrap();
                Ok((*ob, f, v))
            }
            None => throw!(
                self,
                TypeError,
                "Cannot {what} private member {name} from an object whose class did not declare it"
            ),
        }
    }

    /// PrivateGet (7.3.31).
    fn private_get(&mut self, o: &Value, s: Sym) -> Result<Value, Abrupt> {
        let (ob, f, v) = self.private_desc(o, &s, "read")?;
        if f & ACCESSOR != 0 {
            let g = self.accessor_part(ob, &PKey::Y(s.clone()), true);
            if matches!(g, Value::Undefined) {
                let name =
                    s.0.description
                        .as_deref()
                        .map(rust_string)
                        .unwrap_or_default();
                throw!(self, TypeError, "'{name}' was defined without a getter");
            }
            return self.call(&g, o.clone(), &[]);
        }
        Ok(v)
    }

    /// PrivateSet (7.3.32).
    fn private_set(&mut self, o: &Value, s: Sym, v: Value) -> Result<(), Abrupt> {
        let (ob, f, _) = self.private_desc(o, &s, "write")?;
        let k = PKey::Y(s.clone());
        let name =
            s.0.description
                .as_deref()
                .map(rust_string)
                .unwrap_or_default();
        if f & ACCESSOR != 0 {
            let st = self.accessor_part(ob, &k, false);
            if matches!(st, Value::Undefined) {
                throw!(self, TypeError, "'{name}' was defined without a setter");
            }
            self.call(&st, o.clone(), &[v])?;
            return Ok(());
        }
        if f & WRITABLE == 0 {
            throw!(self, TypeError, "Private method {name} is not writable");
        }
        self.heap.get_mut(ob).props.set(k, v, f);
        Ok(())
    }

    /// PrivateFieldAdd / PrivateMethodOrAccessorAdd (7.3.28-29).
    fn private_add(&mut self, o: &Value, s: Sym, v: Value, flags: u8) -> Result<(), Abrupt> {
        let Value::Obj(ob) = o else { unreachable!() };
        let k = PKey::Y(s.clone());
        if self.heap.get(*ob).props.flags(&k).is_some() {
            let name =
                s.0.description
                    .as_deref()
                    .map(rust_string)
                    .unwrap_or_default();
            throw!(
                self,
                TypeError,
                "Cannot initialize {name} twice on the same object"
            );
        }
        self.heap.get_mut(*ob).props.define(k, v, flags);
        Ok(())
    }

    /// After marking: drop dead weak-collection entries, clear dead WeakRef targets and queue
    /// FinalizationRegistry cleanup jobs for collected targets.
    fn clear_dead_weak_refs(&mut self) {
        let alive = |slots: &Vec<Slot>, r: &ObjRef| {
            let s = &slots[r.idx as usize];
            s.gen == r.gen && s.mark
        };
        let mut cleanups = vec![];
        for idx in 0..self.heap.slots.len() {
            if !self.heap.slots[idx].mark {
                continue;
            }
            let Some(obj) = self.heap.slots[idx].obj.take() else {
                continue;
            };
            let mut obj = obj;
            match &mut obj.kind {
                Kind::WeakColl(d, _) => d.objs.retain(|k, _| alive(&self.heap.slots, k)),
                Kind::WeakRef(w) => {
                    if let Some(crate::builtins_collections::WeakTarget::Obj(o)) = w {
                        if !alive(&self.heap.slots, o) {
                            *w = None;
                        }
                    }
                }
                Kind::FinReg(d) => {
                    let mut keep = vec![];
                    for (t, h, tok) in std::mem::take(&mut d.cells) {
                        let dead = matches!(&t, crate::builtins_collections::WeakTarget::Obj(o) if !alive(&self.heap.slots, o));
                        if dead {
                            cleanups.push((d.cleanup.clone(), h));
                            continue;
                        }
                        let tok = match tok {
                            Some(crate::builtins_collections::WeakTarget::Obj(o))
                                if !alive(&self.heap.slots, &o) =>
                            {
                                None
                            }
                            t => t,
                        };
                        keep.push((t, h, tok));
                    }
                    d.cells = keep;
                }
                _ => {}
            }
            self.heap.slots[idx].obj = Some(obj);
        }
        for (cb, h) in cleanups {
            // The callback and held value were marked (strongly held by the registry).
            self.jobs.push_back(Job::Cleanup(cb, h));
        }
    }

    /// GlobalDeclarationInstantiation (16.1.7) / the global part of EvalDeclarationInstantiation.
    pub fn global_declaration_instantiation(
        &mut self,
        d: &crate::compiler::GlobalDecls,
    ) -> Result<(), Abrupt> {
        let g = self.global;
        for (n, _) in &d.lex {
            let nm = rust_string(n);
            if self.global_var_names.contains(n) || self.global_lex.contains_key(n) {
                throw!(
                    self,
                    SyntaxError,
                    "Identifier '{nm}' has already been declared"
                );
            }
            if self
                .heap
                .get(g)
                .props
                .flags(&PKey::S(n.clone()))
                .is_some_and(|f| f & CONFIGURABLE == 0)
            {
                throw!(
                    self,
                    SyntaxError,
                    "Identifier '{nm}' has already been declared"
                );
            }
        }
        for n in d.vars.iter().chain(d.funcs.iter()) {
            if self.global_lex.contains_key(n) {
                let nm = rust_string(n);
                throw!(
                    self,
                    SyntaxError,
                    "Identifier '{nm}' has already been declared"
                );
            }
        }
        for n in &d.funcs {
            // CanDeclareGlobalFunction (9.1.1.4.16)
            let ok = match self.get_own_property(g, &PKey::S(n.clone())) {
                None => self.heap.get(g).extensible,
                Some(p) => {
                    p.configurable == Some(true)
                        || (p.is_data() && p.writable == Some(true) && p.enumerable == Some(true))
                }
            };
            if !ok {
                let nm = rust_string(n);
                throw!(self, TypeError, "Cannot declare global function '{nm}'");
            }
        }
        for n in &d.vars {
            let has = self.heap.get(g).props.flags(&PKey::S(n.clone())).is_some();
            if !has && !self.heap.get(g).extensible {
                let nm = rust_string(n);
                throw!(self, TypeError, "Cannot declare global variable '{nm}'");
            }
        }
        for (n, is_const) in &d.lex {
            self.global_lex.insert(n.clone(), (Value::Empty, *is_const));
        }
        for n in &d.vars {
            let k = PKey::S(n.clone());
            if self.heap.get(g).props.flags(&k).is_none() {
                let fl = ENUMERABLE | WRITABLE | if d.deletable { CONFIGURABLE } else { 0 };
                self.heap.get_mut(g).props.set(k, Value::Undefined, fl);
            }
            self.global_var_names.insert(n.clone());
        }
        Ok(())
    }

    /// CreateGlobalFunctionBinding (9.1.1.4.18).
    fn create_global_function_binding(
        &mut self,
        n: Key,
        f: Value,
        deletable: bool,
    ) -> Result<(), Abrupt> {
        let g = self.global;
        let k = PKey::S(n.clone());
        let existing = self.get_own_property(g, &k);
        let d = match existing {
            None => crate::props::PropDesc::data(
                f.clone(),
                ENUMERABLE | WRITABLE | if deletable { CONFIGURABLE } else { 0 },
            ),
            Some(p) if p.configurable == Some(true) => crate::props::PropDesc::data(
                f.clone(),
                ENUMERABLE | WRITABLE | if deletable { CONFIGURABLE } else { 0 },
            ),
            Some(_) => crate::props::PropDesc {
                value: Some(f.clone()),
                ..Default::default()
            },
        };
        if !self.define_own_property(g, k.clone(), d)? {
            throw!(self, TypeError, "Cannot redefine property: {}", k.display());
        }
        self.set_strict(&Value::Obj(g), k, f)?;
        self.global_var_names.insert(n);
        Ok(())
    }

    /// The dynamic-binding object on the environment chain that holds `k`, if any.
    fn dyn_holder(&self, mut env: ObjRef, k: &Key) -> Option<ObjRef> {
        let pk = PKey::S(k.clone());
        loop {
            let (dynamic, parent) = match &self.heap.get(env).kind {
                Kind::Env {
                    dynamic, parent, ..
                } => (*dynamic, *parent),
                _ => return None,
            };
            if let Some(d) = dynamic {
                if self.heap.get(d).props.flags(&pk).is_some() {
                    return Some(d);
                }
            }
            env = parent?;
        }
    }

    /// PerformEval for a direct eval (19.2.1.1) from the running frame.
    fn direct_eval(
        &mut self,
        src: &[u16],
        cap: &crate::compiler::EvalCapture,
    ) -> Result<Value, Abrupt> {
        let caller = self.frames.last().unwrap();
        let strict = caller.code.strict;
        let in_function = cap.fns.iter().any(|f| !f.arrow && !f.is_script);
        let derived = cap.fns.iter().rev().find(|f| !f.arrow).is_some_and(|f| {
            f.scopes
                .first()
                .is_some_and(|s| s.0.iter().any(|(n, _, _)| n == "%this"))
        });
        let in_field_init = matches!(
            caller.code.name.as_str(),
            "<instance_fields_initializer>" | "<static_initializer>"
        );
        let private_names: Vec<String> = cap
            .fns
            .iter()
            .flat_map(|f| f.scopes.iter())
            .flat_map(|s| s.0.iter())
            .filter_map(|(n, _, _)| n.strip_prefix('#').map(|x| x.to_string()))
            .collect();
        let opts = crate::parser::ParseOptions {
            strict,
            new_target_ok: in_function,
            in_method: caller.home.is_some(),
            allow_super_call: derived,
            in_field_init,
            private_names,
        };
        let text = String::from_utf16_lossy(src);
        let prog = match crate::parser::parse_with(&text, &opts) {
            Ok(p) => p,
            Err(crate::parser::ParseError::SyntaxError(m, line)) => {
                throw!(self, SyntaxError, "{m} (line {line})")
            }
            Err(crate::parser::ParseError::Unsupported(u)) => {
                throw!(self, SyntaxError, "unsupported: {u}")
            }
            Err(crate::parser::ParseError::LimitExceeded(l)) => {
                throw!(self, RangeError, "eval: {l}")
            }
        };
        let code = match crate::compiler::compile_eval(&prog, Some(cap)) {
            Ok(c) => c,
            Err(crate::compiler::CompileError::SyntaxError(m)) => throw!(self, SyntaxError, "{m}"),
            Err(crate::compiler::CompileError::Unsupported(u)) => {
                throw!(self, SyntaxError, "unsupported: {u}")
            }
        };
        let caller = self.frames.last().unwrap();
        let (env, this, nt, home, callee) = (
            caller.env,
            caller.this.clone(),
            caller.new_target.clone(),
            caller.home,
            caller.callee,
        );
        self.run_eval_code(code, Some(env), this, nt, home, callee)
    }

    /// Run compiled eval code in a fresh environment whose parent is `parent`.
    pub fn run_eval_code(
        &mut self,
        code: Rc<FuncCode>,
        parent: Option<ObjRef>,
        this: Value,
        new_target: Value,
        home: Option<ObjRef>,
        callee: Option<ObjRef>,
    ) -> Result<Value, Abrupt> {
        let mut slots = vec![Value::Undefined; code.nslots];
        for s in &code.tdz_slots {
            slots[*s as usize] = Value::Empty;
        }
        let env = self.alloc(
            None,
            Kind::Env {
                slots,
                parent,
                dynamic: None,
            },
        );
        if self.frames.len() >= self.limits.max_frames || self.native_depth > 200 {
            throw!(self, RangeError, "Maximum call stack size exceeded");
        }
        let base = self.frames.len();
        let stack_base = self.stack.len();
        self.frames.push(Frame {
            code,
            pc: 0,
            env,
            this,
            callee,
            construct: None,
            handlers: vec![],
            stack_base,
            new_target,
            home,
        });
        self.native_depth += 1;
        let r = self.run(base);
        self.native_depth -= 1;
        r
    }

    /// ClearKeptObjects (9.10.3).
    pub fn clear_kept_objects(&mut self) {
        self.kept_alive.clear();
    }

    /// Value of a global property installed by the realm (no getters involved).
    pub fn get_own_global(&self, name: &str) -> Value {
        self.heap
            .get(self.global)
            .props
            .get(&key(name))
            .cloned()
            .unwrap_or(Value::Undefined)
    }

    /// Backtracking steps one RegExp execution may take: a share of the realm's step budget.
    pub fn regexp_step_budget(&self) -> u64 {
        self.limits
            .max_steps
            .saturating_sub(self.steps)
            .clamp(1_000_000, 20_000_000)
    }

    /// IteratorStepValue on an IterRec: Some(value), or None when done. Any abrupt completion
    /// from the iterator marks the record done (so it is not closed afterwards).
    fn iter_rec_step(&mut self, r: ObjRef) -> Result<Option<Value>, Abrupt> {
        let (iter, next) = match &self.heap.get(r).kind {
            Kind::IterRec { done: true, .. } => return Ok(None),
            Kind::IterRec { iter, next, .. } => (iter.clone(), next.clone()),
            _ => unreachable!(),
        };
        let rec = crate::builtins_array::IterRecord {
            iterator: iter,
            next,
        };
        let res = crate::builtins_array::iterator_step_value(self, &rec);
        if !matches!(res, Ok(Some(_))) {
            if let Kind::IterRec { done, .. } = &mut self.heap.get_mut(r).kind {
                *done = true;
            }
        }
        res
    }

    /// GetTemplateObject (13.2.8.4): one frozen template array per site, cached per realm.
    fn template_object(&mut self, site: Rc<crate::ast::TemplateSite>) -> Result<Value, Abrupt> {
        let id = Rc::as_ptr(&site) as usize;
        if let Some((_, o)) = self.template_cache.get(&id) {
            return Ok(Value::Obj(*o));
        }
        let cooked: Vec<Value> = site
            .cooked
            .iter()
            .map(|c| match c {
                Some(s) => Value::Str(s.clone().into()),
                None => Value::Undefined,
            })
            .collect();
        let raw: Vec<Value> = site
            .raw
            .iter()
            .map(|s| Value::Str(s.clone().into()))
            .collect();
        let t = self.new_array(cooked);
        self.temp_roots.push(Value::Obj(t));
        let r = self.new_array(raw);
        self.temp_roots.push(Value::Obj(r));
        let res = (|| {
            self.set_integrity_level(r, true)?;
            self.heap
                .get_mut(t)
                .props
                .define(key("raw"), Value::Obj(r), 0);
            self.set_integrity_level(t, true)
        })();
        self.temp_roots.truncate(self.temp_roots.len() - 2);
        res?;
        self.template_cache.insert(id, (site, t));
        Ok(Value::Obj(t))
    }

    /// The record's iterator if it is not done (for IteratorClose).
    fn iter_rec_open(&self, r: ObjRef) -> Option<crate::builtins_array::IterRecord> {
        match &self.heap.get(r).kind {
            Kind::IterRec {
                iter,
                next,
                done: false,
                ..
            } => Some(crate::builtins_array::IterRecord {
                iterator: iter.clone(),
                next: next.clone(),
            }),
            _ => None,
        }
    }

    /// Enumerable string keys of `o` and its prototypes, shadowed keys excluded.
    fn for_in_keys(&mut self, o: ObjRef) -> Result<Vec<Key>, Abrupt> {
        let mut seen: std::collections::HashSet<Key> = std::collections::HashSet::new();
        let mut out = vec![];
        let mut cur = Some(o);
        while let Some(c) = cur {
            for k in self.x_own_property_keys(c)? {
                let PKey::S(s) = &k else { continue };
                if seen.contains(s) {
                    continue;
                }
                let d = self.x_get_own_property(c, &k)?;
                if d.is_none() {
                    continue;
                }
                seen.insert(s.clone());
                if d.is_some_and(|d| d.enumerable == Some(true)) {
                    out.push(s.clone());
                }
            }
            cur = self.x_get_prototype_of(c)?;
        }
        Ok(out)
    }

    /// CopyDataProperties (7.3.25).
    pub fn copy_data_properties(
        &mut self,
        target: ObjRef,
        src: &Value,
        excl: &[PKey],
    ) -> Result<(), Abrupt> {
        if matches!(src, Value::Undefined | Value::Null) {
            return Ok(());
        }
        let from = self.to_object(src)?;
        self.temp_roots.push(Value::Obj(from));
        let r = (|| {
            for k in self.x_own_property_keys(from)? {
                if excl.contains(&k) {
                    continue;
                }
                if self
                    .x_get_own_property(from, &k)?
                    .is_some_and(|d| d.enumerable == Some(true))
                {
                    let v = self.get(&Value::Obj(from), &k)?;
                    self.define_own_property(
                        target,
                        k,
                        crate::props::PropDesc::data(v, DEFAULT_FLAGS),
                    )?;
                }
            }
            Ok(())
        })();
        self.temp_roots.pop();
        r
    }

    /// Name of the binding accessed by the instruction just executed in the current frame.
    fn slot_name(&self, _depth: u16, _slot: u16) -> String {
        let f = self.frames.last().unwrap();
        let c = &f.code.code;
        c.env_names
            .get(&(f.pc - 1))
            .map(|k| rust_string(&c.consts[*k as usize]))
            .unwrap_or_else(|| "variable".into())
    }
}

impl Vm {
    pub fn stats(&self) -> (usize, usize, usize) {
        (self.heap.collections, self.heap.live, self.heap.peak)
    }
}

/// Property key from a value already converted by ToKey (string or symbol).
pub fn key_of_value(v: Value) -> PKey {
    match v {
        Value::Sym(s) => PKey::Y(s),
        Value::Str(s) => PKey::S(s),
        other => unreachable!("ToKey produced {other:?}"),
    }
}

/// Canonical array index (ECMA-262 6.1.7): "0".."4294967294" without leading zeros.
/// True when assigning `v` to an array `length` of `len` would shrink it (slow path:
/// non-configurable elements may block truncation).
fn val_len_shrinks(len: usize, v: &Value) -> bool {
    matches!(v, Value::Num(n) if *n < len as f64)
}

pub fn array_index(k: &[u16]) -> Option<u32> {
    if k.is_empty() || k.len() > 10 || (k[0] == b'0' as u16 && k.len() > 1) {
        return None;
    }
    let mut v: u64 = 0;
    for &c in k {
        if !(48..=57).contains(&c) {
            return None;
        }
        v = v * 10 + (c - 48) as u64;
    }
    if v >= u32::MAX as u64 {
        return None;
    }
    Some(v as u32)
}

pub fn to_uint32(n: f64) -> u32 {
    if !n.is_finite() {
        return 0;
    }
    let t = n.trunc();
    let m = t.rem_euclid(4294967296.0);
    m as u32
}

fn is_js_ws(c: u16) -> bool {
    matches!(
        c,
        9 | 10 | 11 | 12 | 13 | 32 | 0xa0 | 0x1680 | 0x2000
            ..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff
    )
}

pub fn trim_js(s: &[u16]) -> &[u16] {
    let a = s.iter().position(|c| !is_js_ws(*c)).unwrap_or(s.len());
    let b = s
        .iter()
        .rposition(|c| !is_js_ws(*c))
        .map(|i| i + 1)
        .unwrap_or(a);
    &s[a..b.max(a)]
}

/// StringToNumber (ECMA-262 7.1.4.1.1).
pub fn string_to_number(s: &[u16]) -> f64 {
    let t = trim_js(s);
    if t.is_empty() {
        return 0.0;
    }
    let Ok(st) = String::from_utf16(t) else {
        return f64::NAN;
    };
    let lower = st.to_ascii_lowercase();
    for (p, r) in [("0x", 16), ("0o", 8), ("0b", 2)] {
        if let Some(d) = lower.strip_prefix(p) {
            if d.is_empty() || !d.chars().all(|c| c.is_digit(r)) {
                return f64::NAN;
            }
            return d
                .chars()
                .fold(0.0, |a, c| a * r as f64 + c.to_digit(r).unwrap() as f64);
        }
    }
    match st.as_str() {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    // StrDecimalLiteral: digits, optional fraction, optional exponent. Rust's parser also accepts
    // "inf"/"nan"/"infinity", which JS does not, so validate the shape first.
    let b = st.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let ds = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let mut digits = i - ds;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        let fs = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        digits += i - fs;
    }
    if digits == 0 {
        return f64::NAN;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        let es = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == es {
            return f64::NAN;
        }
    }
    if i != b.len() {
        return f64::NAN;
    }
    let norm = if st.ends_with('.') || st.contains(".e") || st.contains(".E") {
        st.replacen('.', ".0", 1)
    } else {
        st.clone()
    };
    let norm = if norm.starts_with('.') || norm.starts_with("-.") || norm.starts_with("+.") {
        norm.replacen('.', "0.", 1)
    } else {
        norm
    };
    norm.parse::<f64>().unwrap_or(f64::NAN)
}
