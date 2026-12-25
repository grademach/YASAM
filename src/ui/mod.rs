//! Application and main window.

mod dialogs;
mod game_page;
mod images;
mod picker;
mod worker_proxy;

use std::cell::{OnceCell, RefCell};
use std::process::ExitCode;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use crate::games::{COVER, GameInfo, list_owned_games, local_art};
use crate::steam::{SteamClient, SteamError, steam_root};
use game_page::GamePage;
use picker::PickerPage;

const APP_ID: &str = "io.github.grademach.YASAM";

pub fn run() -> ExitCode {
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_startup(|app| {
        let css = gtk::CssProvider::new();
        css.load_from_string(include_str!("style.css"));
        let display = gdk::Display::default().expect("GTK has a display once started");
        gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        app.set_accels_for_action("win.open-appid", &["<Control>o"]);
        app.set_accels_for_action("win.reload", &["<Control>r"]);
        app.set_accels_for_action("win.find", &["<Control>f"]);
    });
    app.connect_activate(|app| match app.active_window() {
        Some(window) => window.present(),
        None => MainWindow::open(app),
    });
    app.run_with_args::<&str>(&[]).into()
}

fn load_games() -> Result<Vec<GameInfo>, SteamError> {
    let client = SteamClient::connect(0)?;
    Ok(list_owned_games(&client, &steam_root()?))
}

/// Shows short messages at the bottom of the window.
#[derive(Clone)]
struct Toasts(adw::ToastOverlay);

impl Toasts {
    fn show(&self, text: &str) {
        // Titles are markup by default, and these can hold names from games.
        self.0.add_toast(adw::Toast::builder().title(text).use_markup(false).timeout(3).build());
    }
}

/// Kept alive by its window's signal handlers.
struct MainWindow {
    window: adw::ApplicationWindow,
    toasts: Toasts,
    nav: adw::NavigationView,
    picker: OnceCell<Rc<PickerPage>>,
    game: RefCell<Option<Rc<GamePage>>>,
}

impl MainWindow {
    fn open(app: &adw::Application) {
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("YASAM")
            .default_width(1180)
            .default_height(800)
            .width_request(420)
            .height_request(480)
            .build();
        let nav = adw::NavigationView::new();
        let overlay = adw::ToastOverlay::new();
        overlay.set_child(Some(&nav));
        window.set_content(Some(&overlay));

        let this = Rc::new(MainWindow {
            window,
            toasts: Toasts(overlay),
            nav,
            picker: OnceCell::new(),
            game: RefCell::default(),
        });
        let main = this.clone();
        let picker = this.picker.get_or_init(|| PickerPage::new(move |info| main.open_game(info), load_games));
        this.nav.add(&picker.page);

        // Dropping a game page ends its worker.
        let main = this.clone();
        this.nav.connect_popped(move |_, _| drop(main.game.take()));
        let main = this.clone();
        this.window.connect_close_request(move |window| {
            let game = main.game.borrow().clone();
            if let Some(page) = game.filter(|page| page.has_unsaved()) {
                if window.visible_dialog().is_none() {
                    let main = main.clone();
                    // Closing would only close the dialog that is still on its way out.
                    page.discard_then(move |_| {
                        main.game.take();
                        main.window.destroy();
                    });
                }
                return glib::Propagation::Stop;
            }
            main.game.take();
            glib::Propagation::Proceed
        });

        let action = |name: &str, run: fn(&Rc<MainWindow>)| {
            let main = this.clone();
            let action = gio::SimpleAction::new(name, None);
            action.connect_activate(move |_, _| {
                // Keyboard shortcuts still arrive while a dialog is waiting for an answer.
                if main.window.visible_dialog().is_none() {
                    run(&main);
                }
            });
            this.window.add_action(&action);
        };
        action("open-appid", |main| main.ask_appid());
        action("reload", |main| {
            let game = main.game.borrow().clone();
            match game {
                Some(page) => page.reload(),
                None => main.picker.get().into_iter().for_each(PickerPage::reload),
            }
        });
        action("find", |main| match &*main.game.borrow() {
            Some(page) => page.focus_search(),
            None => main.picker.get().into_iter().for_each(|picker| picker.focus_search()),
        });
        action("about", |main| main.about());
        this.window.present();
    }

    fn open_game(self: &Rc<Self>, info: &GameInfo) {
        let Some(current) = self.game.borrow().clone() else {
            let page = GamePage::new(&self.window, self.toasts.clone(), info);
            self.nav.push(&page.page);
            self.game.replace(Some(page));
            return;
        };
        // Only one game is open at a time, so take the place of the current one.
        let (main, info) = (self.clone(), info.clone());
        current.discard_then(move |_| {
            let Some(picker) = main.picker.get() else { return };
            let page = GamePage::new(&main.window, main.toasts.clone(), &info);
            main.nav.replace(&[picker.page.clone(), page.page.clone()]);
            main.game.replace(Some(page));
        });
    }

    fn ask_appid(self: &Rc<Self>) {
        let entry = gtk::Entry::builder()
            .placeholder_text("e.g. 620")
            .input_purpose(gtk::InputPurpose::Digits)
            .activates_default(true)
            .build();
        let dialog = adw::AlertDialog::builder()
            .heading("Open AppID")
            .body("Open any game by its Steam AppID.")
            .extra_child(&entry)
            .build();
        dialog.add_responses(&[("cancel", "Cancel"), ("open", "Open")]);
        dialog.set_response_appearance("open", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("open"));
        dialog.set_focus(Some(&entry));
        let main = self.clone();
        dialog.connect_response(Some("open"), move |_, _| match entry.text().trim().parse() {
            Ok(appid) if appid > 0 => main.open_game(&GameInfo {
                appid,
                name: format!("App {appid}"),
                has_achievements: true,
                installed: false,
                cover: steam_root().ok().and_then(|root| local_art(&root, appid, COVER)),
            }),
            _ => main.toasts.show("Enter a numeric AppID"),
        });
        dialog.present(Some(&self.window));
    }

    fn about(&self) {
        // The app's own icon is only there once it is installed.
        let installed = gtk::IconTheme::for_display(&WidgetExt::display(&self.window)).has_icon(APP_ID);
        adw::AboutDialog::builder()
            .application_name("YASAM")
            .application_icon(if installed { APP_ID } else { "applications-games" })
            .version(env!("CARGO_PKG_VERSION"))
            .developer_name("grademach")
            .license_type(gtk::License::MitX11)
            .comments(
                "Yet Another Steam Achievement Manager, for Linux.\n\
                 Inspired by gibbed's Steam Achievement Manager.",
            )
            .website("https://github.com/grademach/YASAM")
            .build()
            .present(Some(&self.window));
    }
}

/// A page shown when something failed, with a button to try again.
fn error_page(title: &str, retry: impl Fn() + 'static) -> adw::StatusPage {
    let button = gtk::Button::builder()
        .label("Try again")
        .halign(gtk::Align::Center)
        .css_classes(["pill", "suggested-action"])
        .build();
    button.connect_clicked(move |_| retry());
    adw::StatusPage::builder().icon_name("dialog-warning-symbolic").title(title).child(&button).build()
}

fn loading_page(title: &str, description: &str) -> adw::StatusPage {
    let page = adw::StatusPage::builder().title(title).description(description).build();
    page.set_paintable(Some(&adw::SpinnerPaintable::new(Some(&page))));
    page
}

/// "1 change", "2 changes"
fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}
