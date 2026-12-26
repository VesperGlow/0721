//! 构建编排：内容 → 页面模型 → minijinja 渲染 → 写盘。

use crate::config::{Language, SiteConfig};
use crate::content::{self, Content, PageKind, PostBundle, RawPage};
use crate::feeds::{
    card_rss_items, channel_title, feed_json, index_json, render_rss, RssChannel, RssItem,
};
use crate::i18n::I18n;
use crate::markdown;
use crate::meta::{internal_meta_block, schema_blogposting_json, InternalMeta};
use crate::output::{self, render_to, write_file};
use crate::sitemap::write_sitemaps;
use anyhow::{Context, Result};
use chrono::{DateTime, Datelike, FixedOffset};
use minijinja::value::{Kwargs, Value};
use minijinja::{path_loader, Environment, State, UndefinedBehavior};
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

#[derive(Serialize, Clone)]
struct TermRef {
    title: String,
    /// front matter 里的原始大小写（pagefind 的 data-pagefind-meta="tags" 用
    /// 的是原文，不是 term 的自动 title）
    raw: String,
    rel: String,
}

#[derive(Serialize, Clone)]
struct PostRef {
    title: String,
    rel: String,
    date_iso: String,
    date_display: String,
    date_mmdd: String,
    year: String,
    category: Option<TermRef>,
}

#[derive(Serialize)]
struct YearGroup {
    year: String,
    posts: Vec<PostRef>,
}

#[derive(Serialize, Clone)]
struct TranslationRef {
    lang: String,
    locale: String,
    permalink: String,
    rel: String,
}

/// archives 页时间线视图，按年份组织完整文章条目。
#[derive(Serialize)]
struct YearCards<'a> {
    year: String,
    cards: Vec<&'a PostCard>,
}

const COLLECTION_PAGE_SIZE: usize = 6;

#[derive(Serialize)]
struct SiteCtx {
    title: String,
    lang: String,
    locale: String,
    home_rel: String,
    first_post_date: String,
    current_year: i32,
    rss_rel: String,
    jsonfeed_rel: String,
    about_rel: String,
    /// 语言切换按钮的兜底目标：当前页在另一语言没有对应翻译时（比如没有
    /// 对应内容的 taxonomy term 页），退回那个语言的首页——跟
    /// `page.all_translations`（决定 `<head>` 里真正的 hreflang alternate，
    /// 没有翻译就不输出）是两条独立的逻辑
    other_lang_home_rel: String,
    other_lang_locale: String,
}

#[derive(Serialize, Default, Clone)]
struct PageCtx {
    is_home: bool,
    is_post: bool,
    layout: String,
    section: String,
    title: String,
    description_meta: String,
    description: String,
    rel_permalink: String,
    permalink: String,
    /// 当前页面的正式地址。
    canonical: String,
    /// 这个页面自己的 RSS 输出地址（home / term 页才有，
    /// 单篇文章、独立页面、archives、404 没有）
    rss_rel: Option<String>,
    date_iso: String,
    date_display: String,
    reading_time: usize,
    tags: Vec<TermRef>,
    categories: Vec<TermRef>,
    spoiler: Option<String>,
    content_html: String,
    toc_html: String,
    has_toc: bool,
    all_translations: Vec<TranslationRef>,
    /// og/twitter/schema/JSON-LD 的整块 head 输出（Rust 侧构造）
    internal_meta: String,
}

/// 归档卡片/列表卡片（archive-card.html、post-card.html）共用的单篇文章数据，
/// 也是 RSS item 的数据来源
#[derive(Serialize, Clone)]
pub(crate) struct PostCard {
    pub(crate) title: String,
    pub(crate) rel: String,
    pub(crate) permalink: String,
    pub(crate) date_iso: String,
    pub(crate) date_display: String,
    pub(crate) date_mmdd: String,
    pub(crate) year: String,
    /// RSS pubDate（RFC 1123）
    pub(crate) pub_date: String,
    pub(crate) word_count: usize,
    pub(crate) image_count: usize,
    pub(crate) summary: String,
    /// 搜索索引用的原始标签
    pub(crate) tags_raw: Vec<String>,
    pub(crate) categories_raw: Vec<String>,
    /// RSS `<category>` / og keywords：保留作品名与缩写的规范大小写。
    pub(crate) tags_title: Vec<String>,
    pub(crate) cover_url: Option<String>,
    /// 封面全部缩放档位（含原图）的 srcset；首图无变体时为 None，模板退回单 src
    pub(crate) cover_srcset: Option<String>,
    /// 封面 object-position（front matter `cover_position` 优先；竖图默认偏上取景）
    pub(crate) cover_position: Option<String>,
    pub(crate) content_html: String,
    /// 纯文本正文（已合并空白），index.json 的 content 字段用
    pub(crate) plain: String,
    /// JSON Feed date_published/date_modified 用的 RFC3339（UTC 记 Z）
    pub(crate) date_rfc3339: String,
    pub(crate) image: Option<String>,
    /// 排序/跟独立页面混排用；不需要序列化给模板
    #[serde(skip)]
    pub(crate) date: DateTime<FixedOffset>,
    /// front matter `sitemap.disable`：sitemap.xml 构建时过滤用，不需要序列化给模板
    #[serde(skip)]
    pub(crate) sitemap_disable: bool,
}

/// 一个 taxonomy term（单个分类/标签）聚合出的页面数据。文章本体只存
/// LangData.cards 里的下标，避免每个 term 抱一份含全文 HTML 的卡片副本。
#[derive(Serialize, Clone)]
pub(crate) struct TermAgg {
    pub(crate) title: String,
    pub(crate) slug: String,
    pub(crate) rel: String,
    /// 模板里的文章计数（term 云、过滤器角标）
    pub(crate) count: usize,
    /// LangData.cards 的下标（新→旧）
    #[serde(skip)]
    pub(crate) posts: Vec<usize>,
}

/// 按 rel 找到（或首次创建）一个 term 聚合项；Vec 保留首次出现的顺序
fn term_agg<'a>(terms: &'a mut Vec<TermAgg>, raw: &str, tref: &TermRef) -> &'a mut TermAgg {
    if let Some(pos) = terms.iter().position(|t| t.rel == tref.rel) {
        &mut terms[pos]
    } else {
        terms.push(TermAgg {
            title: tref.title.clone(),
            slug: content::urlize(raw),
            rel: tref.rel.clone(),
            count: 0,
            posts: Vec::new(),
        });
        terms.last_mut().unwrap()
    }
}

/// term 云的排序：按数量倒序，同数量按标题字母序（不区分大小写）
fn sort_terms_by_count(terms: &mut [TermAgg]) {
    terms.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });
}

/// 按 TermAgg 里存的下标取出这个 term 的文章卡片（新→旧）
fn term_cards<'a>(cards: &'a [PostCard], term: &TermAgg) -> Vec<&'a PostCard> {
    term.posts.iter().map(|&i| &cards[i]).collect()
}

fn collection_page_rel(root: &str, number: usize) -> String {
    if number <= 1 {
        root.to_string()
    } else {
        format!("{root}page/{number}/")
    }
}

fn category_description(i18n: &I18n, lang: &str, slug: &str, title: &str) -> String {
    match slug {
        "游戏感想" | "game-notes" => {
            i18n.translate(lang, "categoryGameDescription", &HashMap::new())
        }
        "建站手记" | "site-notes" => {
            i18n.translate(lang, "categorySiteDescription", &HashMap::new())
        }
        _ => i18n.translate(
            lang,
            "categoryDescription",
            &HashMap::from([("Title".into(), title.into())]),
        ),
    }
}

pub struct LangData {
    posts: Vec<PageCtx>,
    post_refs: Vec<PostRef>,
    timeline: Vec<YearGroup>,
    pub(crate) newest_date: Option<DateTime<FixedOffset>>,
    total_words: usize,
    pub(crate) categories: Vec<TermAgg>,
    pub(crate) tags: Vec<TermAgg>,
    pub(crate) cards: Vec<PostCard>,
}

pub fn build(source: &Path, theme: &Path, dest: &Path, minify: bool, pagefind: bool) -> Result<()> {
    // 在临时目录完成整站构建，成功后替换旧产物；删除的页面和资源不会残留。
    let output = output::BuildOutput::new(source, theme, dest)?;
    build_site(source, theme, output.path(), Some(output.dest()), minify)?;
    if pagefind {
        let status = std::process::Command::new("pagefind")
            .arg("--site")
            .arg(output.path())
            .status()
            .context("运行 Pagefind 失败，请安装 Pagefind 或使用构建器镜像")?;
        anyhow::ensure!(status.success(), "Pagefind 构建失败：{status}");
    }
    output.publish()?;
    println!("构建完成 → {}", dest.display());
    Ok(())
}

fn build_site(
    source: &Path,
    theme: &Path,
    dest: &Path,
    prev_dest: Option<&Path>,
    minify: bool,
) -> Result<()> {
    output::begin(minify);
    let config = SiteConfig::load(source)?;
    let lang_codes: Vec<String> = config.languages.iter().map(|l| l.code.clone()).collect();
    let i18n = Arc::new(I18n::load(theme, &lang_codes)?);
    let content = content::load(source, &config.default_lang)?;
    let assets = crate::assets::build(theme, dest, minify)?;
    crate::assets::copy_tree(&source.join("static"), dest)?;

    publish_bundle_images(&content, dest, prev_dest)?;

    let env = template_env(theme, i18n.clone(), assets.urls.clone());

    let mut lang_data: HashMap<String, LangData> = HashMap::new();
    for lang in &config.languages {
        lang_data.insert(
            lang.code.clone(),
            build_lang_posts(&config, &content, &i18n, &lang.code)?,
        );
    }

    for lang in &config.languages {
        let render = LangRender {
            env: &env,
            i18n: &i18n,
            config: &config,
            content: &content,
            dest,
            theme_js: &assets.theme_js,
            lang,
            prefix: lang.url_prefix(&config.default_lang),
            site: site_ctx(&config, lang, &content),
            data: &lang_data[&lang.code],
        };
        render.render_all(&lang_data)?;
    }

    write_sitemaps(&config, &content, &lang_data, dest)?;

    write_file(
        dest,
        "robots.txt",
        &format!(
            "User-agent: *\nAllow: /\n\nSitemap: {}/sitemap.xml\n",
            config.base_url
        ),
    )?;

    // 文案完整性检查：渲染过程中任何一次 t() 打空都算构建失败，
    // 不让「构建成功但线上文案空白」这种静默错误溜出去。
    let missing = i18n.missing_keys();
    if !missing.is_empty() {
        anyhow::bail!("i18n 缺少文案 key：{}", missing.join("、"));
    }

    Ok(())
}

/// 文章 bundle 的图片资源只按默认语言路径发布一份；
/// 大图顺带生成 srcset 用的缩放变体（并行，见 images.rs），并复用旧产物中
/// 原图未变动时已生成的变体以加速重建。
fn publish_bundle_images(content: &Content, dest: &Path, prev_dest: Option<&Path>) -> Result<()> {
    let mut resize_jobs = Vec::new();
    for bundle in &content.posts {
        let out_dir = dest.join("posts").join(&bundle.slug);
        let cache_dir = prev_dest
            .map(|prev| prev.join("posts").join(&bundle.slug))
            .filter(|dir| dir.is_dir());
        std::fs::create_dir_all(&out_dir)?;
        for res in &bundle.resources {
            std::fs::copy(&res.disk_path, out_dir.join(&res.name))?;
            if !res.variants.is_empty() {
                resize_jobs.push(crate::images::ResizeJob {
                    src: res.disk_path.clone(),
                    out_dir: out_dir.clone(),
                    cache_dir: cache_dir.clone(),
                    name: res.name.clone(),
                    widths: res.variants.clone(),
                });
            }
        }
    }
    crate::images::generate(&resize_jobs)
}

fn template_env(
    theme: &Path,
    i18n: Arc<I18n>,
    asset_urls: HashMap<String, String>,
) -> Environment<'static> {
    let mut env = Environment::new();
    env.set_loader(path_loader(theme.join("templates")));
    env.set_keep_trailing_newline(true);
    env.set_undefined_behavior(UndefinedBehavior::Chainable);
    env.add_function(
        "t",
        move |state: &State, key: String, kwargs: Kwargs| -> String {
            let lang = state
                .lookup("lang")
                .and_then(|v| v.as_str().map(String::from))
                .unwrap_or_default();
            let mut args = HashMap::new();
            for name in kwargs.args() {
                if let Ok(v) = kwargs.get::<Value>(name) {
                    args.insert(name.to_string(), v.to_string());
                }
            }
            i18n.translate(&lang, &key, &args)
        },
    );
    env.add_function("asset", move |path: String| -> String {
        asset_urls.get(&path).cloned().unwrap_or_else(|| {
            eprintln!("警告: 找不到资源 {path}");
            format!("/{path}")
        })
    });
    env
}

fn site_ctx(config: &SiteConfig, lang: &Language, content: &Content) -> SiteCtx {
    let prefix = lang.url_prefix(&config.default_lang);
    // 每种语言的独立页 URL（sidebar 链接用）：front matter 的
    // url 是最终绝对路径本身（英文页已经自带 /en 前缀）
    let special_rel = |key: &str| -> String {
        content
            .pages
            .iter()
            .find(|p| p.key == key && p.lang == lang.code)
            .and_then(|p| p.fm.url.clone())
            .unwrap_or_default()
    };
    let other = config.languages.iter().find(|l| l.code != lang.code);
    SiteCtx {
        title: config.title.clone(),
        lang: lang.code.clone(),
        locale: lang.locale.clone(),
        home_rel: lang.home_rel(&config.default_lang),
        first_post_date: content
            .posts
            .iter()
            .flat_map(|post| &post.versions)
            .map(|page| page.date)
            .min()
            .map(|date| date.to_rfc3339())
            .unwrap_or_default(),
        current_year: chrono::Utc::now().year(),
        rss_rel: format!("{prefix}/feed.xml"),
        jsonfeed_rel: format!("{prefix}/feed.json"),
        about_rel: special_rel("about"),
        other_lang_home_rel: other
            .map(|l| l.home_rel(&config.default_lang))
            .unwrap_or_default(),
        other_lang_locale: other.map(|l| l.locale.clone()).unwrap_or_default(),
    }
}

/// 一种语言的全部页面渲染。字段都是借用：一次构建里每种语言建一个。
struct LangRender<'a> {
    env: &'a Environment<'static>,
    i18n: &'a I18n,
    config: &'a SiteConfig,
    content: &'a Content,
    dest: &'a Path,
    theme_js: &'a str,
    lang: &'a Language,
    prefix: String,
    site: SiteCtx,
    data: &'a LangData,
}

impl LangRender<'_> {
    fn render_all(&self, lang_data: &HashMap<String, LangData>) -> Result<()> {
        let home = home_ctx(self.config, self.lang, self.data)?;
        let cards: Vec<&PostCard> = self.data.cards.iter().collect();
        self.render_collection("home.html", &home, &cards, false)?;
        // 独立页面单独渲染；订阅只收录文章。
        let page_renders: Vec<(&RawPage, markdown::Rendered)> = self
            .content
            .pages
            .iter()
            .filter(|p| p.lang == self.lang.code && p.kind == PageKind::Page)
            .map(|p| (p, markdown::render(&p.body, &[], "")))
            .collect();
        self.home_feeds(&home)?;
        self.notfound()?;
        self.static_pages(&page_renders)?;
        self.archives()?;
        self.taxonomies(lang_data)?;
        self.post_pages()
    }

    /// 渲染一个页面模板：base 上下文（lang/site/page）+ 模板特有的 extra
    fn render_page(
        &self,
        template: &str,
        out_rel: &str,
        page: &PageCtx,
        extra: Value,
    ) -> Result<()> {
        let base = minijinja::context! {
            lang => self.lang.code.clone(),
            site => &self.site,
            page => page,
            posts => &self.data.post_refs,
            category_links => &self.data.categories,
            timeline => &self.data.timeline,
            theme_js => self.theme_js,
        };
        render_to(
            self.env,
            template,
            self.dest,
            out_rel,
            minijinja::context! { ..extra, ..base },
        )
    }

    fn render_collection(
        &self,
        template: &str,
        root: &PageCtx,
        cards: &[&PostCard],
        is_category: bool,
    ) -> Result<()> {
        let total = cards.len().div_ceil(COLLECTION_PAGE_SIZE).max(1);
        for index in 0..total {
            let number = index + 1;
            let start = index * COLLECTION_PAGE_SIZE;
            let chunk = &cards[start..(start + COLLECTION_PAGE_SIZE).min(cards.len())];
            let mut page = root.clone();
            if root.is_home {
                page.section = "home".into();
            }
            if number > 1 {
                page.is_home = false;
                page.rel_permalink = collection_page_rel(&root.rel_permalink, number);
                page.permalink = format!("{}{}", self.config.base_url, page.rel_permalink);
                page.canonical = page.permalink.clone();
                let marker = self.i18n.translate(
                    &self.lang.code,
                    "currentPageLabel",
                    &HashMap::from([("Number".into(), number.to_string())]),
                );
                page.title = if root.title == self.config.title {
                    marker
                } else {
                    format!("{} · {marker}", root.title)
                };
                page.all_translations.retain(|tr| tr.lang == self.lang.code);
                for tr in &mut page.all_translations {
                    tr.rel = page.rel_permalink.clone();
                    tr.permalink = page.permalink.clone();
                }
                page.internal_meta = internal_meta_block(&InternalMeta::new(
                    self.lang,
                    self.config,
                    &page.permalink,
                    &page.title,
                    &page.description,
                    "",
                ));
            }
            let mut years: Vec<YearCards> = Vec::new();
            for &card in chunk {
                match years.last_mut() {
                    Some(group) if group.year == card.year => group.cards.push(card),
                    _ => years.push(YearCards {
                        year: card.year.clone(),
                        cards: vec![card],
                    }),
                }
            }
            let next =
                (number < total).then(|| collection_page_rel(&root.rel_permalink, number + 1));
            let disk_rel =
                percent_encoding::percent_decode_str(&page.rel_permalink).decode_utf8()?;
            self.render_page(
                template,
                &format!("{}index.html", disk_rel.trim_start_matches('/')),
                &page,
                minijinja::context! {
                    cards => chunk,
                    archive_years => &years,
                    is_category => is_category,
                    list_page => number,
                    list_next_url => next,
                    list_root_url => &root.rel_permalink,
                },
            )?;
        }
        Ok(())
    }

    /// 把带语言前缀的根相对路径写到产物目录
    fn write(&self, rel: &str, content: &str) -> Result<()> {
        write_file(self.dest, rel.trim_start_matches('/'), content)
    }

    /// 写一份 RSS：channel 元数据取自页面上下文（self_link 用 page.rss_rel）
    fn write_feed(
        &self,
        out_rel: &str,
        page: &PageCtx,
        last_build_date: Option<String>,
        items: &[RssItem],
    ) -> Result<()> {
        let self_rel = page.rss_rel.clone().unwrap_or_default();
        let rss = render_rss(
            &RssChannel {
                title: channel_title(&page.title, &self.config.title),
                link: page.permalink.clone(),
                description: &page.description,
                locale: &self.lang.locale,
                author: &self.config.title,
                last_build_date,
                self_link: format!("{}{self_rel}", self.config.base_url),
                base_url: &self.config.base_url,
            },
            items,
        );
        self.write(out_rel, &rss)
    }

    /// 首页的 RSS / JSON Feed / index.json
    fn home_feeds(&self, home: &PageCtx) -> Result<()> {
        let config = self.config;
        let lang = self.lang;
        let card_refs: Vec<&PostCard> = self.data.cards.iter().collect();

        let last_build_date = self.data.cards.first().map(|card| card.pub_date.clone());
        self.write_feed(
            &format!("{}/feed.xml", self.prefix),
            home,
            last_build_date,
            &card_rss_items(&card_refs),
        )?;

        self.write(
            &format!("{}/feed.json", self.prefix),
            &feed_json(
                &config.title,
                &home.permalink,
                &format!("{}{}", config.base_url, self.site.jsonfeed_rel),
                &lang.description,
                &lang.locale,
                &card_refs,
                &config.base_url,
            ),
        )?;

        self.write(
            &format!("{}/index.json", self.prefix),
            &index_json(&card_refs, lang.has_cjk),
        )
    }

    fn notfound(&self) -> Result<()> {
        let ctx = notfound_ctx(self.config, self.lang)?;
        self.render_page(
            "notfound.html",
            format!("{}/404.html", self.prefix).trim_start_matches('/'),
            &ctx,
            minijinja::context! {},
        )
    }

    /// 独立页面（跳过 _index 之类的 Section 页，
    /// 它们只是 `build.render: never` 的占位配置页，没有真实 url）
    fn static_pages(&self, page_renders: &[(&RawPage, markdown::Rendered)]) -> Result<()> {
        for (raw_page, rendered) in page_renders {
            let word_count = if self.lang.has_cjk {
                content::word_count_cjk(&rendered.plain)
            } else {
                content::word_count_latin(&rendered.plain)
            };
            let ctx = static_page_ctx(
                self.config,
                self.lang,
                self.content,
                raw_page,
                rendered.html.clone(),
                word_count,
            )?;
            let template = match raw_page.fm.layout.as_deref() {
                Some("about") => "about.html",
                _ => "single.html",
            };
            let out_rel = format!("{}index.html", ctx.rel_permalink.trim_start_matches('/'));
            self.render_page(
                template,
                &out_rel,
                &ctx,
                minijinja::context! {
                    post_count_fmt => format_number(self.data.post_refs.len()),
                    total_words_fmt => format_number(self.data.total_words),
                },
            )?;
        }
        Ok(())
    }

    fn archives(&self) -> Result<()> {
        let Some(raw_page) = self
            .content
            .archives
            .iter()
            .find(|p| p.lang == self.lang.code)
        else {
            return Ok(());
        };
        let rendered = markdown::render(&raw_page.body, &[], "");
        let ctx = archives_ctx(
            self.config,
            self.lang,
            self.content,
            raw_page,
            rendered.html,
        )?;
        let cards: Vec<&PostCard> = self.data.cards.iter().collect();
        self.render_collection("archives.html", &ctx, &cards, false)
    }

    /// 分类/标签：列表页 + 各 term 页（term 页带自己的 feed.xml）
    fn taxonomies(&self, lang_data: &HashMap<String, LangData>) -> Result<()> {
        let config = self.config;
        for (taxonomy, singular, terms) in [
            ("categories", "category", &self.data.categories),
            ("tags", "tag", &self.data.tags),
        ] {
            let mut sorted_terms = terms.clone();
            sort_terms_by_count(&mut sorted_terms);
            if taxonomy == "categories" {
                let title = self
                    .i18n
                    .translate(&self.lang.code, "navCategories", &HashMap::new());
                let ctx = terms_list_ctx(
                    config,
                    self.lang,
                    taxonomy,
                    singular,
                    &title,
                    self.data.newest_date,
                )?;
                let cards: Vec<&PostCard> = self.data.cards.iter().collect();
                self.render_collection("taxonomy-list.html", &ctx, &cards, true)?;
            }

            for term in &sorted_terms {
                // 按 config.languages 的固定顺序（zh 在前）列出这个 term
                // 在每种语言下的对应页——不管当前渲染的是哪个语言，顺序都一样
                let all_translations: Vec<TranslationRef> = config
                    .languages
                    .iter()
                    .filter_map(|l| {
                        let r = if l.code == self.lang.code {
                            term.rel.clone()
                        } else {
                            let other_terms = if taxonomy == "categories" {
                                &lang_data[&l.code].categories
                            } else {
                                &lang_data[&l.code].tags
                            };
                            let other_term = other_terms.iter().find(|t| t.slug == term.slug)?;
                            format!(
                                "{}/{taxonomy}/{}/",
                                l.url_prefix(&config.default_lang),
                                content::encode_path(&other_term.slug)
                            )
                        };
                        Some(TranslationRef {
                            lang: l.code.clone(),
                            locale: l.locale.clone(),
                            permalink: format!("{}{r}", config.base_url),
                            rel: r,
                        })
                    })
                    .collect();

                let cards = term_cards(&self.data.cards, term);
                let newest = cards.iter().map(|c| c.date).max();
                let description = if taxonomy == "categories" {
                    category_description(self.i18n, &self.lang.code, &term.slug, &term.title)
                } else {
                    self.lang.description.clone()
                };
                let ctx = term_ctx(
                    config,
                    self.lang,
                    singular,
                    term,
                    newest,
                    all_translations,
                    &description,
                )?;
                // 文件系统路径要用没编码过的原始 slug（磁盘目录名就是真实的
                // UTF-8 字符），不能用 term.rel——那个是给 href/canonical 用的
                // 百分号编码形式，两者只在纯 ASCII slug 时恰好相同
                let disk_dir = format!("{}/{taxonomy}/{}/", self.prefix, term.slug)
                    .trim_start_matches('/')
                    .to_string();
                self.render_collection(
                    "taxonomy-term.html",
                    &ctx,
                    &cards,
                    taxonomy == "categories",
                )?;

                let last_build_date =
                    newest.map(|d| d.format("%a, %d %b %Y %H:%M:%S %z").to_string());
                self.write_feed(
                    &format!("{disk_dir}feed.xml"),
                    &ctx,
                    last_build_date,
                    &card_rss_items(&cards),
                )?;
            }
        }
        Ok(())
    }

    fn post_pages(&self) -> Result<()> {
        for page in &self.data.posts {
            let out_rel = format!("{}index.html", page.rel_permalink.trim_start_matches('/'));
            self.render_page("single.html", &out_rel, page, minijinja::context! {})?;
        }
        Ok(())
    }
}

fn build_lang_posts(
    config: &SiteConfig,
    content: &Content,
    i18n: &I18n,
    lang_code: &str,
) -> Result<LangData> {
    let lang = config.language(lang_code);
    let prefix = lang.url_prefix(&config.default_lang);
    let date_layout = i18n.translate(lang_code, "dateFormat", &HashMap::new());

    // 该语言下的文章（已按日期倒序）
    let mut items: Vec<(&PostBundle, &RawPage)> = Vec::new();
    for bundle in &content.posts {
        if let Some(v) = bundle.versions.iter().find(|v| v.lang == lang_code) {
            items.push((bundle, v));
        }
    }
    items.sort_by_key(|b| std::cmp::Reverse(b.1.date));

    let term_ref = |taxonomy: &str, name: &str| TermRef {
        title: if taxonomy == "tags" {
            name.to_string()
        } else {
            content::title_case(name)
        },
        raw: name.to_string(),
        rel: format!(
            "{prefix}/{taxonomy}/{}/",
            content::encode_path(&content::urlize(name))
        ),
    };

    let mut post_refs = Vec::new();
    for (bundle, page) in &items {
        post_refs.push(PostRef {
            title: page.fm.title.clone(),
            rel: format!("{prefix}/posts/{}/", content::encode_path(&bundle.slug)),
            date_iso: page.date.format("%Y-%m-%d").to_string(),
            date_display: page.date.format(&date_layout).to_string(),
            date_mmdd: page.date.format("%m.%d").to_string(),
            year: page.date.format("%Y").to_string(),
            category: page
                .fm
                .categories
                .first()
                .map(|c| term_ref("categories", c)),
        });
    }

    // 文章侧栏按年份分组，保持原本从新到旧的文章顺序。
    let mut timeline: Vec<YearGroup> = Vec::new();
    for post in &post_refs {
        match timeline.last_mut() {
            Some(group) if group.year == post.year => group.posts.push(post.clone()),
            _ => timeline.push(YearGroup {
                year: post.year.clone(),
                posts: vec![post.clone()],
            }),
        }
    }

    let about_permalink = content
        .pages
        .iter()
        .find(|p| p.key == "about" && p.lang == lang_code)
        .and_then(|p| p.fm.url.clone())
        .map(|url| format!("{}{url}", config.base_url));

    let mut posts = Vec::new();
    let mut total_words = 0usize;
    // 用 Vec 保留「首次出现」顺序，而不是 HashMap（迭代顺序每次进程随机，
    // 会导致构建产物不确定）
    let mut cat_terms: Vec<TermAgg> = Vec::new();
    let mut tag_terms: Vec<TermAgg> = Vec::new();
    let mut all_cards: Vec<PostCard> = Vec::new();
    for (idx, (bundle, page)) in items.iter().enumerate() {
        let rel = format!("{prefix}/posts/{}/", content::encode_path(&bundle.slug));
        let bundle_rel = format!("/posts/{}/", content::encode_path(&bundle.slug));
        let rendered = markdown::render(&page.body, &bundle.resources, &bundle_rel);
        let word_count = if lang.has_cjk {
            content::word_count_cjk(&rendered.plain)
        } else {
            content::word_count_latin(&rendered.plain)
        };
        total_words += word_count;
        let reading_time = if lang.has_cjk {
            word_count.div_ceil(501)
        } else {
            word_count.div_ceil(213)
        };
        let h2_count = rendered.toc.iter().filter(|t| t.level == 2).count();
        let has_toc = h2_count > 1;
        let permalink = format!("{}{rel}", config.base_url);
        // 没写 description 时兜底用正文摘要，而不是留空——home/archives 已经有
        // 站点级兜底（lang.description），单篇文章没有，不然 meta
        // description/og/twitter 描述整块留空
        let description =
            page.fm.description.clone().unwrap_or_else(|| {
                plain_summary(&rendered.plain, config.summary_length, lang.has_cjk)
            });
        let date_rfc = page.date.to_rfc3339();

        let all_translations = translations_of(config, bundle);
        let tags: Vec<TermRef> = page.fm.tags.iter().map(|t| term_ref("tags", t)).collect();
        let categories: Vec<TermRef> = page
            .fm
            .categories
            .iter()
            .map(|c| term_ref("categories", c))
            .collect();
        // 保留作品名和缩写的原始大小写，页面、搜索和 SEO 使用同一份标签。
        let og_tags = page.fm.tags.clone();

        // 正文里出现的第一张图（不管 front matter 有没有声明），给 og:image
        // 和 jsonld 的兜底用
        let cover_abs = rendered
            .first_image_src
            .as_ref()
            .map(|src| format!("{}{src}", config.base_url));

        // og:image / twitter:image / itemprop="image"：优先 front matter
        // images（解析为文章资源地址），没声明时使用正文首图。
        // 没有图片的页面不输出图片元数据。
        let og_image = page
            .fm
            .images
            .first()
            .map(|img| resolve_bundle_image(config, bundle, &bundle_rel, img))
            .or(cover_abs);

        let jsonld = schema_blogposting_json(
            &page.fm.title,
            &description,
            og_image.as_deref(),
            &og_tags,
            &permalink,
            &date_rfc,
            &config.title,
            about_permalink.as_deref(),
            &lang.locale,
        );
        let mut meta = InternalMeta::new(
            lang,
            config,
            &permalink,
            &page.fm.title,
            &description,
            &date_rfc,
        );
        meta.og_type = "article";
        meta.section = Some("posts");
        meta.tags = &og_tags;
        meta.image = og_image;
        meta.word_count = Some(word_count);
        meta.jsonld = Some(&jsonld);
        let internal_meta = internal_meta_block(&meta);

        // 归档卡片封面永远是正文里第一张图，跟 og:image 的解析逻辑（会优先
        // 用 front matter images）是两条不同的路径，故意不共用。
        // 卡片封面常态显示宽度只有几百 px：src 取 768w 变体兜底，
        // 别让一张卡片缩略图拖整张 2560 原图。但归档网格是 auto-fit，
        // 筛选后只剩一张卡时会拉到整个内容栏宽（最宽 1060px CSS 像素），
        // 所以 srcset 带上全部档位，靠模板里的 sizes=auto 按真实布局宽度换档。
        let cover_resource = rendered.first_image_src.as_deref().and_then(|src| {
            bundle
                .resources
                .iter()
                .find(|r| format!("{bundle_rel}{}", r.name) == src)
        });
        let cover_url = rendered.first_image_src.clone().map(|src| {
            cover_resource
                .filter(|r| r.variants.contains(&768))
                .map(|r| format!("{bundle_rel}{}", crate::images::variant_name(&r.name, 768)))
                .unwrap_or(src)
        });
        let cover_srcset = cover_resource
            .and_then(|r| crate::images::srcset(&bundle_rel, &r.name, r.width, &r.variants));
        let cover_position = page
            .fm
            .cover_position
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .or_else(|| {
                cover_resource
                    .filter(|r| r.width > 0 && r.height > r.width)
                    .map(|_| "50% 20%".to_string())
            });
        let card = PostCard {
            title: page.fm.title.clone(),
            rel: rel.clone(),
            permalink: permalink.clone(),
            date_iso: post_refs[idx].date_iso.clone(),
            date_display: post_refs[idx].date_display.clone(),
            date_mmdd: post_refs[idx].date_mmdd.clone(),
            year: post_refs[idx].year.clone(),
            pub_date: page.date.format("%a, %d %b %Y %H:%M:%S %z").to_string(),
            word_count,
            image_count: rendered.html.matches("<img").count(),
            summary: description.clone(),
            categories_raw: page.fm.categories.clone(),
            tags_raw: page.fm.tags.clone(),
            tags_title: og_tags.clone(),
            cover_url,
            cover_srcset,
            cover_position,
            content_html: rendered.html.clone(),
            plain: collapse_ws(&html_unescape_typographic(&rendered.plain)),
            date_rfc3339: page.date.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            // JSON Feed 显式封面与页面 SEO 共用 bundle 图片解析。
            image: page
                .fm
                .images
                .first()
                .map(|img| resolve_bundle_image(config, bundle, &bundle_rel, img)),
            date: page.date,
            sitemap_disable: page.fm.sitemap.disable,
        };
        for cat in &page.fm.categories {
            let tref = term_ref("categories", cat);
            term_agg(&mut cat_terms, cat, &tref).posts.push(idx);
        }
        for tag in &page.fm.tags {
            let tref = term_ref("tags", tag);
            term_agg(&mut tag_terms, tag, &tref).posts.push(idx);
        }
        all_cards.push(card);

        posts.push(PageCtx {
            is_home: false,
            is_post: true,
            layout: String::new(),
            section: "posts".into(),
            title: page.fm.title.clone(),
            description_meta: collapse_ws(&description),
            description,
            rel_permalink: rel,
            canonical: permalink.clone(),
            rss_rel: None,
            permalink,
            date_iso: page.date.format("%Y-%m-%d").to_string(),
            date_display: page.date.format(&date_layout).to_string(),
            reading_time,
            tags,
            categories,
            spoiler: page.fm.spoiler.clone(),
            content_html: rendered.html,
            toc_html: markdown::toc_html(&rendered.toc),
            has_toc,
            all_translations,
            internal_meta,
        });
    }
    for term in cat_terms.iter_mut().chain(tag_terms.iter_mut()) {
        term.count = term.posts.len();
    }

    let newest_date = items.first().map(|(_, p)| p.date);
    Ok(LangData {
        posts,
        post_refs,
        timeline,
        newest_date,
        total_words,
        categories: cat_terms,
        tags: tag_terms,
        cards: all_cards,
    })
}

fn home_ctx(config: &SiteConfig, lang: &Language, data: &LangData) -> Result<PageCtx> {
    let prefix = lang.url_prefix(&config.default_lang);
    let rel = lang.home_rel(&config.default_lang);
    let permalink = format!("{}{rel}", config.base_url);
    let date_rfc = data.newest_date.map(|d| d.to_rfc3339()).unwrap_or_default();

    // 首页的语言切换目标：另一语言的首页
    let all_translations = config
        .languages
        .iter()
        .map(|l| {
            let r = l.home_rel(&config.default_lang);
            TranslationRef {
                lang: l.code.clone(),
                locale: l.locale.clone(),
                permalink: format!("{}{r}", config.base_url),
                rel: r,
            }
        })
        .collect();

    let internal_meta = internal_meta_block(&InternalMeta::new(
        lang,
        config,
        &permalink,
        &config.title,
        &lang.description,
        &date_rfc,
    ));

    Ok(PageCtx {
        is_home: true,
        title: config.title.clone(),
        description_meta: collapse_ws(&lang.description),
        description: lang.description.clone(),
        rel_permalink: rel,
        canonical: permalink.clone(),
        rss_rel: Some(format!("{prefix}/feed.xml")),
        permalink,
        all_translations,
        internal_meta,
        ..Default::default()
    })
}

/// 独立页面（如 about）：og:type=article、section=pages
fn static_page_ctx(
    config: &SiteConfig,
    lang: &Language,
    content: &Content,
    page: &RawPage,
    content_html: String,
    word_count: usize,
) -> Result<PageCtx> {
    let url = page.fm.url.clone().unwrap_or_default();
    let permalink = format!("{}{url}", config.base_url);
    let description = page.fm.description.clone().unwrap_or_default();
    let date_rfc = page.date.to_rfc3339();

    let all_translations = config
        .languages
        .iter()
        .filter_map(|l| {
            content
                .pages
                .iter()
                .find(|p| p.key == page.key && p.lang == l.code)
                .and_then(|p| p.fm.url.clone())
                .map(|u| TranslationRef {
                    lang: l.code.clone(),
                    locale: l.locale.clone(),
                    permalink: format!("{}{u}", config.base_url),
                    rel: u,
                })
        })
        .collect();

    let mut meta = InternalMeta::new(
        lang,
        config,
        &permalink,
        &page.fm.title,
        &description,
        &date_rfc,
    );
    meta.og_type = "article";
    meta.section = Some("pages");
    meta.word_count = Some(word_count);
    let internal_meta = internal_meta_block(&meta);

    Ok(PageCtx {
        layout: page.fm.layout.clone().unwrap_or_default(),
        section: "pages".into(),
        title: page.fm.title.clone(),
        description_meta: collapse_ws(&description),
        description,
        rel_permalink: url,
        canonical: permalink.clone(),
        permalink,
        content_html,
        all_translations,
        internal_meta,
        ..Default::default()
    })
}

/// archives 页：og:type=website（section 页而非 article）；URL 是算出来的
/// （content/archives/_index.md 没有自己的 url 字段，不像 about 等独立页面）
fn archives_ctx(
    config: &SiteConfig,
    lang: &Language,
    content: &Content,
    page: &RawPage,
    content_html: String,
) -> Result<PageCtx> {
    let prefix = lang.url_prefix(&config.default_lang);
    let rel = format!("{prefix}/archives/");
    let permalink = format!("{}{rel}", config.base_url);
    let description = page.fm.description.clone().unwrap_or_default();
    let date_rfc = if page.date.timestamp() == 0 {
        String::new()
    } else {
        page.date.to_rfc3339()
    };

    let all_translations = config
        .languages
        .iter()
        .filter_map(|l| {
            content.archives.iter().find(|p| p.lang == l.code)?;
            let r = format!("{}/archives/", l.url_prefix(&config.default_lang));
            Some(TranslationRef {
                lang: l.code.clone(),
                locale: l.locale.clone(),
                permalink: format!("{}{r}", config.base_url),
                rel: r,
            })
        })
        .collect();

    let internal_meta = internal_meta_block(&InternalMeta::new(
        lang,
        config,
        &permalink,
        &page.fm.title,
        &description,
        &date_rfc,
    ));

    Ok(PageCtx {
        layout: "archives".into(),
        section: "archives".into(),
        title: page.fm.title.clone(),
        description_meta: collapse_ws(&description),
        description,
        rel_permalink: rel,
        canonical: permalink.clone(),
        permalink,
        content_html,
        all_translations,
        internal_meta,
        ..Default::default()
    })
}

/// 单个 term 页（如 /tags/example/）：没有专属内容，标题/描述都是自动生成的
/// （标题 = term 的自动 title，描述退到站点描述），日期取这个 term 下
/// 最新一篇文章的日期
fn term_ctx(
    config: &SiteConfig,
    lang: &Language,
    taxonomy_singular: &str,
    term: &TermAgg,
    newest: Option<DateTime<FixedOffset>>,
    all_translations: Vec<TranslationRef>,
    description: &str,
) -> Result<PageCtx> {
    let permalink = format!("{}{}", config.base_url, term.rel);
    let description = description.to_string();
    let date_rfc = newest.map(|d| d.to_rfc3339()).unwrap_or_default();

    let internal_meta = internal_meta_block(&InternalMeta::new(
        lang,
        config,
        &permalink,
        &term.title,
        &description,
        &date_rfc,
    ));

    Ok(PageCtx {
        section: taxonomy_singular.into(),
        title: term.title.clone(),
        description_meta: collapse_ws(&description),
        description,
        rel_permalink: term.rel.clone(),
        canonical: permalink.clone(),
        rss_rel: Some(format!("{}feed.xml", term.rel)),
        permalink,
        all_translations,
        internal_meta,
        ..Default::default()
    })
}

/// 分类列表页使用当前语言的导航标题。
fn terms_list_ctx(
    config: &SiteConfig,
    lang: &Language,
    taxonomy: &str,
    taxonomy_singular: &str,
    title: &str,
    newest_date: Option<DateTime<FixedOffset>>,
) -> Result<PageCtx> {
    let prefix = lang.url_prefix(&config.default_lang);
    let rel = format!("{prefix}/{taxonomy}/");
    let permalink = format!("{}{rel}", config.base_url);
    let description = lang.description.clone();
    let date_rfc = newest_date.map(|d| d.to_rfc3339()).unwrap_or_default();

    // 每种语言各自独立算 rel（不能拿当前语言已经拼好前缀的 rel 去给
    // 别的语言复用），按 config.languages 的固定顺序排列
    let all_translations = config
        .languages
        .iter()
        .map(|l| {
            let r = format!("{}/{taxonomy}/", l.url_prefix(&config.default_lang));
            TranslationRef {
                lang: l.code.clone(),
                locale: l.locale.clone(),
                permalink: format!("{}{r}", config.base_url),
                rel: r,
            }
        })
        .collect();

    let internal_meta = internal_meta_block(&InternalMeta::new(
        lang,
        config,
        &permalink,
        title,
        &description,
        &date_rfc,
    ));

    Ok(PageCtx {
        section: taxonomy_singular.into(),
        title: title.into(),
        description_meta: collapse_ws(&description),
        description,
        canonical: permalink.clone(),
        rel_permalink: rel,
        permalink,
        all_translations,
        internal_meta,
        ..Default::default()
    })
}

fn notfound_ctx(config: &SiteConfig, lang: &Language) -> Result<PageCtx> {
    let prefix = lang.url_prefix(&config.default_lang);
    let rel = format!("{prefix}/404.html");
    let permalink = format!("{}{rel}", config.base_url);

    let all_translations = config
        .languages
        .iter()
        .map(|l| {
            let r = format!("{}/404.html", l.url_prefix(&config.default_lang));
            TranslationRef {
                lang: l.code.clone(),
                locale: l.locale.clone(),
                permalink: format!("{}{r}", config.base_url),
                rel: r,
            }
        })
        .collect();

    let internal_meta = internal_meta_block(&InternalMeta::new(
        lang,
        config,
        &permalink,
        "404 Page not found",
        &lang.description,
        "",
    ));

    Ok(PageCtx {
        title: "404 Page not found".into(),
        description_meta: collapse_ws(&lang.description),
        description: lang.description.clone(),
        rel_permalink: rel,
        canonical: permalink.clone(),
        permalink,
        all_translations,
        internal_meta,
        ..Default::default()
    })
}

fn translations_of(config: &SiteConfig, bundle: &PostBundle) -> Vec<TranslationRef> {
    // 按语言权重排序（zh 在前），包含自身
    let mut out = Vec::new();
    for lang in &config.languages {
        if bundle.versions.iter().any(|v| v.lang == lang.code) {
            let prefix = lang.url_prefix(&config.default_lang);
            let rel = format!("{prefix}/posts/{}/", content::encode_path(&bundle.slug));
            out.push(TranslationRef {
                lang: lang.code.clone(),
                locale: lang.locale.clone(),
                permalink: format!("{}{rel}", config.base_url),
                rel,
            });
        }
    }
    out
}

/// 千位加英文逗号分隔（关于页统计数字用）
fn format_number(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    let len = digits.len();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// 把纯文本里残留的 HTML 实体解码回真实字符（typographer 输出的弯引号/
/// 破折号/省略号，以及被原样转义出来的 `&quot;`/`&#34;` 等）——
/// index.json 与兜底摘要用的是解码后的纯文本形态
fn html_unescape_typographic(s: &str) -> String {
    s.replace("&ldquo;", "\u{201c}")
        .replace("&rdquo;", "\u{201d}")
        .replace("&lsquo;", "\u{2018}")
        .replace("&rsquo;", "\u{2019}")
        .replace("&hellip;", "\u{2026}")
        .replace("&mdash;", "\u{2014}")
        .replace("&ndash;", "\u{2013}")
        .replace("&quot;", "\"")
        .replace("&#34;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

pub(crate) fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 把 front matter `images` 里的文件名解析成完整 URL：命中 bundle 内资源就
/// 带上 /posts/slug/ 前缀，否则当站点根路径处理
fn resolve_bundle_image(
    config: &SiteConfig,
    bundle: &PostBundle,
    bundle_rel: &str,
    img: &str,
) -> String {
    if bundle.resources.iter().any(|r| r.name == *img) {
        format!("{}{bundle_rel}{img}", config.base_url)
    } else {
        format!("{}/{img}", config.base_url)
    }
}

/// 文章没写 description 时的兜底摘要：CJK 语言没有空白分词，按字符数截前
/// `max_words` 个；拉丁语系按空白分词截前 `max_words` 个词，避免切碎单词。
/// 摘要长度来自 site.toml 的 summary_length。
fn plain_summary(plain: &str, max_words: usize, has_cjk: bool) -> String {
    let trimmed = plain.trim();
    if has_cjk {
        let chars: Vec<char> = trimmed.chars().collect();
        if chars.len() <= max_words {
            return trimmed.to_string();
        }
        let excerpt: String = chars[..max_words].iter().collect();
        format!("{excerpt}…")
    } else {
        let words: Vec<&str> = trimmed.split_whitespace().collect();
        if words.len() <= max_words {
            return trimmed.to_string();
        }
        format!("{}…", words[..max_words].join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collection_urls_keep_language_and_encoded_category_paths() {
        assert_eq!(collection_page_rel("/", 1), "/");
        assert_eq!(collection_page_rel("/", 2), "/page/2/");
        assert_eq!(
            collection_page_rel("/en/archives/", 3),
            "/en/archives/page/3/"
        );
        assert_eq!(
            collection_page_rel("/categories/%E6%B8%B8%E6%88%8F/", 2),
            "/categories/%E6%B8%B8%E6%88%8F/page/2/"
        );
    }
}
