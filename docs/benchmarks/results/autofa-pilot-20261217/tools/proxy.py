"""Pass-through proxy to llama-server (127.0.0.1:8081) on 127.0.0.1:8082.
llama-server answers an image input to a text-only model with HTTP 500; AutoFA's probe treats only
400, 415 and 422 as "unsupported". This maps that one answer to 400 and changes nothing else."""
import http.server, urllib.request, urllib.error, json

UP = "http://127.0.0.1:8081"

class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def _go(self):
        n = int(self.headers.get("content-length") or 0)
        body = self.rfile.read(n) if n else None
        req = urllib.request.Request(UP + self.path, data=body, method=self.command,
                                     headers={"content-type": self.headers.get("content-type", "application/json")})
        try:
            r = urllib.request.urlopen(req, timeout=1800); code, data = r.status, r.read()
        except urllib.error.HTTPError as e:
            code, data = e.code, e.read()
            if code == 500 and b"image input is not supported" in data:
                code = 400
        self.send_response(code)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(data)))
        self.end_headers(); self.wfile.write(data)
    do_GET = do_POST = _go
    def log_message(self, *a): pass

http.server.ThreadingHTTPServer(("127.0.0.1", 8082), H).serve_forever()
