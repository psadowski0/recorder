//! The window: one recorder, one job, keyboard first, following the desktop's
//! theme and language live.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gdk, glib, pango};

use crate::audio;
use crate::i18n::Translator;
use crate::library;
use crate::theme::{self, Theme};

pub const APP_ID: &str = "org.omarchy.Recorder";
const APP_NAME: &str = "recorder";

pub fn run() -> glib::ExitCode {
    glib::set_prgname(Some(APP_NAME));
    let look_keys = std::env::var("RECORDER_LOOK_KEYS").is_ok();
    let mut builder = gtk::Application::builder().application_id(APP_ID);
    if look_keys {
        // A screenshot run must open its own window even if the app is open.
        builder = builder.flags(gtk::gio::ApplicationFlags::NON_UNIQUE);
    }
    let application = builder.build();
    let existing: Rc<RefCell<Option<Rc<App>>>> = Rc::new(RefCell::new(None));
    application.connect_activate(move |application| {
        if let Some(app) = existing.borrow().as_ref() {
            app.window.present();
            return;
        }
        let app = build_window(application);
        *existing.borrow_mut() = Some(app);
    });
    application.run()
}

#[derive(Clone, Copy, PartialEq)]
enum StatusKind {
    Success,
    Error,
}

struct App {
    window: gtk::ApplicationWindow,
    css: gtk::CssProvider,
    theme: RefCell<Theme>,
    radius: Cell<u32>,
    base_size: Cell<u32>,
    translator: RefCell<Translator>,

    title: gtk::Label,
    timer: gtk::Label,
    state_label: gtk::Label,
    state_dot: gtk::Box,
    level: gtk::DrawingArea,
    level_shown: Cell<f32>,

    record_button: gtk::Button,
    record_icon: gtk::Image,
    pause_button: gtk::Button,
    pause_icon: gtk::Image,
    device_dropdown: gtk::DropDown,
    device_names: RefCell<Vec<String>>,
    device_empty: gtk::Label,
    input_label: gtk::Label,

    recordings_title: gtk::Label,
    count_label: gtk::Label,
    list: gtk::ListBox,
    empty: gtk::Box,
    empty_title: gtk::Label,
    empty_hint: gtk::Label,

    now_bar: gtk::Box,
    now_label: gtk::Label,
    now_progress: gtk::ProgressBar,

    status: gtk::Label,
    status_generation: Cell<u64>,

    recording: RefCell<Option<audio::RecordingSession>>,
    player: RefCell<audio::Player>,
    playing: RefCell<Option<PathBuf>>,
    selected: RefCell<Option<PathBuf>>,
    recordings: RefCell<Vec<library::Recording>>,
    tick_running: Cell<bool>,

    shortcuts: gtk::Box,
    shortcuts_list: gtk::Box,
    shortcuts_title: gtk::Label,
    confirm: gtk::Box,
    confirm_title: gtk::Label,
    confirm_detail: gtk::Label,
    confirm_yes: gtk::Button,
    confirm_no: gtk::Button,
    confirm_action: RefCell<Option<Box<dyn FnOnce()>>>,

    help_button: gtk::Button,
    folder_button: gtk::Button,
    close_button: gtk::Button,
}

fn build_window(application: &gtk::Application) -> Rc<App> {
    let theme = theme::colors_path()
        .map(|path| Theme::load(&path))
        .unwrap_or_default();
    let radius = theme::hypr_rounding();
    let base_size = theme::omarchy_base_size();
    let translator = Translator::load(theme::omarchy_language());

    let window = gtk::ApplicationWindow::builder()
        .application(application)
        .title("Recorder")
        .default_width(780)
        .default_height(660)
        .build();
    window.set_decorated(false);
    window.add_css_class("recorder");
    window.set_size_request(480, 420);

    let css = gtk::CssProvider::new();
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }

    // ---- header
    let title = gtk::Label::new(Some("Recorder"));
    title.add_css_class("app-title");
    title.set_xalign(0.0);
    let help_button = icon_button("help-about-symbolic");
    let folder_button = icon_button("folder-open-symbolic");
    let close_button = icon_button("window-close-symbolic");
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    header.add_css_class("header");
    header.append(&title);
    header.append(&spacer());
    header.append(&help_button);
    header.append(&folder_button);
    header.append(&close_button);
    let handle = gtk::WindowHandle::builder().child(&header).build();

    // ---- recording status
    let timer = gtk::Label::new(Some("0:00.0"));
    timer.add_css_class("timer");
    let state_dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    state_dot.add_css_class("dot");
    state_dot.set_size_request(8, 8);
    let state_label = gtk::Label::new(Some("Ready"));
    state_label.add_css_class("state");
    let state_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    state_row.set_halign(gtk::Align::Center);
    state_row.append(&state_dot);
    state_row.append(&state_label);
    let timer_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    timer_box.set_halign(gtk::Align::Center);
    timer_box.set_margin_top(18);
    timer_box.append(&timer);
    timer_box.append(&state_row);

    let level = gtk::DrawingArea::new();
    level.set_content_height(18);
    level.set_hexpand(true);
    level.set_margin_top(14);
    level.set_margin_start(6);
    level.set_margin_end(6);

    // ---- transport
    let record_icon = gtk::Image::from_icon_name("media-record-symbolic");
    record_icon.set_pixel_size(30);
    let record_button = gtk::Button::builder().child(&record_icon).build();
    record_button.add_css_class("record");
    record_button.set_valign(gtk::Align::Center);
    let pause_icon = gtk::Image::from_icon_name("media-playback-pause-symbolic");
    pause_icon.set_pixel_size(18);
    let pause_button = gtk::Button::builder().child(&pause_icon).build();
    pause_button.add_css_class("pause");
    pause_button.set_valign(gtk::Align::Center);
    pause_button.set_visible(false);
    let left_slot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    left_slot.set_size_request(52, 52);
    let right_slot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    right_slot.set_size_request(52, 52);
    right_slot.append(&pause_button);
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    controls.set_halign(gtk::Align::Center);
    controls.set_margin_top(18);
    controls.append(&left_slot);
    controls.append(&record_button);
    controls.append(&right_slot);

    // ---- input device
    // The system default comes first and is preselected: cpal's default
    // device is not always among the enumerated ones, and picking the first
    // entry blindly can land on a null device.
    let mut device_names = audio::input_device_names();
    if let Some(default) = audio::default_input_name() {
        device_names.retain(|name| name != &default);
        device_names.insert(0, default);
    }
    let name_refs: Vec<&str> = device_names.iter().map(String::as_str).collect();
    let device_dropdown = if name_refs.is_empty() {
        gtk::DropDown::from_strings(&[""])
    } else {
        gtk::DropDown::from_strings(&name_refs)
    };
    device_dropdown.set_selected(0);
    if device_names.is_empty() {
        device_dropdown.set_sensitive(false);
    }
    device_dropdown.set_size_request(320, -1);
    let input_label = gtk::Label::new(Some("Input"));
    input_label.add_css_class("muted");
    let device_empty = gtk::Label::new(Some("No microphone found"));
    device_empty.add_css_class("muted");
    device_empty.add_css_class("small");
    device_empty.set_visible(device_names.is_empty());
    device_dropdown.set_visible(!device_names.is_empty());
    let device_row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    device_row.set_halign(gtk::Align::Center);
    device_row.set_margin_top(16);
    device_row.append(&input_label);
    device_row.append(&device_dropdown);
    device_row.append(&device_empty);

    // ---- library
    let recordings_title = gtk::Label::new(Some("Recordings"));
    recordings_title.add_css_class("section-title");
    recordings_title.set_xalign(0.0);
    let count_label = gtk::Label::new(Some("0"));
    count_label.add_css_class("count");
    let library_header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    library_header.set_margin_top(18);
    library_header.set_margin_bottom(8);
    library_header.set_margin_start(4);
    library_header.append(&recordings_title);
    library_header.append(&count_label);

    let list = gtk::ListBox::new();
    list.add_css_class("recordings");
    list.set_selection_mode(gtk::SelectionMode::Single);
    list.set_activate_on_single_click(false);
    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&list)
        .build();
    scrolled.add_css_class("recordings-scroll");

    let empty_title = gtk::Label::new(Some("No recordings yet"));
    empty_title.add_css_class("empty-title");
    let empty_hint = gtk::Label::new(Some("Press Space to record your first one."));
    empty_hint.add_css_class("muted");
    empty_hint.add_css_class("small");
    let empty_icon = gtk::Image::from_icon_name("media-record-symbolic");
    empty_icon.set_pixel_size(30);
    empty_icon.add_css_class("muted");
    let empty = gtk::Box::new(gtk::Orientation::Vertical, 6);
    empty.set_valign(gtk::Align::Center);
    empty.set_halign(gtk::Align::Center);
    empty.append(&empty_icon);
    empty.append(&empty_title);
    empty.append(&empty_hint);
    let list_overlay = gtk::Overlay::new();
    list_overlay.set_vexpand(true);
    list_overlay.set_child(Some(&scrolled));
    list_overlay.add_overlay(&empty);

    let now_label = gtk::Label::new(None);
    now_label.add_css_class("now-title");
    now_label.set_xalign(0.0);
    now_label.set_hexpand(true);
    now_label.set_ellipsize(pango::EllipsizeMode::End);
    let now_progress = gtk::ProgressBar::new();
    now_progress.set_valign(gtk::Align::Center);
    now_progress.set_size_request(180, -1);
    let now_bar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    now_bar.add_css_class("now-bar");
    now_bar.set_margin_top(8);
    now_bar.set_visible(false);
    now_bar.append(&now_label);
    now_bar.append(&now_progress);

    let status = gtk::Label::new(None);
    status.add_css_class("status");
    status.set_xalign(0.0);
    status.set_ellipsize(pango::EllipsizeMode::End);
    status.set_margin_top(6);
    status.set_margin_start(4);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.set_margin_start(22);
    content.set_margin_end(22);
    content.append(&timer_box);
    content.append(&level);
    content.append(&controls);
    content.append(&device_row);
    let separator = gtk::Separator::new(gtk::Orientation::Horizontal);
    separator.set_margin_top(20);
    content.append(&separator);
    content.append(&library_header);
    content.append(&list_overlay);
    content.append(&now_bar);
    content.append(&status);

    // ---- sheets
    let shortcuts_title = gtk::Label::new(Some("Keyboard shortcuts"));
    shortcuts_title.add_css_class("sheet-title");
    shortcuts_title.set_xalign(0.0);
    let shortcuts_list = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let shortcuts_close = gtk::Button::with_label("Close");
    shortcuts_close.add_css_class("text");
    shortcuts_close.set_halign(gtk::Align::End);
    let shortcuts_panel = gtk::Box::new(gtk::Orientation::Vertical, 14);
    shortcuts_panel.add_css_class("sheet");
    shortcuts_panel.set_halign(gtk::Align::Center);
    shortcuts_panel.set_valign(gtk::Align::Center);
    shortcuts_panel.set_size_request(430, -1);
    shortcuts_panel.append(&shortcuts_title);
    shortcuts_panel.append(&shortcuts_list);
    shortcuts_panel.append(&shortcuts_close);
    let shortcuts = scrim(&shortcuts_panel);
    shortcuts.set_visible(false);

    let confirm_title = gtk::Label::new(None);
    confirm_title.add_css_class("sheet-title");
    confirm_title.set_xalign(0.0);
    let confirm_detail = gtk::Label::new(None);
    confirm_detail.add_css_class("muted");
    confirm_detail.set_xalign(0.0);
    confirm_detail.set_wrap(true);
    let confirm_no = gtk::Button::with_label("Cancel");
    confirm_no.add_css_class("text");
    let confirm_yes = gtk::Button::with_label("Delete");
    confirm_yes.add_css_class("danger");
    let confirm_buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    confirm_buttons.set_halign(gtk::Align::End);
    confirm_buttons.append(&confirm_no);
    confirm_buttons.append(&confirm_yes);
    let confirm_panel = gtk::Box::new(gtk::Orientation::Vertical, 12);
    confirm_panel.add_css_class("sheet");
    confirm_panel.set_halign(gtk::Align::Center);
    confirm_panel.set_valign(gtk::Align::Center);
    confirm_panel.set_size_request(420, -1);
    confirm_panel.append(&confirm_title);
    confirm_panel.append(&confirm_detail);
    confirm_panel.append(&confirm_buttons);
    let confirm = scrim(&confirm_panel);
    confirm.set_visible(false);

    let overlay = gtk::Overlay::new();
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.append(&handle);
    root.append(&content);
    overlay.set_child(Some(&root));
    overlay.add_overlay(&shortcuts);
    overlay.add_overlay(&confirm);
    window.set_child(Some(&overlay));

    let app = Rc::new(App {
        window,
        css,
        theme: RefCell::new(theme),
        radius: Cell::new(radius),
        base_size: Cell::new(base_size),
        translator: RefCell::new(translator),
        title,
        timer,
        state_label,
        state_dot,
        level,
        level_shown: Cell::new(0.0),
        record_button,
        record_icon,
        pause_button,
        pause_icon,
        device_dropdown,
        device_names: RefCell::new(device_names),
        device_empty,
        input_label,
        recordings_title,
        count_label,
        list,
        empty,
        empty_title,
        empty_hint,
        now_bar,
        now_label,
        now_progress,
        status,
        status_generation: Cell::new(0),
        recording: RefCell::new(None),
        player: RefCell::new(audio::Player::new()),
        playing: RefCell::new(None),
        selected: RefCell::new(None),
        recordings: RefCell::new(Vec::new()),
        tick_running: Cell::new(false),
        shortcuts,
        shortcuts_list,
        shortcuts_title,
        confirm,
        confirm_title,
        confirm_detail,
        confirm_yes,
        confirm_no,
        confirm_action: RefCell::new(None),
        help_button,
        folder_button,
        close_button,
    });

    wire(&app);
    handle_signals(&app);
    apply_theme(&app);
    retranslate(&app);
    refresh_library(&app);
    app.window.present();

    if let Ok(keys) = std::env::var("RECORDER_LOOK_KEYS") {
        let weak = Rc::downgrade(&app);
        glib::timeout_add_local_once(Duration::from_millis(700), move || {
            if let Some(app) = weak.upgrade() {
                apply_keys(&app, &keys);
            }
        });
    }

    watch_desktop(&app);
    app
}

fn scrim(panel: &gtk::Box) -> gtk::Box {
    let scrim = gtk::Box::new(gtk::Orientation::Vertical, 0);
    scrim.add_css_class("scrim");
    scrim.set_hexpand(true);
    scrim.set_vexpand(true);
    scrim.append(panel);
    scrim
}

fn icon_button(icon: &str) -> gtk::Button {
    let button = gtk::Button::from_icon_name(icon);
    button.add_css_class("flat-icon");
    button.set_valign(gtk::Align::Center);
    button
}

fn spacer() -> gtk::Box {
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    spacer
}

// ------------------------------------------------------------- wiring

fn wire(app: &Rc<App>) {
    {
        let weak = Rc::downgrade(app);
        app.record_button
            .connect_clicked(move |_| {
                if let Some(app) = weak.upgrade() {
                    toggle_record(&app);
                }
            });
    }
    {
        let weak = Rc::downgrade(app);
        app.pause_button.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                toggle_pause(&app);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        app.help_button.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                show_shortcuts(&app);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        app.folder_button.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                open_folder(&app);
            }
        });
    }
    {
        let window = app.window.clone();
        app.close_button.connect_clicked(move |_| window.close());
    }
    {
        let weak = Rc::downgrade(app);
        app.list.connect_row_selected(move |_, row| {
            let Some(app) = weak.upgrade() else { return };
            let Some(row) = row else { return };
            let index = row.index();
            let recordings = app.recordings.borrow();
            if let Some(recording) = recordings.get(index.max(0) as usize) {
                app.selected.replace(Some(recording.path.clone()));
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        app.list.connect_row_activated(move |_, row| {
            let Some(app) = weak.upgrade() else { return };
            let index = row.index().max(0) as usize;
            let path = app
                .recordings
                .borrow()
                .get(index)
                .map(|recording| recording.path.clone());
            if let Some(path) = path {
                toggle_play(&app, &path);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        app.confirm_no.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                hide_sheets(&app);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        app.confirm_yes.connect_clicked(move |_| {
            let Some(app) = weak.upgrade() else { return };
            let action = app.confirm_action.borrow_mut().take();
            if let Some(action) = action {
                action();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        app.window.connect_close_request(move |_| {
            if let Some(app) = weak.upgrade() {
                if app.recording.borrow().is_some() {
                    stop_recording(&app);
                }
                app.player.borrow_mut().stop();
            }
            glib::Propagation::Proceed
        });
    }

    app.level.set_draw_func({
        let weak = Rc::downgrade(app);
        move |_, cr, width, height| {
            if let Some(app) = weak.upgrade() {
                draw_level(
                    cr,
                    width as f64,
                    height as f64,
                    app.level_shown.get(),
                    &app.theme.borrow(),
                );
            }
        }
    });

    add_shortcuts(app);
}

fn add_shortcuts(app: &Rc<App>) {
    let controller = gtk::ShortcutController::new();
    controller.set_scope(gtk::ShortcutScope::Global);
    type Action = fn(&Rc<App>);
    let bindings: &[(&str, Action)] = &[
        ("space", toggle_record),
        ("p", toggle_pause),
        ("Return", play_selected),
        ("Delete", delete_selected),
        ("o", open_folder),
        ("question", show_shortcuts),
        ("F1", show_shortcuts),
        ("Escape", escape),
        ("q", quit),
        ("<Control>q", quit),
    ];
    for (keys, action) in bindings {
        let Some(trigger) = gtk::ShortcutTrigger::parse_string(keys) else {
            eprintln!("could not parse shortcut {keys}");
            continue;
        };
        let weak = Rc::downgrade(app);
        let action = *action;
        let callback = gtk::CallbackAction::new(move |_, _| {
            if let Some(app) = weak.upgrade() {
                action(&app);
            }
            glib::Propagation::Stop
        });
        controller.add_shortcut(gtk::Shortcut::new(Some(trigger), Some(callback)));
    }
    app.window.add_controller(controller);
}

// ------------------------------------------------------------- recording

fn toggle_record(app: &Rc<App>) {
    if app.recording.borrow().is_some() {
        stop_recording(app);
    } else {
        start_recording(app);
    }
}

fn start_recording(app: &Rc<App>) {
    let dir = match library::ensure_recordings_dir() {
        Ok(dir) => dir,
        Err(error) => {
            set_status(app, &error.to_string(), StatusKind::Error);
            return;
        }
    };
    let stem = library::new_recording_stem(chrono::Local::now());
    let path = library::unique_path(&dir, &stem);
    let device = selected_device(app);

    match audio::start_recording(device.as_deref(), path) {
        Ok(session) => {
            app.recording.replace(Some(session));
            app.timer.set_text("0:00.0");
            app.level_shown.set(0.0);
            app.pause_button.set_visible(true);
            app.pause_icon
                .set_icon_name(Some("media-playback-pause-symbolic"));
            app.record_icon
                .set_icon_name(Some("media-playback-stop-symbolic"));
            app.record_button.add_css_class("recording");
            update_state(app);
            ensure_tick(app);
        }
        Err(error) => {
            set_status(
                app,
                &app.translator
                    .borrow()
                    .t1("status.record_failed", &error.to_string()),
                StatusKind::Error,
            );
        }
    }
}

fn stop_recording(app: &Rc<App>) {
    let Some(session) = app.recording.take() else {
        return;
    };
    let dropped = session.dropped_samples();
    match session.finish() {
        Ok(path) => {
            if dropped > 0 {
                set_status(
                    app,
                    &app.translator.borrow().t("status.dropped"),
                    StatusKind::Error,
                );
            } else {
                set_status(
                    app,
                    &app.translator
                        .borrow()
                        .t1("status.saved", &library::human_name(&path)),
                    StatusKind::Success,
                );
            }
        }
        Err(error) => set_status(app, &error.to_string(), StatusKind::Error),
    }
    reset_record_ui(app);
    refresh_library(app);
}

fn reset_record_ui(app: &Rc<App>) {
    app.record_icon.set_icon_name(Some("media-record-symbolic"));
    app.record_button.remove_css_class("recording");
    app.pause_button.set_visible(false);
    app.timer.set_text("0:00.0");
    app.level_shown.set(0.0);
    app.level.queue_draw();
    update_state(app);
}

fn toggle_pause(app: &Rc<App>) {
    let paused = {
        let session = app.recording.borrow();
        let Some(session) = session.as_ref() else { return };
        let paused = !session.paused();
        session.set_paused(paused);
        paused
    };
    app.pause_icon.set_icon_name(Some(if paused {
        "media-playback-start-symbolic"
    } else {
        "media-playback-pause-symbolic"
    }));
    update_state(app);
}

fn update_state(app: &Rc<App>) {
    let translator = app.translator.borrow();
    let (key, class) = match app.recording.borrow().as_ref() {
        Some(session) if session.paused() => ("state.paused", "paused"),
        Some(_) => ("state.recording", "recording"),
        None => ("state.ready", ""),
    };
    app.state_label.set_text(&translator.t(key));
    for name in ["recording", "paused"] {
        app.state_label.remove_css_class(name);
        app.state_dot.remove_css_class(name);
    }
    if !class.is_empty() {
        app.state_label.add_css_class(class);
        app.state_dot.add_css_class(class);
    }
    app.record_button.set_tooltip_text(Some(&translator.t(
        if app.recording.borrow().is_some() {
            "action.stop"
        } else {
            "action.record"
        },
    )));
}

fn selected_device(app: &Rc<App>) -> Option<String> {
    let names = app.device_names.borrow();
    if names.is_empty() {
        return None;
    }
    names.get(app.device_dropdown.selected() as usize).cloned()
}

// ------------------------------------------------------------- playback

fn toggle_play(app: &Rc<App>, path: &Path) {
    if app.playing.borrow().as_deref() == Some(path) {
        stop_playback(app);
        return;
    }
    let result = app.player.borrow_mut().play(path);
    match result {
        Ok(()) => {
            app.playing.replace(Some(path.to_path_buf()));
            app.now_bar.set_visible(true);
            app.now_progress.set_fraction(0.0);
            let label = format!(
                "{} · {}",
                app.translator.borrow().t("now.playing"),
                library::human_name(path)
            );
            app.now_label.set_text(&label);
            ensure_tick(app);
            refresh_library(app);
        }
        Err(_) => set_status(
            app,
            &app.translator
                .borrow()
                .t1("status.play_failed", &library::human_name(path)),
            StatusKind::Error,
        ),
    }
}

fn stop_playback(app: &Rc<App>) {
    app.player.borrow_mut().stop();
    app.playing.take();
    app.now_bar.set_visible(false);
    refresh_library(app);
}

fn play_selected(app: &Rc<App>) {
    let path = app
        .selected
        .borrow()
        .clone()
        .or_else(|| app.recordings.borrow().first().map(|recording| recording.path.clone()));
    if let Some(path) = path {
        toggle_play(app, &path);
    }
}

fn delete_selected(app: &Rc<App>) {
    if let Some(path) = app.selected.borrow().clone() {
        confirm_delete(app, path);
    }
}

// ------------------------------------------------------------- sheets

fn show_shortcuts(app: &Rc<App>) {
    show_sheet(app, &app.shortcuts);
}

fn escape(app: &Rc<App>) {
    hide_sheets(app);
}

fn show_sheet(app: &Rc<App>, sheet: &gtk::Box) {
    app.shortcuts.set_visible(false);
    app.confirm.set_visible(false);
    sheet.set_visible(true);
}

fn hide_sheets(app: &Rc<App>) {
    app.shortcuts.set_visible(false);
    app.confirm.set_visible(false);
}

fn confirm_delete(app: &Rc<App>, path: PathBuf) {
    let name = library::human_name(&path);
    {
        let translator = app.translator.borrow();
        app.confirm_title.set_text(&translator.t("delete.title"));
        app.confirm_detail
            .set_text(&translator.t1("delete.detail", &name));
        app.confirm_yes.set_label(&translator.t("action.delete"));
        app.confirm_no.set_label(&translator.t("action.cancel"));
    }
    let weak = Rc::downgrade(app);
    app.confirm_action.replace(Some(Box::new(move || {
        let Some(app) = weak.upgrade() else { return };
        let name = library::human_name(&path);
        let status = match std::fs::remove_file(&path) {
            Ok(()) => (
                app.translator.borrow().t1("status.deleted", &name),
                StatusKind::Success,
            ),
            Err(_) => (
                app.translator.borrow().t1("status.delete_failed", &name),
                StatusKind::Error,
            ),
        };
        if app.selected.borrow().as_deref() == Some(path.as_path()) {
            app.selected.take();
        }
        hide_sheets(&app);
        set_status(&app, &status.0, status.1);
        refresh_library(&app);
    })));
    show_sheet(app, &app.confirm);
}

// ------------------------------------------------------------- library

fn refresh_library(app: &Rc<App>) {
    let recordings = library::scan(&library::recordings_dir());
    let count = recordings.len();

    while let Some(child) = app.list.first_child() {
        app.list.remove(&child);
    }
    for recording in &recordings {
        app.list.append(&build_row(app, recording));
    }
    app.recordings.replace(recordings);
    app.count_label.set_text(&count.to_string());
    app.empty.set_visible(count == 0);

    let selected = app.selected.borrow().clone();
    if let Some(path) = selected {
        let index = app
            .recordings
            .borrow()
            .iter()
            .position(|recording| recording.path == path);
        match index {
            Some(index) => {
                if let Some(row) = app.list.row_at_index(index as i32) {
                    app.list.select_row(Some(&row));
                }
            }
            None => {
                app.selected.take();
            }
        }
    }
}

fn build_row(app: &Rc<App>, recording: &library::Recording) -> gtk::ListBoxRow {
    let is_playing = app.playing.borrow().as_deref() == Some(recording.path.as_path());
    let row = gtk::ListBoxRow::new();
    let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 10);

    let play = gtk::Button::from_icon_name(if is_playing {
        "media-playback-stop-symbolic"
    } else {
        "media-playback-start-symbolic"
    });
    play.add_css_class("row-play");
    play.set_valign(gtk::Align::Center);

    let name = gtk::Label::new(Some(&recording.name));
    name.set_xalign(0.0);
    name.set_ellipsize(pango::EllipsizeMode::End);
    name.add_css_class("row-name");
    let meta = gtk::Label::new(Some(&row_meta(app, recording)));
    meta.set_xalign(0.0);
    meta.set_ellipsize(pango::EllipsizeMode::End);
    meta.add_css_class("muted");
    meta.add_css_class("small");
    let text = gtk::Box::new(gtk::Orientation::Vertical, 1);
    text.set_hexpand(true);
    text.set_valign(gtk::Align::Center);
    text.append(&name);
    text.append(&meta);

    let delete = gtk::Button::from_icon_name("user-trash-symbolic");
    delete.add_css_class("row-delete");
    delete.set_valign(gtk::Align::Center);
    delete.set_tooltip_text(Some(&app.translator.borrow().t("action.delete")));

    hbox.append(&play);
    hbox.append(&text);
    hbox.append(&delete);
    row.set_child(Some(&hbox));

    {
        let path = recording.path.clone();
        let weak = Rc::downgrade(app);
        play.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                toggle_play(&app, &path);
            }
        });
    }
    {
        let path = recording.path.clone();
        let weak = Rc::downgrade(app);
        delete.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                confirm_delete(&app, path.clone());
            }
        });
    }
    row
}

fn row_meta(app: &Rc<App>, recording: &library::Recording) -> String {
    let translator = app.translator.borrow();
    let duration = recording
        .duration
        .map(library::format_duration)
        .unwrap_or_else(|| translator.t("unknown_duration"));
    let date = library::format_date(
        recording.modified,
        &translator.t("time.today"),
        &translator.t("time.yesterday"),
    );
    format!("{duration} · {date} · {}", library::format_size(recording.size))
}

fn open_folder(app: &Rc<App>) {
    let dir = match library::ensure_recordings_dir() {
        Ok(dir) => dir,
        Err(error) => {
            set_status(app, &error.to_string(), StatusKind::Error);
            return;
        }
    };
    if let Err(error) = std::process::Command::new("xdg-open").arg(&dir).spawn() {
        set_status(app, &error.to_string(), StatusKind::Error);
    }
}

// ------------------------------------------------------------- status

fn set_status(app: &Rc<App>, message: &str, kind: StatusKind) {
    let generation = app.status_generation.get() + 1;
    app.status_generation.set(generation);
    app.status.set_text(message);
    app.status.remove_css_class("error");
    app.status.remove_css_class("success");
    match kind {
        StatusKind::Success => app.status.add_css_class("success"),
        StatusKind::Error => app.status.add_css_class("error"),
    }
    let weak = Rc::downgrade(app);
    glib::timeout_add_seconds_local_once(5, move || {
        if let Some(app) = weak.upgrade()
            && app.status_generation.get() == generation
        {
            app.status.set_text("");
        }
    });
}

// ------------------------------------------------------------- ticking

fn ensure_tick(app: &Rc<App>) {
    if app.tick_running.replace(true) {
        return;
    }
    let weak = Rc::downgrade(app);
    glib::timeout_add_local(Duration::from_millis(33), move || {
        let Some(app) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        tick(&app);
        let busy = app.recording.borrow().is_some() || app.player.borrow().is_active();
        if busy {
            glib::ControlFlow::Continue
        } else {
            app.tick_running.set(false);
            glib::ControlFlow::Break
        }
    });
}

fn tick(app: &Rc<App>) {
    if let Some(session) = app.recording.borrow().as_ref() {
        app.timer.set_text(&library::format_elapsed(session.elapsed_secs()));
        let instant = session.level();
        let shown = instant.max(app.level_shown.get() * 0.86);
        app.level_shown.set(shown);
    } else {
        let shown = app.level_shown.get() * 0.80;
        app.level_shown.set(if shown < 0.01 { 0.0 } else { shown });
    }
    app.level.queue_draw();

    let (progress, finished) = {
        let player = app.player.borrow();
        (player.progress(), player.is_finished())
    };
    if app.playing.borrow().is_some() {
        app.now_progress.set_fraction(progress);
    }
    if finished {
        stop_playback(app);
    }
}

fn draw_level(cr: &gtk::cairo::Context, width: f64, height: f64, level: f32, theme: &Theme) {
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    let segments = 40u32;
    let gap = 3.0;
    let segment_width = (width - gap * (segments - 1) as f64) / segments as f64;
    let lit = (level.clamp(0.0, 1.0) * segments as f32).ceil() as u32;
    let off = theme.colors_off();
    for index in 0..segments {
        let x = index as f64 * (segment_width + gap);
        let color = if index < lit {
            let position = index as f32 / segments as f32;
            if position > 0.92 {
                theme.red()
            } else {
                theme.accent()
            }
        } else {
            off.clone()
        };
        let (r, g, b) = theme::parse_hex(&color).unwrap_or((255, 255, 255));
        cr.set_source_rgb(r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
        rounded_rect(cr, x, 3.0, segment_width.max(1.0), height - 6.0, 2.0);
        let _ = cr.fill();
    }
}

fn rounded_rect(cr: &gtk::cairo::Context, x: f64, y: f64, width: f64, height: f64, radius: f64) {
    use std::f64::consts::{FRAC_PI_2, PI};
    let radius = radius.min(width / 2.0).min(height / 2.0);
    cr.new_sub_path();
    cr.arc(x + width - radius, y + radius, radius, -FRAC_PI_2, 0.0);
    cr.arc(x + width - radius, y + height - radius, radius, 0.0, FRAC_PI_2);
    cr.arc(x + radius, y + height - radius, radius, FRAC_PI_2, PI);
    cr.arc(x + radius, y + radius, radius, PI, PI + FRAC_PI_2);
    cr.close_path();
}

// ------------------------------------------------------------- theme and language

fn apply_theme(app: &Rc<App>) {
    let theme = app.theme.borrow();
    let radius = app.radius.get();
    let css = format!(
        "{}{}",
        theme.variables(radius, app.base_size.get()),
        APP_CSS.replace("%R%", &radius.to_string())
    );
    app.css.load_from_string(&css);
    app.level.queue_draw();
}

fn watch_desktop(app: &Rc<App>) {
    let (sender, receiver) = async_channel::unbounded::<theme::DesktopEvent>();
    theme::watch_desktop(sender);
    let weak = Rc::downgrade(app);
    glib::MainContext::default().spawn_local(async move {
        while receiver.recv().await.is_ok() {
            if let Some(app) = weak.upgrade() {
                reload_desktop(&app);
            }
        }
    });

    let (sender, receiver) = async_channel::unbounded::<u32>();
    theme::watch_hyprland_rounding(sender);
    let weak = Rc::downgrade(app);
    glib::MainContext::default().spawn_local(async move {
        while let Ok(radius) = receiver.recv().await {
            if let Some(app) = weak.upgrade() {
                app.radius.set(radius);
                apply_theme(&app);
            }
        }
    });
}

fn reload_desktop(app: &Rc<App>) {
    if let Some(path) = theme::colors_path() {
        app.theme.replace(Theme::load(&path));
    }
    app.radius.set(theme::hypr_rounding());
    app.base_size.set(theme::omarchy_base_size());
    app.translator
        .replace(Translator::load(theme::omarchy_language()));
    apply_theme(app);
    retranslate(app);
}

fn retranslate(app: &Rc<App>) {
    {
        let translator = app.translator.borrow();
        app.window.set_title(Some(&translator.t("app.title")));
        app.title.set_text(&translator.t("app.title"));
        app.recordings_title.set_text(&translator.t("recordings.title"));
        app.input_label.set_text(&translator.t("input.label"));
        app.device_empty.set_text(&translator.t("input.none"));
        app.empty_title.set_text(&translator.t("recordings.empty"));
        app.empty_hint.set_text(&translator.t("recordings.empty_hint"));
        app.help_button
            .set_tooltip_text(Some(&translator.t("tooltip.help")));
        app.folder_button
            .set_tooltip_text(Some(&translator.t("tooltip.folder")));
        app.close_button
            .set_tooltip_text(Some(&translator.t("tooltip.close")));
        app.shortcuts_title.set_text(&translator.t("shortcuts.title"));
        app.confirm_no.set_label(&translator.t("action.cancel"));
    }
    rebuild_shortcuts(app);
    update_state(app);
    refresh_library(app);
}

fn rebuild_shortcuts(app: &Rc<App>) {
    while let Some(child) = app.shortcuts_list.first_child() {
        app.shortcuts_list.remove(&child);
    }
    let translator = app.translator.borrow();
    let rows: &[(&str, &str)] = &[
        ("Space", "shortcuts.record"),
        ("P", "shortcuts.pause"),
        ("Enter", "shortcuts.play"),
        ("Delete", "shortcuts.delete"),
        ("O", "shortcuts.folder"),
        ("?", "shortcuts.help"),
        ("Esc", "shortcuts.close"),
        ("Q", "shortcuts.quit"),
    ];
    for (key, description) in rows {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        let key_label = gtk::Label::new(Some(key));
        key_label.add_css_class("key");
        key_label.set_width_chars(6);
        key_label.set_xalign(0.0);
        let text = gtk::Label::new(Some(&translator.t(description)));
        text.set_xalign(0.0);
        text.set_hexpand(true);
        text.set_wrap(true);
        row.append(&key_label);
        row.append(&text);
        app.shortcuts_list.append(&row);
    }
}

fn quit(app: &Rc<App>) {
    app.window.close();
}

/// A terminated app must still finalize an in-progress recording: SIGTERM
/// and SIGINT close the window, which stops the stream and writes the WAV,
/// instead of leaving a `.part` file behind.
fn handle_signals(app: &Rc<App>) {
    use signal_hook::consts::{SIGINT, SIGTERM};
    let (sender, receiver) = async_channel::unbounded::<()>();
    std::thread::spawn(move || {
        let Ok(mut signals) = signal_hook::iterator::Signals::new([SIGTERM, SIGINT]) else {
            return;
        };
        for _ in signals.forever() {
            let _ = sender.send_blocking(());
        }
    });
    let weak = Rc::downgrade(app);
    glib::MainContext::default().spawn_local(async move {
        while receiver.recv().await.is_ok() {
            if let Some(app) = weak.upgrade() {
                app.window.close();
            }
        }
    });
}

// ------------------------------------------------------------- look mode

/// `RECORDER_LOOK_KEYS` drives the window the way a person would, so
/// `omarchy agent look app` can screenshot each state. It is a development
/// aid, not part of the app's normal use.
fn apply_keys(app: &Rc<App>, keys: &str) {
    for key in keys.split_whitespace() {
        match key.to_lowercase().as_str() {
            "space" => toggle_record(app),
            "p" => toggle_pause(app),
            "return" | "enter" => play_selected(app),
            "delete" => delete_selected(app),
            "down" => move_selection(app, 1),
            "up" => move_selection(app, -1),
            "question" | "?" | "f1" => show_shortcuts(app),
            "escape" => hide_sheets(app),
            "q" => {
                quit(app);
                return;
            }
            other => eprintln!("look: ignoring key {other}"),
        }
    }
}

fn move_selection(app: &Rc<App>, delta: i32) {
    let count = app.recordings.borrow().len() as i32;
    if count == 0 {
        return;
    }
    let current = app
        .selected
        .borrow()
        .as_ref()
        .and_then(|path| {
            app.recordings
                .borrow()
                .iter()
                .position(|recording| &recording.path == path)
        })
        .map(|index| index as i32)
        .unwrap_or(-1);
    let next = (current + delta).clamp(0, count - 1);
    if let Some(row) = app.list.row_at_index(next) {
        app.list.select_row(Some(&row));
    }
}

// ------------------------------------------------------------- style

const APP_CSS: &str = r#"
window.recorder { background-color: @bg; color: @fg; }

box.header { padding: 10px 14px; }
label.app-title { font-weight: 800; letter-spacing: 0.4px; }

label.timer { font-size: 3.4em; font-weight: 200; letter-spacing: 1px; font-feature-settings: "tnum"; }
label.state { font-size: 0.72em; font-weight: 700; letter-spacing: 2px; color: @muted; }
label.state.recording { color: @red; }
label.state.paused { color: @accent; }
box.dot { min-width: 8px; min-height: 8px; border-radius: 99px; background-color: @muted; }
box.dot.recording { background-color: @red; }
box.dot.paused { background-color: @accent; }

button { background: transparent; border: none; box-shadow: none; color: @fg; border-radius: %R%; padding: 6px; }
button:hover { background-color: alpha(@fg, 0.08); }
button:active { background-color: alpha(@fg, 0.14); }
button.flat-icon { min-width: 30px; min-height: 30px; color: @muted; padding: 4px; }
button.flat-icon:hover { color: @fg; }
button.record { min-width: 84px; min-height: 84px; border-radius: 999px; background-color: @accent; color: @accent_fg; }
button.record:hover { background-color: alpha(@accent, 0.85); }
button.record:active { background-color: alpha(@accent, 0.72); }
button.record.recording { background-color: @red; color: @red_fg; }
button.pause { min-width: 52px; min-height: 52px; border-radius: 999px; background-color: alpha(@fg, 0.08); }
button.pause:hover { background-color: alpha(@fg, 0.14); }

dropdown { background-color: alpha(@fg, 0.06); border-radius: %R%; }
dropdown > button { padding: 5px 12px; }

separator { background-color: alpha(@fg, 0.10); min-height: 1px; }

label.muted { color: @muted; }
label.small { font-size: 0.86em; }
label.section-title { font-weight: 700; }
label.count { color: @muted; font-size: 0.86em; }
label.empty-title { font-weight: 600; }
label.row-name { font-weight: 500; }

scrolledwindow.recordings-scroll { background: transparent; }
scrolledwindow.recordings-scroll undershoot, scrolledwindow.recordings-scroll overshoot { background: transparent; }
list.recordings { background: transparent; }
list.recordings > row { padding: 8px 10px; border-radius: %R%; margin: 2px 0; }
list.recordings > row:hover { background-color: alpha(@fg, 0.05); }
list.recordings > row:selected { background-color: @selection; }

button.row-play { min-width: 34px; min-height: 34px; border-radius: 999px; background-color: alpha(@fg, 0.06); padding: 0; }
button.row-play:hover { background-color: alpha(@fg, 0.12); }
button.row-delete { min-width: 30px; min-height: 30px; color: @muted; padding: 0; }
button.row-delete:hover { color: @red; background-color: alpha(@red, 0.10); }

box.now-bar { background-color: @surface; border-radius: %R%; padding: 8px 12px; }
label.now-title { font-weight: 600; }
progressbar { min-height: 3px; }
progressbar > trough { min-height: 3px; background-color: alpha(@fg, 0.12); border-radius: 2px; }
progressbar > trough > progress { min-height: 3px; background-color: @accent; border-radius: 2px; }

label.status { font-size: 0.86em; color: @muted; min-height: 20px; }
label.status.error { color: @red; }
label.status.success { color: @green; }

box.scrim { background-color: alpha(@bg, 0.82); }
box.sheet { background-color: @bg; border: 1px solid @border; border-radius: %R%; padding: 20px; }
label.sheet-title { font-size: 1.15em; font-weight: 700; }
label.key { background-color: alpha(@fg, 0.08); border-radius: 4px; padding: 2px 7px; font-family: monospace; font-size: 0.82em; }
button.text { color: @muted; padding: 6px 12px; }
button.text:hover { color: @fg; }
button.danger { background-color: @red; color: @red_fg; padding: 6px 14px; }
button.danger:hover { background-color: alpha(@red, 0.85); }
"#;
