use anyhow::{Context, Result, bail, ensure};
use rusty_reader_engine::{
    articles::{self, Article, Batch},
    comparison::{Digest, Relation},
    disk, feeds,
    library::{self, Edit, Event, Library, Report},
};
use serde_json::{Value, json};
use std::{collections::HashSet, path::PathBuf};

#[derive(Default)]
pub struct Engine {
    file: Option<PathBuf>,
    expected: Option<Vec<u8>>,
    library: Option<Library>,
    pending: Option<Batch>,
    feed_request: Option<String>,
    digest: Option<Digest>,
    previous: Option<(Library, bool)>,
}

fn id(req: &Value, prop: &str) -> Result<u64> {
    req[prop]
        .as_u64()
        .with_context(|| format!("Choose a {prop}."))
}

fn selected<'a>(library: &'a Library, req: &Value) -> Result<&'a Event> {
    let event = id(req, "event")?;
    library
        .events
        .iter()
        .find(|e| e.id == event)
        .context("Event no longer available.")
}

fn list(lib: &Library, req: &Value) -> Value {
    let query = req["query"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    let events: Vec<_> = lib
        .events
        .iter()
        .filter(|e| (req["saved"] != true || e.saved) && e.search.contains(&query))
        .map(|e| {
            json!({"id":e.id,"title":e.title,"source":e.latest().source(),
        "count":e.reports.len(),"saved":e.saved})
        })
        .collect();
    json!({"events":events,"total":lib.events.len()})
}

fn review(req: &Value) -> Result<Batch> {
    if req["op"] == "paste" {
        let text = |name: &str| req[name].as_str().unwrap_or_default();
        let body = text("body").replace("\r\n", "\n").replace('\r', "\n");
        ensure!(!body.contains('\0'), "Paste plain text only.");
        let article = Article::pasted(text("source"), text("title"), text("date"), &body)?;
        return Ok(Batch {
            articles: vec![article],
            ..Default::default()
        });
    }
    let paths = crate::input_paths(&req["paths"])?;
    ensure!(!paths.is_empty(), "Choose up to 64 local files.");
    for path in &paths {
        let info = path.symlink_metadata()?;
        ensure!(info.is_file(), "Use local files, not links or folders.");
        ensure!(
            info.len() <= articles::INPUT_LIMIT,
            "{} exceeds 4 MiB.",
            path.display()
        );
    }
    articles::review_files(&paths)
}

fn history(event: &Event, digest: &Digest, req: &Value) -> Result<Value> {
    ensure!(
        digest.event == event.id && digest.report == id(req, "report")?,
        "Reopen this report to refresh the comparison."
    );
    let passage = digest
        .details
        .get(id(req, "passage")? as usize)
        .context("Choose a passage.")?;
    let start = req["start"].as_u64().unwrap_or_default() as usize;
    let earlier: Vec<_> = passage
        .history
        .iter()
        .skip(start)
        .take(8)
        .map(|e| {
            let report = &event.reports[e.report];
            json!({"report":report.id,"source":report.source(),"when":report.when(),
            "relation":e.relation.label(),"text":report.article.body[e.span.clone()]})
        })
        .collect();
    Ok(json!({"earlier":earlier,"total":passage.history.len()}))
}

fn citation(report: &Report) -> String {
    let a = &report.article;
    let mut text = format!(
        "{}\n{}  ·  {}\nReport #{}\nOrigin: {}",
        a.title,
        report.source(),
        report.when(),
        report.id,
        a.origin
    );
    if a.source != report.source() {
        text.push_str(&format!("\nOriginal source: {}", a.source));
    }
    if let Some(link) = &a.web {
        text.push_str(&format!("\nArticle: {link}"));
    }
    text
}

impl Engine {
    pub fn handle(&mut self, req: &Value) -> Result<Value> {
        self.dispatch(req, feeds::fetch)
    }

    fn persist(&mut self, next: Library, redo: bool) -> Result<()> {
        let path = self.file.as_ref().context("Library unavailable.")?;
        let bytes = serde_json::to_vec(&next)?;
        disk::commit(path, &self.expected, &bytes)?;
        self.previous = self.library.replace(next).map(|old| (old, redo));
        self.expected = Some(bytes);
        self.digest = None;
        self.pending = None;
        Ok(())
    }

    fn dispatch(
        &mut self,
        req: &Value,
        fetch: impl FnOnce(&str) -> Result<Batch>,
    ) -> Result<Value> {
        let op = req["op"].as_str().context("Missing command.")?;
        // Only the request immediately following a URL review can use it, once.
        let proposed = self.feed_request.take();
        if self.file.is_none() {
            self.file = Some(crate::data_dir()?.join("library.json"));
        }
        let path = self.file.as_ref().context("Library unavailable.")?;
        let confirmed = req["confirmed"] == true;
        if op == "profile" {
            return Ok(json!({"file":path,"ready":self.library.is_some()}));
        }
        let reload = op == "list" && req["reload"] == true;
        if reload {
            ensure!(confirmed, "Confirm reloading the library.");
        }
        if self.library.is_none() || reload {
            let expected = disk::snapshot(path)?;
            let loaded = expected
                .as_deref()
                .map(library::decode)
                .transpose()?
                .unwrap_or_default();
            self.library = Some(loaded);
            self.expected = expected;
            self.pending = None;
            self.previous = None;
            self.digest = None;
        }
        let lib = self.library.as_ref().context("Library unavailable.")?;
        let edit = match op {
            "list" => return Ok(list(lib, req)),
            "backup" => {
                ensure!(confirmed, "Confirm the unencrypted library copy first.");
                let dest = PathBuf::from(req["path"].as_str().context("Choose a file.")?);
                ensure!(
                    crate::store::local(&dest)
                        && dest
                            .extension()
                            .is_some_and(|s| s.eq_ignore_ascii_case("json")),
                    "Choose a new local .json file."
                );
                let parent = dest.parent().context("Choose a folder.")?.canonicalize()?;
                ensure!(
                    parent
                        != path
                            .parent()
                            .context("Library folder unavailable.")?
                            .canonicalize()?,
                    "Choose a folder outside the live library."
                );
                disk::write_new(&dest, &serde_json::to_vec(lib)?)
                    .context("Choose a new file for the separate library copy.")?;
                return Ok(json!(true));
            }
            "feeds" => return Ok(json!(lib.feeds)),
            "prepareFeed" => {
                let address = req["address"].as_str().context("Enter a feed address.")?;
                let url = feeds::public_url(address)?.to_string();
                if req["saved"] == true {
                    ensure!(lib.feeds.contains(&url), "Choose a saved address.");
                }
                self.feed_request = Some(url.clone());
                return Ok(json!({"address":url}));
            }
            "forget" if confirmed => {
                let address = req["address"].as_str().context("Select a feed.")?;
                ensure!(
                    lib.feeds.iter().any(|s| s == address),
                    "Choose a saved address."
                );
                Edit::Forget(address.to_owned())
            }
            "previous" => {
                return Ok(json!({"available":self.previous.is_some(),
                    "redo":self.previous.as_ref().is_some_and(|(_,redo)|*redo)}));
            }
            "undo" | "redo" if confirmed => {
                let (previous, redo) = self
                    .previous
                    .as_ref()
                    .context("No library change to undo.")?;
                ensure!(*redo == (op == "redo"), "Review the change first.");
                self.persist(previous.clone(), op == "undo")?;
                return Ok(
                    json!({"message":"Library restored. Exported files were not changed.","event":null,"report":null}),
                );
            }
            "report" => {
                let event = selected(lib, req)?;
                let index = match req["report"].as_u64() {
                    Some(id) => event
                        .reports
                        .iter()
                        .position(|r| r.id == id)
                        .context("Report not in this event.")?,
                    None => event.reports.len() - 1,
                };
                let r = &event.reports[index];
                let reports: Vec<_> = event
                    .reports
                    .iter()
                    .map(|r| json!({"id":r.id,"when":r.when(),"source":r.source(),"title":r.article.title}))
                    .collect();
                let digest = Digest::build(event, index);
                let passages: Vec<_> = digest.details.iter().map(|d| {
                    let primary = d.history.iter().find(|e|e.relation != Relation::Repeat)
                        .or_else(||d.history.first()).map(|e| {
                            let earlier = &event.reports[e.report];
                            let text = &earlier.article.body[e.span.clone()];
                            let mut excerpt: String = text.chars().take(320).collect();
                            if excerpt.len() < text.len() { excerpt.push('…'); }
                            json!({"report":earlier.id,"when":earlier.when(),"source":earlier.source(),
                                "relation":e.relation.label(),"excerpt":excerpt})
                        });
                    json!({"text":r.article.body[d.span.clone()], "repeats":d.repeats,
                        "changed":d.changed(),"matches":d.history.len(),"primary":primary})
                }).collect();
                let result = json!({"title":event.title,"saved":event.saved,"event":event.id,"reports":reports,
                    "id":r.id,"source":r.source(),"when":r.when(),"reason":r.reason,"article":r.article,
                    "passages":passages,"partial":digest.partial,"baseline":index==0});
                self.digest = Some(digest);
                return Ok(result);
            }
            "citation" | "export" => {
                let event = selected(lib, req)?;
                let report_id = id(req, "report")?;
                let report = event
                    .reports
                    .iter()
                    .find(|r| r.id == report_id)
                    .context("Report not in this event.")?;
                let citation = citation(report);
                if op == "citation" {
                    return Ok(json!({"text":citation}));
                }
                let path = PathBuf::from(req["path"].as_str().context("Choose a new file.")?);
                ensure!(
                    crate::store::local(&path)
                        && path
                            .extension()
                            .is_some_and(|s| s.eq_ignore_ascii_case("txt")),
                    "Choose a new local .txt file."
                );
                let output = format!("{citation}\n\n{}\n", report.article.body);
                disk::write_new(&path, output.as_bytes())?;
                return Ok(json!(true));
            }
            "history" => {
                return history(
                    selected(lib, req)?,
                    self.digest.as_ref().context("Choose a report first.")?,
                    req,
                );
            }
            "paste" | "files" | "download" => {
                self.pending = None;
                let batch = if op == "download" {
                    let address = proposed.context("Review the public address first.")?;
                    ensure!(
                        confirmed && req["address"] == address,
                        "Confirm the exact address before downloading."
                    );
                    let batch = fetch(&address)?;
                    ensure!(
                        batch.address.as_ref() == Some(&address),
                        "The feed address changed."
                    );
                    batch
                } else {
                    review(req)?
                };
                let review: Vec<_> = batch.articles.iter().map(|a| json!({"title":a.title,"source":a.source,"origin":a.origin,
                    "when":a.published.map(articles::date),"duplicate":lib.contains(a),"excerpt":articles::compact(&a.body,300)})).collect();
                let response = json!({"articles":review,"warnings":batch.warnings,"address":batch.address,
                    "saved":batch.address.as_ref().is_some_and(|a|lib.feeds.contains(a))});
                self.pending = Some(batch);
                return Ok(response);
            }
            "cancel" => {
                self.pending = None;
                return Ok(json!(true));
            }
            "add" if confirmed => {
                let batch = self.pending.as_ref().context("Review reports first.")?;
                let address = if req["remember"] == true {
                    Some(
                        batch
                            .address
                            .clone()
                            .context("Local imports cannot subscribe to a feed.")?,
                    )
                } else {
                    None
                };
                let selected: HashSet<usize> = serde_json::from_value(req["indices"].clone())?;
                ensure!(
                    (!selected.is_empty() || address.is_some())
                        && selected.iter().all(|i| *i < batch.articles.len()),
                    "Select reports to add from the current review."
                );
                let articles = batch
                    .articles
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| selected.contains(i))
                    .map(|(_, a)| a.clone())
                    .collect();
                Edit::Import(articles, address)
            }
            "save" => Edit::Save(
                id(req, "event")?,
                req["saved"].as_bool().context("Choose Saved status.")?,
            ),
            "rename" => Edit::Rename(
                id(req, "event")?,
                req["value"].as_str().context("Enter a title.")?.to_owned(),
            ),
            "relabel" => Edit::Relabel(
                id(req, "report")?,
                req["value"].as_str().context("Enter a label.")?.to_owned(),
            ),
            "move" if confirmed => Edit::Move {
                report: id(req, "report")?,
                to: Some(id(req, "destination")?),
            },
            "separate" if confirmed => Edit::Move {
                report: id(req, "report")?,
                to: None,
            },
            "merge" if confirmed => Edit::Merge {
                event: id(req, "event")?,
                into: id(req, "destination")?,
            },
            "remove" if confirmed => Edit::Remove(id(req, "report")?),
            _ => bail!("Choose a Reader command and confirm the change."),
        };
        let mut next = lib.clone();
        let change = next.apply(edit)?;
        self.persist(next, false)?;
        Ok(json!({"message":change.message,"event":change.event,"report":change.report}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn paste(app: &mut Engine, source: &str, body: &str, date: &str) -> Result<Value> {
        app.handle(&json!({"op":"paste","source":source,"body":body,"date":date,"title":"Garden park gates reopen"}))?;
        app.handle(&json!({"op":"add","indices":[0],"confirmed":true}))
    }

    #[test]
    fn preview_does_not_commit_and_changed_passages_retain_the_exact_earlier_quote() -> Result<()> {
        let dir = tempfile::tempdir_in("src")?;
        let file = dir.path().join("reader.json");
        let mut app = Engine {
            file: Some(file.clone()),
            ..Default::default()
        };
        app.handle(&json!({"op":"paste","body":"Preview only","source":"Local"}))?;
        assert!(app.handle(&json!({"op":"add","indices":[0]})).is_err());
        assert!(!file.exists());
        paste(&mut app, "Early", "Tickets cost 4 dollars.", "2026-01-03")?;
        let id = paste(&mut app, "Later", "Tickets cost 6 dollars.", "2026-01-04")?;
        let report = app.handle(&json!({"op":"report","event":id["event"]}))?;
        assert_eq!(report["passages"][0]["changed"], true);
        let matches = |query: &str| {
            list(app.library.as_ref().unwrap(), &json!({"query":query}))["events"]
                .as_array()
                .unwrap()
                .len()
        };
        assert_eq!(matches("  COST 4 Dollars "), 1);
        assert_eq!(matches("Tickets dollars"), 0);
        let evidence = app.handle(
            &json!({"op":"history","event":id["event"],"report":id["report"],"passage":0}),
        )?;
        assert_eq!(evidence["earlier"][0]["text"], "Tickets cost 4 dollars.");
        assert_eq!(evidence["earlier"][0]["relation"], "Different numbers");
        assert_eq!(
            report["passages"][0]["primary"]["report"],
            evidence["earlier"][0]["report"]
        );
        assert_eq!(
            report["passages"][0]["primary"]["excerpt"],
            evidence["earlier"][0]["text"]
        );
        Ok(())
    }

    #[test]
    fn selective_import_save_and_external_conflict_are_non_destructive() -> Result<()> {
        let dir = tempfile::tempdir_in("src")?;
        let file = dir.path().join("reader.json");
        let mut app = Engine {
            file: Some(file.clone()),
            ..Default::default()
        };
        let feed = std::path::absolute(dir.path().join("test.rss"))?;
        fs::write(
            &feed,
            "<rss><channel><title>Local</title><item><title>First article</title></item><item><title>Another item</title></item></channel></rss>",
        )?;
        app.handle(&json!({"op":"files","paths":[feed]}))?;
        assert!(
            app.handle(&json!({"op":"add","indices":[0],"remember":true,"confirmed":true}))
                .is_err()
        );
        let added = app.handle(&json!({"op":"add","indices":[1],"confirmed":true}))?;
        app.handle(&json!({"op":"save","event":added["event"],"saved":true}))?;
        let list = app.handle(&json!({"op":"list","query":"ANOTHER","saved":true}))?;
        assert_eq!(list["total"], 1);
        assert_eq!(list["events"][0]["count"], 1);
        fs::write(&file, "outside data")?;
        assert!(
            app.handle(&json!({"op":"remove","report":added["report"],"confirmed":true}))
                .is_err()
        );
        assert_eq!(fs::read_to_string(file)?, "outside data");
        assert_eq!(app.handle(&json!({"op":"list"}))?["total"], 1);
        let reload = json!({"op":"list","reload":true,"confirmed":true});
        assert!(app.handle(&reload).is_err());
        let copies = std::path::absolute(dir.path().join("copies"))?;
        fs::create_dir(&copies)?;
        let copy = copies.join("library.json");
        let backup = json!({"op":"backup","path":copy,"confirmed":true});
        app.handle(&backup)?;
        assert!(app.handle(&backup).is_err());
        assert!(library::decode(&fs::read(&copy)?)?.events[0].saved);
        assert!(
            app.handle(&json!({"op":"save","event":added["event"],"saved":false}))
                .is_err()
        );
        fs::copy(&copy, dir.path().join("reader.json"))?;
        assert!(app.handle(&json!({"op":"list","reload":true})).is_err());
        assert_eq!(app.handle(&reload)?["total"], 1);
        assert_eq!(app.handle(&json!({"op":"previous"}))?["available"], false);
        Ok(())
    }

    #[test]
    fn mixed_handoffs_never_stage_partial_or_stale_articles() -> Result<()> {
        let dir = tempfile::tempdir_in("src")?;
        let mut app = Engine {
            file: Some(dir.path().join("reader.json")),
            ..Default::default()
        };
        let report = std::path::absolute(dir.path().join("good.md"))?;
        let bad = report.with_file_name("unreadable.rss");
        fs::write(&report, "News from the park.")?;
        fs::write(&bad, "<not-rss/>")?;
        app.handle(&json!({"op":"files","paths":[report]}))?;
        assert!(
            app.handle(&json!({"op":"files","paths":[report,bad]}))
                .is_err()
        );
        assert!(
            app.handle(&json!({"op":"add","confirmed":true,"indices":[0]}))
                .is_err()
        );
        assert_eq!(app.handle(&json!({"op":"list"}))?["total"], 0);
        fs::write(
            &bad,
            "<rss><channel><item/><item><title>Report</title></item></channel></rss>",
        )?;
        let reviewed = app.handle(&json!({"op":"files","paths":[report,bad]}))?;
        assert_eq!(reviewed["articles"].as_array().unwrap().len(), 2);
        assert_eq!(reviewed["warnings"].as_array().unwrap().len(), 1);
        Ok(())
    }

    #[test]
    fn feeds_need_one_exact_confirmation_and_an_independent_import_review() -> Result<()> {
        let dir = tempfile::tempdir_in("src")?;
        let mut app = Engine {
            file: Some(dir.path().join("library.json")),
            ..Default::default()
        };
        let raw = "https://NEWS.example.org/daily.rss";
        let normalized = "https://news.example.org/daily.rss";
        let review = json!({"op":"prepareFeed","address":raw});
        let download = json!({"op":"download","confirmed":true,"address":normalized});
        let no_request = |_: &str| -> Result<Batch> { panic!("Unexpected network operation") };
        assert!(app.dispatch(&download, no_request).is_err());
        assert_eq!(app.dispatch(&review, no_request)?["address"], normalized);
        assert!(
            app.dispatch(&json!({"op":"download","address":normalized}), no_request)
                .is_err()
        );
        app.dispatch(&review, no_request)?;
        assert!(
            app.dispatch(
                &json!({"op":"download","confirmed":true,"address":raw}),
                no_request
            )
            .is_err()
        );
        assert!(app.dispatch(&download, no_request).is_err());
        app.dispatch(&review, no_request)?;
        app.dispatch(&download, |url| {
            assert_eq!(url, normalized);
            let mut batch = articles::feed("<rss><channel><title>Example</title><item><title>Story</title></item></channel></rss>",url)?;
            batch.address = Some(url.to_owned());
            Ok(batch)
        })?;
        assert_eq!(app.handle(&json!({"op":"feeds"}))?, json!([]));
        assert_eq!(app.handle(&json!({"op":"list"}))?["total"], 0);
        app.handle(&json!({"op":"add","confirmed":true,"indices":[0],"remember":true}))?;
        assert_eq!(app.handle(&json!({"op":"feeds"}))?, json!([normalized]));
        app.handle(&json!({"op":"forget","address":normalized,"confirmed":true}))?;
        assert_eq!(app.handle(&json!({"op":"feeds"}))?, json!([]));
        assert_eq!(app.handle(&json!({"op":"list"}))?["total"], 1);
        Ok(())
    }

    #[test]
    fn report_exports_keep_provenance_and_undo_restores_removed_reports() -> Result<()> {
        let dir = tempfile::tempdir_in("src")?;
        let mut app = Engine {
            file: Some(dir.path().join("library.json")),
            ..Default::default()
        };
        let ids = paste(&mut app, "Park News", "New hours.", "2026-01-03")?;
        let dest = std::path::absolute(dir.path().join("report.txt"))?;
        let export = json!({"op":"export","path":dest,"event":ids["event"],"report":ids["report"]});
        app.handle(&export)?;
        assert!(app.handle(&export).is_err());
        let text = fs::read_to_string(dest)?;
        assert!(
            text.contains("New hours.")
                && text.contains("Park News")
                && text.contains("Pasted text")
        );
        app.handle(&json!({"op":"remove","confirmed":true,"report":ids["report"]}))?;
        assert_eq!(app.handle(&json!({"op":"list"}))?["total"], 0);
        app.handle(&json!({"op":"undo","confirmed":true}))?;
        assert_eq!(app.handle(&json!({"op":"list"}))?["total"], 1);
        Ok(())
    }
}
