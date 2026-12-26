# Lilium

双语静态博客构建器与主题仓库。Markdown、HTML 模板、CSS 和原生 JavaScript 由仓库内的 [Rust 构建器](ssg/README.md) 生成静态站。构建器和主题打包为容器镜像，不包含任何实际站点内容；真实站点数据放在独立内容仓库并挂载到容器的 `/lilium`，构建结果写入 `/lilium/public`。部署只需托管静态文件，无需应用后端或数据库。

## 功能

- 中文与 English 页面，共用 `site.toml` 中配置的站名。
- 封面卡片式首页和分类文章列表、按年份排列的文章时间线归档、文章目录、图片灯箱和返回顶部。首页、归档与分类列表每批 6 篇，接近底部时自动读取下一批静态页面；归档跨批次合并同一年份，保留无脚本分页、失败重试和返回时的浏览位置。
- 顶部导航为首页、归档、分类和关于，均为普通链接；分类页在卡片列表上方横向展示「全部」和各个分类，当前分类高亮，窄屏可换行。首页不显示订阅区，关于页保留 RSS 和 JSON Feed 入口。归档固定为时间线，去掉视图切换和分类筛选。列表页去掉可见的页首标题与说明，保留页面元数据和辅助阅读标题。封面复用文章已有图片，桌面三列、平板两列、手机一列。分类表达领域，标签表达具体作品或主题；标签入口放在文章底部，重复作品标签合并，只生成文末实际使用的标签页。
- 文章正文最多 800px，桌面 18px、手机 17px，行高 1.9 倍；各页共用衬线标题和无衬线正文。文章时间线纳入文章页布局，1024px 起在正文左侧使用 sticky 定位，窄屏排在正文后；1280px 起显示自动高亮的右侧目录。两侧栏都隐藏滚动条，不使用悬浮抽屉或额外按钮。全站选中背景、文字选择与搜索标记共用浅色高亮，阅读文章时顶栏归档不显示选中下划线。文末保留标签及订阅，去掉相关文章和上一篇／下一篇。无需加载外部字体或新增运行依赖。
- 跟随系统或手动切换明暗主题。
- 中英文均优先使用 `pagefind_extended` 站内搜索，同时保留静态 JSON 索引回退。
- RSS 与 JSON Feed 订阅，仅收录文章。
- 关于页的文章数和字数在构建期生成，记录时长从最早发表的文章开始计算。

标签页默认使用透明背景的百合花图标（示例源文件位于 `fixture/static/favicon.svg`）。PNG 为 32px，ICO 包含 16–256px 六种尺寸。页面不使用头像、人物立绘或默认分享图。文章有配图时，分享预览使用文章自身的图片；无图页面只输出文字元数据。

正文、列表、导航和统计均由静态 HTML 提供；JavaScript 用于浏览器交互和按需加载下一批列表，搜索只读取站内静态文件。

按全新部署生成：首页、归档、分类、关于、文章及实际标签页为有效页面。移除旧日期文章别名、旧标签别名、`/zh-cn/` 跳转页、`/en/posts/` 重复列表及标签聚合页；必要的 `/page/N/` 提供懒加载和无脚本浏览。

## 目录分离

```text
ssg/                       Rust 构建器源码
theme/                     随构建器发布的主题
  templates/               HTML 模板
  assets/                  CSS 与 JavaScript
  i18n/                    界面中英文案
fixture/                   用于本地验证与 CI 冒烟测试的最小示例站点
scripts/                   源码和静态产物检查
deploy/                    容器命令和可选 Caddy/Quadlet 配置
```

`theme/` 与 `ssg/` 属于构建器，运行时都不需要放到宿主机的站点目录中。真实站点的文章、配置与静态资源保存在独立的内容仓库中，目录结构需包含 `site.toml`、`content/` 与 `static/`。`site.toml` 的 `title` 是两种语言的站名、署名和订阅作者的统一来源；`base_url` 用于 canonical、SEO、订阅和 sitemap。未知配置项会导致构建失败。

## 常驻构建器容器

在仓库根目录构建镜像，然后启动容器，挂载你的独立站点目录（如 `~/lilium`）：

```sh
podman build -f Containerfile -t lilium-builder:local .
podman run -d --name lilium --restart=unless-stopped \
  --userns=keep-id \
  -v "$HOME/lilium:/lilium:z" \
  lilium-builder:local
```

默认镜像只包含编译好的 Rust 程序、Pagefind 和主题，不包含文章、站点配置、Rust 编译器或 Node.js。后台由 Tini 和 `sleep infinity` 等待，不扫描目录、不自动构建、不提供 HTTP 服务。构建和图片处理只在调用命令时启动，完成后退出。

修改文章后运行：

```sh
podman exec -it lilium build
```

自动执行页面、资源与图片处理、HTML/CSS 压缩和 Pagefind 索引生成，成功后将完整产物发布到 `lilium/public/`。脚本和 CI 中可以省略 `-it`，命令的失败状态会传回宿主机。相同目标目录已有构建时，后一个命令立即报错；失败时保留上一份产物，锁随进程退出释放。

空闲进程开销很小，实际用量受容器运行时与文件缓存影响；构建时尤其是图片处理会使用更多内存。可以查看实际统计：

```sh
podman stats --no-stream lilium
```

生产机器可以直接使用 CI 发布的构建器镜像，无需保留构建器源码或安装开发工具。生产数据保存在挂载目录，更新构建器时拉取或构建新镜像，重建同名容器并挂载原目录即可。不要把文章只保存在容器可写层。

`Containerfile` 的 `artifact` 目标仍可直接导出当前站点的静态文件：

```sh
podman build --target artifact --output type=local,dest=./dist \
  -f Containerfile .
```

GitHub Actions 执行测试、格式、clippy、示例站点构建及容器冒烟检查，通过后发布 `ghcr.io/<owner>/<repository>:latest` 构建器镜像。此镜像常驻等待构建命令，不包含任何站点文章。

## 本地开发与构建

不使用容器开发构建器时，需要 Rust（版本见 `rust-toolchain.toml`）、Node.js / npm；检查脚本使用 Python 3.11 或更新版本。

```sh
npm run dev       # http://127.0.0.1:1313/，使用 fixture/ 预览并监听主题变更
npm run build     # 示例站点生产构建与 Pagefind 索引 → fixture/public/
npm run check     # 源码引用、站内链接、SEO 与订阅信息检查
```

预览输出到 `fixture/public-dev/`，不压缩，也不运行 Pagefind，两种语言均可使用 JSON 搜索。独立使用构建器构建任意站点目录：

```sh
cargo run --locked --manifest-path ssg/Cargo.toml -- build \
  --source /path/to/site --theme theme --dest /path/to/site/public --minify
```

`--pagefind` 会在发布前调用 PATH 中的 `pagefind`，失败时不替换旧产物。`--minify` 压缩 HTML/CSS，JavaScript 保持原样。目标目录会被整体替换，不要放手动维护的文件。挂载输出时应挂载 `lilium/` 父目录，不能直接挂载会被替换的 `public/`。

## 静态部署

将 `lilium/public/` 的全部内容上传到静态托管平台或普通文件服务器。站点应部署在域名根目录，支持目录默认文件 `index.html`，找不到文件时返回 `404.html` 与 HTTP 404。

生产产物可直接本地预览：

```sh
python3 -m http.server 8080 --directory lilium/public
```

已有 Caddy 网关时，直接由 Caddy 读取静态文件即可。访问链路为「浏览器 → Caddy → `lilium/public/`」；常驻的 `lilium` 容器只负责按命令构建。

Caddy 同样应只读挂载整个 `lilium/` 父目录，使 `public/` 被整体替换后仍能读取新产物。采用用户级 systemd/Quadlet 管理时：

1. 将 [`deploy/lilium.container`](deploy/lilium.container) 放到 `~/.config/containers/systemd/`。
2. 将 [`deploy/caddy-lilium.conf`](deploy/caddy-lilium.conf) 放到 `~/.config/containers/systemd/caddy.container.d/20-lilium.conf`，为现有 Caddy 容器增加只读挂载。
3. 将 [`deploy/Caddyfile`](deploy/Caddyfile) 中的博客站点配置合并到现有 Caddyfile，保留其他站点配置。示例保留 `/v2/sync/*` 的现有代理，其他博客请求由 `file_server` 处理。
4. 执行 `systemctl --user daemon-reload`，启动 `lilium.service` 并运行 `podman exec lilium build`，验证 Caddy 配置后重启 `caddy.service` 以加载新增挂载。

Caddy 配置保留双语自定义 404、指纹资源长期缓存与 HTML 重新验证。以后修改文章只需重新构建，Caddy 会直接读取新产物，无需重启网关。已有容器由 systemd 管理时，应通过对应服务完成停止和重建。
