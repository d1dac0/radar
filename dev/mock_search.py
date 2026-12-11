"""A local stand-in for the search.radicle.xyz API, for UI work offline.

Every entry below is made-up sample data. Run:

    python dev/mock_search.py [port]
    RADICLE_SEARCH_BASE_URL=http://127.0.0.1:47821 cargo run
"""

import json
import sys
import time
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import parse_qs, urlparse

NOW = int(time.time())
DAY = 86400


def rid(seed: str) -> str:
    return "rad:z" + (seed * 8)[:28]


RESULTS = [
    {"type": "repo", "rid": rid("3gqcJUoA"), "name": "sample-forge",
     "description": "Sample data. A peer-to-peer code forge core, with the storage layer, the gossip protocol and the command-line tools in one workspace.\n\nThis entry exists so the interface has something to show while the real search service is offline.",
     "delegates": ["did:key:z6MksFqXN3Yhqk8pTJdUGLwATkRfQvwZXPqR2qMEhbS9wzpT", "did:key:z6MkireRatUThvd3qzfKht1S44wpm4FEWSSa4PRMTSQZ3voM"],
     "head": "8f2c1d7a9e4b6c3d5f0a1b2c3d4e5f6a7b8c9d0e", "seeding": 214, "patches": 12, "issues": 37, "timestamp": NOW - 2 * 3600},
    {"type": "issue", "rid": rid("3gqcJUoA"), "id": "d4f1a09c7b2e", "title": "Sync stalls when a seed drops mid-fetch",
     "description": "Sample data. Fetching from three seeds, one disconnects and the remaining two never finish.", "timestamp": NOW - 1 * DAY},
    {"type": "patch", "rid": rid("3gqcJUoA"), "id": "a81b3c5d7e9f", "title": "Retry the fetch on a different seed after a timeout",
     "description": "Sample data. Adds a bounded retry with a fresh seed pick.", "timestamp": NOW - 3 * DAY},
    {"type": "repo", "rid": rid("42hL2jL7"), "name": "tidepool-desktop",
     "description": "Sample data. A desktop client for browsing repositories on a local node.",
     "delegates": ["did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK"], "head": "1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b",
     "seeding": 96, "patches": 5, "issues": 18, "timestamp": NOW - 5 * DAY},
    {"type": "repo", "rid": rid("9KpQ7vXw"), "name": "nix-seed-config",
     "description": "Sample data. Declarative configuration for running a public seed node.",
     "delegates": [], "seeding": 41, "patches": 0, "issues": 3, "timestamp": NOW - 9 * DAY},
    {"type": "issue", "rid": rid("42hL2jL7"), "id": "5e6f7a8b9c0d", "title": "Reading pane loses scroll position after refresh",
     "description": "Sample data.", "timestamp": NOW - 12 * DAY},
    {"type": "repo", "rid": rid("Bz81mNcR"), "name": "ci broker",
     "description": "Sample data. Runs builds when patches arrive and reports the result back.",
     "delegates": ["did:key:z6MkgFq6z5fkF2hioLLSNu1zP2qEL1aHXHZzGH1FLFGAnBGz"], "seeding": 73, "patches": 8, "issues": 11, "timestamp": NOW - 20 * DAY},
    {"type": "patch", "rid": rid("Bz81mNcR"), "id": "0c1d2e3f4a5b", "title": "Cache build artefacts between runs",
     "description": "Sample data. Cuts a clean build from nine minutes to two.", "timestamp": NOW - 33 * DAY},
    {"type": "repo", "rid": rid("Tq5wYh2D"), "name": "zig-git-pack",
     "description": "Sample data. A small pack-file reader.", "seeding": 12, "patches": 1, "issues": 0, "timestamp": NOW - 70 * DAY},
    {"type": "issue", "rid": rid("9KpQ7vXw"), "id": "7a8b9c0d1e2f", "title": "Document the firewall ports",
     "description": "Sample data.", "timestamp": NOW - 110 * DAY},
    {"type": "repo", "rid": rid("Lm3xPa9S"), "name": "rust-cob-explorer",
     "description": "Sample data. Inspect collaborative objects from the terminal.", "seeding": 29, "patches": 2, "issues": 6, "timestamp": NOW - 200 * DAY},
    {"type": "patch", "rid": rid("Lm3xPa9S"), "id": "9f8e7d6c5b4a", "title": "Show the object history as a tree",
     "description": "Sample data.", "timestamp": NOW - 400 * DAY},
]


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        url = urlparse(self.path)
        if url.path != "/api/query":
            self.send_error(404)
            return
        words = parse_qs(url.query).get("q", [""])[0].lower().split()
        kinds = [w[5:] for w in words if w.startswith("type:")]
        results = [r for r in RESULTS if not kinds or r["type"] in kinds]
        body = json.dumps({"results": results}).encode()
        time.sleep(0.4)  # long enough to see the loading state
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


if __name__ == "__main__":
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 47821
    print(f"Sample search API on http://127.0.0.1:{port}", flush=True)
    HTTPServer(("127.0.0.1", port), Handler).serve_forever()
