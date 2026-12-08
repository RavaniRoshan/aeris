# ADR 0002: DOM ownership

Status: accepted for M1.

Decision: Nodes live in a per-document arena (`Vec` of slots) addressed by `NodeId { index, generation }`. Stale ids are rejected, never dereferenced. No `Rc<RefCell>` graph and no unsafe. Parser output is separate from DOM storage.

Alternatives: Rc/Weak tree (cycles, borrow panics); raw pointers (unsafe, violates forbid(unsafe_code)).

Falsification: tests show a freed slot's old id returns None after reuse; revisit at M5 if JS GC tracing needs cheaper handles.
