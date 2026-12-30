# SPDX-License-Identifier: GPL-3.0-or-later
# The self-hosted GitHub Actions runner of the build VM (see README.md). Not part of the product.
FROM ubuntu:24.04
ARG RUNNER_VERSION=2.339.1
ARG RUNNER_SHA256=54f810059f43463d2caf9d57fec2fc04fab8f57fd207c6d77be57ff7f07ba11f
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update -qq && apt-get install -y -qq --no-install-recommends \
      ca-certificates curl build-essential pkg-config cmake git zsh fish locales dbus-daemon \
      gnome-keyring python3 jq unzip xz-utils \
 && sed -i "s/^# *\(de_DE.UTF-8\)/\1/" /etc/locale.gen && locale-gen \
 && rm -rf /var/lib/apt/lists/*
RUN mkdir /opt/runner && cd /opt/runner \
 && curl --proto '=https' --tlsv1.2 -fsSL -o runner.tgz \
      "https://github.com/actions/runner/releases/download/v${RUNNER_VERSION}/actions-runner-linux-x64-${RUNNER_VERSION}.tar.gz" \
 && echo "${RUNNER_SHA256}  runner.tgz" | sha256sum -c - \
 && tar xzf runner.tgz && rm runner.tgz && ./bin/installdependencies.sh \
 && rm -rf /var/lib/apt/lists/*
COPY entrypoint.sh /opt/entrypoint.sh
COPY hooks/ /opt/hooks/
RUN chmod 755 /opt/entrypoint.sh /opt/hooks/*.sh \
 && useradd --uid 2001 --no-create-home --home-dir /work/home --shell /bin/bash runner
ENV HOME=/work/home \
    ACTIONS_RUNNER_HOOK_JOB_STARTED=/opt/hooks/job-started.sh \
    ACTIONS_RUNNER_HOOK_JOB_COMPLETED=/opt/hooks/job-completed.sh \
    RUNNER_TOOL_CACHE=/work/job/tool \
    TMPDIR=/work/job/tmp \
    RUSTUP_HOME=/work/job/rustup \
    CARGO_HOME=/work/job/cargo
USER 2001:2001
WORKDIR /work
ENTRYPOINT ["/opt/entrypoint.sh"]
