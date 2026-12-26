#!/bin/sh
# 宿主机一键构建脚本：避免无 systemd user session 时 `podman exec` 触发 cgroupv2 权限报错。
set -eu

LILIUM_USER="${LILIUM_USER:-upcloud}"
LILIUM_DIR="${LILIUM_DIR:-/home/${LILIUM_USER}/lilium}"
LILIUM_IMAGE="${LILIUM_IMAGE:-ghcr.io/vesperglow/lilium:latest}"

run_build() {
    podman run --rm \
        --userns=keep-id \
        -v "${LILIUM_DIR}:/lilium:z" \
        "${LILIUM_IMAGE}" build
}

if [ "$(id -u)" -eq 0 ] && [ "${LILIUM_USER}" != "root" ]; then
    uid="$(id -u "${LILIUM_USER}")"
    cd "/home/${LILIUM_USER}"
    exec runuser -u "${LILIUM_USER}" -- env "XDG_RUNTIME_DIR=/run/user/${uid}" \
        podman run --rm \
            --userns=keep-id \
            -v "${LILIUM_DIR}:/lilium:z" \
            "${LILIUM_IMAGE}" build
fi

exec run_build
