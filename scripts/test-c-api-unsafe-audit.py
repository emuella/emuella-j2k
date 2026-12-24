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
        for anchor in ("unsafe { slice::from_raw_parts(pointer, count) }", "unsafe { write_pieces(&writer, 0, &encoded.bytes) }"):
            with self.subTest(anchor=anchor):
                self.assertIn(anchor, encode)
                changed = encode.replace(anchor, anchor + "; unsafe { pointer.read_volatile() }", 1)
                with self.assertRaises(ValueError):
                    self.audit(changed, "src/encode.rs")

    def test_new_source_file_requires_review(self):
        with self.assertRaises(ValueError):
            self.audit("#[cfg(test)]\nmod tests;", "src/new.rs")

    def test_production_after_a_test_module_is_refused(self):
        added = "\npub fn after(pointer: *const u8) -> u8 {\n    unsafe { pointer.read() }\n}\n"
        for name in ("src/lib.rs", "src/encode.rs"):
            for text in (added, "\npub const AFTER: u8 = 0;\n"):
                with self.subTest(name=name, text=text), self.assertRaisesRegex(ValueError, "follows"):
                    self.audit(self.files[name] + text, name)

    def test_production_in_a_file_named_for_tests_is_refused(self):
        for name in ("src/tests.rs", "src/raw/tests.rs", "src/encode/deeper/tests.rs"):
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, "not the test module"):
                self.audit("pub unsafe fn read(p: *const u8) -> u8 { unsafe { p.read() } }", name)
        encode = self.files["src/encode.rs"]
        module = "#[cfg(test)]\npub(crate) mod tests;"
        self.assertIn(module, encode)
        for declared in ("mod tests;", "pub mod tests;", "#[cfg(not(test))]\nmod tests;"):
            changed = encode.replace(module, declared)
            with self.subTest(declared=declared), self.assertRaises(ValueError):
                self.audit(changed, "src/encode.rs")

    def test_production_that_names_another_file_is_refused(self):
        for text in ('#[path = "encode/tests.rs"]\nmod other;\n', 'include!("encode/tests.rs");\n',
                     '#[cfg_attr(not(test), path = "encode/tests.rs")]\nmod other;\n'):
            with self.subTest(text=text), self.assertRaisesRegex(ValueError, "names another"):
                self.audit(self.source.replace("mod encode;\n", "mod encode;\n" + text, 1))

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
