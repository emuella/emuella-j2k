#!/usr/bin/env python3
"""Check the reviewed inventory of production C ABI unsafe block bodies."""
import collections
import json
from pathlib import Path
import re
import sys


CRATE = Path(__file__).resolve().parent.parent / "crates/emuella-j2k-capi"
INVENTORY = Path(__file__).resolve().parent / "c-api-unsafe-inventory.json"


def sources():
    """Every production source file of the crate by name, so that a new one fails."""
    return {
        path.relative_to(CRATE).as_posix(): path.read_text()
        for path in sorted((CRATE / "src").rglob("*.rs"))
        if path.name != "tests.rs"
    }


def inventory(source):
    # A cfg(test) is also inside production functions, so use the test module.
    production, *tests = re.split(r"#\[cfg\(test\)\]\nmod tests[ ;]", source)
    if len(tests) != 1:
        raise ValueError("C ABI test-module boundary changed")
    # The boundary deliberately uses simple, non-nested unsafe expressions.
    # Fail closed on a new block shape; this is an inventory, not a Rust parser.
    blocks = re.findall(r"\bunsafe\s*\{([^{}]*)\}", production)
    if len(blocks) != len(re.findall(r"\bunsafe\s*\{", production)):
        raise ValueError("unrecognised C ABI unsafe block shape")
    return collections.Counter(" ".join(block.split()) for block in blocks)


def audit(files, expected):
    if files.keys() != expected.keys():
        raise ValueError("C ABI source files changed; review and update the inventory")
    for name, source in files.items():
        if inventory(source) != collections.Counter(expected[name]):
            raise ValueError(
                f"C ABI unsafe block inventory of {name} changed; review and update the inventory"
            )


def main():
    audit(sources(), json.loads(INVENTORY.read_text()))


if __name__ == "__main__":
    try:
        main()
    except ValueError as error:
        sys.exit(str(error))
