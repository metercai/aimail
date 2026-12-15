#!/usr/bin/env python3
"""A tiny DNS responder that serves the L3 DomainControl TXT and forwards everything else.

The published gateway resolves `_email-verification.<domain>` through the resolver
configured in `[relay] dns_server`.  GitHub macOS/Windows runners do not have
dnsmasq, so L3 serves just that TXT record from the Python standard library.

Only the override name/type is synthesized; all other queries are forwarded to the
runner's configured resolver (read from `/etc/resolv.conf` or, on Windows, from the
Windows DNS client).  If no upstream can be discovered, non-override queries fail
closed with SERVFAIL.  No guessed DNS records are created.
"""
from __future__ import annotations

import argparse
import os
import re
import socket
import struct
import subprocess
import sys


def _read_question(packet: bytes) -> tuple[str, int, int, bytes] | None:
    if len(packet) < 12:
        return None
    qdcount = struct.unpack("!H", packet[4:6])[0]
    if qdcount != 1:
        return None
    offset = 12
    labels: list[str] = []
    while True:
        if offset >= len(packet):
            return None
        length = packet[offset]
        offset += 1
        if length == 0:
            break
        if length & 0xC0 or offset + length > len(packet):
            return None
        labels.append(packet[offset : offset + length].decode("ascii", "ignore"))
        offset += length
    if offset + 4 > len(packet):
        return None
    qtype, qclass = struct.unpack("!HH", packet[offset : offset + 4])
    return ".".join(labels).lower().rstrip("."), qtype, qclass, packet[12 : offset + 4]


def _answer(packet: bytes, name: str, txt: str) -> bytes:
    question = _read_question(packet)
    if question is None:
        raise ValueError("malformed DNS question")
    qname, qtype, qclass, qbytes = question
    qflags = struct.unpack("!H", packet[2:4])[0]
    flags = 0x8000 | (qflags & 0x0100)  # QR + copied RD
    answer = b""
    ancount = 0
    if qname == name and qtype == 16 and qclass == 1:
        encoded = txt.encode("utf-8")
        if len(encoded) > 255:
            raise ValueError(f"TXT value is {len(encoded)} bytes, over the 255-byte DNS limit")
        rdata = bytes([len(encoded)]) + encoded
        answer = b"\xc0\x0c" + struct.pack("!HHIH", 16, 1, 60, len(rdata)) + rdata
        flags |= 0x0400  # AA
        ancount = 1
    return (
        packet[:2]
        + struct.pack("!HHHHH", flags, 1, ancount, 0, 0)
        + qbytes
        + answer
    )


def _failure(packet: bytes, rcode: int) -> bytes | None:
    question = _read_question(packet)
    if question is None:
        return None
    qflags = struct.unpack("!H", packet[2:4])[0]
    flags = 0x8000 | (qflags & 0x0100) | rcode
    return packet[:2] + struct.pack("!HHHHH", flags, 1, 0, 0, 0) + question[3]


def _detect_upstreams() -> list[tuple[str, int]]:
    found: list[tuple[str, int]] = []
    try:
        with open("/etc/resolv.conf", encoding="utf-8", errors="ignore") as fh:
            for line in fh:
                if line.lstrip().startswith("nameserver"):
                    parts = line.split()
                    if len(parts) >= 2:
                        found.append((parts[1], 53))
    except OSError:
        pass
    if not found and os.name == "nt":
        try:
            out = subprocess.check_output(
                [
                    "powershell",
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "(Get-DnsClientServerAddress -AddressFamily IPv4).ServerAddresses",
                ],
                text=True,
                stderr=subprocess.DEVNULL,
                timeout=15,
            )
            for token in re.findall(r"\b(?:\d{1,3}\.){3}\d{1,3}\b", out):
                found.append((token, 53))
        except Exception:  # noqa: BLE001 - upstream is optional; a failed probe means SERVFAIL
            pass
    out: list[tuple[str, int]] = []
    for host, port in found:
        if host in ("127.0.0.1", "::1"):
            continue
        if (host, port) not in out:
            out.append((host, port))
    return out


def _parse_upstream(value: str) -> tuple[str, int]:
    if value.startswith("["):
        host, _, tail = value[1:].partition("]")
        return host, int(tail[1:]) if tail.startswith(":") else 53
    if value.count(":") == 1:
        host, port = value.rsplit(":", 1)
        return host, int(port)
    return value, 53


def _forward(packet: bytes, upstreams: list[tuple[str, int]]) -> bytes | None:
    for host, port in upstreams:
        sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        sock.settimeout(2.0)
        try:
            sock.sendto(packet, (host, port))
            data, _ = sock.recvfrom(4096)
            return data
        except OSError:
            continue
        finally:
            sock.close()
    return None


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--port", type=int, required=True)
    ap.add_argument("--name", required=True, help="TXT owner name, e.g. _email-verification.l3.local")
    ap.add_argument("--value", required=True)
    ap.add_argument("--listen", default="127.0.0.1")
    ap.add_argument(
        "--upstream",
        action="append",
        default=[],
        help="host[:port] for all non-override queries; repeatable. Default: the runner resolver.",
    )
    args = ap.parse_args()

    name = args.name.lower().rstrip(".")
    upstreams = [_parse_upstream(value) for value in args.upstream] or _detect_upstreams()
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    sock.bind((args.listen, args.port))
    print(
        f"txt-dns listening on {args.listen}:{args.port} {name} TXT; upstreams={upstreams or 'none (SERVFAIL)'}",
        flush=True,
    )
    while True:
        packet, peer = sock.recvfrom(4096)
        try:
            question = _read_question(packet)
            if question is None:
                continue
            qname, qtype, qclass, _ = question
            if qname == name and qtype == 16 and qclass == 1:
                reply = _answer(packet, name, args.value)
            else:
                reply = _forward(packet, upstreams) if upstreams else _failure(packet, 2)
        except Exception as exc:  # noqa: BLE001 - keep serving; malformed packets are dropped
            print(f"txt-dns dropped query from {peer}: {exc}", file=sys.stderr, flush=True)
            continue
        if reply is not None:
            sock.sendto(reply, peer)


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except KeyboardInterrupt:
        pass
