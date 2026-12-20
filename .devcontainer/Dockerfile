FROM mcr.microsoft.com/devcontainers/base:debian

RUN apt-get update && export DEBIAN_FRONTEND=noninteractive \
    && apt-get -y install --no-install-recommends \
       build-essential \
       pkg-config \
       tini \
    && apt-get clean && rm -rf /var/lib/apt/lists/*

USER vscode
RUN curl -fsSL https://xerj.org/get | sh

USER root
COPY entrypoint.sh /usr/local/bin/entrypoint.sh
RUN chmod +x /usr/local/bin/entrypoint.sh

# tini runs as PID 1 and reaps orphaned processes: sleep alone leaves them as zombies
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/entrypoint.sh"]
CMD ["sleep", "infinity"]
