use crate::{articles::Article, library::Event};
use regex::Regex;
use rust_stemmers::{Algorithm, Stemmer};
use std::{ops::Range, sync::LazyLock};
use unicode_segmentation::UnicodeSegmentation;

const WEEK: u64 = 7 * 24 * 60 * 60;
const MAX_SENTENCES: usize = 300;
const HISTORY_BUDGET: usize = 5000;
static WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[$£€]?[-−+]?[0-9]+(?:[,.][0-9]+)*%?|[\p{L}]+(?:['’][\p{L}]+)*").unwrap()
});
static STEMMER: LazyLock<Stemmer> = LazyLock::new(|| Stemmer::create(Algorithm::English));

#[derive(Default)]
struct Terms {
    words: Vec<String>,
    values: Vec<String>,
    negative: bool,
}

fn terms(text: &str, limit: usize) -> Terms {
    let lower = text.to_lowercase().replace('’', "'");
    let mut terms = Terms::default();
    for token in WORDS.find_iter(&lower).map(|m| m.as_str()) {
        if token.bytes().any(|b| b.is_ascii_digit()) {
            terms.values.push(token.to_owned());
        } else if matches!(
            token,
            "no" | "not" | "never" | "neither" | "without" | "cannot" | "none"
        ) || token.ends_with("n't")
        {
            terms.negative = true;
        } else if token.len() >= 2
            && !matches!(
                token,
                "the"
                    | "to"
                    | "in"
                    | "at"
                    | "with"
                    | "of"
                    | "for"
                    | "an"
                    | "on"
                    | "as"
                    | "is"
                    | "was"
                    | "were"
                    | "are"
                    | "be"
                    | "by"
                    | "it"
                    | "has"
                    | "had"
                    | "have"
                    | "been"
                    | "but"
                    | "or"
                    | "and"
                    | "that"
                    | "from"
                    | "this"
                    | "which"
                    | "will"
                    | "would"
                    | "can"
                    | "could"
                    | "do"
                    | "did"
                    | "does"
                    | "after"
                    | "said"
                    | "says"
                    | "now"
            )
        {
            terms.words.push(STEMMER.stem(token).into_owned());
            if terms.words.len() == limit {
                break;
            }
        }
    }
    terms.words.sort_unstable();
    terms.words.dedup();
    terms
}

fn overlap(a: &[String], b: &[String]) -> (usize, usize) {
    let count = a.iter().filter(|s| b.binary_search(s).is_ok()).count();
    (count, count * 200 / (a.len() + b.len()).max(1))
}

pub struct Signature {
    title: Vec<String>,
    lead: Vec<String>,
    date: Option<i64>,
}

impl Signature {
    pub fn new(article: &Article) -> Self {
        let lead: String = article.body.chars().take(440).collect();
        Self {
            title: terms(&article.title, 24).words,
            lead: terms(&lead, 35).words,
            date: article.published,
        }
    }

    pub fn score(&self, other: &Self) -> Option<usize> {
        if let (Some(a), Some(b)) = (self.date, other.date)
            && a.abs_diff(b) > WEEK
        {
            return None;
        }
        let (titles, headline) = overlap(&self.title, &other.title);
        let (leads, opening) = overlap(&self.lead, &other.lead);
        if (titles >= 3 && headline >= 67)
            || (titles >= 2 && headline >= 52 && leads >= 4 && opening >= 30)
            || (titles == 2 && headline == 100)
            || (titles >= 1 && leads >= 5 && opening >= 62)
            || (leads >= 8 && opening >= 80)
        {
            Some(2 * headline + opening)
        } else {
            None
        }
    }

    pub fn explanation(&self, other: &Self, report: u64) -> String {
        let mut words = Vec::new();
        for (a, b) in [(&self.title, &other.title), (&self.lead, &other.lead)] {
            for word in a {
                if b.binary_search(word).is_ok() && !words.contains(word) && words.len() < 8 {
                    words.push(word.clone());
                }
            }
        }
        format!(
            "Matched report #{report} on headline or opening stems: {}.",
            words.join(", ")
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Relation {
    Repeat,
    Values,
    Negation,
    Both,
}

impl Relation {
    pub fn label(self) -> &'static str {
        match self {
            Self::Repeat => "Similar wording",
            Self::Values => "Different numbers",
            Self::Negation => "Negation differs",
            Self::Both => "Numbers and negation differ",
        }
    }
}

struct Sentence {
    span: Range<usize>,
    features: Terms,
}

impl Sentence {
    fn similarity(&self, other: &Self) -> Option<(usize, Relation)> {
        let a = &self.features;
        let b = &other.features;
        let score = if a.words == b.words && !a.words.is_empty() {
            100
        } else {
            let (count, score) = overlap(&a.words, &b.words);
            if count < 2 || score < 78 {
                return None;
            }
            score
        };
        let relation = match (a.values == b.values, a.negative == b.negative) {
            (true, true) => Relation::Repeat,
            (false, true) => Relation::Values,
            (true, false) => Relation::Negation,
            (false, false) => Relation::Both,
        };
        Some((score, relation))
    }
}

fn sentences(text: &str, limit: usize) -> (Vec<Sentence>, bool) {
    let mut parts = Vec::new();
    let mut position = 0;
    for part in text
        .split_inclusive('\n')
        .flat_map(|line| line.split_sentence_bounds())
        .flat_map(|sentence| sentence.split_inclusive(';'))
    {
        let clean = part.trim();
        let start = position + part.len() - part.trim_start().len();
        position += part.len();
        if !clean.contains(char::is_alphanumeric) {
            continue;
        }
        if parts.len() == limit {
            return (parts, true);
        }
        let mut features = terms(clean, usize::MAX);
        if features.words.is_empty() {
            features.words.push(clean.to_lowercase());
        }
        parts.push(Sentence {
            span: start..start + clean.len(),
            features,
        });
    }
    (parts, false)
}

pub struct Evidence {
    pub report: usize,
    pub span: Range<usize>,
    pub relation: Relation,
}

pub struct Detail {
    pub span: Range<usize>,
    pub history: Vec<Evidence>,
    pub repeats: usize,
}

impl Detail {
    pub fn changed(&self) -> bool {
        self.history.len() != self.repeats
    }
}

pub struct Digest {
    pub event: u64,
    pub report: u64,
    pub details: Vec<Detail>,
    pub partial: bool,
}

impl Digest {
    pub fn build(event: &Event, index: usize) -> Self {
        let report = &event.reports[index];
        let (current, mut partial) = sentences(&report.article.body, MAX_SENTENCES);
        let mut details: Vec<_> = current
            .iter()
            .map(|s| Detail {
                span: s.span.clone(),
                history: Vec::new(),
                repeats: 0,
            })
            .collect();
        let mut remaining = HISTORY_BUDGET;
        for earlier in (0..index).rev() {
            if remaining == 0 {
                partial = true;
                break;
            }
            let (old, limited) = sentences(
                &event.reports[earlier].article.body,
                MAX_SENTENCES.min(remaining),
            );
            partial |= limited;
            remaining -= old.len();
            for (sentence, detail) in current.iter().zip(&mut details) {
                // One best passage per prior report. A repeated quote in one article counts once.
                let best = old
                    .iter()
                    .filter_map(|candidate| {
                        let (score, kind) = sentence.similarity(candidate)?;
                        Some((score, kind, candidate))
                    })
                    .max_by_key(|(score, kind, _)| (*score, *kind == Relation::Repeat));
                if let Some((_, relation, matched)) = best {
                    detail.repeats += usize::from(relation == Relation::Repeat);
                    detail.history.push(Evidence {
                        report: earlier,
                        span: matched.span.clone(),
                        relation,
                    });
                }
            }
        }
        Self {
            event: event.id,
            report: report.id,
            details,
            partial,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{Edit, Library};

    fn report(title: &str, body: &str, source: &str, when: i64) -> Article {
        Article {
            title: title.into(),
            body: body.into(),
            source: source.into(),
            published: Some(when),
            ..Default::default()
        }
    }

    #[test]
    fn local_batch_turns_a_feed_and_a_saved_article_into_a_sourced_update() {
        use crate::articles::Batch;
        use std::{fs, path::PathBuf};
        let base = format!("reader-mixed-{}", std::process::id());
        let paths: Vec<_> = ["html", "rss", "atom"]
            .map(|ext| PathBuf::from(format!("{base}.{ext}")))
            .into();
        let fixtures = [
            r#"<meta property="og:site_name" content="Morning Register"><meta name="date" content="2026-03-02">
               <article><h1>Eastport ferry service returns</h1><p>Ferries depart hourly; tickets are free on Sunday.</p></article>"#,
            r#"<rss><channel><title>Eastport Wire</title><item><title>Eastport ferry service returns</title>
               <pubDate>Sun, 01 Mar 2026 12:00:00 +0000</pubDate><description>Ferries depart hourly.</description></item></channel></rss>"#,
            "<feed><entry>",
        ];
        assert!(paths.iter().all(|p| !p.exists()));
        for (path, data) in paths.iter().zip(fixtures) {
            fs::write(path, data).unwrap();
        }
        let parsed = Batch::files(&paths);
        for path in paths {
            fs::remove_file(path).unwrap();
        }
        let batch = parsed.unwrap();
        assert_eq!(batch.warnings.len(), 1);
        let mut library = Library::default();
        library.apply(Edit::Import(batch.articles, None)).unwrap();
        assert_eq!(library.events.len(), 1);
        let event = &library.events[0];
        assert_eq!(event.latest().source(), "Morning Register");
        let digest = Digest::build(event, 1);
        assert_eq!(digest.details[0].repeats, 1);
        assert!(digest.details[1].history.is_empty());
        assert_eq!(
            &event.latest().article.body[digest.details[1].span.clone()],
            "tickets are free on Sunday."
        );
    }

    #[test]
    fn groups_direct_event_matches_not_independent_stories_about_the_same_town() {
        let title = "Port Alder bridge reopens after storm";
        let first = Signature::new(&report(
            title,
            "Inspectors reopened the bridge.",
            "Port Post",
            0,
        ));
        let same = Signature::new(&report(
            "Crews reopen Port Alder bridge",
            "A lane remains closed.",
            "Shore Radio",
            3600,
        ));
        let different = Signature::new(&report(
            "Port Alder schools close after storm",
            "Classrooms are flooded.",
            "Radio",
            3600,
        ));
        let years_later = Signature::new(&report(title, "Another inspection.", "Post", 40_000_000));
        assert!(first.score(&same).is_some());
        assert!(first.score(&different).is_none());
        assert!(first.score(&years_later).is_none());
    }

    #[test]
    fn report_history_is_chronological_and_excerpts_trace_changes_and_repeats() {
        let title = "Port Alder bridge reopens";
        let older = report(
            title,
            "The east lane reopened. The east lane reopened. Buses can cross. Repairs cost $400.",
            "Alder News",
            10,
        );
        let later = report(
            title,
            "East lane reopened. Buses cannot cross. Repairs cost $450.\nThe ferry runs at noon.",
            "Wire",
            20,
        );
        let mut library = Library::default();
        library
            .apply(Edit::Import(vec![later, older], None))
            .unwrap();
        let event = &library.events[0];
        let digest = Digest::build(event, 1);
        assert_eq!(digest.details.len(), 4);
        assert_eq!(digest.details[0].repeats, 1);
        assert_eq!(digest.details[1].history[0].relation, Relation::Negation);
        let previous = &digest.details[2].history[0];
        assert_eq!(previous.relation, Relation::Values);
        let original = &event.reports[previous.report].article;
        assert_eq!(original.source, "Alder News");
        assert_eq!(&original.body[previous.span.clone()], "Repairs cost $400.");
        assert!(digest.details[3].history.is_empty());
        assert_eq!(
            &event.reports[1].article.body[digest.details[3].span.clone()],
            "The ferry runs at noon."
        );
        assert!(
            Digest::build(event, 0)
                .details
                .iter()
                .all(|d| d.history.is_empty())
        );
    }
}
