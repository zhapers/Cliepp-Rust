#!/usr/bin/env python3
"""Hitung obligations rust-anything dengan kasus HTTP kanonis repo ini.

Kasus HTTP kanonis hanya satu lokasi: `rust/app-cases/http/*.json` di repo
Cliepp-Rust ini. Tool `rust-anything obligations` membaca source Python
asli plus kasus formatnya sendiri (`http/<nama>.toml` + `<nama>.body` +
manifest `rust-anything.json`), jadi script ini men-stage salinan sementara:
`clipx/` dari repo asli (read-only, tidak diubah), `obligations-source.toml`
(scope clipx/, ADR-011), dan kasus JSON yang dikonversi ke format tool.
Stage dihapus sesudahnya; tidak ada salinan kasus kedua yang menetap.

Konversi hanya untuk penghitungan obligations (method/path/status yang
dihitung tool). Body hasil konversi adalah JSON ternormalisasi dari kasus
kanonis, bukan byte mentah respons asli, jadi jangan pakai stage ini untuk
replay byte-for-byte.

Pakai:
    python3 rust/obligations.py [--original ~/workspace/projects/Cliepp-Python]

Exit code mengikuti `obligations --check`: 1 selama masih ada blocker.
Tidak ada waive/attest/bind di script ini; itu keputusan Sul.
"""
import argparse
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent  # rust/
CASES = HERE / "app-cases" / "http"


def toml_str(value: str) -> str:
    # JSON string syntax is valid TOML basic-string syntax for our inputs.
    return json.dumps(value, ensure_ascii=True)


def convert_cases(stage_http: Path) -> list[str]:
    stage_http.mkdir(parents=True)
    recorded = []
    for case_file in sorted(CASES.glob("[0-9]*.json")):
        case = json.loads(case_file.read_text(encoding="utf-8"))
        name = case_file.stem
        lines = ["[request]",
                 f"method = {toml_str(case['method'])}",
                 f"path = {toml_str(case['path'])}"]
        if case.get("request_body") is not None:
            body = json.dumps(case["request_body"], ensure_ascii=False)
            lines.append(f"body = {toml_str(body)}")
            lines += ["", "[request.headers]",
                      'content-type = "application/json"']
        lines += ["", "[response]",
                  f"status = {case['status']}",
                  "optional_headers = []",
                  "", "[response.headers]",
                  f"content-type = {toml_str(case['content_type'])}", ""]
        (stage_http / f"{name}.toml").write_text("\n".join(lines), encoding="utf-8")
        body = case.get("body")
        if body is None:
            text = ""  # body_omitted di kasus kanonis (HTML/WAV besar)
        elif isinstance(body, str):
            text = body
        else:
            text = json.dumps(body, ensure_ascii=False)
        (stage_http / f"{name}.body").write_text(text, encoding="utf-8")
        recorded.append(name)
    return recorded


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--original", type=Path,
                        default=HERE.parent.parent / "Cliepp-Python",
                        help="repo Python asli (read-only)")
    parser.add_argument("--tool", default=str(Path.home() / ".cargo/bin/rust-anything"))
    args = parser.parse_args()
    if not (args.original / "clipx").is_dir():
        print(f"clipx/ tidak ada di {args.original}", file=sys.stderr)
        return 2

    with tempfile.TemporaryDirectory(prefix="cliepp-obligations-") as tmp:
        stage = Path(tmp)
        shutil.copytree(args.original / "clipx", stage / "clipx",
                        ignore=shutil.ignore_patterns("__pycache__"))
        (stage / "rust").mkdir()
        shutil.copy(HERE / "obligations-source.toml",
                    stage / "rust" / "obligations-source.toml")
        recorded = convert_cases(stage / "rust" / "app-cases" / "http")
        manifest = {"schema": "rust-anything/app-cases@1", "name": "clipx",
                    "run": ["python3", "-m", "clipx", "app"],
                    "timeout_secs": 30, "http": {}, "recorded": recorded}
        (stage / "rust" / "app-cases" / "rust-anything.json").write_text(
            json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
        print(f"kasus HTTP dikonversi ke stage: {len(recorded)}")

        evidence = subprocess.run(
            [args.tool, "obligations", str(stage), "--evidence",
             "--json", "--detail", "summary"],
            capture_output=True, text=True)
        if evidence.returncode != 0:
            print(evidence.stdout[-2000:], evidence.stderr[-2000:], file=sys.stderr)
            return evidence.returncode
        report = json.loads(evidence.stdout)
        print(f"sumber tool: {report['sources']}")
        total_uncovered = 0
        for fam in report["families"]:
            total_uncovered += fam["uncovered"]
            print(f"{fam['family']:12} matched={fam['matched']} "
                  f"declared={fam['declared']} uncovered={fam['uncovered']} "
                  f"total={fam['total']}")
        print(f"uncovered total: {total_uncovered}")

        check = subprocess.run(
            [args.tool, "obligations", str(stage), "--check",
             "--json", "--detail", "summary"],
            capture_output=True, text=True)
        standing = json.loads(check.stdout)
        blocking = standing["blocking"]
        print(f"blocking families (belum attest): {len(blocking['families'])}; "
              f"waived={len(standing['waived'])} attested={len(standing['attested'])}; "
              f"--check exit={check.returncode}")
        print(f"blocker lift total: {total_uncovered + len(blocking['families'])} "
              f"(uncovered + families)")
        return check.returncode


if __name__ == "__main__":
    raise SystemExit(main())
