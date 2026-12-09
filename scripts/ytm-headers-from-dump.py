#!/usr/bin/env python3
"""Fix up a YouTube Music header dump into aurora's header file.

Usage:
    ./scripts/ytm-headers-from-dump.py <dump-file> [--out <output>]

Reads a raw dump — copied straight from the browser — and writes a JSON file
aurora can load. Supported inputs:

  * cookie-table dumps (Chrome/Edge "copy" of the cookie table —
    tab-separated name|value|domain|path|expires|size|flags columns):
    builds the full `cookie` header and defaults `x-goog-authuser` to "0".
  * pasted headers (`name: value` lines, e.g. from curl's "copy as cURL" or
    the dev-tools headers panel): keeps the cookie and x-goog-authuser
    (drops browser-only headers — sec-*, host, content-length,
    accept-encoding — and any static authorization header, which aurora
    re-computes fresh per request).
  * a file that is already valid JSON: passed through unchanged.

The output file is written atomically with mode 0600 and is never echoed to
stdout — only cookie names and the output path are printed, so your session
is never written into the log.
"""

import argparse
import json
import os
import re
import sys

DEFAULT_OUT = "~/.config/aurora/ytm-headers.json"

# Reference browser flow drops these from a pasted header block.
DROPPED_HEADER_PREFIXES = ("sec-",)
DROPPED_HEADERS = {"host", "content-length", "accept-encoding", "authorization"}


def fail(msg):
    print(f"error: {msg}", file=sys.stderr)
    raise SystemExit(2)


def expand(path):
    return os.path.expanduser(path)


def read_dump(path):
    try:
        with open(path, "r", encoding="utf-8") as fh:
            return fh.read()
    except OSError as e:
        fail(f"cannot read {path}: {e}")


def parse_dump(text, source_name):
    # 1) Already valid JSON (a previously-fixed file) — pass through.
    try:
        obj = json.loads(text)
        if isinstance(obj, dict):
            return obj, "json"
    except Exception:
        pass

    lines = [l for l in text.splitlines() if l.strip()]
    if not lines:
        fail("dump is empty")

    # 2) Pasted header block: every line is "name: value".
    if all(re.match(r"^[A-Za-z0-9][A-Za-z0-9-]*\s*:", l.strip()) for l in lines):
        headers = {}
        for line in lines:
            name, _, value = line.strip().partition(":")
            name = name.strip().lower()
            value = value.strip()
            if not name:
                continue
            if name in DROPPED_HEADERS or name.startswith(DROPPED_HEADER_PREFIXES):
                continue
            headers[name] = value
        if "cookie" not in headers:
            fail("pasted header block has no cookie header")
        headers.setdefault("x-goog-authuser", "0")
        return headers, "headers"
        
    # 2b) Raw cookie string: semicolon-separated rows, "name=value; name=value"
    joined = " ".join(l.strip() for l in lines)
    if "\t" not in joined and re.match(r"^[^\s=;:]+=", joined):
        pairs = [p.strip() for p in joined.split(";") if "=" in p]
        return {"cookie": "; ".join(pairs), "x-goog-authuser": "0"}, "cookie-string"
        
    # 3) Cookie table: tab-separated rows, col 1 = name, col 2 = value.
    cookie_pairs = []
    for i, line in enumerate(lines, start=1):
        cols = line.split("\t")
        if len(cols) >= 2 and cols[0].strip() and cols[1].strip():
            cookie_pairs.append((cols[0].strip(), cols[1].strip()))
            continue
        fail(f"line {i} is not recognizable (dump must be a cookie table, header paste, or JSON)")
    if not cookie_pairs:
        fail("no cookie rows found")
    cookie_header = "; ".join(f"{n}={v}" for n, v in cookie_pairs)
    headers = {"cookie": cookie_header, "x-goog-authuser": "0"}
    return headers, "cookie-table"


def check_cookie_cred(headers, out_path):
    cookie = headers.get("cookie")
    if cookie is None:
        return  # nothing to validate against — header paste / JSON pass-through
    if "__Secure-3PAPISID=" not in cookie:
        fail("cookie has no __Secure-3PAPISID entry — paste browser cookies from YouTube Music (music.youtube.com), not an unrelated domain")


def atomic_write(path, data):
    out_dir = os.path.dirname(path)
    tmp = os.path.join(out_dir, f".ytm-headers-{os.getpid()}.tmp")
    try:
        fd = os.open(tmp, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
        try:
            with os.fdopen(fd, "w", encoding="utf-8") as fh:
                fh.write(data)
        finally:
            try:
                os.close(fd)
            except Exception:
                pass
        os.chmod(tmp, 0o600)
        os.replace(tmp, path)
    except BaseException:
        try:
            os.unlink(tmp)
        except Exception:
            pass
        raise


def describe_cookies(cookie):
    names = []
    for part in cookie.split(";"):
        part = part.strip()
        if "=" in part:
            name = part.split("=", 1)[0].strip()
            if name:
                names.append(name)
    return names


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dump", help="raw dump file (or - for stdin)")
    parser.add_argument(
        "--out",
        default=DEFAULT_OUT,
        help=f"output JSON file (default: {DEFAULT_OUT})",
    )
    args = parser.parse_args()

    text = read_dump(args.dump) if args.dump != "-" else sys.stdin.read()
    headers, fmt = parse_dump(text, args.dump)

    out_path = expand(args.out)
    out_dir = os.path.dirname(out_path)
    if out_dir and not os.path.isdir(out_dir):
        fail(f"output directory does not exist: {out_dir}")

    check_cookie_cred(headers, out_path)

    data = json.dumps(headers, indent=2, sort_keys=True) + "\n"
    atomic_write(out_path, data)

    cookie = headers.get("cookie")
    if cookie:
        names = describe_cookies(cookie)
        print(f"wrote {len(names)} cookies ({', '.join(names)}) to {out_path}")
    else:
        print(f"wrote headers ({', '.join(sorted(headers))}) to {out_path}")
    print(f"format: {fmt}")


if __name__ == "__main__":
    main()
