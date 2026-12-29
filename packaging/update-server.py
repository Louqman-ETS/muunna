"""Stands in for GitHub while updates are tried: `update-server.py PORT FILE [wrong]`.

Like GitHub, it sends the file from another server. With `wrong`, the fingerprint announced is not the
one of the file."""
import hashlib, http.server, json, os, re, socketserver, sys, threading

port, path = int(sys.argv[1]), sys.argv[2]
name = os.path.basename(path)
version = re.search(r"\d+\.\d+\.\d+", name)[0]
data = open(path, "rb").read()
sha = "0" * 64 if "wrong" in sys.argv[3:] else hashlib.sha256(data).hexdigest()
asset = {"id": 7, "name": name, "state": "uploaded", "size": len(data), "digest": "sha256:" + sha}
releases = [{"tag_name": "v" + version, "draft": False, "prerelease": True, "assets": [asset]}]


class Handler(http.server.BaseHTTPRequestHandler):
    def send(self, code, body=b"", **headers):
        self.send_response(code)
        for k, v in headers.items():
            self.send_header(k, v)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.server.server_port == port + 1:
            return self.send(200, data)
        if self.path.startswith("/releases?"):
            return self.send(200, json.dumps(releases).encode())
        if self.path == "/releases/assets/7" and self.headers.get("Accept") == "application/octet-stream":
            return self.send(302, Location=f"http://localhost:{port + 1}/file?signature=1")
        self.send(404, b"{}")

    def log_message(self, form, *args):
        print(self.server.server_port, form % args, flush=True)


class Server(http.server.ThreadingHTTPServer):
    def server_bind(self):
        # Python would first look for the name of the machine, which takes up to a minute on some.
        socketserver.TCPServer.server_bind(self)
        self.server_name, self.server_port = "localhost", self.server_address[1]


servers = [Server(("127.0.0.1", p), Handler) for p in (port, port + 1)]
threading.Thread(target=servers[1].serve_forever, daemon=True).start()
servers[0].serve_forever()
