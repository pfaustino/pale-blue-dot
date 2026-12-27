FROM ubuntu:24.04

ENV DEBIAN_FRONTEND=noninteractive

RUN apt-get update && apt-get install -y --no-install-recommends \
        boinc-client \
        ca-certificates \
        curl \
        libzip4t64 \
        procps \
        python3 \
    && rm -rf /var/lib/apt/lists/*

COPY cruncher/entrypoint.sh /opt/pbd/entrypoint.sh
RUN chmod +x /opt/pbd/entrypoint.sh \
    && mkdir -p /var/lib/boinc

WORKDIR /var/lib/boinc
ENTRYPOINT ["/opt/pbd/entrypoint.sh"]
