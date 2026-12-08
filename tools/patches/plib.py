"""Apply several whitespace-insensitive replacements to one file atomically.

patch(path, [(old, new), ...]): every `old` must match exactly once (see wsub._pattern);
nothing is written unless all replacements apply.
"""
import re
import sys
import os

sys.path.insert(0, os.path.dirname(__file__))
from wsub import _pattern  # noqa: E402


def patch(path, pairs):
    s = open(path).read()
    for old, new in pairs:
        pat = re.compile(_pattern(old))
        found = list(pat.finditer(s))
        if len(found) != 1:
            raise SystemExit(f"{path}: expected 1 match, found {len(found)} for:\n{old[:200]}")
        m = found[0]
        s = s[: m.start()] + new + s[m.end():]
    open(path, "w").write(s)
