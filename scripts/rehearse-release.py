#!/usr/bin/env python3
"""Rehearse the 0.1.0 selection offline using the extracted hosted uploads."""

import argparse
import json
import sys
import tarfile
import zipfile
from pathlib import Path

sys.dont_write_bytecode = True

from release_transfer import rehearse  # noqa: E402


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("root", type=Path)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("--sha256", required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--tree", required=True)
    args = parser.parse_args()
    try:
        report = rehearse(args.root, args.manifest.read_bytes(), args.sha256, args.commit, args.tree)
    except (OSError, ValueError, TypeError, AttributeError, KeyError, EOFError,
            tarfile.TarError, zipfile.BadZipFile) as error:
        parser.exit(1, f"release rehearsal failed: {error}\n")
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
