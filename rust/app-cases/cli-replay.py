#!/usr/bin/env python3
"""Replay kasus CLI terekam (app-cases/cli/*.txt) lawan binary Rust.

Pakai: cli-replay.py <path-binary-cliepp>
Kasus doctor + run-bad-segment dikecualikan dari perbandingan
persis: doctor asli crash Linux (creationflags) dan segment asli
traceback Python; Rust mencetak pesan sama tanpa traceback
(CLI-DESIGN.md). Keduanya tetap dijalankan dan dilaporkan.
Keluar 0 hanya bila kasus persis semua cocok.
"""
import os
import pathlib
import subprocess
import sys
import tempfile

BINARY = sys.argv[1]
CASES = sorted((pathlib.Path(__file__).parent / "cli").glob("*.txt"))
EXCLUDED = {"doctor.txt", "run-bad-segment.txt"}


def parse_case(text):
    lines = text.splitlines()
    command = lines[0].removeprefix("$ python3 -m clipx").strip()
    exit_code = int(lines[1].removeprefix("exit:").strip())
    stdout_at = lines.index("--- stdout ---")
    stderr_at = lines.index("--- stderr ---")
    stdout = "\n".join(lines[stdout_at + 1:stderr_at])
    stderr = "\n".join(lines[stderr_at + 1:])
    return command, exit_code, stdout, stderr


def main():
    passed, failed, excluded = 0, [], []
    with tempfile.TemporaryDirectory() as home:
        env = {**os.environ, "CLIPX_HOME": home}
        for path in CASES:
            command, exit_code, stdout, stderr = parse_case(path.read_text())
            args = command.split() if command else []
            run = subprocess.run(
                [BINARY, *args], capture_output=True, text=True, env=env
            )
            if path.name in EXCLUDED:
                excluded.append(f"{path.name}: exit {run.returncode} (asli {exit_code})")
                continue
            ok = (
                run.returncode == exit_code
                and run.stdout.rstrip("\n") == stdout.rstrip("\n")
                and run.stderr.rstrip("\n") == stderr.rstrip("\n")
            )
            if ok:
                passed += 1
            else:
                failed.append(
                    f"{path.name}: exit {run.returncode}!={exit_code} "
                    f"stdout={run.stdout!r} stderr={run.stderr!r}"
                )
    for line in excluded:
        print(f"dikecualikan {line}")
    for line in failed:
        print(f"GAGAL {line}")
    print(f"cli replay {passed}/{passed + len(failed)} persis, "
          f"{len(excluded)} dikecualikan tercatat")
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
