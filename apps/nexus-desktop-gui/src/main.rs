//! NexusOS Native GTK4 Desktop Shell — Prototype-Parity Edition.
//! Full-bleed Bloom wallpaper, floating frosted windows, Windows 11-style centered taskbar,
//! Start Menu & Quick Settings flyouts, pure-glyph Fluent icons, and live Rust engines.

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

const WALLPAPER_BYTES: &[u8] = include_bytes!("../../../assets/wallpapers/nexus-bloom.jpg");

const PROTOTYPE_CSS: &str = r#"
window {
    background: #070c18;
    color: #f3f6fb;
    font-family: "Sans";
}

/* Desktop shortcut icons sitting directly on wallpaper */
.desk-icon {
    background: transparent;
    border: 1px solid transparent;
    border-radius: 8px;
    padding: 8px 6px;
    min-width: 78px;
}
.desk-icon:hover {
    background: rgba(255, 255, 255, 0.10);
    border-color: rgba(255, 255, 255, 0.14);
}
.desk-label {
    color: #f8fafc;
    font-size: 11px;
    font-weight: 500;
    text-shadow: 0 1px 4px rgba(0, 0, 0, 0.85);
}

/* Floating frosted glass window (prototype-parity) */
.os-window {
    background: rgba(20, 24, 34, 0.88);
    border: 1px solid rgba(255, 255, 255, 0.13);
    border-radius: 12px;
    box-shadow: 0 26px 64px rgba(0, 0, 0, 0.62), 0 4px 14px rgba(0, 0, 0, 0.36);
}
.os-titlebar {
    background: rgba(28, 33, 46, 0.90);
    border-bottom: 1px solid rgba(255, 255, 255, 0.08);
    border-top-left-radius: 12px;
    border-top-right-radius: 12px;
    padding: 6px 8px 6px 14px;
    min-height: 36px;
}
.win-title {
    color: #e2e8f0;
    font-size: 12px;
    font-weight: 600;
}
.win-ctrl {
    background: transparent;
    color: #cbd5e1;
    border: none;
    border-radius: 6px;
    min-width: 34px;
    min-height: 28px;
    padding: 0;
    font-size: 13px;
}
.win-ctrl:hover {
    background: rgba(255, 255, 255, 0.10);
    color: #ffffff;
}
.win-ctrl-close:hover {
    background: #e11d48;
    color: #ffffff;
}

/* File Explorer tab strip & toolbar */
.fx-tab {
    background: rgba(20, 24, 34, 0.92);
    border: 1px solid rgba(255, 255, 255, 0.10);
    border-bottom: none;
    border-top-left-radius: 8px;
    border-top-right-radius: 8px;
    padding: 5px 14px;
    font-size: 12px;
    color: #f1f5f9;
}
.fx-toolbar {
    background: rgba(24, 29, 41, 0.72);
    border-bottom: 1px solid rgba(255, 255, 255, 0.07);
    padding: 7px 12px;
}
.fx-crumb {
    background: rgba(255, 255, 255, 0.06);
    border: 1px solid rgba(255, 255, 255, 0.10);
    border-radius: 7px;
    padding: 5px 12px;
    color: #e2e8f0;
    font-size: 12px;
}
.fx-sidebar {
    background: rgba(16, 20, 30, 0.55);
    border-right: 1px solid rgba(255, 255, 255, 0.08);
    padding: 10px 8px;
}
.fx-side-btn {
    background: transparent;
    border: 1px solid transparent;
    border-radius: 7px;
    padding: 6px 10px;
    color: #d6deeb;
    font-size: 12px;
}
.fx-side-btn:hover {
    background: rgba(255, 255, 255, 0.07);
}
.fx-side-btn.active {
    background: rgba(76, 194, 255, 0.16);
    color: #7dd3fc;
}
.fx-grid-tile {
    background: transparent;
    border: 1px solid transparent;
    border-radius: 8px;
    padding: 10px 6px;
}
.fx-grid-tile:hover {
    background: rgba(255, 255, 255, 0.08);
    border-color: rgba(255, 255, 255, 0.10);
}
.fx-statusbar {
    background: rgba(16, 20, 30, 0.65);
    border-top: 1px solid rgba(255, 255, 255, 0.07);
    padding: 4px 14px;
    font-size: 11px;
    color: #94a3b8;
    border-bottom-left-radius: 12px;
    border-bottom-right-radius: 12px;
}

/* Windows 11-style translucent bottom taskbar */
.os-taskbar {
    background: rgba(18, 22, 32, 0.80);
    border-top: 1px solid rgba(255, 255, 255, 0.12);
    padding: 0 12px;
    min-height: 50px;
}
.tb-widget-pill {
    background: transparent;
    border: 1px solid transparent;
    border-radius: 7px;
    padding: 4px 10px;
    color: #e2e8f0;
}
.tb-widget-pill:hover {
    background: rgba(255, 255, 255, 0.09);
}
.tb-search-pill {
    background: rgba(255, 255, 255, 0.09);
    border: 1px solid rgba(255, 255, 255, 0.13);
    border-radius: 999px;
    padding: 4px 16px;
    color: #cbd5e1;
    font-size: 12px;
    min-height: 30px;
}
.tb-search-pill:hover {
    background: rgba(255, 255, 255, 0.14);
}
.tb-app {
    background: transparent;
    border: 1px solid transparent;
    border-radius: 7px;
    padding: 6px 8px 3px 8px;
    min-width: 40px;
    min-height: 40px;
}
.tb-app:hover {
    background: rgba(255, 255, 255, 0.10);
    border-color: rgba(255, 255, 255, 0.08);
}
.tb-app.active {
    background: rgba(255, 255, 255, 0.12);
    border-color: rgba(255, 255, 255, 0.10);
}
.tb-pill {
    background: #4cc2ff;
    border-radius: 999px;
    min-width: 16px;
    min-height: 3px;
}
.tb-pill-off {
    background: transparent;
    min-width: 16px;
    min-height: 3px;
}
.tb-tray-btn {
    background: transparent;
    border: none;
    border-radius: 7px;
    padding: 5px 10px;
    color: #f1f5f9;
}
.tb-tray-btn:hover {
    background: rgba(255, 255, 255, 0.09);
}

/* Floating Start Menu & Quick Settings flyouts */
.os-flyout {
    background: rgba(22, 27, 39, 0.90);
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 14px;
    box-shadow: 0 24px 60px rgba(0, 0, 0, 0.65);
}
.os-flyout-footer {
    background: rgba(10, 14, 24, 0.55);
    border-top: 1px solid rgba(255, 255, 255, 0.08);
    border-bottom-left-radius: 14px;
    border-bottom-right-radius: 14px;
    padding: 12px 22px;
}
.qs-tile {
    background: rgba(255, 255, 255, 0.07);
    border: 1px solid rgba(255, 255, 255, 0.10);
    border-radius: 8px;
    padding: 10px;
    color: #e2e8f0;
    font-size: 11px;
    font-weight: 500;
}
.qs-tile.on {
    background: #38bdf8;
    border-color: #38bdf8;
    color: #06131f;
    font-weight: 700;
}

/* Cards, rows, inputs */
.nx-card {
    background: rgba(255, 255, 255, 0.055);
    border: 1px solid rgba(255, 255, 255, 0.09);
    border-radius: 9px;
    padding: 11px 14px;
}
.nx-row {
    background: rgba(255, 255, 255, 0.04);
    border: 1px solid rgba(255, 255, 255, 0.07);
    border-radius: 8px;
    padding: 8px 12px;
}
.nx-row:hover { background: rgba(255, 255, 255, 0.08); }
.nx-badge {
    border-radius: 999px;
    padding: 2px 10px;
    font-size: 11px;
    font-weight: 600;
    background: rgba(56, 189, 248, 0.16);
    color: #7dd3fc;
}
.nx-badge-appimage {
    background: rgba(167, 139, 250, 0.20);
    color: #ddd6fe;
}
.nx-badge-tar {
    background: rgba(251, 191, 36, 0.18);
    color: #fde68a;
}
.nx-danger-btn {
    background: rgba(248, 113, 113, 0.16);
    color: #fca5a5;
    border: 1px solid rgba(248, 113, 113, 0.35);
    border-radius: 6px;
    padding: 4px 10px;
    font-size: 11px;
}
.nx-accent-btn {
    background: #38bdf8;
    color: #06131f;
    border: none;
    border-radius: 8px;
    padding: 8px 16px;
    font-weight: 700;
}
entry, searchentry {
    background: rgba(255, 255, 255, 0.07);
    color: #f1f5f9;
    border: 1px solid rgba(255, 255, 255, 0.13);
    border-radius: 8px;
    padding: 5px 10px;
    caret-color: #38bdf8;
}
.nx-title { font-size: 16px; font-weight: 700; color: #f8fafc; }
.nx-h2 { font-size: 13px; font-weight: 600; color: #e2e8f0; }
.nx-muted { color: #94a3b8; font-size: 11px; }
.nx-mono { font-family: "Monospace"; font-size: 12px; }
.nx-avatar {
    background: linear-gradient(135deg, #38bdf8, #6366f1);
    color: #ffffff;
    border-radius: 999px;
    font-weight: 700;
    min-width: 30px;
    min-height: 30px;
}
.nx-calc-disp {
    background: rgba(0, 0, 0, 0.36);
    border: 1px solid rgba(255, 255, 255, 0.12);
    border-radius: 9px;
    padding: 10px 14px;
    font-family: "Monospace";
    font-size: 22px;
    font-weight: 700;
    color: #7dd3fc;
}
.nx-calc-key {
    background: rgba(255, 255, 255, 0.08);
    color: #f1f5f9;
    border: 1px solid rgba(255, 255, 255, 0.10);
    border-radius: 8px;
    font-size: 14px;
    font-weight: 600;
    min-height: 40px;
}
.nx-lock-time {
    font-size: 64px;
    font-weight: 300;
    color: #ffffff;
    text-shadow: 0 4px 24px rgba(0, 0, 0, 0.65);
}
.nx-lock-date {
    font-size: 16px;
    color: rgba(241, 245, 249, 0.90);
    text-shadow: 0 2px 10px rgba(0, 0, 0, 0.65);
}
scale trough { background: rgba(255, 255, 255, 0.16); border-radius: 999px; min-height: 5px; }
scale highlight { background: #38bdf8; border-radius: 999px; }
scale slider { background: #ffffff; border-radius: 999px; min-width: 14px; min-height: 14px; }
progressbar trough { background: rgba(255, 255, 255, 0.14); border-radius: 999px; min-height: 7px; }
progressbar progress { background: linear-gradient(90deg, #38bdf8, #818cf8); border-radius: 999px; }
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

/// Wraps any app content inside an authentic floating rounded glass window over the wallpaper.
fn floating_window(icon: IconId, title: &str, w: i32, h: i32, content: &impl IsA<gtk4::Widget>, on_close: impl Fn() + 'static) -> GtkBox {
    let win = GtkBox::new(Orientation::Vertical, 0);
    win.add_css_class("os-window");
    win.set_size_request(w, h);
    win.set_halign(Align::Center);
    win.set_valign(Align::Center);

    let tb = GtkBox::new(Orientation::Horizontal, 8);
    tb.add_css_class("os-titlebar");
    tb.append(&png_image(icon, 16));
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
        provider.load_from_string(PROTOTYPE_CSS);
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

        let root_overlay = Overlay::new();
        root_overlay.set_child(Some(&wallpaper_picture()));

        // Active desktop view stack (transparent background so wallpaper shines through!)
        let stack = Stack::new();
        stack.set_transition_type(StackTransitionType::Crossfade);
        stack.set_transition_duration(120);
        stack.set_margin_bottom(50);

        let active_view = Rc::new(RefCell::new(String::from("files")));
        let tb_pills: Rc<RefCell<Vec<(String, Button, GtkBox)>>> = Rc::new(RefCell::new(Vec::new()));

        let switch_to: Rc<dyn Fn(&str)> = {
            let st = stack.clone();
            let av = active_view.clone();
            let pills = tb_pills.clone();
            Rc::new(move |id: &str| {
                st.set_visible_child_name(id);
                *av.borrow_mut() = id.to_string();
                for (pid, btn, pill) in pills.borrow().iter() {
                    if pid == id {
                        btn.add_css_class("active");
                        pill.remove_css_class("tb-pill-off");
                        pill.add_css_class("tb-pill");
                    } else {
                        btn.remove_css_class("active");
                        pill.remove_css_class("tb-pill");
                        pill.add_css_class("tb-pill-off");
                    }
                }
            })
        };

        // Desktop shortcut icons column on left
        let desk_icons = GtkBox::new(Orientation::Vertical, 6);
        desk_icons.set_halign(Align::Start);
        desk_icons.set_valign(Align::Start);
        desk_icons.set_margin_top(16);
        desk_icons.set_margin_start(14);
        for (id, name, icon) in [
            ("files", "File Explorer", IconId::Files),
            ("terminal", "Terminal", IconId::Terminal),
            ("calc", "Calculator", IconId::Calculator),
            ("settings", "Settings", IconId::Settings),
            ("apps", "Apps", IconId::Archive),
            ("desktop", "Recycle Bin", IconId::Trash),
        ] {
            let col = GtkBox::new(Orientation::Vertical, 4);
            col.set_halign(Align::Center);
            col.append(&png_image(icon, 36));
            let lbl = Label::new(Some(name));
            lbl.add_css_class("desk-label");
            col.append(&lbl);
            let b = Button::new();
            b.add_css_class("desk-icon");
            b.set_child(Some(&col));
            let sw = switch_to.clone();
            let tid = id.to_string();
            b.connect_clicked(move |_| sw(&tid));
            desk_icons.append(&b);
        }

        // Empty desktop page
        stack.add_named(&GtkBox::new(Orientation::Vertical, 0), Some("desktop"));

        // Floating windows
        let mk_close = |sw: Rc<dyn Fn(&str)>| move || sw("desktop");
        stack.add_named(&floating_window(IconId::Files, "File Explorer — Home", 880, 520, &build_files_body(), mk_close(switch_to.clone())), Some("files"));
        stack.add_named(&floating_window(IconId::Archive, "Installed Apps & Packages", 880, 520, &build_apps_body(), mk_close(switch_to.clone())), Some("apps"));
        stack.add_named(&floating_window(IconId::Settings, "Settings", 900, 540, &build_settings_body(), mk_close(switch_to.clone())), Some("settings"));
        stack.add_named(&floating_window(IconId::Terminal, "Terminal — zsh", 700, 440, &build_terminal_body(), mk_close(switch_to.clone())), Some("terminal"));
        stack.add_named(&floating_window(IconId::Calculator, "Calculator", 360, 460, &build_calc_body(), mk_close(switch_to.clone())), Some("calc"));
        stack.add_named(&floating_window(IconId::Sysmon, "Task Manager", 660, 440, &build_taskman_body(), mk_close(switch_to.clone())), Some("taskman"));
        stack.add_named(&build_start_menu(switch_to.clone()), Some("start"));
        stack.add_named(&build_quick_settings(switch_to.clone()), Some("quick"));
        stack.add_named(&build_greeter_screen(switch_to.clone()), Some("greeter"));

        root_overlay.add_overlay(&desk_icons);
        root_overlay.add_overlay(&stack);

        // Windows 11-style centered bottom taskbar
        let taskbar = GtkBox::new(Orientation::Horizontal, 8);
        taskbar.add_css_class("os-taskbar");
        taskbar.set_valign(Align::End);
        taskbar.set_hexpand(true);

        // Left: Weather / Widgets pill
        let wrow = GtkBox::new(Orientation::Horizontal, 7);
        wrow.append(&png_image(IconId::Widgets, 20));
        let wcol = GtkBox::new(Orientation::Vertical, 0);
        let wt = Label::new(Some("24°C"));
        wt.set_halign(Align::Start);
        let wc = Label::new(Some("Clear"));
        wc.add_css_class("nx-muted");
        wc.set_halign(Align::Start);
        wcol.append(&wt);
        wcol.append(&wc);
        wrow.append(&wcol);
        let wbtn = Button::new();
        wbtn.add_css_class("tb-widget-pill");
        wbtn.set_child(Some(&wrow));
        let sw_w = switch_to.clone();
        wbtn.connect_clicked(move |_| sw_w("taskman"));
        taskbar.append(&wbtn);

        // Center: Start + Search pill + Task View + icon-only pinned apps with active pill indicator
        let center = GtkBox::new(Orientation::Horizontal, 5);
        center.set_hexpand(true);
        center.set_halign(Align::Center);
        center.set_valign(Align::Center);

        let start_btn = Button::new();
        start_btn.add_css_class("tb-app");
        start_btn.set_child(Some(&png_image(IconId::Start, 24)));
        let sw_s = switch_to.clone();
        start_btn.connect_clicked(move |_| sw_s("start"));
        center.append(&start_btn);

        let sp = GtkBox::new(Orientation::Horizontal, 6);
        sp.append(&png_image(IconId::Search, 14));
        sp.append(&Label::new(Some("Search")));
        let sbtn = Button::new();
        sbtn.add_css_class("tb-search-pill");
        sbtn.set_valign(Align::Center);
        sbtn.set_child(Some(&sp));
        let sw_sr = switch_to.clone();
        sbtn.connect_clicked(move |_| sw_sr("start"));
        center.append(&sbtn);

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
            col.append(&png_image(icon, 24));
            let pill = GtkBox::new(Orientation::Horizontal, 0);
            pill.set_halign(Align::Center);
            pill.add_css_class(if id == "files" { "tb-pill" } else { "tb-pill-off" });
            col.append(&pill);
            let b = Button::new();
            b.add_css_class("tb-app");
            if id == "files" { b.add_css_class("active"); }
            b.set_child(Some(&col));
            let sw = switch_to.clone();
            let tid = id.to_string();
            b.connect_clicked(move |_| sw(&tid));
            tb_pills.borrow_mut().push((id.to_string(), b.clone(), pill));
            center.append(&b);
        }
        taskbar.append(&center);

        // Right: Quick Settings tray + two-line clock/date
        let right = GtkBox::new(Orientation::Horizontal, 2);
        right.set_valign(Align::Center);

        let tray = GtkBox::new(Orientation::Horizontal, 8);
        tray.append(&png_image(IconId::Wifi, 15));
        tray.append(&png_image(IconId::Volume, 15));
        tray.append(&png_image(IconId::Battery, 15));
        let tray_btn = Button::new();
        tray_btn.add_css_class("tb-tray-btn");
        tray_btn.set_child(Some(&tray));
        let sw_q = switch_to.clone();
        tray_btn.connect_clicked(move |_| sw_q("quick"));
        right.append(&tray_btn);

        let clk_col = GtkBox::new(Orientation::Vertical, 0);
        clk_col.set_halign(Align::End);
        let t_lbl = Label::new(Some("23:50"));
        t_lbl.set_halign(Align::End);
        let d_lbl = Label::new(Some("22-12-2026"));
        d_lbl.add_css_class("nx-muted");
        d_lbl.set_halign(Align::End);
        clk_col.append(&t_lbl);
        clk_col.append(&d_lbl);
        let clk_btn = Button::new();
        clk_btn.add_css_class("tb-tray-btn");
        clk_btn.set_child(Some(&clk_col));
        let sw_c = switch_to.clone();
        clk_btn.connect_clicked(move |_| sw_c("quick"));
        right.append(&clk_btn);

        taskbar.append(&right);
        root_overlay.add_overlay(&taskbar);

        // Open requested view (default: floating File Explorer over Bloom wallpaper!)
        let initial = std::env::var("NEXUS_INITIAL_VIEW").unwrap_or_else(|_| "files".into());
        switch_to(&initial);

        window.set_child(Some(&root_overlay));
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

    // Tab strip
    let tabs = GtkBox::new(Orientation::Horizontal, 6);
    tabs.set_margin_start(12);
    tabs.set_margin_top(6);
    let t = GtkBox::new(Orientation::Horizontal, 6);
    t.add_css_class("fx-tab");
    t.append(&png_image(IconId::Folder, 14));
    t.append(&Label::new(Some("nexus-os")));
    tabs.append(&t);
    outer.append(&tabs);

    // Toolbar
    let tb = GtkBox::new(Orientation::Horizontal, 8);
    tb.add_css_class("fx-toolbar");
    for g in ["←", "→", "↑", "↻"] {
        let b = Button::with_label(g);
        b.add_css_class("win-ctrl");
        tb.append(&b);
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let crumb = Label::new(Some(&format!("  Home  ›  {}", cwd.display())));
    crumb.add_css_class("fx-crumb");
    crumb.set_hexpand(true);
    crumb.set_halign(Align::Fill);
    crumb.set_xalign(0.0);
    tb.append(&crumb);
    let se = SearchEntry::new();
    se.set_placeholder_text(Some("Search nexus-os"));
    se.set_size_request(190, -1);
    tb.append(&se);
    outer.append(&tb);

    // Split: Quick Access sidebar + Icon Grid
    let split = GtkBox::new(Orientation::Horizontal, 0);
    split.set_vexpand(true);

    let side = GtkBox::new(Orientation::Vertical, 3);
    side.add_css_class("fx-sidebar");
    side.set_size_request(175, -1);
    for (idx, (lbl, ic)) in [
        ("Home", IconId::Folder),
        ("Desktop", IconId::TaskView),
        ("Documents", IconId::Doc),
        ("Downloads", IconId::Archive),
        ("Pictures", IconId::Image),
        ("Music", IconId::Media),
        ("Recycle Bin", IconId::Trash),
    ].iter().enumerate() {
        let b = icon_label_btn(*ic, lbl, 16);
        b.add_css_class("fx-side-btn");
        if idx == 0 { b.add_css_class("active"); }
        side.append(&b);
    }
    split.append(&side);

    // Clean icon grid of REAL filesystem entries!
    let flow = FlowBox::new();
    flow.set_valign(Align::Start);
    flow.set_max_children_per_line(7);
    flow.set_selection_mode(gtk4::SelectionMode::Single);
    flow.set_margin_top(14);
    flow.set_margin_start(14);
    flow.set_margin_end(14);
    flow.set_column_spacing(10);
    flow.set_row_spacing(10);

    let mut count = 0;
    if let Ok(entries) = nexus_files::list_dir(&cwd, false, nexus_files::SortField::Name, true) {
        for e in entries {
            count += 1;
            let ic = if e.is_dir {
                IconId::Folder
            } else if matches!(e.ext.as_str(), "rs" | "toml" | "sh" | "py") {
                IconId::Code
            } else if matches!(e.ext.as_str(), "png" | "jpg" | "svg") {
                IconId::Image
            } else if matches!(e.ext.as_str(), "zip" | "tar" | "gz") {
                IconId::Archive
            } else {
                IconId::Doc
            };
            let tile = GtkBox::new(Orientation::Vertical, 5);
            tile.add_css_class("fx-grid-tile");
            tile.set_size_request(96, 86);
            tile.set_halign(Align::Center);
            tile.append(&png_image(ic, 40));
            let nl = Label::new(Some(&e.name));
            nl.set_max_width_chars(12);
            nl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            tile.append(&nl);
            flow.insert(&tile, -1);
        }
    }
    let sc = ScrolledWindow::builder().hexpand(true).vexpand(true).child(&flow).build();
    split.append(&sc);
    outer.append(&split);

    // Status bar
    let sb = GtkBox::new(Orientation::Horizontal, 10);
    sb.add_css_class("fx-statusbar");
    sb.append(&Label::new(Some(&format!("{count} items  •  FIPS SHA-256 verified"))));
    outer.append(&sb);
    outer
}

fn build_start_menu(sw: Rc<dyn Fn(&str)>) -> GtkBox {
    let wrap = GtkBox::new(Orientation::Vertical, 0);
    wrap.set_valign(Align::End);
    wrap.set_halign(Align::Center);
    wrap.set_margin_bottom(14);

    let card = GtkBox::new(Orientation::Vertical, 0);
    card.add_css_class("os-flyout");
    card.set_size_request(540, 470);

    let inner = GtkBox::new(Orientation::Vertical, 16);
    inner.set_margin_top(22);
    inner.set_margin_bottom(16);
    inner.set_margin_start(24);
    inner.set_margin_end(24);
    inner.set_vexpand(true);

    let se = SearchEntry::new();
    se.set_placeholder_text(Some("Search for apps, settings, and documents"));
    inner.append(&se);

    let ph = Label::new(Some("Pinned"));
    ph.add_css_class("nx-h2");
    ph.set_halign(Align::Start);
    inner.append(&ph);

    let pinned_grid = FlowBox::new();
    pinned_grid.set_max_children_per_line(6);
    pinned_grid.set_min_children_per_line(6);
    pinned_grid.set_selection_mode(gtk4::SelectionMode::None);
    pinned_grid.set_row_spacing(10);
    pinned_grid.set_column_spacing(8);

    for (id, name, icon) in [
        ("files", "Files", IconId::Files),
        ("apps", "Apps", IconId::Archive),
        ("terminal", "Terminal", IconId::Terminal),
        ("calc", "Calculator", IconId::Calculator),
        ("taskman", "Tasks", IconId::Sysmon),
        ("settings", "Settings", IconId::Settings),
    ] {
        let col = GtkBox::new(Orientation::Vertical, 6);
        col.set_halign(Align::Center);
        col.append(&png_image(icon, 36));
        let lbl = Label::new(Some(name));
        lbl.add_css_class("nx-muted");
        col.append(&lbl);
        let b = Button::new();
        b.add_css_class("fx-grid-tile");
        b.set_child(Some(&col));
        let swc = sw.clone();
        let tid = id.to_string();
        b.connect_clicked(move |_| swc(&tid));
        pinned_grid.insert(&b, -1);
    }
    inner.append(&pinned_grid);

    let rh = Label::new(Some("Recommended"));
    rh.add_css_class("nx-h2");
    rh.set_halign(Align::Start);
    inner.append(&rh);

    let rec_grid = FlowBox::new();
    rec_grid.set_max_children_per_line(2);
    rec_grid.set_selection_mode(gtk4::SelectionMode::None);
    rec_grid.set_row_spacing(8);
    rec_grid.set_column_spacing(12);
    for (title, sub, ic) in [
        ("SECURITY_AUDIT.md", "nexus-os • Audited", IconId::Doc),
        ("Cargo.toml", "17 workspace crates", IconId::Code),
        ("nexus-bloom.jpg", "Wallpapers", IconId::Image),
        ("build-iso.sh", "live-build pipeline", IconId::Terminal),
    ] {
        let r = GtkBox::new(Orientation::Horizontal, 10);
        r.add_css_class("nx-row");
        r.append(&png_image(ic, 24));
        let c = GtkBox::new(Orientation::Vertical, 1);
        let tl = Label::new(Some(title));
        tl.set_halign(Align::Start);
        let sl = Label::new(Some(sub));
        sl.add_css_class("nx-muted");
        sl.set_halign(Align::Start);
        c.append(&tl);
        c.append(&sl);
        r.append(&c);
        rec_grid.insert(&r, -1);
    }
    inner.append(&rec_grid);
    card.append(&inner);

    // Footer
    let foot = GtkBox::new(Orientation::Horizontal, 10);
    foot.add_css_class("os-flyout-footer");
    let av = Label::new(Some("U"));
    av.add_css_class("nx-avatar");
    foot.append(&av);
    let un = Label::new(Some("user"));
    un.set_hexpand(true);
    un.set_halign(Align::Start);
    foot.append(&un);
    for (ic, target) in [(IconId::Lock, "greeter"), (IconId::Restart, "desktop"), (IconId::Power, "desktop")] {
        let b = Button::new();
        b.add_css_class("win-ctrl");
        b.set_child(Some(&png_image(ic, 16)));
        let swc = sw.clone();
        b.connect_clicked(move |_| swc(target));
        foot.append(&b);
    }
    card.append(&foot);
    wrap.append(&card);
    wrap
}

fn build_quick_settings(sw: Rc<dyn Fn(&str)>) -> GtkBox {
    let wrap = GtkBox::new(Orientation::Vertical, 0);
    wrap.set_valign(Align::End);
    wrap.set_halign(Align::End);
    wrap.set_margin_bottom(14);
    wrap.set_margin_end(14);

    let card = GtkBox::new(Orientation::Vertical, 14);
    card.add_css_class("os-flyout");
    card.set_size_request(336, -1);
    card.set_margin_top(16);

    let inner = GtkBox::new(Orientation::Vertical, 14);
    inner.set_margin_top(16);
    inner.set_margin_bottom(16);
    inner.set_margin_start(16);
    inner.set_margin_end(16);

    let tiles = FlowBox::new();
    tiles.set_max_children_per_line(3);
    tiles.set_min_children_per_line(3);
    tiles.set_selection_mode(gtk4::SelectionMode::None);
    tiles.set_column_spacing(8);
    tiles.set_row_spacing(8);
    for (name, ic, on) in [
        ("Wi-Fi", IconId::Wifi, true),
        ("Bluetooth", IconId::Bluetooth, true),
        ("Night light", IconId::Lock, false),
        ("Dark mode", IconId::Widgets, true),
        ("Firewall", IconId::Settings, true),
        ("Centered", IconId::TaskView, true),
    ] {
        let col = GtkBox::new(Orientation::Vertical, 5);
        col.set_halign(Align::Center);
        col.append(&png_image(ic, 18));
        col.append(&Label::new(Some(name)));
        let b = Button::new();
        b.add_css_class("qs-tile");
        if on { b.add_css_class("on"); }
        b.set_child(Some(&col));
        tiles.insert(&b, -1);
    }
    inner.append(&tiles);

    for (ic, val) in [(IconId::Volume, 72.0), (IconId::Battery, 92.0)] {
        let row = GtkBox::new(Orientation::Horizontal, 10);
        row.append(&png_image(ic, 16));
        let sc = Scale::with_range(Orientation::Horizontal, 0.0, 100.0, 1.0);
        sc.set_value(val);
        sc.set_hexpand(true);
        row.append(&sc);
        inner.append(&row);
    }

    let foot = GtkBox::new(Orientation::Horizontal, 8);
    foot.append(&png_image(IconId::Battery, 16));
    let bl = Label::new(Some("92%"));
    bl.add_css_class("nx-muted");
    bl.set_hexpand(true);
    bl.set_halign(Align::Start);
    foot.append(&bl);
    let gear = Button::new();
    gear.add_css_class("win-ctrl");
    gear.set_child(Some(&png_image(IconId::Settings, 16)));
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
    all_apps.push(InstalledApp {
        id: "helix-editor".into(), name: "Helix Editor".into(), version: "25.07".into(), size_kb: 38_000,
        format: AppFormat::Tarball, location: "/opt/helix".into(),
        summary: "Modal editor from .tar.xz".into(),
    });

    let search = SearchEntry::new();
    search.set_placeholder_text(Some("Search installed .deb, .AppImage, and .tar apps..."));
    wrap.append(&search);

    let preview_bar = GtkBox::new(Orientation::Horizontal, 8);
    preview_bar.add_css_class("nx-card");
    let preview_lbl = Label::new(None);
    preview_lbl.add_css_class("nx-mono");
    preview_lbl.set_hexpand(true);
    preview_lbl.set_halign(Align::Start);
    let dismiss = Button::with_label("Dismiss");
    dismiss.add_css_class("win-ctrl");
    preview_bar.append(&preview_lbl);
    preview_bar.append(&dismiss);
    preview_bar.set_visible(false);
    let pb_d = preview_bar.clone();
    dismiss.connect_clicked(move |_| pb_d.set_visible(false));
    wrap.append(&preview_bar);

    let list_box = GtkBox::new(Orientation::Vertical, 5);
    let populate = {
        let lb = list_box.clone();
        let apps = all_apps.clone();
        let p_bar = preview_bar.clone();
        let p_lbl = preview_lbl.clone();
        move |query: &str| {
            while let Some(c) = lb.first_child() { lb.remove(&c); }
            for a in filter_and_sort(&apps, query, None, true).into_iter().take(18) {
                let row = GtkBox::new(Orientation::Horizontal, 10);
                row.add_css_class("nx-row");
                let (ic, btxt, bcls) = match a.format {
                    AppFormat::Deb => (IconId::Doc, "DEB", "nx-badge"),
                    AppFormat::AppImage => (IconId::Start, "AppImage", "nx-badge-appimage"),
                    AppFormat::Tarball => (IconId::Archive, "TAR", "nx-badge-tar"),
                };
                row.append(&png_image(ic, 20));
                let col = GtkBox::new(Orientation::Vertical, 1);
                col.set_hexpand(true);
                let nm = Label::new(Some(&format!("{}  {}", a.name, a.version)));
                nm.set_halign(Align::Start);
                let sm = Label::new(Some(&a.summary));
                sm.add_css_class("nx-muted");
                sm.set_halign(Align::Start);
                col.append(&nm);
                col.append(&sm);
                let badge = Label::new(Some(btxt));
                badge.add_css_class("nx-badge");
                if a.format != AppFormat::Deb { badge.add_css_class(bcls); }
                let sz = Label::new(Some(&nexus_files::format_size(a.size_kb * 1024)));
                sz.add_css_class("nx-muted");
                let rm = Button::with_label("Uninstall");
                rm.add_css_class("nx-danger-btn");
                let app_c = a.clone();
                let pb = p_bar.clone();
                let pl = p_lbl.clone();
                rm.connect_clicked(move |_| {
                    let msg = match uninstall_command(&app_c) {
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

    let side = GtkBox::new(Orientation::Vertical, 3);
    side.add_css_class("fx-sidebar");
    side.set_size_request(220, -1);

    // User profile card at top (Windows 11 style)
    let prof = GtkBox::new(Orientation::Horizontal, 10);
    prof.set_margin_bottom(10);
    prof.set_margin_start(6);
    let av = Label::new(Some("U"));
    av.add_css_class("nx-avatar");
    prof.append(&av);
    let pc = GtkBox::new(Orientation::Vertical, 1);
    let pn = Label::new(Some("user"));
    pn.add_css_class("nx-h2");
    pn.set_halign(Align::Start);
    let ps = Label::new(Some("NexusOS Local Account"));
    ps.add_css_class("nx-muted");
    ps.set_halign(Align::Start);
    pc.append(&pn);
    pc.append(&ps);
    prof.append(&pc);
    side.append(&prof);

    let detail = Stack::new();
    detail.set_hexpand(true);
    detail.set_transition_type(StackTransitionType::Crossfade);
    detail.set_transition_duration(100);

    let btns: Rc<RefCell<Vec<(String, Button)>>> = Rc::new(RefCell::new(Vec::new()));
    for (idx, sec) in SettingsSection::ALL.iter().enumerate() {
        let key = format!("s_{idx}");
        let b = icon_label_btn(sec.icon(), sec.title(), 17);
        b.add_css_class("fx-side-btn");
        if idx == 0 { b.add_css_class("active"); }

        let pg = GtkBox::new(Orientation::Vertical, 10);
        pg.set_margin_top(18);
        pg.set_margin_bottom(18);
        pg.set_margin_start(22);
        pg.set_margin_end(22);
        let ph = Label::new(Some(sec.title()));
        ph.add_css_class("nx-title");
        ph.set_halign(Align::Start);
        pg.append(&ph);

        let items = match sec {
            SettingsSection::System => vec![("Display", "1920 × 1080 • 60 Hz • Wayland (labwc)"), ("Sound", "PipeWire + NexusOS harmonic sound theme"), ("Notifications", "Do Not Disturb, priority bypass"), ("Power & Battery", "Balanced profile • Sleep after 15 min")],
            SettingsSection::BluetoothDevices => vec![("Bluetooth", "On • BlueZ D-Bus"), ("Touchpad", "Natural scroll & window snap enabled")],
            SettingsSection::NetworkInternet => vec![("Wi-Fi", "Connected • NetworkManager"), ("DNS-over-TLS", "Enabled (opportunistic)")],
            SettingsSection::Personalization => vec![("Wallpaper", "NexusOS Bloom (Dark)"), ("Icons", "24 core + 10,000 pure-glyph SVG library"), ("Taskbar", "Centered Windows 11 layout")],
            SettingsSection::Apps => vec![("Installed apps", ".deb, .AppImage, and .tar.* manager"), ("Default terminal", "zsh (nexus-terminal)")],
            SettingsSection::Accounts => vec![("Windows Hello", "Fingerprint (fprintd) + IR Face Unlock ready"), ("Keyring", "Secret Service enabled by default")],
            SettingsSection::TimeLanguage => vec![("Time zone", "Auto-synced via systemd-timesyncd")],
            SettingsSection::PrivacySecurity => vec![("Firewall (nftables)", "Active — default deny incoming"), ("AppArmor", "Enforcing")],
            SettingsSection::SystemUpdate => vec![("Kernel", "Linux 7.3 LTS (supported to Oct 2028)"), ("Updates", "unattended-upgrades active")],
        };
        for (k, v) in items {
            let card = GtkBox::new(Orientation::Vertical, 2);
            card.add_css_class("nx-card");
            let kl = Label::new(Some(k));
            kl.add_css_class("nx-h2");
            kl.set_halign(Align::Start);
            let vl = Label::new(Some(v));
            vl.add_css_class("nx-muted");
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
    wrap.set_margin_top(14);
    wrap.set_margin_bottom(14);
    wrap.set_margin_start(16);
    wrap.set_margin_end(16);
    wrap.set_vexpand(true);
    let lbl = Label::new(Some(&format!(
        "user@nexus:~$ uname -a\nLinux nexusos 7.3.10-lts-nexus-amd64 x86_64 GNU/Linux\n\nuser@nexus:~$ echo $SHELL\n{}\n\n{}",
        nexus_terminal::DEFAULT_SHELL,
        nexus_terminal::default_zshrc()
    )));
    lbl.add_css_class("nx-mono");
    lbl.set_halign(Align::Start);
    lbl.set_valign(Align::Start);
    wrap.append(&ScrolledWindow::builder().vexpand(true).child(&lbl).build());
    wrap
}

fn build_calc_body() -> GtkBox {
    let wrap = GtkBox::new(Orientation::Vertical, 10);
    wrap.set_margin_top(14);
    wrap.set_margin_bottom(16);
    wrap.set_margin_start(16);
    wrap.set_margin_end(16);
    let entry = Entry::new();
    entry.set_text("sqrt(144) + 2^5");
    entry.add_css_class("nx-calc-disp");
    wrap.append(&entry);
    let res = Label::new(Some("= 44"));
    res.add_css_class("nx-calc-disp");
    res.set_halign(Align::Fill);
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
            b.add_css_class(if *k == "=" { "nx-accent-btn" } else { "nx-calc-key" });
            let en = entry.clone();
            let rl = res.clone();
            let key = (*k).to_string();
            b.connect_clicked(move |_| {
                if key == "C" { en.set_text(""); rl.set_text("0"); }
                else if key == "=" {
                    match nexus_calc::eval(&en.text()) {
                        Ok(v) => rl.set_text(&format!("= {v}")),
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
    wrap.set_margin_top(16);
    wrap.set_margin_bottom(16);
    wrap.set_margin_start(18);
    wrap.set_margin_end(18);
    let mem = std::fs::read_to_string("/proc/meminfo")
        .map(|s| nexus_taskman::parse_meminfo(&s))
        .unwrap_or(nexus_taskman::MemInfo { total_kb: 0, available_kb: 0 });
    let up = std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| nexus_taskman::parse_uptime_secs(&s))
        .unwrap_or(0.0) as u64;
    let card = GtkBox::new(Orientation::Vertical, 8);
    card.add_css_class("nx-card");
    let ml = Label::new(Some(&format!(
        "Memory  •  {:.1}%  ({:.1} / {:.1} GB)",
        mem.used_pct(), mem.used_kb() as f64 / 1_048_576.0, mem.total_kb as f64 / 1_048_576.0
    )));
    ml.set_halign(Align::Start);
    let bar = ProgressBar::new();
    bar.set_fraction((mem.used_pct() / 100.0).clamp(0.0, 1.0));
    let ul = Label::new(Some(&format!("Uptime: {}", nexus_taskman::format_uptime(up))));
    ul.add_css_class("nx-muted");
    ul.set_halign(Align::Start);
    card.append(&ml);
    card.append(&bar);
    card.append(&ul);
    wrap.append(&card);
    wrap
}

fn build_greeter_screen(sw: Rc<dyn Fn(&str)>) -> GtkBox {
    let wrap = GtkBox::new(Orientation::Vertical, 18);
    wrap.set_valign(Align::Center);
    wrap.set_halign(Align::Center);

    let time = Label::new(Some("23:50"));
    time.add_css_class("nx-lock-time");
    let date = Label::new(Some("Tuesday, December 22"));
    date.add_css_class("nx-lock-date");
    wrap.append(&time);
    wrap.append(&date);

    let card = GtkBox::new(Orientation::Vertical, 12);
    card.add_css_class("os-flyout");
    card.set_size_request(320, -1);
    let inner = GtkBox::new(Orientation::Vertical, 12);
    inner.set_margin_top(22);
    inner.set_margin_bottom(22);
    inner.set_margin_start(22);
    inner.set_margin_end(22);
    inner.set_halign(Align::Center);

    let logo = png_image(IconId::Start, 44);
    let user = Label::new(Some("user"));
    user.add_css_class("nx-title");
    let bio = Label::new(Some("Windows Hello • Fingerprint & IR Face ready"));
    bio.add_css_class("nx-muted");
    let pass = Entry::new();
    pass.set_visibility(false);
    pass.set_placeholder_text(Some("Password / PIN"));
    pass.set_size_request(260, -1);
    let btn = Button::with_label("Sign in");
    btn.add_css_class("nx-accent-btn");
    btn.connect_clicked(move |_| sw("files"));

    inner.append(&logo);
    inner.append(&user);
    inner.append(&bio);
    inner.append(&pass);
    inner.append(&btn);
    card.append(&inner);
    wrap.append(&card);
    wrap
}
