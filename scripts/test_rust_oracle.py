"""Offline tests for the optional Rust audit tooling."""
import importlib.util
from pathlib import Path
import tempfile
import unittest


class OracleTest(unittest.TestCase):
    def test_generic_calls_and_multibyte_prefix(self):
        path = Path(__file__).with_name("rust-oracle.py")
        spec = importlib.util.spec_from_file_location("oracle", path)
        oracle = importlib.util.module_from_spec(spec)
        try:
            spec.loader.exec_module(oracle)
        except ModuleNotFoundError as error:
            if error.name not in {"tree_sitter", "tree_sitter_rust"}:
                raise
            self.skipTest("install the optional Rust audit dependencies")
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            source = root / "build.rs"
            text = 'fn f() { let _ = "🦀"; x.run::<T>(m::cb); m::run(); }'
            source.write_text(text, encoding="utf-8")
            names, functions = oracle.inventory(root)
            self.assertEqual(functions, [(source.as_uri(), 0, 3)])
            method = names[source.as_uri(), 0, 25]
            self.assertEqual(method["column"], 27)
            self.assertEqual(method["caller"], 3)
            self.assertEqual(method["kind"], "method")
            self.assertEqual([v["kind"] for v in names.values() if v["name"] == "run"],
                             ["method", "qualified"])
            self.assertEqual([v["kind"] for v in names.values() if v["name"] == "cb"],
                             ["callback"])
            source.write_text("trait T { fn run() {} } impl T for X { fn run() {} }", encoding="utf-8")
            names, functions = oracle.inventory(root)
            self.assertEqual(len(functions), 2)
            self.assertFalse(oracle.is_use(names[functions[1]]))
