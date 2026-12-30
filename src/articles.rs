use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, NaiveDate, Utc};
use ego_tree::iter::Edge;
use reqwest::Url;
use roxmltree::{Document, Node, ParsingOptions};
use scraper::{ElementRef, Html, Selector};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};
use unicode_segmentation::UnicodeSegmentation;

pub const INPUT_LIMIT: u64 = 4 * 1024 * 1024;
pub const REPORT_LIMIT: usize = 192 * 1024;
pub const TITLE_LIMIT: usize = 200;
pub const SOURCE_LIMIT: usize = 100;
const BATCH_COUNT: usize = 400;
const BATCH_BYTES: usize = 12 * 1024 * 1024;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Article {
    pub title: String,
    pub source: String,
    pub body: String,
    pub origin: String,
    pub web: Option<String>,
    pub key: Option<String>,
    pub published: Option<i64>,
}

impl Article {
    pub fn pasted(source: &str, title: &str, date: &str, body: &str) -> Result<Self> {
        ensure!(!source.trim().is_empty(), "Enter the publisher or source.");
        ensure!(!body.trim().is_empty(), "Paste some article text.");
        let published = if date.trim().is_empty() {
            None
        } else {
            Some(timestamp(date).context("Use YYYY-MM-DD or a timestamp with a time zone.")?)
        };
        Self {
            title: title.to_owned(),
            source: source.to_owned(),
            body: body.to_owned(),
            origin: "Pasted text".into(),
            published,
            ..Default::default()
        }
        .finish()
    }

    fn finish(mut self) -> Result<Self> {
        self.title = compact(&self.title, TITLE_LIMIT);
        self.source = compact(&self.source, SOURCE_LIMIT);
        self.body = self.body.trim().to_owned();
        ensure!(
            !self.body.is_empty() || !self.title.is_empty(),
            "No readable text or title"
        );
        if self.body.is_empty() {
            self.body.clone_from(&self.title);
        }
        ensure!(
            self.body.len() <= REPORT_LIMIT,
            "Article exceeds 192 KiB of text"
        );
        if self.title.is_empty() {
            let first = self
                .body
                .split_sentence_bounds()
                .next()
                .unwrap_or(&self.body);
            self.title = compact(first, TITLE_LIMIT.min(120));
        }
        if self.source.is_empty() {
            self.source = compact(&self.origin, SOURCE_LIMIT);
        }
        Ok(self)
    }
}

pub fn compact(text: &str, max: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some((end, _)) = line.char_indices().nth(max.saturating_sub(1))
        && line[end..].chars().count() > 1
    {
        return format!("{}…", &line[..end]);
    }
    line
}

pub fn timestamp(value: &str) -> Option<i64> {
    let date = value.trim();
    DateTime::parse_from_rfc3339(date)
        .or_else(|_| DateTime::parse_from_rfc2822(date))
        .ok()
        .map(|d| d.timestamp())
        .or_else(|| {
            Some(
                NaiveDate::parse_from_str(date, "%Y-%m-%d")
                    .ok()?
                    .and_hms_opt(0, 0, 0)?
                    .and_utc()
                    .timestamp(),
            )
        })
}

pub fn date(seconds: i64) -> String {
    DateTime::<Utc>::from_timestamp(seconds, 0)
        .map(|d| d.format("%d %b %Y · %H:%M UTC").to_string())
        .unwrap_or_else(|| "Unknown date".into())
}

fn web_link(text: &str) -> Option<String> {
    let url = Url::parse(text.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && url.as_str().len() <= 2048)
        .then(|| url.to_string())
}

pub fn read_text(reader: impl Read) -> Result<String> {
    let mut buffer = Vec::new();
    reader.take(INPUT_LIMIT + 1).read_to_end(&mut buffer)?;
    ensure!(buffer.len() as u64 <= INPUT_LIMIT, "Input exceeds 4 MiB");
    let text = std::str::from_utf8(&buffer)
        .context("Expected UTF-8; convert the file and retry")?
        .trim_start_matches('\u{feff}');
    ensure!(
        !text.contains('\0') && !text.trim().is_empty(),
        "Input is empty or binary"
    );
    Ok(text.to_owned())
}

#[derive(Default)]
pub struct Batch {
    pub articles: Vec<Article>,
    pub warnings: Vec<String>,
    pub address: Option<String>,
}

impl Batch {
    pub fn files(paths: &[PathBuf]) -> Result<Self> {
        ensure!(paths.len() <= 64, "Select at most 64 files per import.");
        let mut batch = Self::default();
        for path in paths {
            match file(path) {
                Ok(other) => {
                    batch.articles.extend(other.articles);
                    batch.warnings.extend(other.warnings);
                    batch.check_limits()?;
                }
                Err(e) => batch.warnings.push(format!(
                    "{}: {e:#}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                )),
            }
        }
        Ok(batch)
    }

    fn check_limits(&self) -> Result<()> {
        ensure!(
            self.articles.len() <= BATCH_COUNT
                && self.articles.iter().map(|a| a.body.len()).sum::<usize>() <= BATCH_BYTES,
            "Batch exceeds 400 reports or 12 MiB of text. Import a smaller selection."
        );
        Ok(())
    }
}

fn file(path: &Path) -> Result<Batch> {
    ensure!(path.is_file(), "Select individual files, not folders");
    let origin = path.file_name().unwrap_or_default().to_string_lossy();
    let source = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let text = || read_text(File::open(path)?);
    let article = match ext.as_str() {
        "xml" | "rss" | "atom" | "rdf" => return feed(&text()?, &origin),
        "txt" | "md" => plain(&text()?, &source, &origin)?,
        "html" | "htm" => html(&text()?, &source, &origin)?,
        _ => bail!("Choose RSS, Atom, XML, TXT, MD or HTML"),
    };
    Ok(Batch {
        articles: vec![article],
        ..Default::default()
    })
}

fn plain(text: &str, source: &str, origin: &str) -> Result<Article> {
    let text = text.trim();
    let mut article = Article {
        source: source.into(),
        origin: origin.into(),
        ..Default::default()
    };
    if let Some((first, rest)) = text.split_once('\n')
        && (rest.lines().next().is_some_and(|s| s.trim().is_empty()) || first.starts_with("# "))
        && first.chars().count() <= TITLE_LIMIT
        && !rest.trim().is_empty()
    {
        article.title = first.trim_start_matches("# ").to_owned();
        article.body = rest.to_owned();
    } else {
        article.body = text.to_owned();
    }
    article.finish()
}

fn select<'a>(doc: &'a Html, css: &str) -> Option<ElementRef<'a>> {
    doc.select(&Selector::parse(css).ok()?).next()
}

fn visible(root: ElementRef<'_>) -> String {
    let mut text = String::new();
    let mut hidden = 0;
    for edge in root.traverse() {
        let (node, open) = match edge {
            Edge::Open(node) => (node, true),
            Edge::Close(node) => (node, false),
        };
        if let Some(tag) = node.value().as_element() {
            let name = tag.name();
            if matches!(
                name,
                "head"
                    | "script"
                    | "style"
                    | "svg"
                    | "nav"
                    | "aside"
                    | "footer"
                    | "form"
                    | "button"
                    | "iframe"
                    | "template"
                    | "noscript"
                    | "canvas"
                    | "video"
                    | "audio"
            ) || tag.attr("hidden").is_some()
                || tag.attr("aria-hidden") == Some("true")
            {
                if open {
                    hidden += 1;
                } else {
                    hidden -= 1;
                }
            } else if hidden == 0
                && matches!(
                    name,
                    "p" | "br"
                        | "li"
                        | "h1"
                        | "h2"
                        | "h3"
                        | "h4"
                        | "tr"
                        | "blockquote"
                        | "div"
                        | "section"
                        | "article"
                )
            {
                text.push('\n');
            }
        } else if open
            && hidden == 0
            && let Some(content) = node.value().as_text()
        {
            for ch in content.chars() {
                text.push(if ch.is_whitespace() { ' ' } else { ch });
            }
        }
    }
    text.lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn html(text: &str, source: &str, origin: &str) -> Result<Article> {
    let doc = Html::parse_document(text);
    let meta = |css: &str| select(&doc, css).and_then(|e| e.attr("content"));
    let root = ["article", "main", "body"]
        .iter()
        .find_map(|css| select(&doc, css))
        .unwrap_or_else(|| doc.root_element());
    let title = select(&doc, "h1")
        .map(visible)
        .or_else(|| meta("meta[property='og:title']").map(str::to_owned))
        .or_else(|| select(&doc, "title").map(visible))
        .unwrap_or_default();
    let mut body = visible(root);
    if let Some((first, rest)) = body.split_once('\n')
        && first.trim() == title.trim()
        && !rest.is_empty()
    {
        body = rest.to_owned();
    }
    let published = meta(
        "meta[property='article:published_time'],meta[name='date'],meta[itemprop='datePublished']",
    )
    .or_else(|| select(&doc, "time[datetime]").and_then(|e| e.attr("datetime")))
    .and_then(timestamp);
    Article {
        source: meta("meta[property='og:site_name']")
            .unwrap_or(source)
            .to_owned(),
        title,
        body,
        published,
        origin: origin.to_owned(),
        web: select(&doc, "link[rel='canonical']")
            .and_then(|e| e.attr("href"))
            .and_then(web_link),
        key: None,
    }
    .finish()
}

fn child<'a, 'b>(node: Node<'a, 'b>, name: &str) -> Option<Node<'a, 'b>> {
    node.children()
        .find(|n| n.is_element() && n.tag_name().name() == name)
}

fn contents(node: Node<'_, '_>, may_be_html: bool) -> String {
    if node.children().any(|n| n.is_element()) {
        let fragment = &node.document().input_text()[node.range()];
        return visible(Html::parse_fragment(fragment).root_element());
    }
    let value: String = node
        .children()
        .filter(|n| n.is_text())
        .filter_map(|n| n.text())
        .collect();
    let is_html = matches!(node.attribute("type"), Some("html" | "xhtml" | "text/html"));
    if is_html || (may_be_html && value.contains(['<', '&'])) {
        visible(Html::parse_fragment(&value).root_element())
    } else {
        value.trim().to_owned()
    }
}

fn field(node: Node<'_, '_>, name: &str) -> Option<String> {
    child(node, name)
        .map(|x| contents(x, false))
        .filter(|s| !s.is_empty())
}

fn entry(node: Node<'_, '_>, atom: bool, channel: &str, origin: &str) -> Result<Article> {
    let web = node
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "link")
        .filter(|n| matches!(n.attribute("rel"), None | Some("alternate")))
        .find_map(|n| n.attribute("href").or_else(|| n.text()).and_then(web_link));
    let key = field(node, if atom { "id" } else { "guid" }).filter(|s| s.len() <= 2048);
    let source = child(node, "source")
        .and_then(|s| {
            if atom {
                field(s, "title")
            } else {
                Some(contents(s, false))
            }
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| channel.to_owned());
    let published = ["published", "pubDate", "date", "updated"]
        .into_iter()
        .find_map(|name| field(node, name).and_then(|s| timestamp(&s)));
    let body = ["encoded", "content", "description", "summary"]
        .into_iter()
        .filter_map(|name| child(node, name))
        .map(|n| contents(n, !atom))
        .find(|s| !s.is_empty())
        .unwrap_or_default();
    Article {
        title: field(node, "title").unwrap_or_default(),
        source,
        body,
        origin: origin.to_owned(),
        web,
        key,
        published,
    }
    .finish()
}

pub fn feed(xml: &str, origin: &str) -> Result<Batch> {
    let doc = Document::parse_with_options(
        xml,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: 100_000,
        },
    )
    .context("Unreadable feed XML")?;
    let root = doc.root_element();
    let (container, channel, atom) = match root.tag_name().name() {
        "rss" => {
            let channel = child(root, "channel").context("RSS channel missing")?;
            (channel, channel, false)
        }
        "RDF" => (
            root,
            child(root, "channel").context("RSS channel missing")?,
            false,
        ),
        "feed" => (root, root, true),
        _ => bail!("Expected an RSS or Atom feed, not a web page"),
    };
    let mut batch = Batch::default();
    let title = compact(
        &field(channel, "title").unwrap_or_else(|| origin.to_string()),
        SOURCE_LIMIT,
    );
    let record = if atom { "entry" } else { "item" };
    for (i, item) in container
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == record)
        .enumerate()
    {
        ensure!(
            i < BATCH_COUNT,
            "Feed contains more than {BATCH_COUNT} entries"
        );
        match entry(item, atom, &title, origin) {
            Ok(article) => batch.articles.push(article),
            Err(e) => batch
                .warnings
                .push(format!("{title}, entry {}: {e:#}", i + 1)),
        }
    }
    if batch.articles.is_empty() && batch.warnings.is_empty() {
        batch.warnings.push(format!("{title} has no entries."));
    }
    batch.check_limits()?;
    Ok(batch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rss_prefers_full_content_and_preserves_provenance() {
        let xml = r#"<rss version="2.0" xmlns:content="http://purl.org/rss/1.0/modules/content/"><channel>
          <title>Harbor &amp; Hill</title>
          <item><title>Ferry service returns</title><guid>log-28</guid>
          <link>https://news.example/ferry</link><pubDate>Tue, 14 Apr 2026 07:30:00 +0200</pubDate>
          <description>Read more...</description>
          <content:encoded><![CDATA[<p>The <strong>ferry</strong> is back.</p><script>no()</script><p>Fares are $4.</p>]]></content:encoded></item>
          <item><title>Evening sailing</title><description>&lt;p&gt;Tonight at 7.&lt;/p&gt;</description></item>
        </channel></rss>"#;
        let batch = feed(xml, "harbor.rss").unwrap();
        assert_eq!(batch.articles.len(), 2);
        let a = &batch.articles[0];
        assert_eq!(a.source, "Harbor & Hill");
        assert_eq!(a.body, "The ferry is back.\nFares are $4.");
        assert_eq!(a.web.as_deref(), Some("https://news.example/ferry"));
        assert_eq!(a.published, timestamp("2026-04-14T05:30:00Z"));
        assert_eq!(batch.articles[1].body, "Tonight at 7.");
    }

    #[test]
    fn namespaced_atom_handles_alternate_links_xhtml_and_html() {
        let xml = r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>Bay Daily</title>
          <entry><title>Flood warnings lifted</title><id>urn:example:8</id>
          <source><title>Coast Office</title></source><link rel="self" href="https://news.example/entry"/>
          <link href="https://news.example/tide"/><updated>2026-12-03T02:04:00Z</updated>
          <content type="xhtml"><div xmlns="http://www.w3.org/1999/xhtml"><p>The tide has fallen.</p></div></content></entry>
          <entry><title>Gates reopen</title><summary type="html">&lt;b&gt;All clear.&lt;/b&gt;</summary></entry>
        </feed>"#;
        let batch = feed(xml, "bay.atom").unwrap();
        let a = &batch.articles[0];
        assert_eq!(a.source, "Coast Office");
        assert_eq!(a.web.as_deref(), Some("https://news.example/tide"));
        assert_eq!(a.body, "The tide has fallen.");
        assert_eq!(batch.articles[1].body, "All clear.");
    }

    #[test]
    fn local_html_and_plain_text_retain_article_content_not_navigation() {
        let page = r#"<html><head><meta property="og:site_name" content="Bay Times"><meta property="article:published_time" content="2026-12-04"></head>
            <body><nav>Other links</nav><article><h1>Ferry returns</h1><p>Service <b>has</b> resumed.</p>
            <div hidden>Ignore</div><iframe src="https://invalid.example/">hidden</iframe><p>Departures at 9.</p></article></body></html>"#;
        let article = html(page, "local", "bay.html").unwrap();
        let txt = plain(
            "Ferry returns\r\n\r\nService has resumed.\nDepartures at 9.",
            "report",
            "report.txt",
        )
        .unwrap();
        assert_eq!(article.body, txt.body);
        assert_eq!(article.title, txt.title);
        assert_eq!(article.source, "Bay Times");
        assert!(article.published.is_some());
    }

    #[test]
    fn bad_feeds_and_oversized_inputs_fail_without_following_references() {
        assert!(feed("<rss><channel>", "broken.xml").is_err());
        assert!(feed(r#"<!DOCTYPE rss [<!ENTITY x "x">]><rss><channel><title>&x;</title></channel></rss>"#, "bad.xml").is_err());
        assert!(read_text(std::io::repeat(b'a')).is_err());
        assert!(read_text(&[0xff, 0xfe][..]).is_err());
    }
}
