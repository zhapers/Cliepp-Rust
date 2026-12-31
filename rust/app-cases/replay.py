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

# Mock provider wave 3: respons berurutan sama seperti saat rekam.
MOCK_RESPONSES = {
    "/v1/models": [(200, {"data": [{"id": "models/zeta"}, {"id": "alpha"}, {"id": "alpha"}]}),
                   (401, {"error": "bad key"})],
    "/v1/chat/completions": [(200, {"choices": [{"message": {"content": "OK"}}],
                                     "usage": {"prompt_tokens": 5, "completion_tokens": 1}}),
                              (401, {"error": {"message": "invalid api key"}}),
                              (200, {"choices": [{"message": {"content": "OK"}}]})],
}
MOCK_BASE = None


def start_mock():
    global MOCK_BASE
    import threading
    from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

    class Mock(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def _handle(self):
            length = int(self.headers.get("Content-Length") or 0)
            self.rfile.read(length)
            queue = MOCK_RESPONSES.get(self.path, [])
            status, body = queue.pop(0) if queue else (404, {"error": "no mock"})
            raw = json.dumps(body).encode()
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

        do_GET = _handle
        do_POST = _handle

    server = ThreadingHTTPServer(("127.0.0.1", 0), Mock)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    MOCK_BASE = f"http://127.0.0.1:{server.server_address[1]}/v1"

HOME = sys.argv[2]
CASES = sorted(pathlib.Path(__file__).parent.glob("http/*.json"))
learned = {}  # placeholder -> nilai nyata dari respons create


def normalize(value):
    if isinstance(value, str):
        value = value.replace(HOME, "<CLIPX_HOME>")
        if MOCK_BASE:
            value = value.replace(MOCK_BASE, "<MOCK>")
        for placeholder, real in learned.items():
            value = value.replace(real, placeholder)
        value = re.sub(r"-([0-9a-f]{8})\.(srt|ass)", r"-<rand>.\2", value)
        value = re.sub(r"0x[0-9a-f]+", "0x<ptr>", value)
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
                             ("<split-preset-id>", None), ("<job-id>", None),
                             ("<clip-id>", None), ("<clip2-id>", None),
                             ("<folder-id>", None)):
        expected = json.dumps(case.get("body"))
        if placeholder not in expected or placeholder in learned:
            continue
        real = None
        if isinstance(body.get("item"), dict):
            real = body["item"].get("id")
        elif isinstance(body.get("folder"), dict):
            real = body["folder"].get("id")
        elif isinstance(body.get("job"), dict):
            real = body["job"].get("id")
        elif isinstance(body.get("id"), str):
            real = body["id"]
        if real:
            learned[placeholder] = real


def main():
    start_mock()
    # Fixture wave 4: file GGML lokal palsu untuk kasus download/select lokal.
    home_path = pathlib.Path(HOME)
    home_path.mkdir(parents=True, exist_ok=True)
    (home_path / "exports").mkdir(exist_ok=True)
    (home_path / "exports" / "fake-ggml.bin").write_bytes(b"ggml")
    # Fixture wave 5: exe Windows di-rename .onnx, gerbang format harus menolak.
    (home_path / "exports" / "fake-onnx.onnx").write_bytes(b"MZ" + bytes(200))
    passed, failed = 0, []
    for path in CASES:
        if path.name.startswith("138-"):
            # Fixture wave 6: project + overlay PNG untuk estimate/overlay-media.
            import base64
            (home_path / "exports" / "overlay.png").write_bytes(base64.b64decode(
                "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8Xw8AAwMCAO+ip1sAAAAASUVORK5CYII="))
            project_dir = home_path / "projects" / "proj01"
            project_dir.mkdir(parents=True, exist_ok=True)
            (project_dir / "project.json").write_text(json.dumps({
                "id": "proj01", "name": "Fixture",
                "created": "2026-12-31T00:00:00", "updated": "2026-12-31T00:00:00",
                "status": "ready",
                "source": {"path": str(home_path / "exports" / "source.mp4"),
                           "width": 1920, "height": 1080, "duration": 10},
                "clips": [{"id": "clip01", "start": 0, "end": 5, "hook": "",
                           "description": "",
                           "overlays": [{"id": "ovl001", "kind": "image",
                                         "path": str(home_path / "exports" / "overlay.png"),
                                         "start": 0, "end": 5, "x": 0.5, "y": 0.5,
                                         "w": 0.4}]}],
                "renders": []}))
        case = json.loads(path.read_text())
        url_path = case["path"]
        for placeholder, real in learned.items():
            url_path = url_path.replace(placeholder, real)
        data = None
        headers = {}
        if case.get("request_body") is not None:
            raw_body = json.dumps(case["request_body"]).replace("<MOCK>", MOCK_BASE).replace("<CLIPX_HOME>", HOME)
            for placeholder, real in learned.items():
                raw_body = raw_body.replace(placeholder, real)
            data = raw_body.encode()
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
        if case.get("poll_until_terminal"):
            import time
            for _ in range(100):
                try:
                    current = json.loads(raw)
                except ValueError:
                    break
                if current.get("status") in ("done", "error", "cancelled"):
                    break
                time.sleep(0.1)
                poll = urllib.request.Request(BASE + url_path, method="GET")
                try:
                    with urllib.request.urlopen(poll) as response:
                        status, raw = response.status, response.read()
                except urllib.error.HTTPError as error:
                    status, raw = error.code, error.read()
                    break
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
