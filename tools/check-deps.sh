#!/usr/bin/env bash
# ADR 0001 falsification check: fail if a forbidden engine appears in the dependency graph.
set -euo pipefail
deny='^(servo|mozjs|v8|rusty_v8|cef|wry|webkit2gtk|boa_engine|nova_vm|deno_core|blink)'
if cargo tree --workspace --prefix none 2>/dev/null | awk '{print $1}' | grep -E "$deny"; then
  echo "FORBIDDEN dependency found" >&2; exit 1
fi
echo "dependency denylist: clean"
