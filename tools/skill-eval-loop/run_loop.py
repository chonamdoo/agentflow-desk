#!/usr/bin/env python3
from __future__ import annotations

import importlib.util
import sys
from pathlib import Path

PACKAGE_DIR = Path(__file__).resolve().parent
PACKAGE_NAME = "skill_eval_loop"


def _load_cli_main():
    if PACKAGE_NAME not in sys.modules:
        init_spec = importlib.util.spec_from_file_location(
            PACKAGE_NAME,
            PACKAGE_DIR / "__init__.py",
            submodule_search_locations=[str(PACKAGE_DIR)],
        )
        if init_spec is None or init_spec.loader is None:
            raise RuntimeError(f"Failed to load package from {PACKAGE_DIR}")
        pkg = importlib.util.module_from_spec(init_spec)
        sys.modules[PACKAGE_NAME] = pkg
        init_spec.loader.exec_module(pkg)
    cli_mod = __import__(f"{PACKAGE_NAME}.cli", fromlist=["main"])
    return cli_mod.main


if __name__ == "__main__":
    raise SystemExit(_load_cli_main()(sys.argv[1:]))
