mod dialogs;
mod reading;

use crate::{
    articles::Batch,
    comparison::Digest,
    library::{Edit, Event, Library, Outcome},
};
use anyhow::{Result, anyhow};
use dialogs::{Dialog, Preview};
use pulse_ui::{
    self as p, Shell, eframe,
    egui::{self, Align, Context, Key, Modifiers, ScrollArea, Ui},
};
use reading::{Filter, Tab};
use std::{
    path::PathBuf,
    sync::{Arc, mpsc},
    time::Duration,
};

const EVENTS: usize = 0;
const SAVED: usize = 1;
const FEEDS: usize = 2;

struct Worker<T> {
    title: &'static str,
    result: mpsc::Receiver<Result<T>>,
}

impl<T: Send + 'static> Worker<T> {
    fn start(
        ctx: &Context,
        title: &'static str,
        run: impl FnOnce() -> Result<T> + Send + 'static,
    ) -> Self {
        let (send, result) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = send.send(run());
            ctx.request_repaint();
        });
        Self { title, result }
    }

    fn take(&self) -> Option<Result<T>> {
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Err(anyhow!("{} stopped unexpectedly.", self.title))),
        }
    }
}

enum Message {
    Opened(Library),
    Prepared(Preview),
    Changed(Library, Outcome),
}

pub struct Reader {
    shell: Shell,
    page: usize,
    ready: bool,
    library: Arc<Library>,
    generation: u64,
    visible: Vec<usize>,
    query: String,
    event: u64,
    report: u64,
    tab: Tab,
    filter: Filter,
    back_to: Option<u64>,
    address: String,
    dialog: Option<Dialog>,
    preview: Option<Preview>,
    job: Option<Worker<Message>>,
    comparing: Option<Worker<(u64, Digest)>>,
    digest: Option<Digest>,
    failed_digest: bool,
    writing: bool,
    closing: bool,
    error: Option<String>,
}

impl Reader {
    pub fn new(cc: &eframe::CreationContext<'_>, shell: Shell) -> Self {
        let path = shell.dir.join("library.json");
        let job = Worker::start(&cc.egui_ctx, "Opening the local library", move || {
            Library::load(&path).map(Message::Opened)
        });
        Self {
            shell,
            page: EVENTS,
            ready: false,
            library: Arc::new(Library::default()),
            generation: 0,
            visible: Vec::new(),
            query: String::new(),
            event: 0,
            report: 0,
            tab: Tab::Changes,
            filter: Filter::All,
            back_to: None,
            address: String::new(),
            dialog: None,
            preview: None,
            job: Some(job),
            comparing: None,
            digest: None,
            failed_digest: false,
            writing: false,
            closing: false,
            error: None,
        }
    }

    fn select(&mut self, event: u64, report: u64) {
        if (event, report) != (self.event, self.report) {
            if event != self.event {
                self.tab = Tab::Changes;
            }
            self.event = event;
            self.report = report;
            self.filter = Filter::All;
            self.failed_digest = false;
            self.back_to = None;
        }
    }

    fn rebuild(&mut self) {
        let query = self.query.trim().to_lowercase();
        self.visible = self
            .library
            .events
            .iter()
            .enumerate()
            .filter(|(_, e)| (self.page != SAVED || e.saved) && e.search.contains(&query))
            .map(|(i, _)| i)
            .collect();
        let selected = self
            .visible
            .iter()
            .map(|&i| &self.library.events[i])
            .find(|e| e.id == self.event)
            .or_else(|| self.visible.first().map(|&i| &self.library.events[i]));
        if let Some(event) = selected {
            let report = event
                .reports
                .iter()
                .find(|r| r.id == self.report)
                .unwrap_or_else(|| event.latest());
            self.select(event.id, report.id);
        } else {
            self.select(0, 0);
        }
    }

    fn locate(&self) -> Option<(usize, usize)> {
        let e = self
            .library
            .events
            .iter()
            .position(|e| e.id == self.event)?;
        let r = self.library.events[e]
            .reports
            .iter()
            .position(|r| r.id == self.report)?;
        Some((e, r))
    }

    fn commit(&mut self, ctx: &Context, change: impl FnOnce() -> Edit + Send + 'static) {
        if self.job.is_some() {
            return;
        }
        let library = Arc::clone(&self.library);
        let path = self.shell.dir.join("library.json");
        self.error = None;
        self.writing = true;
        self.job = Some(Worker::start(
            ctx,
            "Updating and saving the library",
            move || {
                // The old snapshot stays usable if any validation or disk write fails.
                let mut updated = (*library).clone();
                let outcome = updated.apply(change())?;
                updated.save(&path)?;
                Ok(Message::Changed(updated, outcome))
            },
        ));
    }

    fn edit(&mut self, ctx: &Context, change: Edit) {
        self.commit(ctx, move || change);
    }

    fn prepare(
        &mut self,
        ctx: &Context,
        title: &'static str,
        parse: impl FnOnce() -> Result<Batch> + Send + 'static,
    ) {
        if self.job.is_some() {
            return;
        }
        self.error = None;
        let library = Arc::clone(&self.library);
        self.job = Some(Worker::start(ctx, title, move || {
            Ok(Message::Prepared(Preview::new(parse()?, &library)))
        }));
    }

    fn files(&mut self, ctx: &Context, paths: Vec<PathBuf>) {
        self.prepare(ctx, "Reading local articles and feeds", move || {
            Batch::files(&paths)
        });
    }

    fn pick(&mut self, ctx: &Context) {
        if let Some(paths) = rfd::FileDialog::new()
            .add_filter(
                "News and articles",
                &["rss", "xml", "atom", "rdf", "txt", "md", "html", "htm"],
            )
            .pick_files()
        {
            self.files(ctx, paths);
        }
    }

    fn complete(&mut self, ctx: &Context) {
        if let Some(result) = self.comparing.as_ref().and_then(Worker::take) {
            self.comparing = None;
            match result {
                Ok((generation, digest)) if generation == self.generation => {
                    self.digest = Some(digest)
                }
                Err(e) => {
                    self.error = Some(format!("{e:#}"));
                    self.failed_digest = true;
                }
                _ => {}
            }
        }
        let Some(result) = self.job.as_ref().and_then(Worker::take) else {
            return;
        };
        self.job = None;
        self.writing = false;
        match result {
            Ok(Message::Opened(library)) => {
                self.library = Arc::new(library);
                self.ready = true;
                self.rebuild();
            }
            Ok(Message::Prepared(preview)) => self.preview = Some(preview),
            Ok(Message::Changed(library, outcome)) => {
                self.preview = None;
                self.library = Arc::new(library);
                self.generation += 1;
                self.digest = None;
                self.failed_digest = false;
                self.back_to = None;
                if let Some(id) = outcome.event {
                    self.page = EVENTS;
                    self.query.clear();
                    self.select(id, outcome.report.unwrap_or(0));
                    self.tab = Tab::Changes;
                }
                self.rebuild();
                self.shell.notice(outcome.message);
                if self.closing {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            Err(error) => self.error = Some(format!("{error:#}")),
        }
        self.closing = false;
    }

    fn digest(&self) -> Option<&Digest> {
        self.digest
            .as_ref()
            .filter(|d| d.event == self.event && d.report == self.report)
    }

    fn compare(&mut self, ctx: &Context) {
        if self.page != FEEDS
            && self.tab == Tab::Changes
            && !self.failed_digest
            && self.comparing.is_none()
            && self.job.is_none()
            && self.preview.is_none()
            && self.digest().is_none()
            && let Some((e, r)) = self.locate()
        {
            let library = Arc::clone(&self.library);
            let generation = self.generation;
            self.comparing = Some(Worker::start(ctx, "Comparing earlier reports", move || {
                Ok((generation, Digest::build(&library.events[e], r)))
            }));
        }
        if self.comparing.is_some() || self.job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn shortcuts(&mut self, ctx: &Context) {
        let paths = p::dropped(ctx);
        let control = |key| ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, key));
        if !paths.is_empty() {
            self.files(ctx, paths);
        } else if control(Key::O) {
            self.pick(ctx);
        } else if control(Key::N) {
            self.dialog = Some(Dialog::paste());
        } else if self.page != FEEDS
            && let Some((e, r)) = self.locate()
        {
            let event = &self.library.events[e];
            if control(Key::D) {
                self.edit(ctx, Edit::Save(event.id, !event.saved));
            } else if ctx.input_mut(|i| i.consume_key(Modifiers::ALT, Key::ArrowLeft)) && r > 0 {
                self.select(event.id, event.reports[r - 1].id);
            } else if ctx.input_mut(|i| i.consume_key(Modifiers::ALT, Key::ArrowRight))
                && r + 1 < event.reports.len()
            {
                self.select(event.id, event.reports[r + 1].id);
            }
        }
    }

    fn events(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let title = if self.page == SAVED {
            "Saved events"
        } else {
            "Events"
        };
        p::header(ui, title, |ui| {
            if p::primary(ui, t, "Import files…").clicked() {
                self.pick(ui.ctx());
            }
            if ui.button("Paste report…").clicked() {
                self.dialog = Some(Dialog::paste());
            }
        });
        if self.library.events.is_empty() {
            p::empty(
                ui,
                t,
                "\u{e8f1}",
                "Read an event across reports",
                "Drop RSS or Atom files, local text or HTML articles here. You can also paste a report. Review the selection before adding it.",
            );
            p::panel(ui, t, |ui| {
                ui.label(p::section("How the comparison works"));
                ui.label("Reader groups similar headlines and opening passages. Pick a report to see what appeared before and what looks new in this library.");
                ui.label(p::small(t, "The comparison uses English word stems, not a fact check. Use Organize to correct groups. Only Public feeds can make a network request."));
            });
            return;
        }
        let before = self.query.clone();
        let count = format!("{} events", self.visible.len());
        p::filter_bar(
            ui,
            t,
            &mut self.query,
            "Find events, sources or passages  ·  Ctrl+F",
            &count,
        );
        if before != self.query {
            self.rebuild();
        }
        if self.visible.is_empty() {
            let tip = if self.page == SAVED && self.query.trim().is_empty() {
                "Use Save on an event to keep it here."
            } else {
                "Clear the search or try another phrase."
            };
            p::empty(ui, t, "\u{e721}", "No matching events", tip);
            return;
        }
        let library = Arc::clone(&self.library);
        let width = (ui.available_width() * 0.31).clamp(210., 330.);
        let height = ui.available_height();
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(width, height),
                egui::Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing.y = 6.;
                    ScrollArea::vertical()
                        .id_salt(("events", self.page))
                        .auto_shrink([false, false])
                        .show_rows(ui, 62., self.visible.len(), |ui, range| {
                            for i in range {
                                let event = &library.events[self.visible[i]];
                                if event_item(ui, t, event, event.id == self.event).clicked() {
                                    self.select(event.id, event.latest().id);
                                    self.tab = Tab::Changes;
                                }
                            }
                        });
                },
            );
            if let Some((e, r)) = self.locate() {
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    self.reading(ui, &library.events[e], r);
                });
            }
        });
    }
}

fn event_item(ui: &mut Ui, t: p::Palette, event: &Event, selected: bool) -> egui::Response {
    let count = event.reports.len();
    let unit = if count == 1 { "report" } else { "reports" };
    let saved = if event.saved { "Saved  ·  " } else { "" };
    let detail = format!("{saved}{count} {unit}  ·  {}", event.latest().source());
    p::item(ui, t, &event.title, &detail, selected).on_hover_text(format!(
        "{}\n{}\n{}",
        event.title,
        detail,
        event.latest().when()
    ))
}

impl eframe::App for Reader {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.complete(ctx);
        let mut page = self.page;
        self.shell.nav(ctx, &mut page, &[
            ("\u{e8f1}", "Events"),
            ("\u{e734}", "Saved"),
            ("\u{e93e}", "Public feeds"),
        ], "Ctrl+O   Import\nCtrl+N   Paste report\nCtrl+D   Save event\nCtrl+F   Find\nAlt+← / →   Report");
        if self.ready && self.job.is_none() && self.dialog.is_none() && self.preview.is_none() {
            if page != self.page {
                self.page = page;
                self.query.clear();
                self.rebuild();
            }
            self.shortcuts(ctx);
        }
        let t = self.shell.t;
        p::body(t).show(ctx, |ui| {
            if let Some(job) = &self.job {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(job.title);
                });
            } else if !self.ready {
                p::empty(
                    ui,
                    t,
                    "\u{e7ba}",
                    "Library not opened",
                    &format!(
                        "{}\nThe file has not been replaced. Check {} and reopen Reader.",
                        self.error.as_deref().unwrap_or("Read failed"),
                        self.shell.dir.join("library.json").display()
                    ),
                );
            } else {
                if let Some(error) = self.error.clone() {
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(t.warning, error);
                        if ui.small_button("Dismiss").clicked() {
                            self.error = None;
                        }
                    });
                }
                if self.preview.is_some() {
                    self.preview_page(ui);
                } else if self.page == FEEDS {
                    self.feed_page(ui);
                } else {
                    self.events(ui);
                }
            }
        });
        self.show_dialog(ctx);
        self.compare(ctx);
        if self.writing && ctx.input(|i| i.viewport().close_requested()) {
            self.closing = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        self.shell.finish(ctx);
    }
}
