#!/usr/bin/env python3
"""Container health probe for the coordinator."""

from __future__ import annotations

import os
import urllib.request

port = os.environ.get("PORT", "8080")
urllib.request.urlopen(f"http://127.0.0.1:{port}/health", timeout=3)
