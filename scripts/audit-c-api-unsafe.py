#!/usr/bin/env python3
"""Check the reviewed inventory of production C ABI unsafe block bodies."""
import collections
import json
from pathlib import Path
import re
import sys


CRATE = Path(__file__).resolve().parent.parent / "crates/emuella-j2k-capi"
INVENTORY = Path(__file__).resolve().parent / "c-api-unsafe-inventory.json"


# A cfg(test) is also inside production functions, so use the test module.
BOUNDARY = re.compile(r"^#\[cfg\(test\)\]\n(?:pub\(crate\) )?mod tests([ ;])", re.M)


def sources():
    """Every source file of the crate by name, so that a new one fails."""
    return {
        path.relative_to(CRATE).as_posix(): path.read_text()
        for path in sorted((CRATE / "src").rglob("*.rs"))
    }


def is_test_file(name, files):
    """Whether a file is the test module of a source file, and of nothing else."""
    parent, _, last = name.rpartition("/")
    if last != "tests.rs":
        return False
    for owner in ("src/lib.rs",) if parent == "src" else (parent + ".rs", parent + "/mod.rs"):
        declared = BOUNDARY.search(files.get(owner, ""))
        if declared and declared[1] == ";":
            return True
    raise ValueError(f"{name} is not the test module of its parent")


def production(source):
    """What comes before the test module, after which there may be nothing."""
    found = list(BOUNDARY.finditer(source))
    if len(found) != 1:
        raise ValueError("C ABI test-module boundary changed")
    after = source[found[0].end() :]
    if found[0][1] == " ":
        # The first brace in the first column closes what was opened there.
        body, closed, after = after.partition("\n}\n")
        if not body.startswith("{") or not closed:
            raise ValueError("unrecognised C ABI test module")
    if after.strip():
        raise ValueError("C ABI source follows its test module")
    before = source[: found[0].start()]
    # Either could compile a file that this gate takes for something else.
    if re.search(r"#\s*\[\s*(?:cfg_attr\b[^\]]*)?\bpath\b|\binclude\s*!", before):
        raise ValueError("C ABI production source names another file")
    return before


def inventory(source):
    before = production(source)
    # The boundary deliberately uses simple, non-nested unsafe expressions.
    # Fail closed on a new block shape; this is an inventory, not a Rust parser.
    blocks = re.findall(r"\bunsafe\s*\{([^{}]*)\}", before)
    if len(blocks) != len(re.findall(r"\bunsafe\s*\{", before)):
        raise ValueError("unrecognised C ABI unsafe block shape")
    return collections.Counter(" ".join(block.split()) for block in blocks)


def audit(files, expected):
    files = {name: source for name, source in files.items() if not is_test_file(name, files)}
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
