"""Whitespace-insensitive search/replace for source patches (rustfmt reflows code).

Usage from Python:  from wsub import wsub; wsub(path, old, new)
The match treats any run of whitespace in `old` as `\\s*` and also allows optional trailing
commas before closing brackets, so patches written against unformatted code still apply.
Raises if `old` is not found exactly once.
"""
import re


def _pattern(old: str) -> str:
    """Token-level pattern: identifiers keep their boundaries, punctuation may be surrounded by
    any whitespace, and a trailing comma may precede any closing bracket."""
    toks = re.findall(r"\w+|\s+|.", old.strip(), re.S)
    out = []
    prev_word = False
    pending_ws = False
    for tok in toks:
        if tok.isspace():
            pending_ws = True
            continue
        word = bool(re.match(r"\w", tok))
        if out:
            if word and prev_word:
                out.append(r"\s+")
            else:
                out.append(r"\s*")
        if tok in ")]}":
            out.append(r",?\s*")
        out.append(re.escape(tok))
        prev_word = word
        pending_ws = False
    return "".join(out)


def wsub(path: str, old: str, new: str, count: int = 1) -> None:
    s = open(path).read()
    pat = re.compile(_pattern(old))
    found = list(pat.finditer(s))
    if len(found) != count:
        raise SystemExit(f"{path}: expected {count} match(es), found {len(found)} for: {old[:80]!r}")
    s = pat.sub(lambda m: new, s, count=count)
    open(path, "w").write(s)
