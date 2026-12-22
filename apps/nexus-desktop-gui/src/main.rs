//! NexusOS Native GTK4 Desktop Shell — v3 Ultra-Minimal & Quiet Edition.
//! Linear / COSMIC / Arc aesthetic: matte charcoal, hairline borders, Inter typography,
//! single quiet indigo accent (#7c93ff), slim 30px top bar, compact floating dock,
//! command-palette launcher, and original minimalist obsidian horizon wallpaper.

use gtk4::gdk::Texture;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Application, ApplicationWindow, Box as GtkBox, Button, ContentFit, CssProvider, Entry,
    FlowBox, Image, Label, Orientation, Overlay, Picture, ProgressBar, Scale, ScrolledWindow,
    SearchEntry, Stack, StackTransitionType,
};
use nexus_apps::{filter_and_sort, parse_dpkg_query, uninstall_command, AppFormat, InstalledApp};
use nexus_settings::SettingsSection;
use shell_core::icons::IconId;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

const WALLPAPER_BYTES: &[u8] = include_bytes!("../../../assets/wallpapers/nexus-horizon.jpg");

const QUIET_CSS: &str = r#"
window {
    background: #0b0c0f;
    color: #e8eaee;
    font-family: "Inter", "Sans";
    font-size: 13px;
}

/* Ultra-slim 30px top status bar */
.top-bar {
    background: rgba(11, 12, 15, 0.82);
    border-bottom: 1px solid rgba(255, 255, 255, 0.055);
    padding: 0 14px;
    min-height: 30px;
}
.top-item {
    background: transparent;
    border: none;
    border-radius: 5px;
    padding: 2px 8px;
    color: #c5cad3;
    font-size: 12px;
    font-weight: 500;
}
.top-item:hover {
    background: rgba(255, 255, 255, 0.06);
    color: #f3f4f6;
}
.top-brand {
    color: #e8eaee;
    font-size: 12px;
    font-weight: 600;
    letter-spacing: -0.01em;
}
.top-clock {
    color: #d4d8e0;
    font-size: 12px;
    font-weight: 500;
}

/* Compact floating bottom dock (Linear / macOS inspired) */
.floating-dock {
    background: rgba(18, 19, 24, 0.88);
    border: 1px solid rgba(255, 255, 255, 0.08);
    border-radius: 14px;
    padding: 5px 8px;
    box-shadow: 0 14px 36px rgba(0, 0, 0, 0.55);
}
.dock-sep {
    background: rgba(255, 255, 255, 0.08);
    min-width: 1px;
    margin: 6px 4px;
}
.dock-btn {
    background: transparent;
    border: 1px solid transparent;
    border-radius: 9px;
    padding: 6px 9px 3px 9px;
    min-width: 40px;
    min-height: 40px;
}
.dock-btn:hover {
    background: rgba(255, 255, 255, 0.075);
}
.dock-btn.active {
    background: rgba(255, 255, 255, 0.055);
}
.dock-dot {
    background: #7c93ff;
    border-radius: 999px;
    min-width: 4px;
    min-height: 4px;
}
.dock-dot-off {
    background: transparent;
    min-width: 4px;
    min-height: 4px;
}

/* Matte charcoal floating windows — zero fake murky glass */
.os-window {
    background: #111216;
    border: 1px solid rgba(255, 255, 255, 0.085);
    border-radius: 12px;
    box-shadow: 0 28px 70px rgba(0, 0, 0, 0.65), 0 0 0 1px rgba(0, 0, 0, 0.5);
}
.os-titlebar {
    background: #15171c;
    border-bottom: 1px solid rgba(255, 255, 255, 0.055);
    border-top-left-radius: 12px;
    border-top-right-radius: 12px;
    padding: 6px 10px 6px 14px;
    min-height: 36px;
}
.win-title {
    color: #c9cdd6;
    font-size: 12px;
    font-weight: 500;
}
.win-ctrl {
    background: transparent;
    color: #6b7280;
    border: none;
    border-radius: 6px;
    min-width: 28px;
    min-height: 24px;
    padding: 0;
    font-size: 13px;
}
.win-ctrl:hover {
    background: rgba(255, 255, 255, 0.08);
    color: #f3f4f6;
}
.win-ctrl-close:hover {
    background: rgba(239, 68, 68, 0.85);
    color: #ffffff;
}

/* Sidebar & toolbar */
.pane-sidebar {
    background: #14161b;
    border-right: 1px solid rgba(255, 255, 255, 0.055);
    padding: 12px 10px;
}
.pane-toolbar {
    background: #13151a;
    border-bottom: 1px solid rgba(255, 255, 255, 0.055);
    padding: 8px 14px;
}
.pane-status {
    background: #14161b;
    border-top: 1px solid rgba(255, 255, 255, 0.055);
    border-bottom-left-radius: 12px;
    border-bottom-right-radius: 12px;
    padding: 5px 14px;
    font-size: 11px;
    color: #707784;
}
.nav-item {
    background: transparent;
    border: 1px solid transparent;
    border-radius: 7px;
    padding: 6px 10px;
    color: #a1a8b5;
    font-size: 12px;
    font-weight: 500;
}
.nav-item:hover {
    background: rgba(255, 255, 255, 0.045);
    color: #e8eaee;
}
.nav-item.active {
    background: rgba(124, 147, 255, 0.11);
    color: #e8eaee;
    border-color: rgba(124, 147, 255, 0.22);
}
.crumb-bar {
    background: #191b22;
    border: 1px solid rgba(255, 255, 255, 0.06);
    border-radius: 7px;
    padding: 5px 11px;
    color: #b4bac5;
    font-size: 12px;
}
.grid-tile {
    background: transparent;
    border: 1px solid transparent;
    border-radius: 8px;
    padding: 10px 6px;
}
.grid-tile:hover {
    background: rgba(255, 255, 255, 0.045);
    border-color: rgba(255, 255, 255, 0.06);
}
.grid-label {
    color: #d1d5dc;
    font-size: 12px;
    font-weight: 400;
}

/* Command Palette Launcher (Raycast / Linear inspired) */
.palette {
    background: #14151a;
    border: 1px solid rgba(255, 255, 255, 0.10);
    border-radius: 14px;
    box-shadow: 0 32px 80px rgba(0, 0, 0, 0.72);
}
.palette-search {
    background: transparent;
    border: none;
    border-bottom: 1px solid rgba(255, 255, 255, 0.07);
    border-radius: 0;
    padding: 14px 18px;
    font-size: 15px;
    color: #f3f4f6;
}
.palette-row {
    background: transparent;
    border: none;
    border-radius: 8px;
    padding: 8px 12px;
    color: #d8dce4;
}
.palette-row:hover {
    background: rgba(255, 255, 255, 0.055);
}
.palette-row.selected {
    background: rgba(124, 147, 255, 0.12);
    color: #f5f7fa;
}
.palette-foot {
    background: #101115;
    border-top: 1px solid rgba(255, 255, 255, 0.06);
    border-bottom-left-radius: 14px;
    border-bottom-right-radius: 14px;
    padding: 8px 16px;
}

/* Quiet Quick Settings popover — zero blinding cyan slabs */
.qs-tile {
    background: #1c1e25;
    border: 1px solid rgba(255, 255, 255, 0.07);
    border-radius: 9px;
    padding: 10px 8px;
    color: #9ba2b0;
    font-size: 11px;
    font-weight: 500;
}
.qs-tile.on {
    background: #23283a;
    border-color: rgba(124, 147, 255, 0.45);
    color: #eef1f7;
}

/* Cards, rows, badges, buttons */
.card {
    background: #17191f;
    border: 1px solid rgba(255, 255, 255, 0.06);
    border-radius: 9px;
    padding: 12px 14px;
}
.list-row {
    background: #15171c;
    border: 1px solid rgba(255, 255, 255, 0.05);
    border-radius: 8px;
    padding: 9px 12px;
}
.list-row:hover {
    background: #1b1d24;
    border-color: rgba(255, 255, 255, 0.08);
}
.badge {
    border-radius: 6px;
    padding: 2px 8px;
    font-size: 11px;
    font-weight: 500;
    background: rgba(255, 255, 255, 0.06);
    color: #9aa2b0;
}
.badge-accent {
    background: rgba(124, 147, 255, 0.14);
    color: #b4c2ff;
}
.btn-danger {
    background: transparent;
    color: #f87171;
    border: 1px solid rgba(248, 113, 113, 0.24);
    border-radius: 6px;
    padding: 4px 10px;
    font-size: 11px;
    font-weight: 500;
}
.btn-danger:hover {
    background: rgba(248, 113, 113, 0.12);
}
.btn-primary {
    background: #7c93ff;
    color: #0b0d14;
    border: none;
    border-radius: 8px;
    padding: 8px 16px;
    font-size: 12px;
    font-weight: 600;
}
.btn-primary:hover {
    background: #92a5ff;
}
.kbd {
    background: rgba(255, 255, 255, 0.06);
    border: 1px solid rgba(255, 255, 255, 0.09);
    border-radius: 4px;
    padding: 1px 5px;
    font-size: 10px;
    color: #8b929e;
    font-family: "Monospace";
}
entry, searchentry {
    background: #191b22;
    color: #e8eaee;
    border: 1px solid rgba(255, 255, 255, 0.08);
    border-radius: 7px;
    padding: 5px 10px;
    caret-color: #7c93ff;
}
.h1 { font-size: 17px; font-weight: 600; color: #f1f3f7; letter-spacing: -0.02em; }
.h2 { font-size: 13px; font-weight: 600; color: #e2e5ec; }
.muted { color: #7f8694; font-size: 11px; }
.section-cap { color: #636976; font-size: 10px; font-weight: 600; letter-spacing: 0.06em; }
.mono { font-family: "Monospace"; font-size: 12px; color: #b8bec9; }
.avatar {
    background: #23283a;
    border: 1px solid rgba(124, 147, 255, 0.35);
    color: #c7d2ff;
    border-radius: 999px;
    font-size: 12px;
    font-weight: 600;
    min-width: 28px;
    min-height: 28px;
}
.lock-time {
    font-size: 72px;
    font-weight: 200;
    color: #f3f4f6;
    letter-spacing: -0.04em;
}
.lock-date {
    font-size: 14px;
    font-weight: 400;
    color: #9ba2b0;
}
.calc-disp {
    background: #16181e;
    border: 1px solid rgba(255, 255, 255, 0.07);
    border-radius: 9px;
    padding: 12px 14px;
    font-family: "Monospace";
    font-size: 22px;
    font-weight: 600;
    color: #f1f3f7;
}
.calc-key {
    background: #1a1c23;
    color: #dde1e8;
    border: 1px solid rgba(255, 255, 255, 0.06);
    border-radius: 8px;
    font-size: 14px;
    font-weight: 500;
    min-height: 40px;
}
.calc-key:hover { background: #23262f; }
scale trough { background: rgba(255, 255, 255, 0.12); border-radius: 999px; min-height: 4px; }
scale highlight { background: #7c93ff; border-radius: 999px; }
scale slider { background: #e8eaee; border-radius: 999px; min-width: 12px; min-height: 12px; }
progressbar trough { background: rgba(255, 255, 255, 0.09); border-radius: 999px; min-height: 6px; }
progressbar progress { background: #7c93ff; border-radius: 999px; }
"#;

fn icon_png_bytes(icon: IconId) -> &'static [u8] {
    match icon {
        IconId::Start => include_bytes!("../../../assets/icons-png/apps/start.png"),
        IconId::Files => include_bytes!("../../../assets/icons-png/apps/files.png"),
        IconId::Settings => include_bytes!("../../../assets/icons-png/apps/settings.png"),
        IconId::Terminal => include_bytes!("../../../assets/icons-png/apps/terminal.png"),
        IconId::Notes => include_bytes!("../../../assets/icons-png/apps/notes.png"),
        IconId::Sysmon => include_bytes!("../../../assets/icons-png/apps/sysmon.png"),
        IconId::Calculator => include_bytes!("../../../assets/icons-png/apps/calculator.png"),
        IconId::Trash => include_bytes!("../../../assets/icons-png/apps/trash.png"),
        IconId::Folder => include_bytes!("../../../assets/icons-png/files/folder.png"),
        IconId::Doc => include_bytes!("../../../assets/icons-png/files/doc.png"),
        IconId::Code => include_bytes!("../../../assets/icons-png/files/code.png"),
        IconId::Image => include_bytes!("../../../assets/icons-png/files/image.png"),
        IconId::Archive => include_bytes!("../../../assets/icons-png/files/archive.png"),
        IconId::Media => include_bytes!("../../../assets/icons-png/files/media.png"),
        IconId::Wifi => include_bytes!("../../../assets/icons-png/system/wifi.png"),
        IconId::Volume => include_bytes!("../../../assets/icons-png/system/volume.png"),
        IconId::Battery => include_bytes!("../../../assets/icons-png/system/battery.png"),
        IconId::Bluetooth => include_bytes!("../../../assets/icons-png/system/bluetooth.png"),
        IconId::Search => include_bytes!("../../../assets/icons-png/system/search.png"),
        IconId::TaskView => include_bytes!("../../../assets/icons-png/system/taskview.png"),
        IconId::Widgets => include_bytes!("../../../assets/icons-png/system/widgets.png"),
        IconId::Lock => include_bytes!("../../../assets/icons-png/system/lock.png"),
        IconId::Restart => include_bytes!("../../../assets/icons-png/system/restart.png"),
        IconId::Power => include_bytes!("../../../assets/icons-png/system/power.png"),
    }
}

fn png_image(icon: IconId, size: i32) -> Image {
    let bytes = glib::Bytes::from_static(icon_png_bytes(icon));
    match Texture::from_bytes(&bytes) {
        Ok(tex) => {
            let img = Image::from_paintable(Some(&tex));
            img.set_pixel_size(size);
            img
        }
        Err(_) => Image::new(),
    }
}

fn live_clock_short() -> String {
    glib::DateTime::now_local()
        .ok()
        .and_then(|dt| dt.format("%a %d %b  %H:%M").ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| "Tue 22 Dec  18:26".into())
}

fn live_time_only() -> String {
    glib::DateTime::now_local()
        .ok()
        .and_then(|dt| dt.format("%H:%M").ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| "18:26".into())
}

fn live_date_only() -> String {
    glib::DateTime::now_local()
        .ok()
        .and_then(|dt| dt.format("%A, %B %e").ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| "Tuesday, December 22".into())
}

fn wallpaper_picture() -> Picture {
    let bytes = glib::Bytes::from_static(WALLPAPER_BYTES);
    let pic = Picture::new();
    if let Ok(tex) = Texture::from_bytes(&bytes) {
        pic.set_paintable(Some(&tex));
    }
    pic.set_content_fit(ContentFit::Cover);
    pic.set_hexpand(true);
    pic.set_vexpand(true);
    pic
}

fn icon_label_btn(icon: IconId, text: &str, size: i32) -> Button {
    let row = GtkBox::new(Orientation::Horizontal, 8);
    row.set_halign(Align::Start);
    row.append(&png_image(icon, size));
    row.append(&Label::new(Some(text)));
    let btn = Button::new();
    btn.set_child(Some(&row));
    btn
}

fn floating_window(icon: IconId, title: &str, w: i32, h: i32, content: &impl IsA<gtk4::Widget>, on_close: impl Fn() + 'static) -> GtkBox {
    let win = GtkBox::new(Orientation::Vertical, 0);
    win.add_css_class("os-window");
    win.set_size_request(w, h);
    win.set_halign(Align::Center);
    win.set_valign(Align::Center);

    let tb = GtkBox::new(Orientation::Horizontal, 8);
    tb.add_css_class("os-titlebar");
    tb.append(&png_image(icon, 15));
    let tl = Label::new(Some(title));
    tl.add_css_class("win-title");
    tl.set_hexpand(true);
    tl.set_halign(Align::Start);
    tb.append(&tl);

    let b_min = Button::with_label("—");
    b_min.add_css_class("win-ctrl");
    let b_max = Button::with_label("□");
    b_max.add_css_class("win-ctrl");
    let b_cls = Button::with_label("×");
    b_cls.add_css_class("win-ctrl");
    b_cls.add_css_class("win-ctrl-close");
    b_cls.connect_clicked(move |_| on_close());
    tb.append(&b_min);
    tb.append(&b_max);
    tb.append(&b_cls);

    win.append(&tb);
    win.append(content);
    win
}

fn main() {
    let app = Application::builder()
        .application_id("org.nexusos.DesktopGui")
        .build();

    app.connect_activate(|app| {
        let provider = CssProvider::new();
        provider.load_from_string(QUIET_CSS);
        if let Some(display) = gtk4::gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let window = ApplicationWindow::builder()
            .application(app)
            .title("NexusOS")
            .default_width(1280)
            .default_height(720)
            .build();

        let root = Overlay::new();
        root.set_child(Some(&wallpaper_picture()));

        let stack = Stack::new();
        stack.set_transition_type(StackTransitionType::Crossfade);
        stack.set_transition_duration(120);
        stack.set_margin_top(30);
        stack.set_margin_bottom(72);

        let dock_dots: Rc<RefCell<Vec<(String, Button, GtkBox)>>> = Rc::new(RefCell::new(Vec::new()));
        let active_title_lbl = Label::new(Some("Files"));
        active_title_lbl.add_css_class("top-item");

        let switch_to: Rc<dyn Fn(&str)> = {
            let st = stack.clone();
            let dots = dock_dots.clone();
            let tl = active_title_lbl.clone();
            Rc::new(move |id: &str| {
                st.set_visible_child_name(id);
                tl.set_text(match id {
                    "desktop" => "Desktop",
                    "files" => "Files",
                    "apps" => "Apps",
                    "settings" => "Settings",
                    "terminal" => "Terminal",
                    "calc" => "Calculator",
                    "taskman" => "Monitor",
                    "start" => "Launcher",
                    "quick" => "Controls",
                    "greeter" => "Locked",
                    _ => "NexusOS",
                });
                for (pid, btn, dot) in dots.borrow().iter() {
                    if pid == id {
                        btn.add_css_class("active");
                        dot.remove_css_class("dock-dot-off");
                        dot.add_css_class("dock-dot");
                    } else {
                        btn.remove_css_class("active");
                        dot.remove_css_class("dock-dot");
                        dot.add_css_class("dock-dot-off");
                    }
                }
            })
        };

        // Clean serene desktop
        stack.add_named(&GtkBox::new(Orientation::Vertical, 0), Some("desktop"));

        let mk_close = |sw: Rc<dyn Fn(&str)>| move || sw("desktop");
        stack.add_named(&floating_window(IconId::Files, "Files", 880, 510, &build_files_body(), mk_close(switch_to.clone())), Some("files"));
        stack.add_named(&floating_window(IconId::Archive, "Apps & Packages", 880, 510, &build_apps_body(), mk_close(switch_to.clone())), Some("apps"));
        stack.add_named(&floating_window(IconId::Settings, "Settings", 900, 530, &build_settings_body(), mk_close(switch_to.clone())), Some("settings"));
        stack.add_named(&floating_window(IconId::Terminal, "Terminal — zsh", 700, 430, &build_terminal_body(), mk_close(switch_to.clone())), Some("terminal"));
        stack.add_named(&floating_window(IconId::Calculator, "Calculator", 340, 440, &build_calc_body(), mk_close(switch_to.clone())), Some("calc"));
        stack.add_named(&floating_window(IconId::Sysmon, "System Monitor", 640, 420, &build_taskman_body(), mk_close(switch_to.clone())), Some("taskman"));
        stack.add_named(&build_command_palette(switch_to.clone()), Some("start"));
        stack.add_named(&build_quick_settings(switch_to.clone()), Some("quick"));
        stack.add_named(&build_lock_screen(switch_to.clone()), Some("greeter"));
        root.add_overlay(&stack);

        // Ultra-slim 30px top status bar
        let top = GtkBox::new(Orientation::Horizontal, 8);
        top.add_css_class("top-bar");
        top.set_valign(Align::Start);

        let left_top = GtkBox::new(Orientation::Horizontal, 6);
        left_top.set_hexpand(true);
        left_top.set_halign(Align::Start);
        left_top.append(&png_image(IconId::Start, 14));
        let brand = Label::new(Some("NexusOS"));
        brand.add_css_class("top-brand");
        left_top.append(&brand);
        let sep_t = Label::new(Some("·"));
        sep_t.add_css_class("muted");
        left_top.append(&sep_t);
        left_top.append(&active_title_lbl);
        top.append(&left_top);

        let clk = Label::new(Some(&live_clock_short()));
        clk.add_css_class("top-clock");
        clk.set_hexpand(true);
        clk.set_halign(Align::Center);
        top.append(&clk);

        let right_top = GtkBox::new(Orientation::Horizontal, 6);
        right_top.set_hexpand(true);
        right_top.set_halign(Align::End);
        let tray_icons = GtkBox::new(Orientation::Horizontal, 8);
        tray_icons.append(&png_image(IconId::Wifi, 13));
        tray_icons.append(&png_image(IconId::Volume, 13));
        tray_icons.append(&png_image(IconId::Battery, 13));
        let tray_btn = Button::new();
        tray_btn.add_css_class("top-item");
        tray_btn.set_child(Some(&tray_icons));
        let sw_q = switch_to.clone();
        tray_btn.connect_clicked(move |_| sw_q("quick"));
        right_top.append(&tray_btn);
        top.append(&right_top);
        root.add_overlay(&top);

        // Compact floating bottom dock
        let dock_wrap = GtkBox::new(Orientation::Horizontal, 0);
        dock_wrap.set_valign(Align::End);
        dock_wrap.set_halign(Align::Center);
        dock_wrap.set_margin_bottom(12);

        let dock = GtkBox::new(Orientation::Horizontal, 3);
        dock.add_css_class("floating-dock");

        let launcher_btn = Button::new();
        launcher_btn.add_css_class("dock-btn");
        launcher_btn.set_child(Some(&png_image(IconId::Search, 19)));
        let sw_l = switch_to.clone();
        launcher_btn.connect_clicked(move |_| sw_l("start"));
        dock.append(&launcher_btn);

        let sep = GtkBox::new(Orientation::Horizontal, 0);
        sep.add_css_class("dock-sep");
        dock.append(&sep);

        for (id, icon) in [
            ("files", IconId::Files),
            ("apps", IconId::Archive),
            ("terminal", IconId::Terminal),
            ("calc", IconId::Calculator),
            ("taskman", IconId::Sysmon),
            ("settings", IconId::Settings),
        ] {
            let col = GtkBox::new(Orientation::Vertical, 3);
            col.set_halign(Align::Center);
            col.set_valign(Align::Center);
            col.append(&png_image(icon, 21));
            let dot = GtkBox::new(Orientation::Horizontal, 0);
            dot.set_halign(Align::Center);
            dot.add_css_class(if id == "files" { "dock-dot" } else { "dock-dot-off" });
            col.append(&dot);
            let b = Button::new();
            b.add_css_class("dock-btn");
            if id == "files" { b.add_css_class("active"); }
            b.set_child(Some(&col));
            let sw = switch_to.clone();
            let tid = id.to_string();
            b.connect_clicked(move |_| sw(&tid));
            dock_dots.borrow_mut().push((id.to_string(), b.clone(), dot));
            dock.append(&b);
        }
        dock_wrap.append(&dock);
        root.add_overlay(&dock_wrap);

        let initial = std::env::var("NEXUS_INITIAL_VIEW").unwrap_or_else(|_| "desktop".into());
        switch_to(&initial);

        window.set_child(Some(&root));
        window.present();

        if let Ok(ms_str) = std::env::var("NEXUS_AUTO_QUIT_MS") {
            if let Ok(ms) = ms_str.parse::<u64>() {
                let ac = app.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(ms), move || ac.quit());
            }
        }
    });

    app.run();
}

fn build_files_body() -> GtkBox {
    let outer = GtkBox::new(Orientation::Vertical, 0);
    outer.set_vexpand(true);

    let tb = GtkBox::new(Orientation::Horizontal, 8);
    tb.add_css_class("pane-toolbar");
    for g in ["←", "→", "↑"] {
        let b = Button::with_label(g);
        b.add_css_class("win-ctrl");
        tb.append(&b);
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let crumb = Label::new(Some(&format!("  {}", cwd.display())));
    crumb.add_css_class("crumb-bar");
    crumb.set_hexpand(true);
    crumb.set_xalign(0.0);
    tb.append(&crumb);
    let se = SearchEntry::new();
    se.set_placeholder_text(Some("Filter..."));
    se.set_size_request(170, -1);
    tb.append(&se);
    outer.append(&tb);

    let split = GtkBox::new(Orientation::Horizontal, 0);
    split.set_vexpand(true);

    let side = GtkBox::new(Orientation::Vertical, 2);
    side.add_css_class("pane-sidebar");
    side.set_size_request(168, -1);
    let cap = Label::new(Some("PLACES"));
    cap.add_css_class("section-cap");
    cap.set_halign(Align::Start);
    cap.set_margin_start(8);
    cap.set_margin_bottom(6);
    side.append(&cap);
    for (idx, (lbl, ic)) in [
        ("Home", IconId::Folder),
        ("Desktop", IconId::TaskView),
        ("Documents", IconId::Doc),
        ("Downloads", IconId::Archive),
        ("Pictures", IconId::Image),
        ("Trash", IconId::Trash),
    ].iter().enumerate() {
        let b = icon_label_btn(*ic, lbl, 15);
        b.add_css_class("nav-item");
        if idx == 0 { b.add_css_class("active"); }
        side.append(&b);
    }
    split.append(&side);

    let flow = FlowBox::new();
    flow.set_valign(Align::Start);
    flow.set_max_children_per_line(6);
    flow.set_selection_mode(gtk4::SelectionMode::Single);
    flow.set_margin_top(16);
    flow.set_margin_start(16);
    flow.set_margin_end(16);
    flow.set_column_spacing(12);
    flow.set_row_spacing(12);

    let mut count = 0;
    if let Ok(entries) = nexus_files::list_dir(&cwd, false, nexus_files::SortField::Name, true) {
        for e in entries {
            count += 1;
            let ic = if e.is_dir { IconId::Folder }
                else if matches!(e.ext.as_str(), "rs" | "toml" | "sh" | "py") { IconId::Code }
                else if matches!(e.ext.as_str(), "png" | "jpg" | "svg") { IconId::Image }
                else if matches!(e.ext.as_str(), "zip" | "tar" | "gz") { IconId::Archive }
                else { IconId::Doc };
            let tile = GtkBox::new(Orientation::Vertical, 6);
            tile.add_css_class("grid-tile");
            tile.set_size_request(100, 86);
            tile.set_halign(Align::Center);
            tile.append(&png_image(ic, 38));
            let nl = Label::new(Some(&e.name));
            nl.add_css_class("grid-label");
            nl.set_max_width_chars(14);
            nl.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
            tile.append(&nl);
            flow.insert(&tile, -1);
        }
    }
    split.append(&ScrolledWindow::builder().hexpand(true).vexpand(true).child(&flow).build());
    outer.append(&split);

    let sb = GtkBox::new(Orientation::Horizontal, 10);
    sb.add_css_class("pane-status");
    sb.append(&Label::new(Some(&format!("{count} items"))));
    outer.append(&sb);
    outer
}

/// Raycast / Linear-style Command Palette Launcher
fn build_command_palette(sw: Rc<dyn Fn(&str)>) -> GtkBox {
    let wrap = GtkBox::new(Orientation::Vertical, 0);
    wrap.set_valign(Align::Center);
    wrap.set_halign(Align::Center);

    let card = GtkBox::new(Orientation::Vertical, 0);
    card.add_css_class("palette");
    card.set_size_request(560, -1);

    let se = Entry::new();
    se.set_placeholder_text(Some("Type a command or search apps..."));
    se.add_css_class("palette-search");
    card.append(&se);

    let list = GtkBox::new(Orientation::Vertical, 2);
    list.set_margin_top(8);
    list.set_margin_bottom(10);
    list.set_margin_start(10);
    list.set_margin_end(10);

    let cap = Label::new(Some("APPLICATIONS"));
    cap.add_css_class("section-cap");
    cap.set_halign(Align::Start);
    cap.set_margin_start(10);
    cap.set_margin_top(4);
    cap.set_margin_bottom(4);
    list.append(&cap);

    for (idx, (id, name, desc, ic)) in [
        ("files", "Files", "Browse folders & files", IconId::Files),
        ("apps", "Apps & Packages", "Manage .deb, .AppImage, .tar", IconId::Archive),
        ("terminal", "Terminal", "zsh shell", IconId::Terminal),
        ("calc", "Calculator", "Standard & scientific math", IconId::Calculator),
        ("taskman", "System Monitor", "Live /proc metrics", IconId::Sysmon),
        ("settings", "Settings", "Appearance, security, biometrics", IconId::Settings),
        ("greeter", "Lock Screen", "Fingerprint & IR Face Unlock", IconId::Lock),
    ].iter().enumerate() {
        let row = GtkBox::new(Orientation::Horizontal, 12);
        row.append(&png_image(*ic, 19));
        let col = GtkBox::new(Orientation::Vertical, 0);
        col.set_hexpand(true);
        let nl = Label::new(Some(name));
        nl.set_halign(Align::Start);
        col.append(&nl);
        let dl = Label::new(Some(desc));
        dl.add_css_class("muted");
        dl.set_halign(Align::Start);
        row.append(&col);
        row.append(&dl);
        let b = Button::new();
        b.add_css_class("palette-row");
        if idx == 0 { b.add_css_class("selected"); }
        b.set_child(Some(&row));
        let swc = sw.clone();
        let tid = (*id).to_string();
        b.connect_clicked(move |_| swc(&tid));
        list.append(&b);
    }
    card.append(&list);

    let foot = GtkBox::new(Orientation::Horizontal, 8);
    foot.add_css_class("palette-foot");
    let fl = Label::new(Some("NexusOS Launcher"));
    fl.add_css_class("muted");
    fl.set_hexpand(true);
    fl.set_halign(Align::Start);
    foot.append(&fl);
    for (k, t) in [("↵", "Open"), ("esc", "Dismiss")] {
        let kl = Label::new(Some(k));
        kl.add_css_class("kbd");
        let tl = Label::new(Some(t));
        tl.add_css_class("muted");
        foot.append(&kl);
        foot.append(&tl);
    }
    card.append(&foot);
    wrap.append(&card);
    wrap
}

fn build_quick_settings(sw: Rc<dyn Fn(&str)>) -> GtkBox {
    let wrap = GtkBox::new(Orientation::Vertical, 0);
    wrap.set_valign(Align::Start);
    wrap.set_halign(Align::End);
    wrap.set_margin_top(10);
    wrap.set_margin_end(14);

    let card = GtkBox::new(Orientation::Vertical, 14);
    card.add_css_class("palette");
    card.set_size_request(300, -1);

    let inner = GtkBox::new(Orientation::Vertical, 14);
    inner.set_margin_top(14);
    inner.set_margin_bottom(14);
    inner.set_margin_start(14);
    inner.set_margin_end(14);

    let tiles = FlowBox::new();
    tiles.set_max_children_per_line(2);
    tiles.set_min_children_per_line(2);
    tiles.set_selection_mode(gtk4::SelectionMode::None);
    tiles.set_column_spacing(8);
    tiles.set_row_spacing(8);

    for (name, ic, on) in [
        ("Wi-Fi", IconId::Wifi, true),
        ("Bluetooth", IconId::Bluetooth, true),
        ("Do Not Disturb", IconId::Lock, false),
        ("Firewall", IconId::Settings, true),
    ] {
        let row = GtkBox::new(Orientation::Horizontal, 8);
        row.set_halign(Align::Start);
        row.append(&png_image(ic, 16));
        row.append(&Label::new(Some(name)));
        let b = Button::new();
        b.add_css_class("qs-tile");
        if on { b.add_css_class("on"); }
        b.set_child(Some(&row));
        tiles.insert(&b, -1);
    }
    inner.append(&tiles);

    for (ic, val) in [(IconId::Volume, 72.0), (IconId::Battery, 92.0)] {
        let row = GtkBox::new(Orientation::Horizontal, 10);
        row.append(&png_image(ic, 14));
        let sc = Scale::with_range(Orientation::Horizontal, 0.0, 100.0, 1.0);
        sc.set_value(val);
        sc.set_hexpand(true);
        row.append(&sc);
        inner.append(&row);
    }

    let foot = GtkBox::new(Orientation::Horizontal, 8);
    let bl = Label::new(Some("Battery 92%"));
    bl.add_css_class("muted");
    bl.set_hexpand(true);
    bl.set_halign(Align::Start);
    foot.append(&bl);
    let gear = Button::new();
    gear.add_css_class("win-ctrl");
    gear.set_child(Some(&png_image(IconId::Settings, 14)));
    gear.connect_clicked(move |_| sw("settings"));
    foot.append(&gear);
    inner.append(&foot);

    card.append(&inner);
    wrap.append(&card);
    wrap
}

fn build_apps_body() -> GtkBox {
    let wrap = GtkBox::new(Orientation::Vertical, 10);
    wrap.set_margin_top(14);
    wrap.set_margin_bottom(14);
    wrap.set_margin_start(16);
    wrap.set_margin_end(16);
    wrap.set_vexpand(true);

    let mut all_apps: Vec<InstalledApp> = std::process::Command::new("dpkg-query")
        .args(["-W", "-f=${Package}\t${Version}\t${Installed-Size}\t${binary:Summary}\n"])
        .output()
        .ok()
        .map(|o| parse_dpkg_query(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default();
    all_apps.push(InstalledApp {
        id: "zen-browser".into(), name: "Zen Browser".into(), version: "1.0".into(), size_kb: 142_000,
        format: AppFormat::AppImage, location: "/home/user/Applications/Zen.AppImage".into(),
        summary: "Portable AppImage browser".into(),
    });

    let search = SearchEntry::new();
    search.set_placeholder_text(Some("Search packages (.deb, .AppImage, .tar)..."));
    wrap.append(&search);

    let preview_bar = GtkBox::new(Orientation::Horizontal, 8);
    preview_bar.add_css_class("card");
    let preview_lbl = Label::new(None);
    preview_lbl.add_css_class("mono");
    preview_lbl.set_hexpand(true);
    preview_lbl.set_halign(Align::Start);
    let dismiss = Button::with_label("×");
    dismiss.add_css_class("win-ctrl");
    preview_bar.append(&preview_lbl);
    preview_bar.append(&dismiss);
    preview_bar.set_visible(false);
    let pbd = preview_bar.clone();
    dismiss.connect_clicked(move |_| pbd.set_visible(false));
    wrap.append(&preview_bar);

    let list_box = GtkBox::new(Orientation::Vertical, 4);
    let populate = {
        let lb = list_box.clone();
        let apps = all_apps.clone();
        let p_bar = preview_bar.clone();
        let p_lbl = preview_lbl.clone();
        move |query: &str| {
            while let Some(c) = lb.first_child() { lb.remove(&c); }
            for a in filter_and_sort(&apps, query, None, true).into_iter().take(18) {
                let row = GtkBox::new(Orientation::Horizontal, 10);
                row.add_css_class("list-row");
                let (ic, btxt) = match a.format {
                    AppFormat::Deb => (IconId::Doc, "deb"),
                    AppFormat::AppImage => (IconId::Start, "AppImage"),
                    AppFormat::Tarball => (IconId::Archive, "tar"),
                };
                row.append(&png_image(ic, 18));
                let col = GtkBox::new(Orientation::Vertical, 1);
                col.set_hexpand(true);
                let nm = Label::new(Some(&format!("{}  {}", a.name, a.version)));
                nm.set_halign(Align::Start);
                let sm = Label::new(Some(&a.summary));
                sm.add_css_class("muted");
                sm.set_halign(Align::Start);
                col.append(&nm);
                col.append(&sm);
                let badge = Label::new(Some(btxt));
                badge.add_css_class("badge");
                if a.format == AppFormat::AppImage { badge.add_css_class("badge-accent"); }
                let sz = Label::new(Some(&nexus_files::format_size(a.size_kb * 1024)));
                sz.add_css_class("muted");
                let rm = Button::with_label("Remove");
                rm.add_css_class("btn-danger");
                let ac = a.clone();
                let pb = p_bar.clone();
                let pl = p_lbl.clone();
                rm.connect_clicked(move |_| {
                    let msg = match uninstall_command(&ac) {
                        Ok(argv) => format!("Dry-run: {}", argv.join(" ")),
                        Err(e) => format!("Blocked: {e}"),
                    };
                    pl.set_text(&msg);
                    pb.set_visible(true);
                });
                row.append(&col);
                row.append(&badge);
                row.append(&sz);
                row.append(&rm);
                lb.append(&row);
            }
        }
    };
    populate("");
    search.connect_search_changed(move |s| populate(&s.text()));
    wrap.append(&ScrolledWindow::builder().vexpand(true).child(&list_box).build());
    wrap
}

fn build_settings_body() -> GtkBox {
    let split = GtkBox::new(Orientation::Horizontal, 0);
    split.set_vexpand(true);

    let side = GtkBox::new(Orientation::Vertical, 2);
    side.add_css_class("pane-sidebar");
    side.set_size_request(214, -1);

    let prof = GtkBox::new(Orientation::Horizontal, 10);
    prof.set_margin_bottom(14);
    prof.set_margin_start(6);
    let av = Label::new(Some("U"));
    av.add_css_class("avatar");
    prof.append(&av);
    let pc = GtkBox::new(Orientation::Vertical, 0);
    let pn = Label::new(Some("user"));
    pn.add_css_class("h2");
    pn.set_halign(Align::Start);
    let ps = Label::new(Some("Local account"));
    ps.add_css_class("muted");
    ps.set_halign(Align::Start);
    pc.append(&pn);
    pc.append(&ps);
    prof.append(&pc);
    side.append(&prof);

    let detail = Stack::new();
    detail.set_hexpand(true);
    detail.set_transition_type(StackTransitionType::Crossfade);
    detail.set_transition_duration(90);

    let btns: Rc<RefCell<Vec<(String, Button)>>> = Rc::new(RefCell::new(Vec::new()));
    for (idx, sec) in SettingsSection::ALL.iter().enumerate() {
        let key = format!("s_{idx}");
        let b = icon_label_btn(sec.icon(), sec.title(), 15);
        b.add_css_class("nav-item");
        if idx == 0 { b.add_css_class("active"); }

        let pg = GtkBox::new(Orientation::Vertical, 10);
        pg.set_margin_top(22);
        pg.set_margin_bottom(22);
        pg.set_margin_start(28);
        pg.set_margin_end(28);
        let ph = Label::new(Some(sec.title()));
        ph.add_css_class("h1");
        ph.set_halign(Align::Start);
        ph.set_margin_bottom(4);
        pg.append(&ph);

        let items = match sec {
            SettingsSection::System => vec![("Display", "1920 × 1080 · 60 Hz · Wayland"), ("Sound", "PipeWire · NexusOS harmonic cues"), ("Notifications", "Do Not Disturb & priority bypass"), ("Power", "Balanced · Sleep after 15m")],
            SettingsSection::BluetoothDevices => vec![("Bluetooth", "On · BlueZ D-Bus"), ("Touchpad", "Natural scroll & edge snap")],
            SettingsSection::NetworkInternet => vec![("Wi-Fi", "Connected · NetworkManager"), ("DNS-over-TLS", "Enabled (opportunistic)")],
            SettingsSection::Personalization => vec![("Theme", "Matte Charcoal · Single indigo accent"), ("Wallpaper", "NexusOS Horizon"), ("Icons", "24 core + 10,000 pure-glyph SVGs")],
            SettingsSection::Apps => vec![("Installed apps", ".deb, .AppImage, .tar.*"), ("Default shell", "zsh")],
            SettingsSection::Accounts => vec![("Biometrics", "Fingerprint (fprintd) & IR Face ready"), ("Keyring", "Secret Service enabled")],
            SettingsSection::TimeLanguage => vec![("Time zone", "Automatic via systemd-timesyncd")],
            SettingsSection::PrivacySecurity => vec![("Firewall", "nftables default-deny active"), ("AppArmor", "Enforcing")],
            SettingsSection::SystemUpdate => vec![("Kernel", "Linux 7.3 LTS (to Oct 2028)"), ("Security updates", "unattended-upgrades enabled")],
        };
        for (k, v) in items {
            let card = GtkBox::new(Orientation::Vertical, 2);
            card.add_css_class("card");
            let kl = Label::new(Some(k));
            kl.add_css_class("h2");
            kl.set_halign(Align::Start);
            let vl = Label::new(Some(v));
            vl.add_css_class("muted");
            vl.set_halign(Align::Start);
            card.append(&kl);
            card.append(&vl);
            pg.append(&card);
        }
        detail.add_named(&pg, Some(&key));
        let dt = detail.clone();
        let all = btns.clone();
        let kc = key.clone();
        b.connect_clicked(move |_| {
            dt.set_visible_child_name(&kc);
            for (bid, bt) in all.borrow().iter() {
                if bid == &kc { bt.add_css_class("active"); } else { bt.remove_css_class("active"); }
            }
        });
        btns.borrow_mut().push((key, b.clone()));
        side.append(&b);
    }
    split.append(&side);
    split.append(&ScrolledWindow::builder().hexpand(true).vexpand(true).child(&detail).build());
    split
}

fn build_terminal_body() -> GtkBox {
    let wrap = GtkBox::new(Orientation::Vertical, 8);
    wrap.set_margin_top(16);
    wrap.set_margin_bottom(16);
    wrap.set_margin_start(18);
    wrap.set_margin_end(18);
    let lbl = Label::new(Some(&format!(
        "user@nexus ~ % uname -a\nLinux nexusos 7.3.10-lts-nexus-amd64 x86_64 GNU/Linux\n\nuser@nexus ~ % echo $SHELL\n{}\n\n{}",
        nexus_terminal::DEFAULT_SHELL,
        nexus_terminal::default_zshrc()
    )));
    lbl.add_css_class("mono");
    lbl.set_halign(Align::Start);
    lbl.set_valign(Align::Start);
    wrap.append(&ScrolledWindow::builder().vexpand(true).child(&lbl).build());
    wrap
}

fn build_calc_body() -> GtkBox {
    let wrap = GtkBox::new(Orientation::Vertical, 10);
    wrap.set_margin_top(16);
    wrap.set_margin_bottom(16);
    wrap.set_margin_start(16);
    wrap.set_margin_end(16);
    let entry = Entry::new();
    entry.set_text("sqrt(144) + 2^5");
    entry.add_css_class("calc-disp");
    wrap.append(&entry);
    let res = Label::new(Some("44"));
    res.add_css_class("calc-disp");
    res.set_xalign(1.0);
    wrap.append(&res);

    let grid = gtk4::Grid::new();
    grid.set_row_spacing(6);
    grid.set_column_spacing(6);
    grid.set_column_homogeneous(true);
    let keys = [
        ["7", "8", "9", "/"],
        ["4", "5", "6", "*"],
        ["1", "2", "3", "-"],
        ["0", ".", "^", "+"],
        ["(", ")", "C", "="],
    ];
    for (r, row) in keys.iter().enumerate() {
        for (c, k) in row.iter().enumerate() {
            let b = Button::with_label(k);
            b.add_css_class(if *k == "=" { "btn-primary" } else { "calc-key" });
            let en = entry.clone();
            let rl = res.clone();
            let key = (*k).to_string();
            b.connect_clicked(move |_| {
                if key == "C" { en.set_text(""); rl.set_text("0"); }
                else if key == "=" {
                    match nexus_calc::eval(&en.text()) {
                        Ok(v) => rl.set_text(&format!("{v}")),
                        Err(e) => rl.set_text(&format!("Error: {e}")),
                    }
                } else { en.set_text(&format!("{}{}", en.text(), key)); }
            });
            grid.attach(&b, c as i32, r as i32, 1, 1);
        }
    }
    wrap.append(&grid);
    wrap
}

fn build_taskman_body() -> GtkBox {
    let wrap = GtkBox::new(Orientation::Vertical, 12);
    wrap.set_margin_top(18);
    wrap.set_margin_bottom(18);
    wrap.set_margin_start(20);
    wrap.set_margin_end(20);
    let mem = std::fs::read_to_string("/proc/meminfo")
        .map(|s| nexus_taskman::parse_meminfo(&s))
        .unwrap_or(nexus_taskman::MemInfo { total_kb: 0, available_kb: 0 });
    let up = std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| nexus_taskman::parse_uptime_secs(&s))
        .unwrap_or(0.0) as u64;
    let card = GtkBox::new(Orientation::Vertical, 8);
    card.add_css_class("card");
    let ml = Label::new(Some(&format!(
        "Memory  ·  {:.1}%  ({:.1} / {:.1} GB)",
        mem.used_pct(), mem.used_kb() as f64 / 1_048_576.0, mem.total_kb as f64 / 1_048_576.0
    )));
    ml.add_css_class("h2");
    ml.set_halign(Align::Start);
    let bar = ProgressBar::new();
    bar.set_fraction((mem.used_pct() / 100.0).clamp(0.0, 1.0));
    let ul = Label::new(Some(&format!("Uptime  ·  {}", nexus_taskman::format_uptime(up))));
    ul.add_css_class("muted");
    ul.set_halign(Align::Start);
    card.append(&ml);
    card.append(&bar);
    card.append(&ul);
    wrap.append(&card);
    wrap
}

fn build_lock_screen(sw: Rc<dyn Fn(&str)>) -> GtkBox {
    let wrap = GtkBox::new(Orientation::Vertical, 12);
    wrap.set_valign(Align::Center);
    wrap.set_halign(Align::Center);

    let time = Label::new(Some(&live_time_only()));
    time.add_css_class("lock-time");
    let date = Label::new(Some(&live_date_only()));
    date.add_css_class("lock-date");
    date.set_margin_bottom(24);
    wrap.append(&time);
    wrap.append(&date);

    let card = GtkBox::new(Orientation::Vertical, 10);
    card.add_css_class("palette");
    card.set_size_request(290, -1);
    let inner = GtkBox::new(Orientation::Vertical, 10);
    inner.set_margin_top(20);
    inner.set_margin_bottom(20);
    inner.set_margin_start(20);
    inner.set_margin_end(20);
    inner.set_halign(Align::Center);

    let pass = Entry::new();
    pass.set_visibility(false);
    pass.set_placeholder_text(Some("Password"));
    pass.set_size_request(248, -1);
    let btn = Button::with_label("Unlock");
    btn.add_css_class("btn-primary");
    btn.set_size_request(248, -1);
    btn.connect_clicked(move |_| sw("desktop"));
    let bio = Label::new(Some("Fingerprint · IR Face ready"));
    bio.add_css_class("muted");

    inner.append(&pass);
    inner.append(&btn);
    inner.append(&bio);
    card.append(&inner);
    wrap.append(&card);
    wrap
}
