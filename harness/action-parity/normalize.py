#!/usr/bin/env python3
"""Volatile-field normalizer for oracle board texts.

Empirically (2026-07-09, pcbnew 9.0.2 SaveDocumentToString + file save):
  * The post-ACTION board text is byte-deterministic across cold sessions
    (rotate/flip/etc. mutate items in place, keeping UUIDs) -> raw compare is
    enough for both determinism and pre-vs-after semantics.
  * UNDO restores geometry exactly but BOARD_COMMIT regenerates the UUIDs of the
    affected footprint's child items (it swaps in a cloned pre-image whose
    children get fresh KIIDs). So the pre-vs-after-undo round-trip must compare
    UUID-canonicalized text.
  * KiCad 9 s-expr carries NO timestamps (tstamp was replaced by uuid); version
    / generator / generator_version are fixed strings. UUIDs are the only
    volatile field observed.

The normalizer canonicalizes every UUID token to a positional placeholder
(uuid-000001, ... in order of first appearance), so structurally-identical
boards compare equal regardless of UUID regeneration. This is a *comparison*
transform only; recorded oracle refs keep their raw text.
"""

import re

# canonical 8-4-4-4-12 hex uuid
_UUID_RE = re.compile(
    r"[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-"
    r"[0-9a-fA-F]{4}-[0-9a-fA-F]{12}")


def canonicalize_uuids(text):
    """Replace each distinct UUID with uuid-NNNNNN in order of first appearance."""
    mapping = {}

    def repl(m):
        u = m.group(0)
        if u not in mapping:
            mapping[u] = f"uuid-{len(mapping) + 1:06d}"
        return mapping[u]

    return _UUID_RE.sub(repl, text)


def normalize(text):
    """Full normalization for oracle comparison (currently: UUID canonicalization)."""
    return canonicalize_uuids(text)


def equal_normalized(a, b):
    return normalize(a) == normalize(b)


if __name__ == "__main__":
    import sys
    a = open(sys.argv[1]).read()
    b = open(sys.argv[2]).read()
    print("raw equal:", a == b)
    print("normalized equal:", equal_normalized(a, b))
