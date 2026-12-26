# syntax=docker/dockerfile:1

FROM docker.io/library/rust:1.96.1-alpine AS compiler

ARG PAGEFIND_VERSION=1.3.0

RUN apk add --no-cache build-base curl

WORKDIR /src
# 先用空壳 crate 编译依赖，利用层缓存：源码变更时不必重编全部依赖。
COPY ssg/Cargo.toml ssg/Cargo.lock ./ssg/
RUN mkdir -p ssg/src \
 && echo 'fn main() {}' > ssg/src/main.rs \
 && cargo build --release --locked --manifest-path ssg/Cargo.toml \
 && rm -rf ssg/src

COPY ssg/src ./ssg/src
# touch 保证 mtime 晚于空壳构建，促使 cargo 重编本 crate（依赖仍走缓存）。
RUN touch ssg/src/main.rs \
 && cargo build --release --locked --manifest-path ssg/Cargo.toml

# 按当前构建架构下载 pagefind_extended 独立二进制（支持中文分词），运行时无需 Node.js 或网络。
RUN case "$(uname -m)" in \
      x86_64) pagefind_arch=x86_64 ;; \
      aarch64) pagefind_arch=aarch64 ;; \
      *) echo 'Unsupported Pagefind architecture' >&2; exit 1 ;; \
    esac \
 && curl -fsSL -o /tmp/pagefind.tar.gz \
      "https://github.com/CloudCannon/pagefind/releases/download/v${PAGEFIND_VERSION}/pagefind_extended-v${PAGEFIND_VERSION}-${pagefind_arch}-unknown-linux-musl.tar.gz" \
 && tar -xzf /tmp/pagefind.tar.gz -C /usr/local/bin \
 && mv /usr/local/bin/pagefind_extended /usr/local/bin/pagefind \
 && rm -rf /tmp/*

FROM docker.io/library/alpine:3.23 AS builder-base
RUN apk add --no-cache tini
COPY --from=compiler /src/ssg/target/release/ssg /usr/local/bin/ssg
COPY --from=compiler /usr/local/bin/pagefind /usr/local/bin/pagefind
COPY theme /usr/share/lilium/theme
COPY --chmod=755 deploy/container-build.sh /usr/local/bin/build
WORKDIR /lilium
# PID 1 负责信号转发与回收；空闲时不启动构建器、监听器或 HTTP 服务。
ENTRYPOINT ["/sbin/tini", "--"]
CMD ["sleep", "infinity"]

# 可选的静态产物导出目标，默认以仓库内 fixture 示例站点构建。
FROM builder-base AS site
COPY fixture /lilium
RUN build

# 可单独导出产物：podman build --target artifact --output type=local,dest=./dist -f Containerfile .
FROM scratch AS artifact
COPY --from=site /lilium/public /

# 默认镜像仅包含工具和主题，文章与配置通过 /lilium 挂载。
FROM builder-base AS builder
