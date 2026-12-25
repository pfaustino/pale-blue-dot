# Stock BOINC server 1.6.3, built from the published source release.
# marius311/boinc-server-docker images last moved in 2019 and ship a 1.2-era
# server, so this harness builds the current server instead of pulling those.

FROM ubuntu:24.04

ARG BOINC_TAG=server_release/1.6/1.6.3
ENV DEBIAN_FRONTEND=noninteractive \
    BOINC_TAG=${BOINC_TAG} \
    PROJECT=pbd \
    PROJECT_ROOT=/home/boincadm/projects/pbd \
    BOINC_SRC=/opt/boinc

RUN apt-get update && apt-get install -y --no-install-recommends \
        apache2 \
        autoconf \
        automake \
        ca-certificates \
        curl \
        g++ \
        git \
        sudo \
        libapache2-mod-php \
        libcurl4-openssl-dev \
        libmariadb-dev \
        libmariadb-dev-compat \
        libssl-dev \
        libtool \
        libzip-dev \
        m4 \
        make \
        mariadb-client \
        nlohmann-json3-dev \
        pkg-config \
        php-cli \
        php-gd \
        php-mysql \
        php-xml \
        python3 \
        python3-mysqldb \
        python3-setuptools \
        python-is-python3 \
        unzip \
        wget \
    && rm -rf /var/lib/apt/lists/*

RUN git clone --depth 1 --branch "${BOINC_TAG}" https://github.com/BOINC/boinc.git "${BOINC_SRC}" \
    && cd "${BOINC_SRC}" \
    && ./_autosetup \
    && ./configure --disable-manager \
    && make -j"$(nproc)" \
    && make -C samples/wrapper -j"$(nproc)"

RUN useradd --create-home --shell /bin/bash boincadm \
    && usermod -a -G boincadm www-data \
    && a2enmod cgi \
    && mkdir -p /opt/pbd /run/pbd

COPY server/entrypoint.sh server/configure_project.sh /opt/pbd/
COPY experiment /opt/pbd/experiment
RUN chmod +x /opt/pbd/entrypoint.sh /opt/pbd/configure_project.sh \
        /opt/pbd/experiment/hash_sweep.py \
    && chown -R boincadm:boincadm /opt/pbd /home/boincadm

EXPOSE 80
WORKDIR /home/boincadm
ENTRYPOINT ["/opt/pbd/entrypoint.sh"]
