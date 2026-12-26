#!/bin/sh
set -eu

if [ "$#" -ne 0 ]; then
    echo '用法: build（从 /lilium 读取站点，写入 /lilium/public）' >&2
    exit 2
fi

exec ssg build \
    --source "${LILIUM_HOME:-/lilium}" \
    --theme "${LILIUM_THEME:-/usr/share/lilium/theme}" \
    --minify --pagefind
