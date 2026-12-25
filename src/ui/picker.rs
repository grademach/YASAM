//! Game picker: a searchable grid of every owned game.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::{gio, glib, pango};

use super::images::{ImageSlot, Source};
use super::{error_page, loading_page};
use crate::games::{COVER, GameInfo, store_art_url};
use crate::steam::SteamError;

const COVER_W: i32 = 168;
const COVER_H: i32 = 252;

type LoadGames = fn() -> Result<Vec<GameInfo>, SteamError>;

struct GameCard {
    root: gtk::Box,
    placeholder: gtk::Label,
    cover: ImageSlot,
    name: gtk::Label,
    sub: gtk::Label,
}

impl GameCard {
    fn new() -> Self {
        let placeholder = gtk::Label::builder()
            .wrap(true)
            .justify(gtk::Justification::Center)
            .css_classes(["cover-placeholder"])
            .valign(gtk::Align::Center)
            .build();
        let picture = gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).can_shrink(true).build();
        let frame = gtk::Overlay::builder()
            .child(&placeholder)
            .css_classes(["cover"])
            .overflow(gtk::Overflow::Hidden)
            .width_request(COVER_W)
            .height_request(COVER_H)
            .halign(gtk::Align::Center)
            .build();
        frame.add_overlay(&picture);

        let name = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .max_width_chars(18)
            .css_classes(["game-name"])
            .build();
        let sub = gtk::Label::builder().xalign(0.0).css_classes(["game-sub"]).build();
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .width_request(COVER_W)
            .halign(gtk::Align::Center)
            .build();
        text.append(&name);
        text.append(&sub);

        let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
        root.append(&frame);
        root.append(&text);
        GameCard { root, placeholder, cover: ImageSlot::new(&picture, COVER_W * 2, COVER_H * 2), name, sub }
    }

    fn bind(&self, info: &GameInfo) {
        let GameInfo { appid, name, .. } = info;
        self.name.set_label(name);
        self.root.set_tooltip_text(Some(&format!("{name} ({appid})")));
        self.sub.set_label(&format!("{appid}{}", if info.has_achievements { "" } else { " · no achievements" }));
        self.placeholder.set_label(name);
        let local = info.cover.clone().map(Source::File);
        self.cover.set(local.into_iter().chain([Source::Url(store_art_url(*appid, COVER))]).collect());
    }
}

struct Filter {
    only_with_achievements: Cell<bool>,
    only_installed: Cell<bool>,
    query: RefCell<String>,
}

/// One of the on/off settings of a [`Filter`].
type Flag = fn(&Filter) -> &Cell<bool>;

impl Filter {
    fn matches(&self, info: &GameInfo) -> bool {
        let query = self.query.borrow();
        (info.has_achievements || !self.only_with_achievements.get())
            && (info.installed || !self.only_installed.get())
            && (info.name.to_lowercase().contains(&*query) || info.appid.to_string() == *query)
    }
}

pub struct PickerPage {
    pub page: adw::NavigationPage,
    load_games: LoadGames,
    store: gio::ListStore,
    filtered: gtk::FilterListModel,
    stack: gtk::Stack,
    error: adw::StatusPage,
    search: gtk::SearchEntry,
    status_bar: gtk::Label,
}

/// Runs `f` on the game in a list item made by [`PickerPage`].
fn with_info<T>(item: &glib::Object, f: impl FnOnce(&GameInfo) -> T) -> T {
    f(&item.downcast_ref::<glib::BoxedAnyObject>().expect("games are boxed").borrow())
}

impl PickerPage {
    pub fn new(on_open: impl Fn(&GameInfo) + 'static, load_games: LoadGames) -> Rc<Self> {
        let filter = Rc::new(Filter {
            only_with_achievements: Cell::new(true),
            only_installed: Cell::new(false),
            query: RefCell::default(),
        });
        let gtk_filter = gtk::CustomFilter::new({
            let filter = filter.clone();
            move |item| with_info(item, |info| filter.matches(info))
        });
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let filtered = gtk::FilterListModel::new(Some(store.clone()), Some(gtk_filter.clone()));

        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("a grid makes list items");
            let card = GameCard::new();
            item.set_child(Some(&card.root));
            item.connect_item_notify(move |item| {
                if let Some(object) = item.item() {
                    with_info(&object, |info| card.bind(info));
                }
            });
        });
        let grid = gtk::GridView::builder()
            .model(&gtk::NoSelection::new(Some(filtered.clone())))
            .factory(&factory)
            .single_click_activate(true)
            .max_columns(14)
            .min_columns(2)
            .css_classes(["games-grid"])
            .build();

        let search = gtk::SearchEntry::builder()
            .placeholder_text("Search games or AppID")
            .tooltip_text("Search (Ctrl+F)")
            .hexpand(true)
            .build();
        let filters = gio::Menu::new();
        filters.append(Some("Only with achievements"), Some("picker.with-achievements"));
        filters.append(Some("Only installed"), Some("picker.installed"));
        let filter_button = gtk::MenuButton::builder()
            .label("Filter")
            .menu_model(&filters)
            .tooltip_text("Choose which games are listed")
            .build();
        let menu = gio::Menu::new();
        menu.append(Some("Open AppID…"), Some("win.open-appid"));
        menu.append(Some("Reload games"), Some("win.reload"));
        menu.append(Some("About YASAM"), Some("win.about"));
        let menu_button = gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .menu_model(&menu)
            .primary(true)
            .tooltip_text("Main menu")
            .build();
        let header = adw::HeaderBar::builder()
            .title_widget(&adw::Clamp::builder().maximum_size(420).child(&search).build())
            .build();
        header.pack_start(&filter_button);
        header.pack_end(&menu_button);

        let stack = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).build();
        let status_bar = gtk::Label::builder().css_classes(["game-sub"]).margin_top(6).margin_bottom(6).build();
        let view = adw::ToolbarView::builder().content(&stack).build();
        view.add_top_bar(&header);
        view.add_bottom_bar(&status_bar);

        let this = Rc::new_cyclic(|weak: &Weak<Self>| {
            let weak = weak.clone();
            PickerPage {
                page: adw::NavigationPage::builder().title("YASAM").tag("picker").child(&view).build(),
                load_games,
                store,
                filtered,
                stack,
                error: error_page("Steam isn't available", move || {
                    weak.upgrade().iter().for_each(Self::reload);
                }),
                search,
                status_bar,
            }
        });
        let loading = loading_page("Finding your games", "Asking the Steam client what you own");
        let empty = adw::StatusPage::builder()
            .icon_name("edit-find-symbolic")
            .title("No games match")
            .description("Try another search, or change what the Filter menu hides.")
            .build();
        let scroller =
            gtk::ScrolledWindow::builder().child(&grid).hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).build();
        this.stack.add_named(&loading, Some("loading"));
        this.stack.add_named(&this.error, Some("error"));
        this.stack.add_named(&empty, Some("empty"));
        this.stack.add_named(&scroller, Some("grid"));

        let on_open = Rc::new(on_open);
        let open_at = {
            let filtered = this.filtered.clone();
            move |position| {
                if let Some(item) = filtered.item(position) {
                    // Not from inside with_info: opening a page can run any amount of code.
                    let info = with_info(&item, GameInfo::clone);
                    on_open(&info);
                }
            }
        };
        grid.connect_activate({
            let open_at = open_at.clone();
            move |_, position| open_at(position)
        });
        this.search.connect_activate(move |_| open_at(0));
        this.search.connect_search_changed({
            let (filter, gtk_filter) = (filter.clone(), gtk_filter.clone());
            move |entry| {
                filter.query.replace(entry.text().trim().to_lowercase());
                gtk_filter.changed(gtk::FilterChange::Different);
            }
        });
        let actions = gio::SimpleActionGroup::new();
        let toggles: [(_, Flag); 2] =
            [("with-achievements", |f| &f.only_with_achievements), ("installed", |f| &f.only_installed)];
        for (name, flag) in toggles {
            let action = gio::SimpleAction::new_stateful(name, None, &flag(&filter).get().to_variant());
            let (filter, gtk_filter) = (filter.clone(), gtk_filter.clone());
            action.connect_activate(move |action, _| {
                let on = !flag(&filter).get();
                flag(&filter).set(on);
                action.set_state(&on.to_variant());
                gtk_filter.changed(gtk::FilterChange::Different);
            });
            actions.add_action(&action);
        }
        this.page.insert_action_group("picker", Some(&actions));
        let weak = Rc::downgrade(&this);
        this.filtered.connect_items_changed(move |_, _, _, _| {
            weak.upgrade().iter().for_each(|page| page.update_status());
        });
        this.reload();
        this
    }

    pub fn reload(self: &Rc<Self>) {
        self.stack.set_visible_child_name("loading");
        let (this, load_games) = (Rc::downgrade(self), self.load_games);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(load_games).await;
            let Some(this) = this.upgrade() else { return };
            match result {
                Ok(Ok(games)) => this.show(games),
                Ok(Err(e)) => this.fail(&e.to_string()),
                Err(_) => this.fail("Reading Steam's game list crashed."),
            }
        });
    }

    pub fn focus_search(&self) {
        self.search.grab_focus();
    }

    fn show(&self, games: Vec<GameInfo>) {
        let items: Vec<_> = games.into_iter().map(glib::BoxedAnyObject::new).collect();
        self.stack.set_visible_child_name("grid");
        self.store.splice(0, self.store.n_items(), &items);
        self.update_status();
        self.search.grab_focus();
    }

    fn fail(&self, message: &str) {
        self.error.set_description(Some(&glib::markup_escape_text(message)));
        self.stack.set_visible_child_name("error");
    }

    fn update_status(&self) {
        // Searching doesn't bring back the list while there is none to show.
        if matches!(self.stack.visible_child_name().as_deref(), Some("error" | "loading")) {
            return;
        }
        let shown = self.filtered.n_items();
        let games = self.store.iter::<glib::Object>().flatten();
        let with_achievements = games.filter(|item| with_info(item, |info| info.has_achievements)).count();
        self.status_bar.set_label(&format!(
            "{} owned games · {with_achievements} with achievements · {shown} shown",
            self.store.n_items()
        ));
        self.stack.set_visible_child_name(if shown > 0 { "grid" } else { "empty" });
    }
}
