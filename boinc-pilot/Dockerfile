# Railway / local image for the Phase 1 coordinator.
# Stock BOINC remains in server/ for the Phase 0.5 harness.

FROM python:3.12-slim

ENV PYTHONDONTWRITEBYTECODE=1 \
    PYTHONUNBUFFERED=1 \
    PBD_DATA_DIR=/data \
    PORT=8080

WORKDIR /app
COPY coordinator /app/coordinator
COPY experiment /app/experiment

RUN mkdir -p /data
VOLUME ["/data"]
EXPOSE 8080

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD python3 -c "import os,urllib.request; urllib.request.urlopen('http://127.0.0.1:%s/health' % os.environ.get('PORT','8080'), timeout=3)"

CMD ["python3", "-m", "coordinator"]
