//! One game's achievements and stats, with staged changes and confirmation.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::{gio, glib, pango};

use super::dialogs::{apply_failed, confirm_changes, confirm_discard, format_time, remove_cheated};
use super::images::{ImageSlot, Source};
use super::worker_proxy::WorkerProxy;
use super::{Toasts, count, error_page, loading_page};
use crate::changes::{PendingChanges, Plan, validate_stat};
use crate::games::{GameInfo, HERO, local_art, store_art_url};
use crate::model::{AchievementState, GameData, SortBy, StatState};
use crate::steam::steam_root;
use crate::worker::Command;

const ICON: i32 = 56;
const HERO_SIZE: (i32, i32) = (1920, 620);
const HERO_HEIGHT: i32 = 200;
/// Up to this width the filter bar takes two lines.
const NARROW: f64 = 680.0;

fn label(classes: &[&str]) -> gtk::Label {
    gtk::Label::builder().xalign(0.0).css_classes(classes).build()
}

/// Runs `f` on the achievement in a list item made by [`GamePage`].
fn with_state<T>(item: &glib::Object, f: impl FnOnce(&AchievementState) -> T) -> T {
    f(&item.downcast_ref::<glib::BoxedAnyObject>().expect("achievements are boxed").borrow())
}

struct AchievementRow {
    page: Weak<GamePage>,
    state: RefCell<Option<AchievementState>>,
    /// Set while the switch is moved by code rather than by the user.
    refreshing: Cell<bool>,
    root: gtk::Box,
    icon: ImageSlot,
    name: gtk::Label,
    tags: adw::WrapBox,
    description: gtk::Label,
    meta: gtk::Label,
    percent_box: gtk::Box,
    percent: gtk::Label,
    percent_bar: gtk::ProgressBar,
    switch: gtk::Switch,
    more: gtk::MenuButton,
}

impl AchievementRow {
    fn new(page: Weak<GamePage>) -> Rc<Self> {
        let picture = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Cover)
            .css_classes(["ach-icon"])
            .overflow(gtk::Overflow::Hidden)
            .valign(gtk::Align::Center)
            .width_request(ICON)
            .height_request(ICON)
            .build();

        let name = label(&["ach-name"]);
        name.set_ellipsize(pango::EllipsizeMode::End);
        let tags = adw::WrapBox::builder().child_spacing(6).line_spacing(3).valign(gtk::Align::Center).build();
        let top = adw::WrapBox::builder().child_spacing(8).line_spacing(3).build();
        top.append(&name);
        top.append(&tags);
        let description = label(&["ach-desc"]);
        description.set_wrap(true);
        description.set_wrap_mode(pango::WrapMode::WordChar);
        let meta = label(&["ach-meta"]);
        meta.set_wrap(true);
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(3)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();
        text.append(&top);
        text.append(&description);
        text.append(&meta);

        let percent = label(&["pct-label"]);
        percent.set_xalign(1.0);
        let percent_bar = gtk::ProgressBar::builder().css_classes(["pct"]).build();
        let percent_box =
            gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).valign(gtk::Align::Center).build();
        percent_box.append(&percent);
        percent_box.append(&percent_bar);

        let switch = gtk::Switch::builder().valign(gtk::Align::Center).build();
        let more = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .valign(gtk::Align::Center)
            .css_classes(["flat", "circular"])
            .tooltip_text("More")
            .build();

        let root = gtk::Box::builder().spacing(14).css_classes(["ach-card"]).build();
        root.append(&picture);
        root.append(&text);
        root.append(&percent_box);
        root.append(&switch);
        root.append(&more);

        let row = Rc::new(AchievementRow {
            page,
            state: RefCell::default(),
            refreshing: Cell::new(false),
            root,
            icon: ImageSlot::new(&picture, ICON * 2, ICON * 2),
            name,
            tags,
            description,
            meta,
            percent_box,
            percent,
            percent_bar,
            switch,
            more,
        });
        let weak = Rc::downgrade(&row);
        row.switch.connect_active_notify(move |switch| {
            if let Some(row) = weak.upgrade() {
                row.toggled(switch.is_active());
            }
        });
        row
    }

    fn bind(&self, state: &AchievementState) {
        self.name.set_label(&state.name);
        let hidden = if state.hidden { "Hidden achievement" } else { "" };
        let description = if state.description.is_empty() { hidden } else { &state.description };
        self.description.set_label(description);
        self.description.set_visible(!description.is_empty());

        self.percent_box.set_visible(state.global_percent.is_some());
        if let Some(percent) = state.global_percent {
            self.percent.set_label(&format!("{percent:.1}%"));
            self.percent.set_tooltip_text(Some(&format!("{percent:.1}% of players have this")));
            self.percent_bar.set_fraction((percent / 100.0).min(1.0));
            self.percent.set_css_classes(if percent < 10.0 { &["pct-label", "rare"] } else { &["pct-label"] });
        }

        let menu = gio::Menu::new();
        for (text, action) in
            [("Remove cheated (same unlock time)…", "page.uncheat"), ("Copy API name", "page.copy-id")]
        {
            let item = gio::MenuItem::new(Some(text), None);
            item.set_action_and_target_value(Some(action), Some(&state.id.to_variant()));
            menu.append_item(&item);
        }
        self.more.set_menu_model(Some(&menu));
        self.state.replace(Some(state.clone()));
        self.refresh();
    }

    /// Shows whether a change is staged for this achievement.
    fn refresh(&self) {
        let state = self.state.borrow();
        let (Some(page), Some(s)) = (self.page.upgrade(), &*state) else { return };
        let target = page.pending.borrow().target_achieved(s);
        let changed = target != s.achieved;

        self.refreshing.set(true);
        self.switch.set_active(target);
        self.refreshing.set(false);
        self.switch.set_sensitive(!s.protected);
        self.switch.set_tooltip_text(s.protected.then_some("Protected: this game only lets its servers change it"));

        while let Some(tag) = self.tags.first_child() {
            self.tags.remove(&tag);
        }
        let change = if target { "Will unlock" } else { "Will lock" };
        for (text, classes, show) in [
            ("Hidden", &["tag"][..], s.hidden),
            ("Protected", &["tag", "warning"], s.protected),
            (change, &["tag", "accent"], changed),
        ] {
            if show {
                self.tags.append(&gtk::Label::builder().label(text).css_classes(classes).build());
            }
        }
        self.root.set_css_classes(if changed { &["ach-card", "pending"] } else { &["ach-card"] });
        self.meta.set_label(&match (s.achieved, s.unlock_time) {
            (false, _) => "Locked".to_owned(),
            (true, 0) => "Unlocked".to_owned(),
            (true, time) => format!("Unlocked {}", format_time(time)),
        });
        let url = if target || s.icon_gray_url.is_empty() { &s.icon_url } else { &s.icon_gray_url };
        self.icon.set(if url.is_empty() { vec![] } else { vec![Source::Url(url.clone())] });
    }

    fn toggled(&self, active: bool) {
        if self.refreshing.get() {
            return;
        }
        // Staging refreshes this row, so let go of the state first.
        let id = self.state.borrow().as_ref().map(|s| s.id.clone());
        if let (Some(page), Some(id)) = (self.page.upgrade(), id) {
            page.stage(&Plan::from([(id, active)]));
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    All,
    Locked,
    Unlocked,
}

const MODES: [(Mode, &str, &str); 3] =
    [(Mode::All, "all", "All"), (Mode::Locked, "locked", "Locked"), (Mode::Unlocked, "unlocked", "Unlocked")];

const SORTS: [(SortBy, &str, &str); 5] = [
    (SortBy::Game, "game", "Game order"),
    (SortBy::Rarest, "rarest", "Rarest first"),
    (SortBy::MostCommon, "common", "Most common first"),
    (SortBy::Unlocked, "unlocked", "Recently unlocked"),
    (SortBy::Name, "name", "Name"),
];

struct Filter {
    mode: Cell<Mode>,
    query: RefCell<String>,
}

impl Filter {
    fn matches(&self, a: &AchievementState) -> bool {
        let query = self.query.borrow();
        let in_mode = match self.mode.get() {
            Mode::All => true,
            Mode::Locked => !a.achieved,
            Mode::Unlocked => a.achieved,
        };
        in_mode && [&a.name, &a.description, &a.id].iter().any(|text| text.to_lowercase().contains(&*query))
    }
}

/// Whether an achievement should end up unlocked.
type Target = fn(&PendingChanges, &AchievementState) -> bool;

/// Label, action and effect of what can be done to every achievement in the list.
const BULK: [(&str, &str, Target); 3] = [
    ("Unlock", "unlock-shown", |_, _| true),
    ("Lock", "lock-shown", |_, _| false),
    ("Invert", "invert-shown", |pending, a| !pending.target_achieved(a)),
];

struct Hero {
    root: gtk::Overlay,
    title: gtk::Label,
    subtitle: gtk::Label,
    bar: gtk::ProgressBar,
}

impl Hero {
    fn new(info: &GameInfo) -> Self {
        let picture = gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).can_shrink(true).build();
        // As an overlay the picture doesn't count for the height, which would grow with the window.
        let space = gtk::Box::builder().height_request(HERO_HEIGHT).build();
        let root = gtk::Overlay::builder().child(&space).css_classes(["hero"]).overflow(gtk::Overflow::Hidden).build();
        root.add_overlay(&picture);
        root.add_overlay(&gtk::Box::builder().css_classes(["hero-shade"]).build());

        let title = label(&["hero-title"]);
        title.set_label(&info.name);
        title.set_ellipsize(pango::EllipsizeMode::End);
        let subtitle = label(&["hero-sub"]);
        let bar = gtk::ProgressBar::builder().halign(gtk::Align::Start).width_request(360).build();
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .valign(gtk::Align::End)
            .margin_start(28)
            .margin_end(28)
            .margin_bottom(22)
            .build();
        text.append(&title);
        text.append(&subtitle);
        text.append(&bar);
        root.add_overlay(&text);

        let local = steam_root().ok().and_then(|root| local_art(&root, info.appid, HERO)).map(Source::File);
        let sources = local.into_iter().chain([Source::Url(store_art_url(info.appid, HERO))]);
        ImageSlot::new(&picture, HERO_SIZE.0, HERO_SIZE.1).set(sources.collect());
        Hero { root, title, subtitle, bar }
    }

    fn update(&self, game: &GameData) {
        let (done, total) = (game.unlocked_count(), game.achievements.len());
        self.title.set_label(&game.name);
        self.subtitle.set_label(&match (100 * done).checked_div(total) {
            Some(percent) => format!("{done} of {total} unlocked  ·  {percent}%"),
            None => "No achievements".to_owned(),
        });
        self.bar.set_fraction(if total == 0 { 0.0 } else { done as f64 / total as f64 });
    }
}

struct StatRow {
    row: adw::EntryRow,
    /// Shows the current value while another one is staged.
    was: gtk::Label,
}

struct Stats {
    page: adw::PreferencesPage,
    tab: adw::ViewStackPage,
    group: RefCell<Option<adw::PreferencesGroup>>,
    rows: RefCell<HashMap<String, StatRow>>,
    /// What is wrong with the values that can't be staged, by stat id.
    errors: RefCell<BTreeMap<String, String>>,
}

/// Lives as long as the main window keeps it; signal handlers only hold weak references.
pub struct GamePage {
    pub page: adw::NavigationPage,
    actions: gio::SimpleActionGroup,
    window: adw::ApplicationWindow,
    toasts: Toasts,
    appid: u32,
    worker: RefCell<Option<WorkerProxy>>,
    game: RefCell<Option<GameData>>,
    pending: RefCell<PendingChanges>,
    /// Set while waiting for the worker.
    busy: Cell<bool>,

    store: gio::ListStore,
    filtered: gtk::FilterListModel,
    rows: RefCell<Vec<Weak<AchievementRow>>>,

    toolbar: adw::ToolbarView,
    stack: gtk::Stack,
    error: adw::StatusPage,
    hero: Hero,
    tabs: adw::ViewStack,
    search: gtk::SearchEntry,
    list_stack: gtk::Stack,
    no_match: adw::StatusPage,
    stats: Stats,
    /// Takes the place of the header's own back button, which goes away with `can-pop`.
    back: gtk::Button,
    pending_label: gtk::Label,
    apply: gtk::Button,
}

impl GamePage {
    pub fn new(window: &adw::ApplicationWindow, toasts: Toasts, info: &GameInfo) -> Rc<Self> {
        let page = Rc::new_cyclic(|weak| Self::build(weak, window, toasts, info));
        page.load();
        page
    }

    // layout -------------------------------------------------------------------------------

    fn build(weak: &Weak<Self>, window: &adw::ApplicationWindow, toasts: Toasts, info: &GameInfo) -> Self {
        let filter = Rc::new(Filter { mode: Cell::new(Mode::All), query: RefCell::default() });
        let gtk_filter = gtk::CustomFilter::new({
            let filter = filter.clone();
            move |item| with_state(item, |a| filter.matches(a))
        });
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let filtered = gtk::FilterListModel::new(Some(store.clone()), Some(gtk_filter.clone()));

        // achievements tab
        let no_match =
            adw::StatusPage::builder().icon_name("edit-find-symbolic").title("No achievements match").build();
        let list_stack = gtk::Stack::new();
        let (list, sort) = achievement_list(weak, &filtered);
        list_stack.add_named(&list, Some("list"));
        list_stack.add_named(&no_match, Some("empty"));
        filtered.connect_items_changed({
            let list_stack = list_stack.clone();
            move |model, _, _, _| show_list_or_empty(&list_stack, model)
        });
        let achievements = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let (filter_bar, search) = filter_bar(weak, filter, gtk_filter);
        let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            NARROW,
            adw::LengthUnit::Sp,
        ));
        narrow.add_setter(&filter_bar, "orientation", Some(&gtk::Orientation::Vertical.to_value()));
        narrow.add_setter(&achievements, "css-classes", Some(&["narrow"].to_value()));
        achievements.append(&adw::Clamp::builder().maximum_size(1000).child(&filter_bar).build());
        achievements.append(&list_stack);

        let tabs = adw::ViewStack::builder().vexpand(true).build();
        tabs.add_titled_with_icon(&achievements, Some("achievements"), "Achievements", "starred-symbolic");
        let stats_page = adw::PreferencesPage::new();
        let stats = Stats {
            tab: tabs.add_titled_with_icon(&stats_page, Some("stats"), "Stats", "view-list-bullet-symbolic"),
            page: stats_page,
            group: RefCell::default(),
            rows: RefCell::default(),
            errors: RefCell::default(),
        };

        let hero = Hero::new(info);
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&hero.root);
        content.append(&tabs);
        let error = error_page("Couldn't load this game", {
            let weak = weak.clone();
            move || weak.upgrade().iter().for_each(|page| page.load())
        });
        let stack = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).build();
        stack.add_named(&loading_page("Loading achievements", "Talking to Steam as this game"), Some("loading"));
        stack.add_named(&error, Some("error"));
        stack.add_named(&content, Some("content"));

        let reload = gtk::Button::builder()
            .icon_name("view-refresh-symbolic")
            .action_name("win.reload")
            .tooltip_text("Reload from Steam")
            .build();
        let switcher = adw::ViewSwitcher::builder().stack(&tabs).policy(adw::ViewSwitcherPolicy::Wide).build();
        narrow.add_setter(&switcher, "policy", Some(&adw::ViewSwitcherPolicy::Narrow.to_value()));
        let header = adw::HeaderBar::builder().title_widget(&switcher).build();
        header.pack_end(&reload);
        let back = gtk::Button::builder()
            .icon_name("go-previous-symbolic")
            .action_name("page.leave")
            .tooltip_text("Back")
            .visible(false)
            .build();
        header.pack_start(&back);

        let pending_label = gtk::Label::builder().css_classes(["heading"]).ellipsize(pango::EllipsizeMode::End).build();
        let apply = gtk::Button::builder().label("Apply…").css_classes(["pill", "suggested-action"]).build();
        apply.connect_clicked(on_click(weak, |page| page.confirm()));
        let toolbar = adw::ToolbarView::builder().content(&stack).reveal_bottom_bars(false).build();
        toolbar.add_top_bar(&header);
        toolbar.add_bottom_bar(&pending_bar(weak, &pending_label, &apply));

        let bin = adw::BreakpointBin::builder().child(&toolbar).width_request(360).height_request(400).build();
        bin.add_breakpoint(narrow);
        let page =
            adw::NavigationPage::builder().title(&info.name).tag(format!("game-{}", info.appid)).child(&bin).build();
        let actions = actions(weak);
        actions.add_action(&sort);
        page.insert_action_group("page", Some(&actions));
        let shortcuts = gtk::ShortcutController::new();
        for keys in ["Escape", "<Alt>Left"] {
            let trigger = gtk::ShortcutTrigger::parse_string(keys);
            shortcuts.add_shortcut(gtk::Shortcut::new(trigger, Some(gtk::NamedAction::new("page.leave"))));
        }
        page.add_controller(shortcuts);

        GamePage {
            page,
            actions,
            window: window.clone(),
            toasts,
            appid: info.appid,
            worker: RefCell::default(),
            game: RefCell::default(),
            pending: RefCell::default(),
            busy: Cell::new(false),
            store,
            filtered,
            rows: RefCell::default(),
            toolbar,
            stack,
            error,
            hero,
            tabs,
            search,
            list_stack,
            no_match,
            stats,
            back,
            pending_label,
            apply,
        }
    }

    // data ---------------------------------------------------------------------------------

    /// Sends a command to this game's worker, starting one if needed, and handles the reply here.
    fn call(self: &Rc<Self>, command: Command, on_reply: impl FnOnce(&Rc<Self>, Result<GameData, String>) + 'static) {
        let mut worker = self.worker.borrow_mut();
        if !worker.as_ref().is_some_and(WorkerProxy::alive) {
            *worker = match WorkerProxy::spawn(self.appid) {
                Ok(worker) => Some(worker),
                Err(e) => {
                    drop(worker);
                    return on_reply(self, Err(format!("Could not start a worker: {e}")));
                }
            };
        }
        let Some(reply) = worker.as_ref().map(|w| w.call(command)) else { return };
        self.busy.set(true);
        let page = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let reply = reply.await;
            if let Some(page) = page.upgrade() {
                page.busy.set(false);
                on_reply(&page, reply);
            }
        });
    }

    /// Staged changes, and typed values that can't be staged as they are.
    fn unsaved_count(&self) -> usize {
        self.pending.borrow().count() + self.stats.errors.borrow().len()
    }

    /// Whether leaving now would lose staged changes. Ones being written are not lost.
    pub fn has_unsaved(&self) -> bool {
        !self.busy.get() && self.unsaved_count() > 0
    }

    /// Runs `f`, which loses staged changes, after asking if there are any.
    pub fn discard_then(self: &Rc<Self>, f: impl Fn(&Rc<Self>) + 'static) {
        if !self.has_unsaved() {
            return f(self);
        }
        let page = Rc::downgrade(self);
        confirm_discard(&self.window, self.unsaved_count(), move || {
            if let Some(page) = page.upgrade() {
                page.revert();
                f(&page);
            }
        });
    }

    pub fn reload(self: &Rc<Self>) {
        if !self.busy.get() {
            self.discard_then(|page| page.load());
        }
    }

    fn load(self: &Rc<Self>) {
        self.stack.set_visible_child_name("loading");
        self.toolbar.set_reveal_bottom_bars(false);
        self.call(Command::Load, |page, reply| match reply {
            Ok(game) => {
                page.set_game(game);
                page.stack.set_visible_child_name("content");
            }
            Err(e) => {
                page.error.set_description(Some(&glib::markup_escape_text(&e)));
                page.stack.set_visible_child_name("error");
            }
        });
    }

    fn set_game(self: &Rc<Self>, game: GameData) {
        self.pending.borrow_mut().clear();
        self.stats.errors.borrow_mut().clear();
        self.page.set_title(&game.name);
        self.hero.update(&game);
        if game.achievements.is_empty() {
            self.no_match.set_title("This game has no achievements");
            self.no_match.set_description(
                (!game.has_schema).then_some("Steam has no achievement data for it, or it never shipped any."),
            );
        }
        let items: Vec<_> = game.achievements.iter().cloned().map(glib::BoxedAnyObject::new).collect();
        self.store.splice(0, self.store.n_items(), &items);
        show_list_or_empty(&self.list_stack, &self.filtered);
        self.rebuild_stats(&game.stats);
        self.game.replace(Some(game));
        self.pending_changed();
    }

    fn rebuild_stats(self: &Rc<Self>, stats: &[StatState]) {
        let group =
            adw::PreferencesGroup::builder().title("Stats").description("Nothing is written until you apply.").build();
        let mut rows = HashMap::new();
        for s in stats {
            let row = adw::EntryRow::builder()
                .use_markup(false)
                .title(stat_title(s))
                .text(s.value.to_string())
                .sensitive(!s.protected)
                .build();
            let (page, stat) = (Rc::downgrade(self), s.clone());
            row.connect_changed(move |row| {
                if let Some(page) = page.upgrade() {
                    page.stage_stat(&stat, &row.text());
                }
            });
            let was = gtk::Label::builder()
                .label(format!("was {}", s.value))
                .css_classes(["tag", "accent"])
                .valign(gtk::Align::Center)
                .visible(false)
                .build();
            row.add_suffix(&was);
            group.add(&row);
            rows.insert(s.id.clone(), StatRow { row, was });
        }
        self.stats.page.add(&group);
        if let Some(old) = self.stats.group.replace(Some(group)) {
            self.stats.page.remove(&old);
        }
        self.stats.rows.replace(rows);
        self.stats.tab.set_visible(!stats.is_empty());
    }

    pub fn focus_search(&self) {
        self.tabs.set_visible_child_name("achievements");
        self.search.grab_focus();
    }

    // staging ------------------------------------------------------------------------------

    fn stage(&self, plan: &Plan) {
        if let Some(game) = &*self.game.borrow() {
            self.pending.borrow_mut().update(plan, game);
        }
        self.pending_changed();
    }

    /// Stages a change for every achievement in the list, as filtered.
    fn stage_shown(&self, target: Target) {
        let plan = {
            let pending = self.pending.borrow();
            let shown = self.filtered.iter::<glib::Object>().flatten();
            shown.map(|item| with_state(&item, |a| (a.id.clone(), target(&pending, a)))).collect()
        };
        self.stage(&plan);
    }

    /// The bulk actions, with how many achievements each one would change right now.
    fn bulk_menu(&self) -> gio::Menu {
        let pending = self.pending.borrow();
        let changes = |target: Target| {
            let shown = self.filtered.iter::<glib::Object>().flatten();
            let changes = |a: &AchievementState| !a.protected && target(&pending, a) != pending.target_achieved(a);
            shown.filter(|item| with_state(item, changes)).count()
        };
        let staging = gio::Menu::new();
        for (label, action, target) in BULK {
            let n = changes(target);
            staging.append(Some(&format!("{label} {n} shown")), Some(&format!("page.{action}")));
            if let Some(action) = self.actions.lookup_action(action).and_downcast::<gio::SimpleAction>() {
                action.set_enabled(n > 0);
            }
        }
        let other = gio::Menu::new();
        other.append(Some("Remove cheated achievements…"), Some("page.uncheat-any"));
        let menu = gio::Menu::new();
        menu.append_section(None, &staging);
        menu.append_section(None, &other);
        menu
    }

    /// Stages what was typed for a stat, or notes why that isn't possible.
    fn stage_stat(&self, stat: &StatState, text: &str) {
        self.pending.borrow_mut().unset_stat(&stat.id);
        self.stats.errors.borrow_mut().remove(&stat.id);
        // The current value is always fine, even one that couldn't be typed, like NaN.
        if text.trim() != stat.value.to_string() {
            match validate_stat(stat, text) {
                Ok(value) => self.pending.borrow_mut().set_stat(stat, value),
                Err(e) => drop(self.stats.errors.borrow_mut().insert(stat.id.clone(), e)),
            }
        }
        self.pending_changed();
    }

    fn revert(&self) {
        self.pending.borrow_mut().clear();
        self.stats.errors.borrow_mut().clear();
        if let Some(game) = &*self.game.borrow() {
            let rows = self.stats.rows.borrow();
            for s in &game.stats {
                if let Some(StatRow { row, .. }) = rows.get(&s.id) {
                    row.set_text(&s.value.to_string());
                }
            }
        }
        self.pending_changed();
    }

    fn pending_changed(&self) {
        self.rows.borrow_mut().retain(|row| row.strong_count() > 0);
        for row in self.rows.borrow().iter().filter_map(Weak::upgrade) {
            row.refresh();
        }
        let (pending, errors) = (self.pending.borrow(), self.stats.errors.borrow());
        for (id, StatRow { row, was }) in &*self.stats.rows.borrow() {
            let error = errors.get(id);
            if error.is_some() {
                row.add_css_class("error");
            } else {
                row.remove_css_class("error");
            }
            row.set_tooltip_text(error.map(String::as_str));
            was.set_visible(error.is_some() || pending.stats.contains_key(id));
        }
        let text = errors.values().next().cloned();
        self.pending_label.set_label(&text.unwrap_or_else(|| count(pending.count(), "pending change")));
        self.apply.set_sensitive(errors.is_empty());
        let n = pending.count() + errors.len();
        self.toolbar.set_reveal_bottom_bars(n > 0);
        self.page.set_can_pop(n == 0);
        self.back.set_visible(n > 0);
    }

    fn confirm(self: &Rc<Self>) {
        let (game, pending) = (self.game.borrow(), self.pending.borrow());
        let Some(game) = &*game else { return };
        if pending.count() == 0 || !self.stats.errors.borrow().is_empty() {
            return;
        }
        let page = Rc::downgrade(self);
        confirm_changes(&self.window, &pending.summary(game), move || {
            page.upgrade().iter().for_each(|page| page.apply());
        });
    }

    fn apply(self: &Rc<Self>) {
        let (n, command) = {
            let pending = self.pending.borrow();
            let (achievements, stats) = (pending.achievements.clone(), pending.stats.clone());
            (pending.count(), Command::Apply { achievements, stats })
        };
        self.toolbar.set_sensitive(false);
        self.call(command, move |page, reply| {
            page.toolbar.set_sensitive(true);
            match reply {
                Ok(game) => {
                    page.set_game(game);
                    page.toasts.show(&format!("Stored {} on Steam", count(n, "change")));
                }
                Err(e) => {
                    let weak = Rc::downgrade(page);
                    apply_failed(&page.window, &format!("{}.", e.trim_end_matches('.')), move || {
                        if let Some(page) = weak.upgrade() {
                            page.revert();
                            page.load();
                        }
                    });
                }
            }
        });
    }

    fn open_uncheat(self: &Rc<Self>, anchor_id: Option<&str>) {
        if let Some(game) = &*self.game.borrow() {
            let page = Rc::downgrade(self);
            remove_cheated(&self.window, game, anchor_id, move |plan| {
                page.upgrade().iter().for_each(|page| page.stage(plan));
            });
        }
    }
}

fn show_list_or_empty(stack: &gtk::Stack, model: &gtk::FilterListModel) {
    stack.set_visible_child_name(if model.n_items() > 0 { "list" } else { "empty" });
}

fn stat_title(s: &StatState) -> String {
    let mut notes = Vec::new();
    if s.min.is_some() || s.max.is_some() {
        let limit = |n: Option<_>| n.map_or("any".to_owned(), |n: crate::model::Number| n.to_string());
        notes.push(format!("{} to {}", limit(s.min), limit(s.max)));
    }
    if s.increment_only {
        notes.push("only increases".to_owned());
    }
    if s.protected {
        notes.push("protected".to_owned());
    }
    if notes.is_empty() { s.name.clone() } else { format!("{}  ·  {}", s.name, notes.join(", ")) }
}

/// A click handler that runs `f` on the page while it exists.
fn on_click(page: &Weak<GamePage>, f: impl Fn(&Rc<GamePage>) + 'static) -> impl Fn(&gtk::Button) + 'static {
    let page = page.clone();
    move |_| page.upgrade().iter().for_each(&f)
}

/// The list, and the action that sorts it.
fn achievement_list(page: &Weak<GamePage>, model: &gtk::FilterListModel) -> (gtk::ScrolledWindow, gio::SimpleAction) {
    let sort_by = Rc::new(Cell::new(SortBy::Game));
    let sorter = gtk::CustomSorter::new({
        let sort_by = sort_by.clone();
        move |a, b| with_state(a, |a| with_state(b, |b| sort_by.get().compare(a, b))).into()
    });
    let sorted = gtk::SortListModel::new(Some(model.clone()), Some(sorter.clone()));
    let factory = gtk::SignalListItemFactory::new();
    let page = page.clone();
    factory.connect_setup(move |_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().expect("a list makes list items");
        let row = AchievementRow::new(page.clone());
        if let Some(page) = page.upgrade() {
            page.rows.borrow_mut().push(Rc::downgrade(&row));
        }
        item.set_child(Some(&row.root));
        item.set_activatable(false);
        item.connect_item_notify(move |item| {
            if let Some(object) = item.item() {
                with_state(&object, |state| row.bind(state));
            }
        });
    });
    let list = gtk::ListView::builder()
        .model(&gtk::NoSelection::new(Some(sorted.clone())))
        .factory(&factory)
        .css_classes(["ach-list"])
        .build();
    let clamp = adw::ClampScrollable::builder().maximum_size(1000).child(&list).margin_start(16).margin_end(16).build();
    let scroller =
        gtk::ScrolledWindow::builder().child(&clamp).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build();

    let action = gio::SimpleAction::new_stateful("sort", Some(glib::VariantTy::STRING), &SORTS[0].1.to_variant());
    action.connect_activate(move |action, wanted| {
        let sort = SORTS.iter().find(|(_, name, _)| wanted.and_then(|w| w.str()) == Some(*name));
        let Some((by, name, _)) = sort else { return };
        action.set_state(&name.to_variant());
        sort_by.set(*by);
        sorter.changed(gtk::SorterChange::Different);
        if sorted.n_items() > 0 {
            list.scroll_to(0, gtk::ListScrollFlags::NONE, None);
        }
    });
    (scroller, action)
}

/// The bar above the list, and its search entry.
fn filter_bar(
    page: &Weak<GamePage>,
    filter: Rc<Filter>,
    gtk_filter: gtk::CustomFilter,
) -> (gtk::Box, gtk::SearchEntry) {
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Search achievements")
        .tooltip_text("Search (Ctrl+F)")
        .hexpand(true)
        .build();
    search.connect_search_changed({
        let (filter, gtk_filter) = (filter.clone(), gtk_filter.clone());
        move |entry| {
            filter.query.replace(entry.text().trim().to_lowercase());
            gtk_filter.changed(gtk::FilterChange::Different);
        }
    });

    let modes = adw::ToggleGroup::builder().css_classes(["round"]).build();
    for (_, name, label) in MODES {
        modes.add(adw::Toggle::builder().name(name).label(label).build());
    }
    modes.set_active_name(Some("all"));
    modes.connect_active_name_notify(move |modes| {
        let active = modes.active_name();
        let mode = MODES.iter().find(|(_, name, _)| active.as_deref() == Some(*name));
        filter.mode.set(mode.map_or(Mode::All, |(mode, ..)| *mode));
        gtk_filter.changed(gtk::FilterChange::Different);
    });

    let menu = gio::Menu::new();
    for (_, name, label) in SORTS {
        let item = gio::MenuItem::new(Some(label), None);
        item.set_action_and_target_value(Some("page.sort"), Some(&name.to_variant()));
        menu.append_item(&item);
    }
    let sort = gtk::MenuButton::builder()
        .icon_name("view-sort-descending-symbolic")
        .menu_model(&menu)
        .tooltip_text("Sort")
        .build();

    let bulk = gtk::MenuButton::builder()
        .label("Bulk actions")
        .tooltip_text("Change every achievement in the list at once")
        .build();
    let page = page.clone();
    bulk.set_create_popup_func(move |button| {
        if let Some(page) = page.upgrade() {
            button.set_menu_model(Some(&page.bulk_menu()));
        }
    });

    let buttons = gtk::Box::builder().spacing(10).build();
    modes.set_hexpand(true);
    buttons.append(&modes);
    buttons.append(&sort);
    buttons.append(&bulk);
    let bar = gtk::Box::builder().spacing(10).margin_top(14).margin_bottom(10).margin_start(16).margin_end(16).build();
    bar.append(&search);
    bar.append(&buttons);
    (bar, search)
}

fn pending_bar(page: &Weak<GamePage>, label: &gtk::Label, apply: &gtk::Button) -> gtk::ActionBar {
    let revert = gtk::Button::builder().label("Revert").css_classes(["pill"]).build();
    revert.connect_clicked(on_click(page, |page| page.revert()));
    let bar = gtk::ActionBar::new();
    bar.pack_start(label);
    bar.pack_end(apply);
    bar.pack_end(&revert);
    bar
}

fn actions(page: &Weak<GamePage>) -> gio::SimpleActionGroup {
    let group = gio::SimpleActionGroup::new();
    let add = |name: &str, takes_id: bool, run: fn(&Rc<GamePage>, &str)| {
        let action = gio::SimpleAction::new(name, takes_id.then_some(glib::VariantTy::STRING));
        let page = page.clone();
        action.connect_activate(move |_, id| {
            if let Some(page) = page.upgrade() {
                run(&page, id.and_then(|id| id.str()).unwrap_or_default());
            }
        });
        group.add_action(&action);
    };
    add("uncheat", true, |page, id| page.open_uncheat(Some(id)));
    add("uncheat-any", false, |page, _| page.open_uncheat(None));
    for (_, name, target) in BULK {
        let action = gio::SimpleAction::new(name, None);
        let page = page.clone();
        action.connect_activate(move |_, _| page.upgrade().iter().for_each(|page| page.stage_shown(target)));
        group.add_action(&action);
    }
    add("leave", false, |page, _| {
        page.discard_then(|page| {
            let _ = page.page.activate_action("navigation.pop", None);
        });
    });
    add("copy-id", true, |page, id| {
        page.window.clipboard().set_text(id);
        page.toasts.show("API name copied");
    });
    group
}
