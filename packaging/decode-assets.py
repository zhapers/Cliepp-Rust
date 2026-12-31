#!/usr/bin/env python3
"""Decode binary static assets stored as text `.b64` in this repo.

The Muse GitHub App snapshot push only carries UTF-8 text, so the woff2
fonts and cliepp.png/.ico live in `static/` as `<name>.b64`. This script
(stdlib only) decodes each one back to its original location next to the
`.b64` file, e.g. `static/fonts/x.woff2.b64` -> `static/fonts/x.woff2`.
Decoded files are gitignored; run this before packaging or local dev.
"""
import base64
import hashlib
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
STATIC = ROOT / "static"


def main() -> int:
    sources = sorted(STATIC.rglob("*.b64"))
    if not sources:
        print(f"no .b64 files under {STATIC}", file=sys.stderr)
        return 1
    for src in sources:
        dst = src.with_suffix("")  # strip only the trailing .b64
        try:
            data = base64.b64decode(src.read_bytes(), validate=False)
        except Exception as error:
            print(f"{src}: invalid base64: {error}", file=sys.stderr)
            return 1
        dst.parent.mkdir(parents=True, exist_ok=True)
        dst.write_bytes(data)
        print(f"{dst.relative_to(ROOT)} {len(data)} bytes "
              f"sha256={hashlib.sha256(data).hexdigest()}")
    print(f"decoded {len(sources)} assets")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
