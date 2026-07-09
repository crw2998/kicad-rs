// Minimal static file server (node built-in http, no deps) for the browser
// harness. Serves a root directory (default: ../../../web/dist) on localhost
// with correct MIME types for ES modules + wasm. localhost is a secure context,
// so module workers + OPFS work without TLS.

import { createServer } from "node:http";
import { readFile, stat } from "node:fs/promises";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = fileURLToPath(new URL(".", import.meta.url));
const DEFAULT_ROOT = normalize(join(__dirname, "..", "..", "..", "web", "dist"));

const MIME = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".wasm": "application/wasm",
  ".map": "application/json",
  ".png": "image/png",
};

export function startServer(root = DEFAULT_ROOT, port = 0) {
  const server = createServer(async (req, res) => {
    try {
      const url = new URL(req.url, "http://localhost");
      let path = normalize(join(root, decodeURIComponent(url.pathname)));
      if (!path.startsWith(root)) {
        res.writeHead(403).end("forbidden");
        return;
      }
      let st = await stat(path).catch(() => null);
      if (st && st.isDirectory()) {
        path = join(path, "index.html");
        st = await stat(path).catch(() => null);
      }
      if (!st) {
        res.writeHead(404).end("not found");
        return;
      }
      const body = await readFile(path);
      res.writeHead(200, {
        "content-type": MIME[extname(path)] ?? "application/octet-stream",
        // Not required by the storage design, but harmless + future-proofs the
        // GL/threads path (docs/wasm-architecture.md §9).
        "cache-control": "no-store",
      });
      res.end(body);
    } catch (e) {
      res.writeHead(500).end(String(e));
    }
  });
  return new Promise((resolve) => {
    server.listen(port, "127.0.0.1", () => {
      const addr = server.address();
      resolve({ server, port: addr.port, url: `http://127.0.0.1:${addr.port}` });
    });
  });
}

// CLI: `node server.mjs [root] [port]`
if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const root = process.argv[2] ? normalize(process.argv[2]) : DEFAULT_ROOT;
  const port = process.argv[3] ? Number(process.argv[3]) : 8080;
  const { url } = await startServer(root, port);
  console.log(`serving ${root} at ${url}`);
}
