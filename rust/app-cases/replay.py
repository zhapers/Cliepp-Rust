#!/usr/bin/env python3
"""Replay kasus HTTP terekam (app-cases/http/*.json) lawan server Rust.

Pakai: replay.py http://127.0.0.1:PORT <CLIPX_HOME server>
Server harus jalan dengan CLIPX_HOME kosong baru; kasus berurutan
(tulis-baca-hapus satu sesi). Placeholder id/timestamp/path dinormalisasi
seperti saat rekam. Keluar 0 hanya bila semua cocok persis.
"""
import hashlib
import json
import pathlib
import re
import sys
import urllib.error
import urllib.request

BASE = sys.argv[1].rstrip("/")
HOME = sys.argv[2]
CASES = sorted(pathlib.Path(__file__).parent.glob("http/*.json"))
learned = {}  # placeholder -> nilai nyata dari respons create


def normalize(value):
    if isinstance(value, str):
        value = value.replace(HOME, "<CLIPX_HOME>")
        for placeholder, real in learned.items():
            value = value.replace(real, placeholder)
        return re.sub(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(:\d{2})?(\.\d+)?(Z|[+-]\d{2}:?\d{2})?",
                      "<timestamp>", value)
    if isinstance(value, list):
        return [normalize(v) for v in value]
    if isinstance(value, dict):
        out = {}
        for key, item in value.items():
            if key == "drives":
                out[key] = "<volatile>"
            elif key in ("total_bytes", "free_bytes"):
                out[key] = "<volatile>"
            else:
                out[key] = normalize(item)
        return out
    return value


def learn(case, body):
    # id hasil create dipakai kasus berikutnya lewat placeholder.
    if not isinstance(body, dict):
        return
    for placeholder, key in (("<skill-id>", None), ("<layout-preset-id>", None),
                             ("<split-preset-id>", None)):
        expected = json.dumps(case.get("body"))
        if placeholder not in expected:
            continue
        real = None
        if isinstance(body.get("item"), dict):
            real = body["item"].get("id")
        elif isinstance(body.get("id"), str):
            real = body["id"]
        if real:
            learned[placeholder] = real


def main():
    passed, failed = 0, []
    for path in CASES:
        case = json.loads(path.read_text())
        url_path = case["path"]
        for placeholder, real in learned.items():
            url_path = url_path.replace(placeholder, real)
        data = None
        headers = {}
        if case.get("request_body") is not None:
            data = json.dumps(case["request_body"]).encode()
            headers["Content-Type"] = "application/json"
        request = urllib.request.Request(BASE + url_path, data=data,
                                         headers=headers, method=case["method"])
        try:
            with urllib.request.urlopen(request) as response:
                status, raw = response.status, response.read()
                ctype = response.headers.get_content_type()
        except urllib.error.HTTPError as error:
            status, raw = error.code, error.read()
            ctype = error.headers.get_content_type()
        learn(case, json.loads(raw) if raw[:1] in b"[{" else None)
        ok = status == case["status"]
        detail = ""
        omitted = case.get("body_omitted")
        if omitted:
            ok = ok and len(raw) == omitted["bytes"] and \
                hashlib.sha256(raw).hexdigest() == omitted["sha256"]
            detail = f"bytes {len(raw)} vs {omitted['bytes']}"
        elif isinstance(case.get("body"), (dict, list)):
            try:
                got = normalize(json.loads(raw))
            except ValueError:
                got = None
            ok = ok and got == normalize(case["body"])
            if got != normalize(case["body"]):
                detail = f"body beda: {json.dumps(got)[:200]}"
        else:
            ok = ok and raw.decode("utf-8", "replace") == case.get("body")
        if ok:
            passed += 1
        else:
            failed.append(f"{path.name}: status {status} vs {case['status']} {detail}")
    print(f"replay {passed}/{len(CASES)} cocok persis")
    for line in failed:
        print("GAGAL", line)
    return 0 if not failed else 1


if __name__ == "__main__":
    raise SystemExit(main())
