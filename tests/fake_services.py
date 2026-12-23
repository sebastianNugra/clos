"""An HTTPS server that imitates AI services and a web page for the boot tests.

What it answers depends on the question. It listens on this machine only.
"""

import http.server
import json
import ssl
import threading
import time

GOOD_KEY = "good-key-123"

PAGE = """<!doctype html><html><head><title>No</title><script>no()</script></head>
<body><h1>Test page</h1><p>Caf&eacute; &amp; <b>ca&#241;a</b></p></body></html>"""


class Service:
    """Runs the server. `requests` has every request that it understood."""

    def __init__(self, certificates):
        self.requests = []
        service = self

        class Handler(BaseHandler):
            requests = service.requests

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.server.daemon_threads = True
        self.server.handle_error = lambda *_: None
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(certificates / "server.pem", certificates / "server.key")
        # The handshake happens in the thread of each connection.
        self.server.socket = context.wrap_socket(
            self.server.socket, server_side=True, do_handshake_on_connect=False
        )
        self.port = self.server.server_address[1]
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def stop(self):
        self.server.shutdown()
        self.server.server_close()


class BaseHandler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    requests = []

    def log_message(self, *_):
        pass

    def do_GET(self):
        self.requests.append((self.path, dict(self.headers), None))
        body = PAGE.encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.requests.append((self.path, dict(self.headers), body))
        claude = self.path == "/v1/messages"
        messages = body["messages"] if claude else body["input"][1:]
        question = messages[-1]["content"]
        key = self.headers.get("x-api-key") or self.headers.get("Authorization", "")[7:]
        if key != GOOD_KEY:
            return self.fail(401, "invalid test key")
        if question == "busy":
            return self.fail(529, "Overloaded")
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Transfer-Encoding", "chunked")
        self.end_headers()
        answers = {
            "hola": "¡Hola! Soy un servidor de prueba.",
            "count": f"This request has {len(messages)} messages.",
            "long": " ".join(f"word{number}" for number in range(1500)) + " END",
        }
        text = answers.get(question, "The answer took a while.")
        if question == "slow":
            for _ in range(4):
                self.event({"type": "ping"})
                time.sleep(1)
        if claude:
            self.claude(text, question)
        else:
            self.chatgpt(text)

    def claude(self, text, question):
        self.event({"type": "message_start", "message": {"usage": {"input_tokens": 20}}})
        thinking = {"type": "thinking", "thinking": "", "signature": ""}
        self.event({"type": "content_block_start", "index": 0, "content_block": thinking})
        signature = {"type": "signature_delta", "signature": "signed"}
        self.event({"type": "content_block_delta", "index": 0, "delta": signature})
        self.event({"type": "content_block_stop", "index": 0})
        block = {"type": "text", "text": ""}
        self.event({"type": "content_block_start", "index": 1, "content_block": block})
        for start in range(0, len(text), 7):
            delta = {"type": "text_delta", "text": text[start : start + 7]}
            self.event({"type": "content_block_delta", "index": 1, "delta": delta})
            if question == "cut" and start > 7:
                # Without a goodbye, as if somebody had cut the cable.
                self.connection.unwrap = None
                self.close_connection = True
                self.connection.shutdown(2)
                return
        self.event({"type": "content_block_stop", "index": 1})
        reason = "refusal" if question == "refuse" else "end_turn"
        end = {"type": "message_delta", "delta": {"stop_reason": reason}}
        self.event({**end, "usage": {"output_tokens": 9}})
        self.event({"type": "message_stop"})
        self.chunk(b"")

    def chatgpt(self, text):
        self.event({"type": "response.created", "response": {"id": "r"}})
        for start in range(0, len(text), 5):
            delta = text[start : start + 5]
            self.event({"type": "response.output_text.delta", "delta": delta})
        usage = {"input_tokens": 4, "output_tokens": 6}
        self.event({"type": "response.completed", "response": {"usage": usage}})
        self.chunk(b"")

    def event(self, data):
        line = json.dumps(data, ensure_ascii=False)
        event = f"event: {data['type']}\ndata: {line}\n\n".encode()
        # Cuts characters and lines in half, as networks do.
        middle = len(event) // 2
        self.chunk(event[:middle])
        self.chunk(event[middle:])

    def chunk(self, data):
        self.wfile.write(b"%x\r\n%s\r\n" % (len(data), data))
        self.wfile.flush()

    def fail(self, status, message):
        error = {"type": "error", "error": {"type": "test", "message": message}}
        body = json.dumps(error).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
