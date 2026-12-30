use super::{Reader, event_item};
use crate::{
    articles::{Article, Batch, REPORT_LIMIT, SOURCE_LIMIT, TITLE_LIMIT, compact, timestamp},
    feeds,
    library::{Edit, Library},
};
use pulse_ui::{
    self as p,
    egui::{Button, Context, Key, Label, RichText, ScrollArea, TextEdit, Ui},
};
use std::sync::Arc;

pub(super) struct Preview {
    batch: Arc<Batch>,
    include: Vec<Option<bool>>,
    remember: bool,
    known: bool,
}

impl Preview {
    pub(super) fn new(batch: Batch, library: &Library) -> Self {
        let known = batch
            .address
            .as_ref()
            .is_some_and(|s| library.feeds.contains(s));
        let include = batch
            .articles
            .iter()
            .map(|a| (!library.contains(a)).then_some(true))
            .collect();
        Self {
            batch: Arc::new(batch),
            include,
            remember: false,
            known,
        }
    }
}

pub(super) enum Name {
    Event(u64),
    Source(u64),
}

pub(super) enum Dialog {
    Paste {
        source: String,
        title: String,
        date: String,
        body: String,
    },
    Name {
        target: Name,
        value: String,
    },
    Fetch(String),
    Target {
        event: u64,
        report: Option<u64>,
        query: String,
        selected: Option<u64>,
    },
    Confirm {
        heading: &'static str,
        message: String,
        action: &'static str,
        edit: Edit,
        destructive: bool,
    },
}

impl Dialog {
    pub(super) fn paste() -> Self {
        Self::Paste {
            source: String::new(),
            title: String::new(),
            date: String::new(),
            body: String::new(),
        }
    }

    pub(super) fn target(event: u64, report: Option<u64>) -> Self {
        Self::Target {
            event,
            report,
            query: String::new(),
            selected: None,
        }
    }

    fn captions(&self) -> (&'static str, &'static str) {
        match self {
            Self::Paste { .. } => ("Paste a report", "Preview"),
            Self::Name {
                target: Name::Event(_),
                ..
            } => ("Rename event", "Save"),
            Self::Name { .. } => ("Edit source label", "Save"),
            Self::Fetch(_) => ("Contact this public feed?", "Download once"),
            Self::Target {
                report: Some(_), ..
            } => ("Move report to another event", "Move"),
            Self::Target { .. } => ("Merge this event into another", "Merge"),
            Self::Confirm {
                heading, action, ..
            } => (heading, action),
        }
    }
}

impl Reader {
    pub(super) fn preview_page(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let Some(preview) = &mut self.preview else {
            return;
        };
        let chosen = preview.include.iter().filter(|v| **v == Some(true)).count();
        let duplicates = preview.include.iter().filter(|v| v.is_none()).count();
        let mut accept = false;
        let mut cancel = ui.input(|i| i.key_pressed(Key::Escape));
        p::header(ui, "Review import", |ui| {
            let label = if chosen > 0 {
                format!("Add {chosen} report(s)")
            } else {
                "Save address".into()
            };
            if chosen > 0 || preview.remember {
                accept = p::primary(ui, t, &label).clicked();
            }
            cancel |= ui.button("Cancel").clicked();
        });
        if cancel {
            self.preview = None;
            self.error = None;
            return;
        }
        if accept {
            let selected = preview.include.clone();
            let batch = Arc::clone(&preview.batch);
            let url = if preview.remember {
                batch.address.clone()
            } else {
                None
            };
            self.commit(ui.ctx(), move || {
                let articles = batch
                    .articles
                    .iter()
                    .zip(selected)
                    .filter(|(_, selected)| *selected == Some(true))
                    .map(|(article, _)| article.clone())
                    .collect();
                Edit::Import(articles, url)
            });
            return;
        }
        if let Some(address) = &preview.batch.address {
            ui.add(Label::new(p::small(t, address)).truncate())
                .on_hover_text(address);
            if !preview.known {
                ui.checkbox(
                    &mut preview.remember,
                    "Save address in Public feeds for manual refresh",
                );
            } else {
                ui.label(p::small(
                    t,
                    "Saved public feed. There is no automatic refresh.",
                ));
            }
        }
        ui.horizontal_wrapped(|ui| {
            if ui.small_button("Select all").clicked() {
                preview.include.iter_mut().flatten().for_each(|b| *b = true);
            }
            if ui.small_button("None").clicked() {
                preview
                    .include
                    .iter_mut()
                    .flatten()
                    .for_each(|b| *b = false);
            }
            ui.label(p::small(
                t,
                format!("{chosen} selected   ·   {duplicates} already in the library"),
            ));
        });
        ScrollArea::vertical().id_salt("import").show(ui, |ui| {
            let warnings = &preview.batch.warnings;
            if !warnings.is_empty() {
                p::panel(ui, t, |ui| {
                    ui.colored_label(t.warning, format!("{} input issue(s)", warnings.len()));
                    for warning in warnings {
                        ui.add(Label::new(p::small(t, warning)).wrap());
                    }
                });
            }
            if chosen == 0 && duplicates > 0 && duplicates == preview.include.len() {
                ui.label("No new reports. Existing stories and your corrections are unchanged.");
            }
            for (article, selected) in preview.batch.articles.iter().zip(&mut preview.include) {
                ui.horizontal(|ui| {
                    if let Some(value) = selected {
                        ui.checkbox(value, "");
                    } else {
                        ui.label(p::small(t, "Added"));
                    }
                    let detail = format!("{}  ·  {}", article.source, article.origin);
                    let item = p::item(ui, t, &article.title, &detail, *selected == Some(true));
                    if item
                        .on_hover_ui(|ui| {
                            ui.set_max_width(420.);
                            ui.label(&article.title);
                            ui.label(p::small(
                                t,
                                article.body.chars().take(400).collect::<String>(),
                            ));
                        })
                        .clicked()
                        && let Some(value) = selected
                    {
                        *value = !*value;
                    }
                });
            }
        });
    }

    fn ask_for_feed(&mut self, raw: &str) {
        match feeds::public_url(raw) {
            Ok(url) => {
                self.error = None;
                self.dialog = Some(Dialog::Fetch(url.to_string()));
            }
            Err(e) => self.error = Some(format!("{e:#}")),
        }
    }

    pub(super) fn feed_page(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        p::header(ui, "Public feeds", |ui| {
            if ui.button("Import local files…").clicked() {
                self.pick(ui.ctx());
            }
        });
        let library = Arc::clone(&self.library);
        ScrollArea::vertical().id_salt("feeds").show(ui, |ui| {
            p::panel(ui, t, |ui| {
                ui.label(p::section("Download RSS or Atom"));
                ui.label("Use a public HTTPS path without credentials, tokens, query parameters or a fragment. Redirects are not followed.");
                ui.horizontal(|ui| {
                    ui.add(TextEdit::singleline(&mut self.address)
                        .hint_text("Public feed URL")
                        .desired_width((ui.available_width() - 164.).max(100.)));
                    if p::primary(ui, t, "Download…").clicked() {
                        self.ask_for_feed(&self.address.clone());
                    }
                });
                ui.label(p::small(t, "Reader contacts a website only after you confirm. It never downloads linked pages, images or attachments."));
            });
            ui.label(p::section("Saved addresses"));
            if library.feeds.is_empty() {
                p::empty(ui, t, "\u{e93e}", "No saved addresses", "Choose Save address when reviewing a download. Local XML imports never subscribe you.");
            }
            for address in &library.feeds {
                p::panel(ui, t, |ui| {
                    ui.add(Label::new(address).selectable(true).wrap());
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Refresh…").clicked() {
                            self.ask_for_feed(address);
                        }
                        if ui.button("Forget…").clicked() {
                            self.dialog = Some(Dialog::Confirm {
                                heading: "Forget this feed?",
                                message: format!("{address}\n\nThis removes the refresh shortcut. Imported reports and their source information stay in the library."),
                                action: "Forget",
                                edit: Edit::Forget(address.clone()),
                                destructive: true,
                            });
                        }
                    });
                });
            }
        });
    }

    pub(super) fn show_dialog(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let t = self.shell.t;
        let (title, action) = dialog.captions();
        let mut accepted = false;
        let mut enabled = true;
        let mut destructive = false;
        let closed = p::dialog(ctx, t, title, |ui| {
            match &mut dialog {
                Dialog::Paste {
                    source,
                    title,
                    date,
                    body,
                } => {
                    ui.add(
                        TextEdit::singleline(&mut *source)
                            .hint_text("Publisher or source (required)")
                            .char_limit(SOURCE_LIMIT)
                            .desired_width(f32::INFINITY),
                    );
                    ui.add(
                        TextEdit::singleline(&mut *title)
                            .hint_text("Headline (optional)")
                            .char_limit(TITLE_LIMIT)
                            .desired_width(f32::INFINITY),
                    );
                    ui.add(
                        TextEdit::singleline(&mut *date)
                            .hint_text("Published (optional) · YYYY-MM-DD or ISO with zone")
                            .char_limit(60)
                            .desired_width(f32::INFINITY),
                    );
                    ScrollArea::vertical().max_height(150.).show(ui, |ui| {
                        ui.add(
                            TextEdit::multiline(&mut *body)
                                .hint_text("Paste article text…")
                                .char_limit(REPORT_LIMIT + 1)
                                .desired_width(f32::INFINITY)
                                .desired_rows(7),
                        );
                    });
                    enabled = !source.trim().is_empty() && !body.trim().is_empty();
                    if !date.trim().is_empty() && timestamp(date).is_none() {
                        ui.colored_label(t.warning, "Use YYYY-MM-DD or include a time zone.");
                        enabled = false;
                    } else if body.len() > REPORT_LIMIT {
                        ui.colored_label(t.warning, "Paste at most 192 KiB of article text.");
                        enabled = false;
                    }
                }
                Dialog::Name { target, value } => {
                    let limit = if matches!(target, Name::Event(_)) {
                        TITLE_LIMIT
                    } else {
                        SOURCE_LIMIT
                    };
                    ui.add(
                        TextEdit::singleline(&mut *value)
                            .char_limit(limit)
                            .desired_width(f32::INFINITY),
                    );
                    if matches!(target, Name::Source(_)) {
                        ui.label(p::small(
                            t,
                            "Applies to this report. Leave blank to restore the imported source.",
                        ));
                    } else {
                        enabled = !value.trim().is_empty();
                    }
                }
                Dialog::Fetch(url) => {
                    ScrollArea::vertical().max_height(150.).show(ui, |ui| {
                        ui.add(Label::new(url.as_str()).selectable(true).wrap());
                    });
                    ui.label("This sends a public HTTPS request. The publisher can see your IP address and requested path. No library data is sent.");
                    ui.label(p::small(t, "Confirm only a public URL without private tokens. Review the downloaded entries before saving."));
                }
                Dialog::Target {
                    event,
                    report,
                    query,
                    selected,
                } => {
                    if let Some(from) = self.library.events.iter().find(|e| e.id == *event) {
                        let caption = if let Some(id) = report {
                            from.reports
                                .iter()
                                .find(|r| r.id == *id)
                                .map(|r| {
                                    format!(
                                        "Move “{}” only. An empty event disappears.",
                                        compact(&r.article.title, 60)
                                    )
                                })
                                .unwrap_or_default()
                        } else {
                            format!(
                                "Move all {} reports from “{}”. The destination keeps its name.",
                                from.reports.len(),
                                compact(&from.title, 54)
                            )
                        };
                        ui.label(caption);
                    }
                    let previous = query.clone();
                    p::search(ui, query, "Find destination", ui.available_width() - 25.);
                    if *query != previous {
                        *selected = None;
                    }
                    let mut search = p::TextFilter::new(query.trim());
                    ScrollArea::vertical()
                        .id_salt("targets")
                        .max_height(180.)
                        .show(ui, |ui| {
                            for target in &self.library.events {
                                if target.id != *event
                                    && search.matches(&target.title)
                                    && event_item(ui, t, target, *selected == Some(target.id))
                                        .clicked()
                                {
                                    *selected = Some(target.id);
                                }
                            }
                        });
                    enabled = selected.is_some();
                    if let Some(target) =
                        self.library.events.iter().find(|e| *selected == Some(e.id))
                    {
                        ui.label(p::small(
                            t,
                            format!("Destination: {}", compact(&target.title, 64)),
                        ));
                    }
                }
                Dialog::Confirm {
                    message,
                    destructive: danger,
                    ..
                } => {
                    destructive = *danger;
                    ScrollArea::vertical().max_height(245.).show(ui, |ui| {
                        ui.add(Label::new(message.as_str()).wrap());
                    });
                }
            }
            ui.horizontal(|ui| {
                let cancel = ui.button("Cancel").clicked();
                let color = if destructive { t.danger } else { t.accent };
                accepted = ui
                    .add_enabled(
                        enabled,
                        Button::new(RichText::new(action).color(color).font(p::bold(p::BODY))),
                    )
                    .clicked();
                accepted || cancel
            })
            .inner
        });
        if accepted {
            match dialog {
                Dialog::Paste {
                    source,
                    title,
                    date,
                    body,
                } => {
                    self.prepare(ctx, "Reading pasted report", move || {
                        Ok(Batch {
                            articles: vec![Article::pasted(&source, &title, &date, &body)?],
                            ..Default::default()
                        })
                    });
                }
                Dialog::Name { target, value } => {
                    self.edit(
                        ctx,
                        match target {
                            Name::Event(event) => Edit::Rename(event, value),
                            Name::Source(report) => Edit::Relabel(report, value),
                        },
                    );
                }
                Dialog::Fetch(url) => {
                    self.prepare(ctx, "Downloading the requested public feed", move || {
                        feeds::fetch(&url)
                    })
                }
                Dialog::Target {
                    event,
                    report,
                    selected: Some(into),
                    ..
                } => {
                    self.edit(
                        ctx,
                        if let Some(report) = report {
                            Edit::Move {
                                report,
                                to: Some(into),
                            }
                        } else {
                            Edit::Merge { event, into }
                        },
                    );
                }
                Dialog::Target { .. } => {}
                Dialog::Confirm { edit, .. } => self.edit(ctx, edit),
            }
        } else if !closed {
            self.dialog = Some(dialog);
        }
    }
}
