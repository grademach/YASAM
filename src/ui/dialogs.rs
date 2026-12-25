//! Confirmation and "remove cheated achievements" dialogs.

use std::rc::Rc;

use adw::prelude::*;
use gtk::{glib, pango};

use super::count;
use crate::changes::{CHEAT_DISCLAIMER, Plan, Summary, same_time, unlocked_with_time};
use crate::model::{AchievementState, GameData};

pub fn format_time(time: u32) -> String {
    glib::DateTime::from_unix_local(time.into())
        .and_then(|t| t.format("%b %-d, %Y · %H:%M:%S"))
        .map(Into::into)
        .unwrap_or_default()
}

pub fn confirm_changes(parent: &impl IsA<gtk::Widget>, changes: &Summary, on_confirm: impl Fn() + 'static) {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let names = |achievements: &[&AchievementState]| achievements.iter().map(|a| a.name.clone()).collect();
    let sections: [(&str, Vec<String>); 3] = [
        ("Unlock", names(&changes.unlock)),
        ("Lock", names(&changes.lock)),
        ("Stats", changes.stats.iter().map(|(s, new)| format!("{}: {} → {new}", s.name, s.value)).collect()),
    ];
    let total = sections.iter().map(|(_, lines)| lines.len()).sum();
    for (title, lines) in sections.iter().filter(|(_, lines)| !lines.is_empty()) {
        let title = format!("{title} ({})", lines.len());
        body.append(&gtk::Label::builder().label(title).xalign(0.0).css_classes(["section-title"]).build());
        for line in lines {
            let label = gtk::Label::builder().label(line).xalign(0.0).wrap(true).css_classes(["change-list"]);
            body.append(&label.build());
        }
    }
    let scroller = gtk::ScrolledWindow::builder()
        .child(&body)
        .propagate_natural_height(true)
        .max_content_height(320)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build();
    let dialog = adw::AlertDialog::builder()
        .heading(format!("Apply {}?", count(total, "change")))
        .body("These changes are written to your Steam account and show up on your profile.")
        .extra_child(&scroller)
        .default_response("cancel")
        .close_response("cancel")
        .build();
    dialog.add_responses(&[("cancel", "Cancel"), ("apply", "Apply")]);
    dialog.set_response_appearance("apply", adw::ResponseAppearance::Destructive);
    dialog.connect_response(Some("apply"), move |_, _| on_confirm());
    dialog.present(Some(parent));
}

/// Asks before staged changes are thrown away.
pub fn confirm_discard(parent: &impl IsA<gtk::Widget>, changes: usize, on_discard: impl Fn() + 'static) {
    let dialog = adw::AlertDialog::builder()
        .heading(format!("Discard {}?", count(changes, "staged change")))
        .body("Nothing has been written to Steam yet.")
        .default_response("cancel")
        .close_response("cancel")
        .build();
    dialog.add_responses(&[("cancel", "Keep editing"), ("discard", "Discard")]);
    dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
    dialog.connect_response(Some("discard"), move |_, _| on_discard());
    dialog.present(Some(parent));
}

/// Says why applying failed. The changes stay staged unless the user reloads.
pub fn apply_failed(parent: &impl IsA<gtk::Widget>, error: &str, on_reload: impl Fn() + 'static) {
    let dialog = adw::AlertDialog::builder()
        .heading("Couldn't apply changes")
        .body(format!("{error}\n\nYour changes are still staged. Reloading shows what Steam has and discards them."))
        .default_response("close")
        .close_response("close")
        .build();
    dialog.add_responses(&[("reload", "Reload from Steam"), ("close", "Close")]);
    dialog.connect_response(Some("reload"), move |_, _| on_reload());
    dialog.present(Some(parent));
}

/// Pick an achievement; every unlocked one with the same unlock time gets staged for locking.
pub fn remove_cheated(
    parent: &impl IsA<gtk::Widget>,
    game: &GameData,
    anchor_id: Option<&str>,
    on_stage: impl Fn(&Plan) + 'static,
) {
    let dialog =
        adw::Dialog::builder().title("Remove cheated achievements").content_width(560).content_height(680).build();
    let view = adw::ToolbarView::builder().top_bar_style(adw::ToolbarStyle::Flat).build();
    view.add_top_bar(&adw::HeaderBar::new());
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(18)
        .margin_top(6)
        .margin_bottom(18)
        .margin_start(18)
        .margin_end(18)
        .build();
    content.append(&disclaimer());

    let anchors: Vec<AchievementState> = unlocked_with_time(&game.achievements).into_iter().cloned().collect();
    if anchors.is_empty() {
        let nothing = adw::StatusPage::builder()
            .icon_name("emblem-ok-symbolic")
            .title("Nothing to remove")
            .description("No achievement in this game is unlocked with a known unlock time.")
            .build();
        content.append(&nothing);
        view.set_content(Some(&content));
    } else {
        let form = RemoveCheated::new(game, anchors, anchor_id);
        content.append(&form.inputs);
        content.append(&form.result_group);
        let scroller = gtk::ScrolledWindow::builder()
            .child(&content)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .build();
        view.set_content(Some(&scroller));

        let cancel = gtk::Button::builder().label("Cancel").css_classes(["pill"]).build();
        cancel.connect_clicked(glib::clone!(
            #[weak]
            dialog,
            move |_| {
                dialog.close();
            }
        ));
        form.stage.connect_clicked(glib::clone!(
            #[weak]
            dialog,
            #[strong]
            form,
            move |_| {
                on_stage(&form.matches().iter().map(|a| (a.id.clone(), false)).collect());
                dialog.close();
            }
        ));
        let bar = gtk::Box::builder()
            .spacing(12)
            .margin_top(12)
            .margin_bottom(12)
            .margin_start(18)
            .margin_end(18)
            .halign(gtk::Align::End)
            .build();
        bar.append(&cancel);
        bar.append(&form.stage);
        view.add_bottom_bar(&bar);
    }
    dialog.set_child(Some(&view));
    dialog.present(Some(parent));
}

fn disclaimer() -> gtk::Box {
    let icon =
        gtk::Image::builder().icon_name("dialog-warning-symbolic").valign(gtk::Align::Start).pixel_size(20).build();
    let label = gtk::Label::builder()
        .label(CHEAT_DISCLAIMER)
        .wrap(true)
        .wrap_mode(pango::WrapMode::WordChar)
        .xalign(0.0)
        .hexpand(true)
        .build();
    let warning = gtk::Box::builder().spacing(12).css_classes(["disclaimer"]).build();
    warning.append(&icon);
    warning.append(&label);
    warning
}

struct RemoveCheated {
    achievements: Vec<AchievementState>,
    /// What can be picked, in the order of the combo row.
    anchors: Vec<AchievementState>,
    inputs: adw::PreferencesGroup,
    combo: adw::ComboRow,
    window: adw::SpinRow,
    result_group: adw::PreferencesGroup,
    result_list: gtk::ListBox,
    stage: gtk::Button,
}

impl RemoveCheated {
    fn new(game: &GameData, anchors: Vec<AchievementState>, anchor_id: Option<&str>) -> Rc<Self> {
        let labels: gtk::StringList =
            anchors.iter().map(|a| format!("{}  ·  {}", a.name, format_time(a.unlock_time))).collect();
        let picked = anchors.iter().position(|a| Some(&*a.id) == anchor_id).unwrap_or(0);
        let combo = adw::ComboRow::builder()
            .title("Cheated achievement")
            .subtitle("One you know was unlocked by a cheat or a tool")
            .model(&labels)
            .expression(gtk::PropertyExpression::new(
                gtk::StringObject::static_type(),
                None::<gtk::Expression>,
                "string",
            ))
            .enable_search(true)
            .selected(picked as u32)
            .build();
        let window = adw::SpinRow::with_range(0.0, 3600.0, 1.0);
        window.set_title("Time window");
        window.set_subtitle("Seconds before or after its unlock time");
        let inputs = adw::PreferencesGroup::new();
        inputs.add(&combo);
        inputs.add(&window);

        let result_group = adw::PreferencesGroup::new();
        let result_list =
            gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
        result_group.add(&result_list);
        let stage = gtk::Button::builder().css_classes(["pill", "destructive-action"]).build();

        let form = Rc::new(RemoveCheated {
            achievements: game.achievements.clone(),
            anchors,
            inputs,
            combo,
            window,
            result_group,
            result_list,
            stage,
        });
        let weak = Rc::downgrade(&form);
        form.combo.connect_selected_notify(move |_| weak.upgrade().iter().for_each(|f| f.update()));
        let weak = Rc::downgrade(&form);
        form.window.connect_value_notify(move |_| weak.upgrade().iter().for_each(|f| f.update()));
        form.update();
        form
    }

    fn anchor(&self) -> Option<&AchievementState> {
        self.anchors.get(self.combo.selected() as usize)
    }

    fn seconds(&self) -> u32 {
        self.window.value() as u32
    }

    fn matches(&self) -> Vec<&AchievementState> {
        self.anchor()
            .and_then(|anchor| same_time(&self.achievements, &anchor.id, self.seconds()).ok())
            .unwrap_or_default()
    }

    fn update(&self) {
        let matches = self.matches();
        self.result_list.remove_all();
        for a in &matches {
            let row = adw::ActionRow::builder()
                .use_markup(false)
                .title(&a.name)
                .subtitle(format_time(a.unlock_time))
                .title_lines(1)
                .build();
            if self.anchor().is_some_and(|anchor| anchor.id == a.id) {
                let tag = gtk::Label::builder().label("picked").css_classes(["tag", "accent"]);
                row.add_suffix(&tag.valign(gtk::Align::Center).build());
            }
            self.result_list.append(&row);
        }
        self.result_group.set_title(&format!("Will be locked ({})", matches.len()));
        self.result_group.set_description(Some(&match self.seconds() {
            0 => "Unlocked at the same second".to_owned(),
            seconds => format!("Unlocked within {seconds} s"),
        }));
        self.stage.set_label(&format!("Stage {}", count(matches.len(), "lock")));
        self.stage.set_sensitive(!matches.is_empty());
    }
}
