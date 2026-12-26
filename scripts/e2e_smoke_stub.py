#!/usr/bin/env python3
"""Loopback fake upstream for scripts/e2e-smoke.sh (Python 3 stdlib only).

Serves the exact fake-upstream wire shapes pinned by
crates/atomic-router/tests/support/mod.rs::default_body (keep the two in sync; the
integration tests remain the authority) on 127.0.0.1:<port 0>:

  GET  /install    -> 200 {}
  POST /chat       -> chat response JSON, or NDJSON events when "stream": true
  POST /embedding  -> embedding response JSON
  POST /decision   -> decision response JSON
  POST /audio_tts  -> audio_tts response JSON (base64 "hello", audio/wav)
  POST /audio_stt  -> audio_stt response JSON ("hello")
  POST /media      -> opaque response JSON carrying the image JSON used by P31
  POST /tool       -> opaque response JSON ("ok")
  GET  /realtime   -> minimal RFC 6455 upgrade (only with --realtime): sends one
                      text frame (P37) and answers the client close with 1000

Every request is appended to --hits-file as one JSON line {"surface": "<name>"} so
the smoke can assert the exact hit counts (zero provider traffic; only loopback).
The bound port is written to --ready-file.

Client mode (used by P37):
  e2e_smoke_stub.py --ws-client ws://127.0.0.1:PORT/v1/realtime?model=test-realtime
Prints {"status":101,"request_id":"...","text":"...","close_code":1000} and exits 0
when the upgrade is 101, one text frame arrives and the close handshake is 1000.
"""

import argparse
import base64
import hashlib
import json
import os
import socket
import struct
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

WS_GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
REALTIME_GREETING = '{"type":"session.created","session":{"id":"sess_1"}}'

_lock = threading.Lock()
_hits_file = None
_realtime_enabled = False


def record_hit(surface):
    if not _hits_file:
        return
    line = json.dumps({"surface": surface}) + "\n"
    with _lock:
        with open(_hits_file, "a", encoding="utf-8") as handle:
            handle.write(line)
            handle.flush()


def chat_stream_body():
    return (
        "\n".join(
            [
                '{"schema":"atomic-router.chat.event/v1","type":"text_delta","text":"hello"}',
                '{"schema":"atomic-router.chat.event/v1","type":"usage","input_tokens":1,"output_tokens":1,"cached_input_tokens":0,"measures":{}}',
                '{"schema":"atomic-router.chat.event/v1","type":"finish","reason":"stop"}',
            ]
        )
        + "\n"
    )


def opaque_body(text, usage=None):
    return json.dumps(
        {
            "schema": "atomic-router.opaque.response/v1",
            "content": [{"type": "text", "text": text}],
            "is_error": False,
            "usage": {"measures": usage or {"calls": 1}},
        },
        separators=(",", ":"),
    )


def default_response(surface, request):
    """Returns (body_text, content_type); mirrors support/mod.rs::default_body."""
    if surface == "chat":
        if bool(request.get("stream")) if isinstance(request, dict) else False:
            return chat_stream_body(), "application/x-ndjson"
        return (
            json.dumps(
                {
                    "schema": "atomic-router.chat.response/v1",
                    "message": {
                        "role": "assistant",
                        "content": [{"type": "text", "text": "hello"}],
                    },
                    "finish_reason": "stop",
                    "usage": {
                        "input_tokens": 1,
                        "output_tokens": 1,
                        "cached_input_tokens": 0,
                        "measures": {},
                    },
                },
                separators=(",", ":"),
            ),
            "application/json",
        )
    if surface == "decision":
        return (
            json.dumps(
                {
                    "schema": "atomic-router.decision.response/v1",
                    "answers": [],
                    "usage": {
                        "input_tokens": 0,
                        "output_tokens": 0,
                        "cached_input_tokens": 0,
                        "measures": {"requests": 1},
                    },
                },
                separators=(",", ":"),
            ),
            "application/json",
        )
    if surface == "embedding":
        return (
            json.dumps(
                {
                    "schema": "atomic-router.embedding.response/v1",
                    "embeddings": [[0.1, 0.2]],
                    "usage": {
                        "input_tokens": 1,
                        "output_tokens": 0,
                        "cached_input_tokens": 0,
                        "measures": {},
                    },
                },
                separators=(",", ":"),
            ),
            "application/json",
        )
    if surface == "audio_tts":
        return (
            json.dumps(
                {
                    "schema": "atomic-router.audio_tts.response/v1",
                    "audio_base64": "aGVsbG8=",
                    "mime": "audio/wav",
                    "usage": {
                        "input_tokens": 0,
                        "output_tokens": 0,
                        "cached_input_tokens": 0,
                        "measures": {"seconds": 1},
                    },
                },
                separators=(",", ":"),
            ),
            "application/json",
        )
    if surface == "audio_stt":
        return (
            json.dumps(
                {
                    "schema": "atomic-router.audio_stt.response/v1",
                    "text": "hello",
                    "usage": {
                        "input_tokens": 0,
                        "output_tokens": 0,
                        "cached_input_tokens": 0,
                        "measures": {"seconds": 1},
                    },
                },
                separators=(",", ":"),
            ),
            "application/json",
        )
    if surface == "media":
        image_json = json.dumps(
            {
                "images": [
                    {
                        "url": "https://example.invalid/red.jpg",
                        "width": 1024,
                        "height": 1024,
                        "content_type": "image/jpeg",
                    }
                ],
                "prompt": "a red bicycle",
            },
            separators=(",", ":"),
        )
        return opaque_body(image_json, {"calls": 1, "usd": 0.003}), "application/json"
    if surface == "tool":
        return opaque_body("ok"), "application/json"
    return (
        json.dumps(
            {"error": {"code": "not_found", "message": "unknown surface"}},
            separators=(",", ":"),
        ),
        "application/json",
    )


def ws_send(stream, opcode, payload):
    first = 0x80 | opcode
    length = len(payload)
    if length < 126:
        header = struct.pack("!BB", first, length)
    elif length < 65536:
        header = struct.pack("!BBH", first, 126, length)
    else:
        header = struct.pack("!BBQ", first, 127, length)
    stream.write(header + payload)
    stream.flush()


def ws_read(stream):
    """Reads one masked or unmasked WebSocket frame -> (opcode, payload) or None on EOF."""
    header = _read_exact(stream, 2)
    if not header:
        return None
    b1, b2 = struct.unpack("!BB", header)
    opcode = b1 & 0x0F
    masked = bool(b2 & 0x80)
    length = b2 & 0x7F
    if length == 126:
        extra = _read_exact(stream, 2)
        if not extra:
            return None
        length = struct.unpack("!H", extra)[0]
    elif length == 127:
        extra = _read_exact(stream, 8)
        if not extra:
            return None
        length = struct.unpack("!Q", extra)[0]
    mask = _read_exact(stream, 4) if masked else b""
    payload = _read_exact(stream, length) if length else b""
    if payload is None:
        return None
    if masked:
        payload = bytes(byte ^ mask[index % 4] for index, byte in enumerate(payload))
    return opcode, payload


def _read_exact(stream, count):
    data = b""
    while len(data) < count:
        chunk = stream.read(count - len(data))
        if not chunk:
            return None
        data += chunk
    return data


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        sys.stderr.write("%s %s\n" % (self.log_date_time_string(), fmt % args))
        sys.stderr.flush()

    def _send(self, status, body, content_type="application/json"):
        data = body.encode("utf-8") if isinstance(body, str) else body
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)
        self.wfile.flush()

    def do_GET(self):
        path = self.path.split("?", 1)[0]
        if path == "/install":
            record_hit("install")
            self._send(200, "{}")
            return
        if path == "/realtime" and _realtime_enabled:
            record_hit("realtime")
            self._handle_websocket()
            return
        record_hit(path.lstrip("/") or "root")
        self._send(
            404, '{"error":{"code":"not_found","message":"unknown surface"}}'
        )

    def do_POST(self):
        path = self.path.split("?", 1)[0]
        length = int(self.headers.get("Content-Length", "0") or "0")
        raw = self.rfile.read(length) if length > 0 else b""
        try:
            request = json.loads(raw.decode("utf-8")) if raw else None
        except Exception:
            request = None
        surface = path.lstrip("/")
        record_hit(surface or "root")
        body, content_type = default_response(surface, request)
        self._send(200, body, content_type)

    def _handle_websocket(self):
        key = self.headers.get("Sec-WebSocket-Key", "")
        accept = base64.b64encode(
            hashlib.sha1((key + WS_GUID).encode("ascii")).digest()
        ).decode("ascii")
        self.wfile.write(
            (
                "HTTP/1.1 101 Switching Protocols\r\n"
                "Upgrade: websocket\r\n"
                "Connection: Upgrade\r\n"
                "Sec-WebSocket-Accept: %s\r\n\r\n" % accept
            ).encode("ascii")
        )
        self.wfile.flush()
        self.close_connection = True
        ws_send(self.wfile, 0x1, REALTIME_GREETING.encode("utf-8"))
        while True:
            frame = ws_read(self.rfile)
            if frame is None:
                return
            opcode, payload = frame
            if opcode == 0x8:  # close: answer with the same payload (1000 normal)
                ws_send(self.wfile, 0x8, payload if payload else struct.pack("!H", 1000))
                return
            if opcode == 0x9:  # ping
                ws_send(self.wfile, 0xA, payload)
            if opcode == 0x1:  # echo text frames like the integration fake upstream
                ws_send(self.wfile, 0x1, payload)


def ws_client(url):
    """Minimal RFC 6455 client for the P37 probe. Returns (exit_code, result_dict)."""
    if not url.startswith("ws://"):
        return 2, {"error": "ws:// URL required"}
    rest = url[len("ws://") :]
    hostport, _, path = rest.partition("/")
    path = "/" + path
    if ":" in hostport:
        host, port_text = hostport.rsplit(":", 1)
        port = int(port_text)
    else:
        host, port = hostport, 80
    key = base64.b64encode(os.urandom(16)).decode("ascii")
    sock = socket.create_connection((host, port), timeout=10)
    sock.settimeout(10)
    request = (
        "GET %s HTTP/1.1\r\n"
        "Host: %s\r\n"
        "Upgrade: websocket\r\n"
        "Connection: Upgrade\r\n"
        "Sec-WebSocket-Key: %s\r\n"
        "Sec-WebSocket-Version: 13\r\n\r\n" % (path, hostport, key)
    )
    sock.sendall(request.encode("ascii"))
    stream = sock.makefile("rwb", buffering=0)

    header_lines = []
    while True:
        line = stream.readline()
        if not line:
            sock.close()
            return 2, {"error": "connection closed during handshake"}
        line = line.decode("latin-1").rstrip("\r\n")
        if line == "":
            break
        header_lines.append(line)
    status = int(header_lines[0].split(" ")[1]) if header_lines else 0
    headers = {}
    for line in header_lines[1:]:
        if ":" in line:
            name, value = line.split(":", 1)
            headers[name.strip().lower()] = value.strip()
    result = {
        "status": status,
        "request_id": headers.get("x-request-id", ""),
        "text": "",
        "close_code": 0,
    }
    if status != 101:
        sock.close()
        return 2, result

    text = None
    close_code = 0
    # Send a normal close once the greeting arrives, then read the server close.
    deadline_reads = 4
    sent_close = False
    while deadline_reads > 0:
        frame = ws_read(stream)
        if frame is None:
            break
        opcode, payload = frame
        if opcode == 0x1 and text is None:
            text = payload.decode("utf-8", "replace")
            # Masked close frame, code 1000
            mask = os.urandom(4)
            body = struct.pack("!H", 1000)
            masked = bytes(byte ^ mask[i % 4] for i, byte in enumerate(body))
            sock.sendall(struct.pack("!BB", 0x88, 0x82) + mask + masked)
            sent_close = True
            deadline_reads = 3
        elif opcode == 0x8:
            close_code = struct.unpack("!H", payload[:2])[0] if len(payload) >= 2 else 0
            break
        elif opcode == 0x9:
            mask = os.urandom(4)
            masked = bytes(byte ^ mask[i % 4] for i, byte in enumerate(payload))
            sock.sendall(
                struct.pack("!BB", 0x8A, 0x80 | len(masked)) + mask + masked
            )
        deadline_reads -= 1
    if not sent_close:
        try:
            mask = os.urandom(4)
            body = struct.pack("!H", 1000)
            masked = bytes(byte ^ mask[i % 4] for i, byte in enumerate(body))
            sock.sendall(struct.pack("!BB", 0x88, 0x82) + mask + masked)
        except OSError:
            pass
    try:
        sock.close()
    except OSError:
        pass
    result["text"] = text or ""
    result["close_code"] = close_code
    ok = status == 101 and text is not None and close_code == 1000
    return (0 if ok else 1), result


def main():
    global _hits_file, _realtime_enabled
    parser = argparse.ArgumentParser(description="atomic-router e2e smoke loopback stub")
    parser.add_argument("--hits-file", help="append one JSON line per hit")
    parser.add_argument("--ready-file", help="write the bound port here")
    parser.add_argument("--realtime", action="store_true", help="serve GET /realtime")
    parser.add_argument("--ws-client", help="client mode: probe a ws:// URL")
    args = parser.parse_args()

    if args.ws_client:
        code, result = ws_client(args.ws_client)
        sys.stdout.write(json.dumps(result) + "\n")
        sys.exit(code)

    _hits_file = args.hits_file
    _realtime_enabled = args.realtime
    if _hits_file:
        parent = os.path.dirname(os.path.abspath(_hits_file))
        if parent and not os.path.isdir(parent):
            os.makedirs(parent, exist_ok=True)
        open(_hits_file, "a", encoding="utf-8").close()

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.daemon_threads = True
    port = server.server_address[1]
    if args.ready_file:
        tmp = args.ready_file + ".tmp"
        with open(tmp, "w", encoding="utf-8") as handle:
            handle.write(str(port) + "\n")
        os.replace(tmp, args.ready_file)
    sys.stderr.write("stub listening on 127.0.0.1:%d\n" % port)
    sys.stderr.flush()
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
