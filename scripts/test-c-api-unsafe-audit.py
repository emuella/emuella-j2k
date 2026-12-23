#!/usr/bin/env python3
"""Regression probes for the C ABI unsafe inventory gate."""
import importlib.util
import json
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parent.parent
SPEC = importlib.util.spec_from_file_location("audit", ROOT / "scripts/audit-c-api-unsafe.py")
audit = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(audit)


class UnsafeInventoryTests(unittest.TestCase):
    def setUp(self):
        self.files = audit.sources()
        self.source = self.files["src/lib.rs"]
        self.expected = json.loads(audit.INVENTORY.read_text())

    def audit(self, source, name="src/lib.rs"):
        audit.audit(self.files | {name: source}, self.expected)

    def test_reviewed_inventory(self):
        audit.audit(self.files, self.expected)

    def test_new_operation_in_encoding(self):
        encode = self.files["src/encode.rs"]
        for anchor in ("unsafe { slice::from_raw_parts(pointer, count) }", "unsafe { write_pieces(&writer, &encoded.bytes) }"):
            with self.subTest(anchor=anchor):
                self.assertIn(anchor, encode)
                changed = encode.replace(anchor, anchor + "; unsafe { pointer.read_volatile() }", 1)
                with self.assertRaises(ValueError):
                    self.audit(changed, "src/encode.rs")

    def test_new_source_file_requires_review(self):
        with self.assertRaises(ValueError):
            self.audit("#[cfg(test)]\nmod tests;", "src/new.rs")

    def test_new_operation_before_and_after_decode_test_hook(self):
        for anchor in ("unsafe { pointer.read() }", "unsafe { checked_copy(destination, &error.message) }"):
            with self.subTest(anchor=anchor):
                self.assertIn(anchor, self.source)
                changed = self.source.replace(anchor, anchor + "; unsafe { pointer.read_volatile() }", 1)
                with self.assertRaises(ValueError):
                    self.audit(changed)

    def test_addition_inside_existing_delegation_block(self):
        anchor = "unsafe { checked_read(source, \"source\") }"
        self.assertIn(anchor, self.source)
        changed = self.source.replace(anchor, 'unsafe { pointer.read_volatile(); checked_read(source, "source") }', 1)
        with self.assertRaises(ValueError):
            self.audit(changed)

    def test_nested_block_requires_review(self):
        changed = self.source.replace("unsafe { pointer.read() }", "unsafe { { pointer.read() } }", 1)
        with self.assertRaises(ValueError):
            self.audit(changed)


if __name__ == "__main__":
    unittest.main()
