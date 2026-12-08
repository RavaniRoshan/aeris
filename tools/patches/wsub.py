"""Whitespace-insensitive search/replace for source patches (rustfmt reflows code).

Usage from Python:  from wsub import wsub; wsub(path, old, new)
The match treats any run of whitespace in `old` as `\\s*` and also allows optional trailing
commas before closing brackets, so patches written against unformatted code still apply.
Raises if `old` is not found exactly once.
"""
import re


def _pattern(old: str) -> str:
    out = []
    for tok in re.split(r"(\s+)", old.strip()):
        if not tok:
            continue
        if tok.isspace():
            out.append(r"\s*")
        else:
            esc = re.escape(tok)
            out.append(esc)
    pat = "".join(out)
    # allow rustfmt-inserted trailing commas: "x }" may appear as "x, }"
    pat = re.sub(r"(\\s\*)(\\\}|\\\)|\\\])", r",?\1\2", pat)
    return pat


def wsub(path: str, old: str, new: str, count: int = 1) -> None:
    s = open(path).read()
    pat = re.compile(_pattern(old))
    found = list(pat.finditer(s))
    if len(found) != count:
        raise SystemExit(f"{path}: expected {count} match(es), found {len(found)} for: {old[:80]!r}")
    s = pat.sub(lambda m: new, s, count=count)
    open(path, "w").write(s)
