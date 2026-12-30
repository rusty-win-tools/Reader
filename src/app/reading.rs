use super::{
    Reader,
    dialogs::{Dialog, Name},
};
use crate::{
    articles::compact,
    comparison::{Digest, Evidence, Relation},
    library::{Edit, Event, Report},
};
use pulse_ui::{
    self as p, Palette,
    egui::{self, Button, ComboBox, Label, RichText, ScrollArea, Ui},
};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Tab {
    Changes,
    Article,
    Organize,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Filter {
    All,
    New,
    Repeat,
    Changed,
}

impl Reader {
    pub(super) fn reading(&mut self, ui: &mut Ui, event: &Event, index: usize) {
        let t = self.shell.t;
        let report = &event.reports[index];
        ui.horizontal(|ui| {
            ui.add_sized(
                [ui.available_width() - 92., p::CONTROL],
                Label::new(p::section(&event.title))
                    .truncate()
                    .halign(egui::Align::Min),
            )
            .on_hover_text(&event.title);
            let label = if event.saved { "Saved" } else { "Save" };
            if ui
                .add(Button::new(label).selected(event.saved))
                .on_hover_text("Toggle Saved  ·  Ctrl+D")
                .clicked()
            {
                self.edit(ui.ctx(), Edit::Save(event.id, !event.saved));
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.tab, Tab::Changes, "What’s new");
            ui.selectable_value(&mut self.tab, Tab::Article, "Full report");
            ui.selectable_value(&mut self.tab, Tab::Organize, "Organize");
        });
        let mut selected = index;
        let count = event.reports.len();
        ui.horizontal(|ui| {
            if ui
                .add_enabled(index > 0, Button::new("←"))
                .on_hover_text("Older report  ·  Alt+Left")
                .clicked()
            {
                selected -= 1;
            }
            let width = (ui.available_width() - 60.).max(130.);
            let max = (width / 8.) as usize;
            let active = format!("{} / {count}  ·  {}", index + 1, report.source());
            ComboBox::from_id_salt("timeline")
                .selected_text(compact(&active, max))
                .width(width)
                .show_ui(ui, |ui| {
                    for (i, item) in event.reports.iter().enumerate().rev() {
                        let label = format!("{}  ·  {}  ·  {}", i + 1, item.source(), item.when());
                        ui.selectable_value(&mut selected, i, compact(&label, max + 16))
                            .on_hover_text(format!("{label}\n{}", item.article.title));
                    }
                });
            if ui
                .add_enabled(index + 1 < count, Button::new("→"))
                .on_hover_text("Newer report  ·  Alt+Right")
                .clicked()
            {
                selected += 1;
            }
        });
        if index != selected {
            self.select(event.id, event.reports[selected].id);
            return;
        }
        ui.label(p::small(
            t,
            format!("Report #{}  ·  {}", report.id, report.when()),
        ));
        ScrollArea::vertical()
            .id_salt(("reader", self.tab, report.id))
            .auto_shrink([false, false])
            .show(ui, |ui| match self.tab {
                Tab::Changes => self.changes(ui, event, index),
                Tab::Article => self.article(ui, report),
                Tab::Organize => self.organize(ui, event, report),
            });
    }

    fn article(&mut self, ui: &mut Ui, report: &Report) {
        let t = self.shell.t;
        if let Some(id) = self.back_to
            && ui.button(format!("← Back to comparison #{id}")).clicked()
        {
            self.select(self.event, id);
            self.tab = Tab::Changes;
            return;
        }
        p::panel(ui, t, |ui| {
            let article = &report.article;
            ui.label(p::section(&article.title));
            ui.label(RichText::new(report.source()).color(t.accent));
            ui.label(p::small(t, format!("From: {}", article.origin)));
            if report.source() != article.source {
                ui.label(p::small(t, format!("Original label: {}", article.source)));
            }
            if let Some(link) = &article.web {
                ui.add(Label::new(p::small(t, link)).selectable(true).wrap());
            }
            ui.horizontal_wrapped(|ui| {
                if ui.small_button("Copy text").clicked() {
                    ui.ctx().copy_text(article.body.clone());
                    self.shell.notice("Report text copied.");
                }
                if let Some(link) = &article.web
                    && ui.small_button("Copy link").clicked()
                {
                    ui.ctx().copy_text(link.clone());
                    self.shell.notice("Link copied. Reader did not open it.");
                }
            });
            ui.separator();
            ui.add(Label::new(&article.body).wrap().selectable(true));
        });
    }

    fn changes(&mut self, ui: &mut Ui, event: &Event, index: usize) {
        let t = self.shell.t;
        let report = &event.reports[index];
        ui.label(p::section(&report.article.title));
        let mut filter = self.filter;
        let Some(digest) = self.digest() else {
            if self.failed_digest {
                if ui.button("Retry comparison").clicked() {
                    self.failed_digest = false;
                }
            } else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Comparing earlier reports…");
                });
            }
            return;
        };
        let mut inspect = None;
        if index == 0 {
            ui.label(p::small(
                t,
                "First report in this event. Its details form the baseline.",
            ));
        } else {
            ui.label(p::small(t, format!("Compared with {index} earlier report(s). New means no earlier wording match, not independently verified news.")));
        }
        if digest.partial {
            ui.colored_label(t.warning, "Partial comparison: up to 300 sentences per report and 5,000 earlier sentences. Full text is on Full report.");
        }
        let n = digest.details.len();
        let repeated = digest.details.iter().filter(|d| d.repeats > 0).count();
        let changed = digest.details.iter().filter(|d| d.changed()).count();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding.x = 7.;
            ui.selectable_value(&mut filter, Filter::All, format!("All  {n}"));
            ui.selectable_value(&mut filter, Filter::New, format!("New  {}", n - repeated));
            ui.selectable_value(&mut filter, Filter::Repeat, format!("Repeated  {repeated}"));
            ui.selectable_value(&mut filter, Filter::Changed, format!("Changes  {changed}"))
                .on_hover_text("Similar wording with different numbers or negation. This can overlap other filters.");
        });
        let shown = passages(ui, t, event, report, digest, filter, &mut inspect);
        if !shown {
            p::empty(
                ui,
                t,
                "\u{e721}",
                "No details in this view",
                "Try All, inspect the full text, or choose another report.",
            );
        }
        self.filter = filter;
        if let Some(id) = inspect {
            self.select(event.id, id);
            self.back_to = Some(report.id);
            self.tab = Tab::Article;
        }
    }

    fn organize(&mut self, ui: &mut Ui, event: &Event, report: &Report) {
        let t = self.shell.t;
        let more_events = self.library.events.len() > 1;
        let more_reports = event.reports.len() > 1;
        p::panel(ui, t, |ui| {
            ui.label(p::section("This event"));
            ui.label(&event.title);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Rename…").clicked() {
                    self.dialog = Some(Dialog::Name {
                        target: Name::Event(event.id),
                        value: event.title.clone(),
                    });
                }
                if ui
                    .add_enabled(more_events, Button::new("Merge into…"))
                    .clicked()
                {
                    self.dialog = Some(Dialog::target(event.id, None));
                }
            });
        });
        p::panel(ui, t, |ui| {
            ui.label(p::section("Selected report"));
            ui.label(&report.article.title);
            ui.label(p::small(t, &report.reason));
            ui.horizontal_wrapped(|ui| {
                if ui.button("Edit source…").clicked() {
                    self.dialog = Some(Dialog::Name {
                        target: Name::Source(report.id),
                        value: report.source().to_owned(),
                    });
                }
                if ui
                    .add_enabled(more_events, Button::new("Move to…"))
                    .clicked()
                {
                    self.dialog = Some(Dialog::target(event.id, Some(report.id)));
                }
                if ui
                    .add_enabled(more_reports, Button::new("Separate…"))
                    .clicked()
                {
                    self.dialog = Some(Dialog::Confirm {
                        heading: "Make a separate event?",
                        message: format!(
                            "Move “{}” into a new event of its own? Other reports stay here.",
                            report.article.title
                        ),
                        action: "Separate",
                        edit: Edit::Move {
                            report: report.id,
                            to: None,
                        },
                        destructive: false,
                    });
                }
            });
            if ui
                .button(RichText::new("Remove report…").color(t.danger))
                .clicked()
            {
                let extra = if more_reports {
                    ""
                } else {
                    " This also removes the empty event."
                };
                self.dialog = Some(Dialog::Confirm {
                    heading: "Remove from Reader?",
                    message: format!(
                        "Remove “{}” from this local library?{extra} The original file or feed is unaffected.",
                        report.article.title
                    ),
                    action: "Remove",
                    edit: Edit::Remove(report.id),
                    destructive: true,
                });
            }
        });
        ui.label(p::small(t, "Reader compares headline and opening word stems within seven days when both dates are known. Imports don’t regroup existing reports. A repeated source is not independent confirmation."));
    }
}

fn passages(
    ui: &mut Ui,
    t: Palette,
    event: &Event,
    report: &Report,
    digest: &Digest,
    filter: Filter,
    inspect: &mut Option<u64>,
) -> bool {
    let mut shown = false;
    for (index, detail) in digest.details.iter().enumerate() {
        let included = match filter {
            Filter::All => true,
            Filter::New => detail.repeats == 0,
            Filter::Repeat => detail.repeats > 0,
            Filter::Changed => detail.changed(),
        };
        if !included {
            continue;
        }
        shown = true;
        p::panel(ui, t, |ui| {
            ui.horizontal_wrapped(|ui| {
                let (label, color) = if detail.repeats == 0 {
                    ("New".into(), t.accent)
                } else {
                    (
                        format!("Repeated · {} earlier", detail.repeats),
                        t.series[2],
                    )
                };
                ui.label(RichText::new(label).font(p::bold(14.)).color(color));
                if detail.changed() {
                    ui.label(RichText::new("Check change").color(t.warning));
                }
                ui.label(p::small(t, report.source()));
            });
            ui.add(
                Label::new(&report.article.body[detail.span.clone()])
                    .wrap()
                    .selectable(true),
            );
            if detail.history.is_empty() {
                return;
            }
            let primary = detail
                .history
                .iter()
                .position(|m| m.relation != Relation::Repeat)
                .unwrap_or(0);
            evidence(ui, t, event, &detail.history[primary], inspect);
            if detail.history.len() > 1 {
                egui::CollapsingHeader::new(format!(
                    "More earlier reports ({})",
                    detail.history.len() - 1
                ))
                .id_salt(("references", report.id, index))
                .show(ui, |ui| {
                    for (i, earlier) in detail.history.iter().enumerate() {
                        if i != primary {
                            evidence(ui, t, event, earlier, inspect);
                        }
                    }
                });
            }
        });
    }
    shown
}

fn evidence(
    ui: &mut Ui,
    t: Palette,
    event: &Event,
    evidence: &Evidence,
    inspect: &mut Option<u64>,
) {
    let from = &event.reports[evidence.report];
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        let color = if evidence.relation == Relation::Repeat {
            t.sub
        } else {
            t.warning
        };
        ui.label(p::small(t, evidence.relation.label()).color(color));
        if ui
            .small_button(format!(
                "Read #{} · {}",
                from.id,
                compact(from.source(), 30)
            ))
            .clicked()
        {
            *inspect = Some(from.id);
        }
    });
    ui.label(p::small(t, from.when()));
    ui.add(
        Label::new(p::small(t, &from.article.body[evidence.span.clone()]))
            .wrap()
            .selectable(true),
    );
}
