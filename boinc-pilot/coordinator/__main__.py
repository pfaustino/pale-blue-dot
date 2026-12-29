#!/usr/bin/env python3
"""Run the Pale Blue Dot coordinator."""

from __future__ import annotations

import logging
import os

from coordinator.app import app_from_env, serve


def main() -> None:
    logging.basicConfig(
        level=logging.INFO,
        format="%(asctime)s %(levelname)s %(name)s %(message)s",
    )
    port = int(os.environ.get("PORT") or "8080")
    host = os.environ.get("PBD_BIND") or "0.0.0.0"
    app = app_from_env()
    server = serve(host, port, app)
    print(f"pbd coordinator listening on {host}:{port}", flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main()
