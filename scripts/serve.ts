// Serves dist/ with no external requests. TLS is used when TLS_CERT and TLS_KEY name PEM files;
// otherwise plain HTTP, which browsers treat as secure on localhost (see README for Quest).
import { serveDir } from "@std/http/file-server";

const port = Number(Deno.env.get("PORT") ?? 8443);
const certFile = Deno.env.get("TLS_CERT");
const keyFile = Deno.env.get("TLS_KEY");
const tls = certFile && keyFile
  ? { cert: await Deno.readTextFile(certFile), key: await Deno.readTextFile(keyFile) }
  : {};

Deno.serve(
  { hostname: "0.0.0.0", port, ...tls },
  (req) => serveDir(req, { fsRoot: "dist", quiet: true }),
);
