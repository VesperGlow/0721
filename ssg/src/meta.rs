//! head 元数据块：og/twitter/microdata、JSON-LD，以及全站共用的 HTML 转义工具。

use crate::config::{Language, SiteConfig};

pub(crate) struct InternalMeta<'a> {
    pub(crate) permalink: &'a str,
    pub(crate) site_title: &'a str,
    pub(crate) title: &'a str,
    pub(crate) description: &'a str,
    pub(crate) locale: String,
    pub(crate) og_type: &'a str,
    pub(crate) section: Option<&'a str>,
    pub(crate) date_published: &'a str,
    pub(crate) date_modified: &'a str,
    pub(crate) tags: &'a [String],
    pub(crate) image: Option<String>,
    pub(crate) word_count: Option<usize>,
    pub(crate) jsonld: Option<&'a str>,
}

impl<'a> InternalMeta<'a> {
    /// og:type=website、无 tags/jsonld 的基础形态；文章/独立页在此之上覆写
    /// og_type / section / tags / image / word_count / jsonld
    pub(crate) fn new(
        lang: &'a Language,
        config: &'a SiteConfig,
        permalink: &'a str,
        title: &'a str,
        description: &'a str,
        date_rfc: &'a str,
    ) -> Self {
        InternalMeta {
            permalink,
            site_title: &config.title,
            title,
            description,
            locale: lang.locale.replace('-', "_"),
            og_type: "website",
            section: None,
            date_published: date_rfc,
            date_modified: date_rfc,
            tags: &[],
            image: None,
            word_count: None,
            jsonld: None,
        }
    }
}

/// opengraph / twitter cards / schema.org microdata / JSON-LD 的整块 head 输出
pub(crate) fn internal_meta_block(m: &InternalMeta) -> String {
    let esc = escape_attr;
    let mut lines = vec![
        format!(
            "<meta property=\"og:url\" content=\"{}\">",
            esc(m.permalink)
        ),
        format!(
            "<meta property=\"og:site_name\" content=\"{}\">",
            esc(m.site_title)
        ),
        format!("<meta property=\"og:title\" content=\"{}\">", esc(m.title)),
        format!(
            "<meta property=\"og:description\" content=\"{}\">",
            esc(m.description)
        ),
        format!(
            "<meta property=\"og:locale\" content=\"{}\">",
            esc(&m.locale)
        ),
        format!("<meta property=\"og:type\" content=\"{}\">", m.og_type),
    ];
    if m.og_type == "article" {
        if let Some(section) = m.section {
            lines.push(format!(
                "<meta property=\"article:section\" content=\"{}\">",
                esc(section)
            ));
        }
        lines.push(format!(
            "<meta property=\"article:published_time\" content=\"{}\">",
            m.date_published
        ));
        lines.push(format!(
            "<meta property=\"article:modified_time\" content=\"{}\">",
            m.date_modified
        ));
        for tag in m.tags {
            lines.push(format!(
                "<meta property=\"article:tag\" content=\"{}\">",
                esc(tag)
            ));
        }
    }
    if let Some(image) = &m.image {
        lines.push(format!(
            "<meta property=\"og:image\" content=\"{}\">",
            esc(image)
        ));
        lines.push("<meta name=\"twitter:card\" content=\"summary_large_image\">".to_string());
        lines.push(format!(
            "<meta name=\"twitter:image\" content=\"{}\">",
            esc(image)
        ));
    } else {
        lines.push("<meta name=\"twitter:card\" content=\"summary\">".to_string());
    }
    lines.push(format!(
        "<meta name=\"twitter:title\" content=\"{}\">",
        esc(m.title)
    ));
    lines.push(format!(
        "<meta name=\"twitter:description\" content=\"{}\">",
        esc(m.description)
    ));

    lines.push(format!(
        "<meta itemprop=\"name\" content=\"{}\">",
        esc(m.title)
    ));
    lines.push(format!(
        "<meta itemprop=\"description\" content=\"{}\">",
        esc(m.description)
    ));
    if !m.date_published.is_empty() {
        lines.push(format!(
            "<meta itemprop=\"datePublished\" content=\"{}\">",
            m.date_published
        ));
        lines.push(format!(
            "<meta itemprop=\"dateModified\" content=\"{}\">",
            m.date_modified
        ));
    }
    if let Some(wc) = m.word_count {
        if wc > 0 {
            lines.push(format!("<meta itemprop=\"wordCount\" content=\"{wc}\">"));
        }
    }
    if let Some(image) = &m.image {
        lines.push(format!(
            "<meta itemprop=\"image\" content=\"{}\">",
            esc(image)
        ));
    }
    if !m.tags.is_empty() {
        lines.push(format!(
            "<meta itemprop=\"keywords\" content=\"{}\">",
            esc(&m.tags.join(","))
        ));
    }
    if let Some(jsonld) = m.jsonld {
        lines.push(format!(
            "<script type=\"application/ld+json\">{jsonld}</script>"
        ));
    }
    // baseof 里的插入点是 2 格缩进，行间用同样的缩进对齐
    lines.join("\n  ")
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn schema_blogposting_json(
    title: &str,
    description: &str,
    image: Option<&str>,
    tags: &[String],
    permalink: &str,
    date_rfc: &str,
    author: &str,
    about_permalink: Option<&str>,
    locale: &str,
) -> String {
    use serde_json::{json, Map, Value};
    let mut author_obj = Map::new();
    author_obj.insert("@type".into(), json!("Person"));
    author_obj.insert("name".into(), json!(author));
    if let Some(url) = about_permalink {
        author_obj.insert("url".into(), json!(url));
    }
    // serde_json 默认按键排序，保证结构化数据输出稳定。
    let mut root = Map::new();
    root.insert("@context".into(), json!("https://schema.org"));
    root.insert("@type".into(), json!("BlogPosting"));
    root.insert("author".into(), Value::Object(author_obj));
    root.insert("dateModified".into(), json!(date_rfc));
    root.insert("datePublished".into(), json!(date_rfc));
    root.insert(
        "description".into(),
        json!(crate::build::collapse_ws(description)),
    );
    root.insert("headline".into(), json!(title));
    if let Some(image) = image {
        root.insert("image".into(), json!([image]));
    }
    root.insert("inLanguage".into(), json!(locale));
    root.insert("keywords".into(), json!(tags.join(", ")));
    root.insert(
        "mainEntityOfPage".into(),
        json!({"@id": permalink, "@type": "WebPage"}),
    );
    root.insert(
        "publisher".into(),
        json!({"@type": "Person", "name": author}),
    );
    serde_json::to_string(&Value::Object(root)).unwrap_or_default()
}

/// HTML 属性值转义（双引号用数字实体，单引号一并转义）。也用于 RSS/XML
/// 文本节点：数字字符引用在 XML 里同样合法。全站唯一的一份实现——
/// markdown.rs 此前有一份 `"` → `&quot;` 的变体，已统一到这里
/// （`&#34;` 与 `&quot;` 语义等价）。
pub(crate) fn escape_attr(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&#34;")
        .replace('\'', "&#x27;")
}

/// 文本节点转义（只处理 & < >），行内代码等不需要引号转义的场合用。
pub(crate) fn escape_text(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_without_images_use_text_cards_and_omit_image_metadata() {
        let config = crate::config::test_config();
        let lang = config.language(&config.default_lang);
        let mut meta = InternalMeta::new(
            lang,
            &config,
            "https://example.com/",
            "Title",
            "Description",
            "",
        );
        let text_card = internal_meta_block(&meta);
        assert!(text_card.contains("content=\"summary\""));
        assert!(!text_card.contains("og:image"));
        assert!(!text_card.contains("twitter:image"));
        assert!(!text_card.contains("itemprop=\"image\""));

        meta.image = Some("https://example.com/posts/article/cover.webp".into());
        let image_card = internal_meta_block(&meta);
        assert!(image_card.contains("summary_large_image"));
        assert!(image_card.contains("https://example.com/posts/article/cover.webp"));
    }
}
