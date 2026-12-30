use crate::{
    articles::{self, Article, REPORT_LIMIT, SOURCE_LIMIT, TITLE_LIMIT},
    comparison::Signature,
    feeds,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::HashSet,
    fs::File,
    io::{ErrorKind, Read},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

const FORMAT: u8 = 1;
const MAX_REPORTS: usize = 2_000;
const MAX_TEXT: usize = 24 * 1024 * 1024;
const MAX_FILE: usize = 48 * 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
pub struct Report {
    pub id: u64,
    pub article: Article,
    imported: i64,
    alias: Option<String>,
    pub reason: String,
}

impl Report {
    pub fn source(&self) -> &str {
        self.alias.as_deref().unwrap_or(&self.article.source)
    }

    fn order(&self) -> (i64, u64) {
        (self.article.published.unwrap_or(self.imported), self.id)
    }

    pub fn when(&self) -> String {
        let date = articles::date(self.order().0);
        if self.article.published.is_some() {
            date
        } else {
            format!("Imported {date}")
        }
    }

    fn same_item(&self, article: &Article) -> bool {
        let old = &self.article;
        old.source == article.source
            && ((old.key.is_some() && old.key == article.key)
                || (old.web.is_some() && old.web == article.web))
    }

    fn duplicate(&self, article: &Article) -> bool {
        let old = &self.article;
        old.title == article.title
            && old.body == article.body
            && (self.same_item(article)
                || (old.source == article.source && old.published == article.published))
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Event {
    pub id: u64,
    pub title: String,
    pub saved: bool,
    pub reports: Vec<Report>,
    #[serde(skip)]
    pub search: String,
}

impl Event {
    pub fn latest(&self) -> &Report {
        self.reports.last().expect("Events always have a report")
    }

    fn index(&mut self) {
        self.reports.sort_by_key(Report::order);
        self.search = self.title.to_lowercase();
        for report in &self.reports {
            for value in [
                report.source(),
                &report.article.title,
                &report.article.body,
                &report.article.origin,
            ] {
                self.search.push('\n');
                self.search.push_str(&value.to_lowercase());
            }
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Library {
    version: u8,
    next: u64,
    pub events: Vec<Event>,
    pub feeds: Vec<String>,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            version: FORMAT,
            next: 1,
            events: Vec::new(),
            feeds: Vec::new(),
        }
    }
}

pub enum Edit {
    Import(Vec<Article>, Option<String>),
    Save(u64, bool),
    Rename(u64, String),
    Relabel(u64, String),
    Move { report: u64, to: Option<u64> },
    Merge { event: u64, into: u64 },
    Remove(u64),
    Forget(String),
}

#[derive(Default)]
pub struct Outcome {
    pub message: String,
    pub event: Option<u64>,
    pub report: Option<u64>,
}

impl Library {
    pub fn load(path: &Path) -> Result<Self> {
        let file = match File::open(path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            other => other?,
        };
        let mut data = Vec::new();
        file.take((MAX_FILE + 1) as u64).read_to_end(&mut data)?;
        ensure!(
            data.len() <= MAX_FILE,
            "Library exceeds the supported file size."
        );
        let mut library: Self =
            serde_json::from_slice(&data).context("Could not read library JSON")?;
        library.prepare()?;
        Ok(library)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let bytes = serde_json::to_vec(self)?;
        ensure!(
            bytes.len() <= MAX_FILE,
            "Library exceeds 48 MiB on disk. Import a smaller batch."
        );
        pulse_ui::save(path, bytes).context("Could not save library")
    }

    fn prepare(&mut self) -> Result<()> {
        ensure!(self.version == FORMAT, "Unsupported library version.");
        let mut ids = HashSet::new();
        let mut total_bytes = 0;
        let mut count = 0;
        ensure!(
            self.next < u64::MAX - 2 * MAX_REPORTS as u64 && self.next > 0,
            "Invalid ID sequence."
        );
        for event in &mut self.events {
            ensure!(
                !event.reports.is_empty()
                    && ids.insert(event.id)
                    && event.id < self.next
                    && !event.title.trim().is_empty()
                    && event.title.chars().count() <= TITLE_LIMIT,
                "Invalid or empty event."
            );
            for r in &event.reports {
                ensure!(
                    ids.insert(r.id)
                        && r.id < self.next
                        && !r.source().trim().is_empty()
                        && r.source().chars().count() <= SOURCE_LIMIT
                        && !r.article.body.trim().is_empty()
                        && r.article.body.len() <= REPORT_LIMIT,
                    "Invalid report."
                );
                count += 1;
                total_bytes += r.article.body.len();
            }
            ensure!(
                count <= MAX_REPORTS && total_bytes <= MAX_TEXT,
                "Library limit: {MAX_REPORTS} reports or 24 MiB of text. Remove reports or select fewer files."
            );
            event.index();
        }
        self.events.sort_by_key(|e| Reverse(e.latest().order()));
        Ok(())
    }

    fn allocate(&mut self) -> u64 {
        let id = self.next;
        self.next += 1;
        id
    }

    fn create_event(&mut self, title: &str) -> usize {
        let id = self.allocate();
        self.events.push(Event {
            id,
            title: title.to_owned(),
            saved: false,
            reports: Vec::new(),
            search: String::new(),
        });
        self.events.len() - 1
    }

    fn locate(&self, event: u64) -> Result<usize> {
        self.events
            .iter()
            .position(|e| e.id == event)
            .context("Event no longer exists.")
    }

    fn report_position(&self, report: u64) -> Result<(usize, usize)> {
        self.events
            .iter()
            .enumerate()
            .find_map(|(e, event)| {
                event
                    .reports
                    .iter()
                    .position(|r| r.id == report)
                    .map(|r| (e, r))
            })
            .context("Report no longer exists.")
    }

    pub fn contains(&self, article: &Article) -> bool {
        self.events
            .iter()
            .flat_map(|e| &e.reports)
            .any(|r| r.duplicate(article))
    }

    fn import(&mut self, articles: Vec<Article>, address: Option<String>) -> Result<Outcome> {
        let mut outcome = Outcome::default();
        if let Some(raw) = address {
            let url = feeds::public_url(&raw)?.to_string();
            if !self.feeds.contains(&url) {
                self.feeds.push(url);
            }
        }
        let imported = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64;
        let mut signatures = Vec::new();
        for (index, event) in self.events.iter().enumerate() {
            for r in &event.reports {
                signatures.push((index, r.id, Signature::new(&r.article)));
            }
        }
        let mut newest = None;
        let mut added = 0;
        let mut duplicates = 0;
        let mut created = 0;
        for article in articles {
            if self.contains(&article) {
                duplicates += 1;
                continue;
            }
            let signature = Signature::new(&article);
            let revision = self
                .events
                .iter()
                .enumerate()
                .flat_map(|(index, e)| e.reports.iter().map(move |r| (index, r)))
                .filter(|(_, r)| r.same_item(&article))
                .max_by_key(|(_, r)| r.id);
            let (index, reason) = if let Some((index, previous)) = revision {
                (
                    index,
                    format!(
                        "Revision of report #{} with the same item ID or link.",
                        previous.id
                    ),
                )
            } else if let Some((_, index, matched, other)) = signatures
                .iter()
                .filter_map(|(index, id, other)| {
                    Some((signature.score(other)?, *index, *id, other))
                })
                .max_by_key(|(score, _, id, _)| (*score, *id))
            {
                (index, signature.explanation(other, matched))
            } else {
                created += 1;
                (
                    self.create_event(&article.title),
                    "Started a new event.".into(),
                )
            };
            let id = self.allocate();
            let report = Report {
                id,
                imported,
                article,
                alias: None,
                reason,
            };
            if newest.is_none_or(|when| report.order() > when) {
                newest = Some(report.order());
                outcome.event = Some(self.events[index].id);
                outcome.report = Some(id);
            }
            self.events[index].reports.push(report);
            signatures.push((index, id, signature));
            added += 1;
        }
        outcome.message = format!(
            "Added {added} reports · {created} new events · {duplicates} duplicates skipped."
        );
        Ok(outcome)
    }

    pub fn apply(&mut self, edit: Edit) -> Result<Outcome> {
        let mut outcome = Outcome::default();
        match edit {
            Edit::Import(articles, address) => outcome = self.import(articles, address)?,
            Edit::Save(event, saved) => {
                let index = self.locate(event)?;
                self.events[index].saved = saved;
                outcome.message = if saved {
                    "Saved for reading."
                } else {
                    "Removed from Saved."
                }
                .into();
            }
            Edit::Rename(event, title) => {
                let index = self.locate(event)?;
                let title = articles::compact(&title, TITLE_LIMIT);
                ensure!(!title.is_empty(), "Enter an event title.");
                self.events[index].title = title;
                outcome.message = "Event renamed.".into();
            }
            Edit::Relabel(report, label) => {
                let (e, r) = self.report_position(report)?;
                let label = articles::compact(&label, SOURCE_LIMIT);
                self.events[e].reports[r].alias = (!label.is_empty()).then_some(label);
                outcome.message = "Source label updated.".into();
            }
            Edit::Move { report, to } => {
                let (e, r) = self.report_position(report)?;
                let into = if let Some(id) = to {
                    ensure!(id != self.events[e].id, "Choose another event.");
                    self.locate(id)?
                } else {
                    ensure!(
                        self.events[e].reports.len() > 1,
                        "This report is already separate."
                    );
                    let title = self.events[e].reports[r].article.title.clone();
                    self.create_event(&title)
                };
                let mut item = self.events[e].reports.remove(r);
                item.reason = "Placed in this event by you.".into();
                self.events[into].reports.push(item);
                outcome.event = Some(self.events[into].id);
                outcome.report = Some(report);
                self.events.retain(|e| !e.reports.is_empty());
                outcome.message = "Report moved.".into();
            }
            Edit::Merge { event, into } => {
                ensure!(event != into, "Choose another event.");
                let from = self.locate(event)?;
                self.locate(into)?;
                let mut original = self.events.remove(from);
                let destination = self.locate(into)?;
                for r in &mut original.reports {
                    r.reason = "Merged into this event by you.".into();
                }
                self.events[destination].reports.extend(original.reports);
                self.events[destination].saved |= original.saved;
                outcome.event = Some(into);
                outcome.message = "Events merged. All reports retained.".into();
            }
            Edit::Remove(report) => {
                let (e, r) = self.report_position(report)?;
                self.events[e].reports.remove(r);
                self.events.retain(|e| !e.reports.is_empty());
                outcome.message = "Report removed from the library.".into();
            }
            Edit::Forget(address) => {
                self.feeds.retain(|s| *s != address);
                outcome.message = "Feed removed. Imported reports were kept.".into();
            }
        }
        self.prepare()?;
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::articles::feed;
    use std::path::PathBuf;

    const TRANSIT: &str = r#"<rss><channel><title>Metro</title>
        <item><guid>1</guid><title>Oak Street trams resume</title><description>Service resumed at noon.</description></item>
        <item><guid>2</guid><title>Oak Street trams resume</title><description>The line runs hourly.</description></item>
    </channel></rss>"#;

    #[test]
    fn split_survives_reload_and_revisions_follow_the_corrected_group() {
        let mut library = Library::default();
        let xml = feed(TRANSIT, "metro.xml").unwrap();
        let address = "https://news.example.com/metro.xml".to_owned();
        library
            .apply(Edit::Import(xml.articles.clone(), Some(address.clone())))
            .unwrap();
        assert_eq!(library.events.len(), 1);
        let report = library.events[0].latest().id;
        let split = library
            .apply(Edit::Move { report, to: None })
            .unwrap()
            .event
            .unwrap();
        library.apply(Edit::Save(split, true)).unwrap();
        library
            .apply(Edit::Rename(split, "Weekend timetable".into()))
            .unwrap();
        library
            .apply(Edit::Relabel(report, "Transit desk".into()))
            .unwrap();
        let path = PathBuf::from(format!("reader-fixture-{}.json", std::process::id()));
        assert!(!path.exists());
        library.save(&path).unwrap();
        let mut library = Library::load(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        library
            .apply(Edit::Import(xml.articles, Some(address.clone())))
            .unwrap();
        assert_eq!(library.feeds.len(), 1);
        assert_eq!(library.events.len(), 2);
        let revised = feed(&TRANSIT.replace("hourly", "twice an hour"), "metro.xml").unwrap();
        library.apply(Edit::Import(revised.articles, None)).unwrap();
        let event = &library.events[library.locate(split).unwrap()];
        assert_eq!(event.reports.len(), 2);
        assert_eq!(event.title, "Weekend timetable");
        assert!(event.saved && event.search.contains("transit desk"));
        assert!(event.latest().article.body.contains("twice an hour"));
        library.apply(Edit::Forget(address)).unwrap();
        assert!(library.feeds.is_empty());
        assert_eq!(library.events.len(), 2);
    }

    #[test]
    fn merge_move_and_remove_preserve_membership_and_stars() {
        let mut library = Library::default();
        let stories = feed(TRANSIT, "metro.xml").unwrap();
        library.apply(Edit::Import(stories.articles, None)).unwrap();
        let original = library.events[0].id;
        let report = library.events[0].latest().id;
        let other = library
            .apply(Edit::Move { report, to: None })
            .unwrap()
            .event
            .unwrap();
        library.apply(Edit::Save(other, true)).unwrap();
        library
            .apply(Edit::Merge {
                event: other,
                into: original,
            })
            .unwrap();
        assert_eq!(library.events.len(), 1);
        assert!(library.events[0].saved);
        assert_eq!(library.events[0].reports.len(), 2);
        library.apply(Edit::Remove(report)).unwrap();
        assert_eq!(library.events[0].reports.len(), 1);
        let last = library.events[0].latest().id;
        library.apply(Edit::Remove(last)).unwrap();
        assert!(library.events.is_empty());
    }
}
