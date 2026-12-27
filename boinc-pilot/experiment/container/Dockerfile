# Science container for the same hash-sweep experiment.
# Phase 0.5's live loop uses the native wrapper app so two stock BOINC
# clients can reach quorum without Docker-in-Docker. This image is the
# Phase 1 package shape: same computation, no network, scratch workdir.

FROM python:3.12-slim

WORKDIR /scratch
COPY hash_sweep.py /opt/hash_sweep.py

CMD ["python3", "/opt/hash_sweep.py", "--in", "/scratch/in", "--out", "/scratch/out"]
