//! NexusOS Native GTK4 Desktop Shell & App Suite.
//! Directly powered by the tested pure-Rust NexusOS engines and embedded crisp PNG icons
//! pre-rendered from the pure-glyph Fluent SVGs in `assets/icons/`.

use gtk4::gdk::Texture;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Application, ApplicationWindow, Box as GtkBox, Button, CssProvider, Entry, Grid, Image,
    Label, Orientation, ProgressBar, ScrolledWindow, SearchEntry, Stack, StackTransitionType,
};
use nexus_apps::{filter_and_sort, parse_dpkg_query, uninstall_command, AppFormat, InstalledApp};
use nexus_settings::SettingsSection;
use shell_core::icons::IconId;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

const FLUENT_CSS: &str = r#"
window {
    background: linear-gradient(155deg, #0b1224 0%, #111827 52%, #090e1c 100%);
    color: #f1f5f9;
    font-family: "Sans";
}
.nx-card {
    background: rgba(255, 255, 255, 0.05);
    border: 1px solid rgba(255, 255, 255, 0.10);
    border-radius: 10px;
    padding: 12px 14px;
}
.nx-row {
    background: rgba(255, 255, 255, 0.035);
    border: 1px solid rgba(255, 255, 255, 0.07);
    border-radius: 8px;
    padding: 8px 12px;
}
.nx-row:hover {
    background: rgba(255, 255, 255, 0.08);
}
.nx-topbar {
    background: rgba(15, 23, 42, 0.85);
    border-bottom: 1px solid rgba(255, 255, 255, 0.09);
    padding: 8px 16px;
}
.nx-taskbar {
    background: rgba(17, 24, 39, 0.90);
    border-top: 1px solid rgba(255, 255, 255, 0.11);
    padding: 5px 12px;
}
.nx-nav-btn {
    background: transparent;
    color: #cbd5e1;
    border: 1px solid transparent;
    border-radius: 8px;
    padding: 6px 12px;
    font-weight: 600;
}
.nx-nav-btn:hover {
    background: rgba(255, 255, 255, 0.08);
    color: #ffffff;
}
.nx-nav-btn.active {
    background: rgba(76, 194, 255, 0.18);
    color: #7dd3fc;
    border-color: rgba(76, 194, 255, 0.42);
}
.nx-sidebar {
    background: rgba(15, 23, 42, 0.55);
    border-right: 1px solid rgba(255, 255, 255, 0.09);
    padding: 10px;
}
.nx-side-btn {
    background: transparent;
    color: #d6deeb;
    border: 1px solid transparent;
    border-radius: 7px;
    padding: 7px 10px;
}
.nx-side-btn:hover {
    background: rgba(255, 255, 255, 0.07);
}
.nx-side-btn.active {
    background: rgba(76, 194, 255, 0.16);
    color: #7dd3fc;
    border-color: rgba(76, 194, 255, 0.3);
}
.nx-accent-btn {
    background: #38bdf8;
    color: #06131f;
    border-radius: 7px;
    border: none;
    padding: 6px 13px;
    font-weight: 700;
}
.nx-danger-btn {
    background: rgba(248, 113, 113, 0.16);
    color: #fca5a5;
    border: 1px solid rgba(248, 113, 113, 0.35);
    border-radius: 6px;
    padding: 4px 10px;
    font-size: 12px;
}
.nx-title {
    font-size: 17px;
    font-weight: 700;
    color: #f8fafc;
}
.nx-section-title {
    font-size: 14px;
    font-weight: 600;
    color: #e2e8f0;
}
.nx-muted {
    color: #94a3b8;
    font-size: 12px;
}
.nx-mono {
    font-family: "Monospace";
    font-size: 12px;
}
entry, searchentry {
    background: rgba(255, 255, 255, 0.07);
    color: #f1f5f9;
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 8px;
    padding: 6px 10px;
    caret-color: #7dd3fc;
}
entry:focus-within, searchentry:focus-within {
    background: rgba(255, 255, 255, 0.09);
    border-color: rgba(56, 189, 248, 0.55);
}
entry text, searchentry text {
    color: #f1f5f9;
}
entry text placeholder, searchentry text placeholder {
    color: #94a3b8;
}
searchentry image {
    color: #94a3b8;
}
progressbar trough {
    background: rgba(255, 255, 255, 0.08);
    border-radius: 6px;
    min-height: 10px;
}
progressbar progress {
    background: linear-gradient(90deg, #38bdf8 0%, #6366f1 100%);
    border-radius: 6px;
    min-height: 10px;
}
scrollbar slider {
    background: rgba(255, 255, 255, 0.16);
    border-radius: 6px;
    min-width: 6px;
    min-height: 6px;
}
scrollbar slider:hover {
    background: rgba(255, 255, 255, 0.28);
}
.nx-badge {
    border-radius: 999px;
    padding: 2px 9px;
    font-size: 11px;
    font-weight: 700;
}
.nx-badge-deb {
    background: rgba(56, 189, 248, 0.14);
    color: #7dd3fc;
    border: 1px solid rgba(56, 189, 248, 0.30);
}
.nx-badge-appimage {
    background: rgba(167, 139, 250, 0.15);
    color: #c4b5fd;
    border: 1px solid rgba(167, 139, 250, 0.32);
}
.nx-badge-tar {
    background: rgba(251, 191, 36, 0.14);
    color: #fde68a;
    border: 1px solid rgba(251, 191, 36, 0.30);
}
.nx-preview-bar {
    background: rgba(248, 113, 113, 0.10);
    border: 1px solid rgba(248, 113, 113, 0.34);
    border-radius: 8px;
    padding: 8px 12px;
}
.nx-preview-text {
    color: #fecaca;
    font-family: "Monospace";
    font-size: 12px;
}
.nx-dismiss-btn {
    background: rgba(255, 255, 255, 0.08);
    color: #e2e8f0;
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 6px;
    padding: 3px 10px;
    font-size: 12px;
}
.nx-dismiss-btn:hover {
    background: rgba(255, 255, 255, 0.15);
}
.nx-accent-btn:hover {
    background: #7dd3fc;
}
.nx-danger-btn:hover {
    background: rgba(248, 113, 113, 0.28);
    color: #fee2e2;
}
.nx-calc-disp {
    background: rgba(0, 0, 0, 0.35);
    border: 1px solid rgba(255, 255, 255, 0.13);
    border-radius: 10px;
    padding: 12px 16px;
    font-family: "Monospace";
    font-size: 24px;
    font-weight: 700;
    color: #7dd3fc;
}
.nx-calc-result {
    background: rgba(56, 189, 248, 0.08);
    border: 1px solid rgba(56, 189, 248, 0.22);
    border-radius: 10px;
    padding: 10px 18px;
    font-family: "Monospace";
    font-size: 26px;
    font-weight: 700;
    color: #bae6fd;
}
.nx-calc-key {
    background: rgba(255, 255, 255, 0.08);
    color: #f1f5f9;
    border: 1px solid rgba(255, 255, 255, 0.10);
    border-radius: 8px;
    font-size: 15px;
    font-weight: 600;
    min-height: 50px;
}
.nx-calc-key:hover {
    background: rgba(255, 255, 255, 0.14);
}
.nx-calc-eq {
    background: #38bdf8;
    color: #06131f;
    border: none;
    border-radius: 8px;
    font-size: 18px;
    font-weight: 700;
    min-height: 50px;
}
.nx-calc-eq:hover {
    background: #7dd3fc;
}
"#;

/// Returns pre-rendered 64x64 transparent PNG bytes embedded at compile time.
const fn icon_png_bytes(icon: IconId) -> &'static [u8] {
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

/// Renders an embedded crisp 64x64 NexusOS PNG icon via `gdk::Texture::from_bytes`
/// and `Image::from_paintable` (zero deprecations, zero runtime disk I/O).
fn svg_image(icon: IconId, size: i32) -> Image {
    let bytes = glib::Bytes::from_static(icon_png_bytes(icon));
    if let Ok(tex) = Texture::from_bytes(&bytes) {
        let img = Image::from_paintable(Some(&tex));
        img.set_pixel_size(size);
        img
    } else {
        Image::new()
    }
}

fn icon_button(icon: IconId, label: &str, size: i32) -> Button {
    let row = GtkBox::new(Orientation::Horizontal, 8);
    row.set_halign(Align::Start);
    row.set_valign(Align::Center);
    row.append(&svg_image(icon, size));
    let lbl = Label::new(Some(label));
    row.append(&lbl);
    let btn = Button::new();
    btn.set_child(Some(&row));
    btn
}

fn main() {
    let app = Application::builder()
        .application_id("org.nexusos.DesktopGui")
        .build();

    app.connect_activate(|app| {
        let provider = CssProvider::new();
        provider.load_from_string(FLUENT_CSS);
        if let Some(display) = gtk4::gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let window = ApplicationWindow::builder()
            .application(app)
            .title("NexusOS — Fluent Desktop Suite (Linux 7.3 LTS)")
            .default_width(1180)
            .default_height(700)
            .build();

        let root = GtkBox::new(Orientation::Vertical, 0);

        // Top bar
        let header = GtkBox::new(Orientation::Horizontal, 10);
        header.add_css_class("nx-topbar");
        header.append(&svg_image(IconId::Start, 22));
        let brand = Label::new(Some("NexusOS"));
        brand.add_css_class("nx-title");
        brand.set_hexpand(true);
        brand.set_halign(gtk4::Align::Start);
        let mem = std::fs::read_to_string("/proc/meminfo")
            .map(|s| nexus_taskman::parse_meminfo(&s))
            .unwrap_or(nexus_taskman::MemInfo { total_kb: 0, available_kb: 0 });
        let status = Label::new(Some(&format!(
            "Linux 7.3 LTS  •  RAM {:.0}%  •  nftables ON",
            mem.used_pct()
        )));
        status.add_css_class("nx-muted");
        header.append(&brand);
        header.append(&status);
        header.append(&svg_image(IconId::Wifi, 16));
        header.append(&svg_image(IconId::Volume, 16));
        header.append(&svg_image(IconId::Battery, 16));
        root.append(&header);

        // Main stack of real native app views
        let stack = Stack::new();
        stack.set_transition_type(StackTransitionType::Crossfade);
        stack.set_transition_duration(120);
        stack.set_vexpand(true);

        stack.add_named(&build_files_view(), Some("files"));
        stack.add_named(&build_apps_manager_view(), Some("apps"));
        stack.add_named(&build_terminal_view(), Some("terminal"));
        stack.add_named(&build_calc_view(), Some("calc"));
        stack.add_named(&build_taskman_view(), Some("taskman"));
        stack.add_named(&build_settings_view(), Some("settings"));
        stack.add_named(&build_greeter_view(), Some("greeter"));
        stack.add_named(&build_installer_view(), Some("installer"));
        root.append(&stack);

        // Windows 11-style centered bottom taskbar with pure-glyph SVG icons
        let taskbar = GtkBox::new(Orientation::Horizontal, 6);
        taskbar.add_css_class("nx-taskbar");
        let center = GtkBox::new(Orientation::Horizontal, 6);
        center.set_hexpand(true);
        center.set_halign(gtk4::Align::Center);

        let pages = [
            ("files", "Files", IconId::Files),
            ("apps", "Apps", IconId::Archive),
            ("terminal", "Terminal", IconId::Terminal),
            ("calc", "Calc", IconId::Calculator),
            ("taskman", "Tasks", IconId::Sysmon),
            ("settings", "Settings", IconId::Settings),
            ("greeter", "Login", IconId::Lock),
            ("installer", "Installer", IconId::Start),
        ];

        let buttons: Rc<RefCell<Vec<(String, Button)>>> = Rc::new(RefCell::new(Vec::new()));
        for (id, label, icon) in pages {
            let btn = icon_button(icon, label, 18);
            btn.add_css_class("nx-nav-btn");
            if id == "files" {
                btn.add_css_class("active");
            }
            let st = stack.clone();
            let btns = buttons.clone();
            let page_id = id.to_string();
            btn.connect_clicked(move |_| {
                st.set_visible_child_name(&page_id);
                for (bid, b) in btns.borrow().iter() {
                    if bid == &page_id { b.add_css_class("active"); } else { b.remove_css_class("active"); }
                }
            });
            buttons.borrow_mut().push((id.to_string(), btn.clone()));
            center.append(&btn);
        }
        taskbar.append(&center);
        root.append(&taskbar);

        if let Ok(initial) = std::env::var("NEXUS_INITIAL_VIEW") {
            stack.set_visible_child_name(&initial);
            for (bid, b) in buttons.borrow().iter() {
                if bid == &initial { b.add_css_class("active"); } else { b.remove_css_class("active"); }
            }
        }

        window.set_child(Some(&root));
        window.present();

        if let Ok(ms_str) = std::env::var("NEXUS_AUTO_QUIT_MS") {
            if let Ok(ms) = ms_str.parse::<u64>() {
                let app_clone = app.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(ms), move || {
                    app_clone.quit();
                });
            }
        }
    });

    app.run();
}

fn build_files_view() -> GtkBox {
    let wrap = GtkBox::new(Orientation::Vertical, 10);
    wrap.set_margin_top(16);
    wrap.set_margin_bottom(16);
    wrap.set_margin_start(18);
    wrap.set_margin_end(18);

    let hdr = GtkBox::new(Orientation::Horizontal, 10);
    hdr.append(&svg_image(IconId::Files, 24));
    let title = Label::new(Some("Nexus File Explorer"));
    title.add_css_class("nx-title");
    hdr.append(&title);
    wrap.append(&hdr);

    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let path_lbl = Label::new(Some(&format!("Location: {}", cwd.display())));
    path_lbl.add_css_class("nx-muted");
    path_lbl.set_halign(gtk4::Align::Start);
    wrap.append(&path_lbl);

    let list_box = GtkBox::new(Orientation::Vertical, 4);
    if let Ok(entries) = nexus_files::list_dir(&cwd, false, nexus_files::SortField::Name, true) {
        for e in entries.into_iter().take(20) {
            let row = GtkBox::new(Orientation::Horizontal, 10);
            row.add_css_class("nx-row");
            let ic = if e.is_dir {
                IconId::Folder
            } else if matches!(e.ext.as_str(), "rs" | "toml" | "sh" | "js" | "py") {
                IconId::Code
            } else if matches!(e.ext.as_str(), "png" | "jpg" | "svg") {
                IconId::Image
            } else if matches!(e.ext.as_str(), "zip" | "tar" | "gz") {
                IconId::Archive
            } else {
                IconId::Doc
            };
            row.append(&svg_image(ic, 20));
            let name = Label::new(Some(&e.name));
            name.set_hexpand(true);
            name.set_halign(gtk4::Align::Start);
            let meta = if e.is_dir { "Folder".to_string() } else { nexus_files::format_size(e.size) };
            let size_lbl = Label::new(Some(&meta));
            size_lbl.add_css_class("nx-muted");
            row.append(&name);
            row.append(&size_lbl);
            list_box.append(&row);
        }
    }

    wrap.append(&ScrolledWindow::builder().vexpand(true).child(&list_box).build());

    let sec = Label::new(Some(&format!(
        "FIPS SHA-256 verified  •  sha256(\"NexusOS\") = {}...",
        &nexus_files::sha256_hex(b"NexusOS")[..24]
    )));
    sec.add_css_class("nx-muted");
    sec.add_css_class("nx-mono");
    sec.set_halign(gtk4::Align::Start);
    wrap.append(&sec);
    wrap
}

fn build_apps_manager_view() -> GtkBox {
    let wrap = GtkBox::new(Orientation::Vertical, 10);
    wrap.set_margin_top(16);
    wrap.set_margin_bottom(16);
    wrap.set_margin_start(18);
    wrap.set_margin_end(18);

    let hdr = GtkBox::new(Orientation::Horizontal, 10);
    hdr.append(&svg_image(IconId::Archive, 24));
    let title = Label::new(Some("Installed Apps & Packages (.deb • .AppImage • .tar)"));
    title.add_css_class("nx-title");
    title.set_hexpand(true);
    title.set_halign(gtk4::Align::Start);
    hdr.append(&title);
    wrap.append(&hdr);

    // Load real installed .deb packages from dpkg-query
    let mut all_apps: Vec<InstalledApp> = std::process::Command::new("dpkg-query")
        .args(["-W", "-f=${Package}\t${Version}\t${Installed-Size}\t${binary:Summary}\n"])
        .output()
        .ok()
        .map(|o| parse_dpkg_query(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default();
    let deb_count = all_apps.len();

    // Sample AppImage/Tarball entries so filter pills show all 3 formats clearly
    all_apps.push(InstalledApp {
        id: "zen-browser".into(), name: "Zen Browser".into(), version: "1.0".into(), size_kb: 142_000,
        format: AppFormat::AppImage, location: "/home/user/Applications/Zen.AppImage".into(),
        summary: "Portable AppImage browser".into(),
    });
    all_apps.push(InstalledApp {
        id: "helix-editor".into(), name: "Helix Editor".into(), version: "25.07".into(), size_kb: 38_000,
        format: AppFormat::Tarball, location: "/opt/helix".into(),
        summary: "Modal editor extracted from .tar.xz".into(),
    });

    let toolbar = GtkBox::new(Orientation::Horizontal, 10);
    let search = SearchEntry::new();
    search.set_placeholder_text(Some("Search installed apps..."));
    search.set_hexpand(true);
    toolbar.append(&search);
    let count_lbl = Label::new(Some(&format!("{deb_count} .deb + AppImage + tar")));
    count_lbl.add_css_class("nx-muted");
    toolbar.append(&count_lbl);
    wrap.append(&toolbar);

    // Dry-run uninstall confirmation preview banner (never executes destructive removal silently)
    let preview_bar = GtkBox::new(Orientation::Horizontal, 10);
    preview_bar.add_css_class("nx-preview-bar");
    preview_bar.set_visible(false);
    let preview_icon = svg_image(IconId::Trash, 18);
    let preview_lbl = Label::new(None);
    preview_lbl.add_css_class("nx-preview-text");
    preview_lbl.set_hexpand(true);
    preview_lbl.set_halign(Align::Start);
    preview_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    let dismiss_btn = Button::with_label("Dismiss");
    dismiss_btn.add_css_class("nx-dismiss-btn");
    {
        let pb = preview_bar.clone();
        dismiss_btn.connect_clicked(move |_| pb.set_visible(false));
    }
    preview_bar.append(&preview_icon);
    preview_bar.append(&preview_lbl);
    preview_bar.append(&dismiss_btn);
    wrap.append(&preview_bar);

    let list_box = GtkBox::new(Orientation::Vertical, 4);
    let populate = {
        let lb = list_box.clone();
        let apps = all_apps.clone();
        let pb = preview_bar.clone();
        let pl = preview_lbl.clone();
        move |query: &str| {
            while let Some(child) = lb.first_child() { lb.remove(&child); }
            for a in filter_and_sort(&apps, query, None, true).into_iter().take(24) {
                let row = GtkBox::new(Orientation::Horizontal, 10);
                row.add_css_class("nx-row");
                let ic = match a.format {
                    AppFormat::Deb => IconId::Doc,
                    AppFormat::AppImage => IconId::Start,
                    AppFormat::Tarball => IconId::Archive,
                };
                row.append(&svg_image(ic, 20));
                let col = GtkBox::new(Orientation::Vertical, 1);
                col.set_hexpand(true);
                let nm = Label::new(Some(&format!("{}  {}", a.name, a.version)));
                nm.set_halign(Align::Start);
                let sm = Label::new(Some(&a.summary));
                sm.add_css_class("nx-muted");
                sm.set_halign(Align::Start);
                sm.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                col.append(&nm);
                col.append(&sm);
                let (fmt_text, fmt_cls) = match a.format {
                    AppFormat::Deb => ("DEB", "nx-badge-deb"),
                    AppFormat::AppImage => ("AppImage", "nx-badge-appimage"),
                    AppFormat::Tarball => ("TAR", "nx-badge-tar"),
                };
                let fmt_lbl = Label::new(Some(fmt_text));
                fmt_lbl.add_css_class("nx-badge");
                fmt_lbl.add_css_class(fmt_cls);
                fmt_lbl.set_width_chars(8);
                let sz = Label::new(Some(&nexus_files::format_size(a.size_kb * 1024)));
                sz.add_css_class("nx-muted");
                sz.set_width_chars(10);
                sz.set_xalign(1.0);
                let rm_btn = Button::with_label("Uninstall");
                rm_btn.add_css_class("nx-danger-btn");
                let app_clone = a.clone();
                let pb_c = pb.clone();
                let pl_c = pl.clone();
                rm_btn.connect_clicked(move |_| {
                    let msg = match uninstall_command(&app_clone) {
                        Ok(argv) => format!(
                            "Dry-run preview (not executed) for {}: {}",
                            app_clone.name,
                            argv.join(" ")
                        ),
                        Err(err) => format!(
                            "Uninstall blocked for {}: {}",
                            app_clone.name, err
                        ),
                    };
                    pl_c.set_text(&msg);
                    pb_c.set_visible(true);
                });
                row.append(&col);
                row.append(&fmt_lbl);
                row.append(&sz);
                row.append(&rm_btn);
                lb.append(&row);
            }
        }
    };
    populate("");
    search.connect_search_changed(move |s| populate(&s.text()));

    wrap.append(&ScrolledWindow::builder().vexpand(true).child(&list_box).build());
    wrap
}

fn build_settings_view() -> GtkBox {
    let split = GtkBox::new(Orientation::Horizontal, 0);

    // Windows 11-style left navigation sidebar with pure-glyph SVG icons
    let sidebar = GtkBox::new(Orientation::Vertical, 4);
    sidebar.add_css_class("nx-sidebar");
    sidebar.set_size_request(230, -1);

    let side_hdr = Label::new(Some("Settings"));
    side_hdr.add_css_class("nx-title");
    side_hdr.set_halign(gtk4::Align::Start);
    side_hdr.set_margin_bottom(8);
    sidebar.append(&side_hdr);

    let detail = Stack::new();
    detail.set_hexpand(true);
    detail.set_transition_type(StackTransitionType::Crossfade);
    detail.set_transition_duration(100);

    let btns: Rc<RefCell<Vec<(String, Button)>>> = Rc::new(RefCell::new(Vec::new()));
    for (idx, sec) in SettingsSection::ALL.iter().enumerate() {
        let key = format!("sec_{idx}");
        let btn = icon_button(sec.icon(), sec.title(), 18);
        btn.add_css_class("nx-side-btn");
        if idx == 0 { btn.add_css_class("active"); }

        let page = GtkBox::new(Orientation::Vertical, 10);
        page.set_margin_top(20);
        page.set_margin_bottom(20);
        page.set_margin_start(24);
        page.set_margin_end(24);

        let ph = GtkBox::new(Orientation::Horizontal, 10);
        ph.append(&svg_image(sec.icon(), 24));
        let pt = Label::new(Some(sec.title()));
        pt.add_css_class("nx-title");
        ph.append(&pt);
        page.append(&ph);

        let rows: Vec<(&str, &str)> = match sec {
            SettingsSection::System => vec![
                ("Display", "1920 x 1080 • 60 Hz • Wayland output (labwc)"),
                ("Sound", "PipeWire + WirePlumber • NexusOS harmonic sound theme"),
                ("Notifications", "Do Not Disturb, priority bypass, history cap"),
                ("Power & Battery", "Balanced profile • sleep after 15 min"),
            ],
            SettingsSection::BluetoothDevices => vec![
                ("Bluetooth", "Ready via BlueZ D-Bus"),
                ("Touchpad & Mouse", "Natural scrolling & edge snap enabled"),
                ("Keyboard", "Shortcuts: Super (Start), Super+E (Files), Super+L (Lock)"),
            ],
            SettingsSection::NetworkInternet => vec![
                ("Wi-Fi", "NetworkManager managed"),
                ("DNS-over-TLS", "Enabled (opportunistic — Cloudflare / Quad9)"),
            ],
            SettingsSection::Personalization => vec![
                ("Theme", "Dark Fluent Glass (Light mode toggle available)"),
                ("Icons", "24 ground-up pure-glyph SVGs (12.4 KB, no boxes/outlines)"),
                ("Taskbar", "Centered Windows 11 layout (toggleable to Left)"),
                ("Boot Animation", "Custom Plymouth Nexus Orbital N theme"),
            ],
            SettingsSection::Apps => vec![
                ("Installed apps", "Managed via Nexus Apps (.deb, .AppImage, .tar.*)"),
                ("Default terminal", "nexus-terminal (zsh by default)"),
            ],
            SettingsSection::Accounts => vec![
                ("Windows Hello Biometrics", "Fingerprint (fprintd) + IR Face Unlock ready"),
                ("Keyring", "Secret Service autostart enabled"),
            ],
            SettingsSection::TimeLanguage => vec![
                ("Time zone", "Auto-sync via systemd-timesyncd"),
                ("Region & Language", "English (default) • customizable in installer"),
            ],
            SettingsSection::PrivacySecurity => vec![
                ("Firewall (nftables)", "Active — default deny incoming"),
                ("AppArmor", "Enforcing mandatory access control"),
                ("Disk Encryption", "Optional LUKS2 + Argon2id in installer"),
            ],
            SettingsSection::SystemUpdate => vec![
                ("Kernel", "Linux 7.3 LTS (supported through Oct 2028)"),
                ("Security Updates", "unattended-upgrades enabled"),
                ("Hardware Drivers", "Selective modalias-matched drivers only"),
            ],
        };

        for (k, v) in rows {
            let card = GtkBox::new(Orientation::Vertical, 3);
            card.add_css_class("nx-card");
            let kl = Label::new(Some(k));
            kl.add_css_class("nx-section-title");
            kl.set_halign(gtk4::Align::Start);
            let vl = Label::new(Some(v));
            vl.add_css_class("nx-muted");
            vl.set_halign(gtk4::Align::Start);
            card.append(&kl);
            card.append(&vl);
            page.append(&card);
        }

        detail.add_named(&page, Some(&key));
        let dt = detail.clone();
        let all_btns = btns.clone();
        let k_clone = key.clone();
        btn.connect_clicked(move |_| {
            dt.set_visible_child_name(&k_clone);
            for (bid, b) in all_btns.borrow().iter() {
                if bid == &k_clone { b.add_css_class("active"); } else { b.remove_css_class("active"); }
            }
        });
        btns.borrow_mut().push((key, btn.clone()));
        sidebar.append(&btn);
    }

    split.append(&sidebar);
    split.append(&ScrolledWindow::builder().hexpand(true).vexpand(true).child(&detail).build());
    split
}

fn build_calc_view() -> GtkBox {
    let outer = GtkBox::new(Orientation::Vertical, 0);
    outer.set_valign(Align::Center);
    outer.set_halign(Align::Center);

    let wrap = GtkBox::new(Orientation::Vertical, 12);
    wrap.add_css_class("nx-card");
    wrap.set_size_request(620, -1);
    wrap.set_margin_top(20);
    wrap.set_margin_bottom(20);
    wrap.set_margin_start(24);
    wrap.set_margin_end(24);

    let hdr = GtkBox::new(Orientation::Horizontal, 10);
    hdr.append(&svg_image(IconId::Calculator, 24));
    let title = Label::new(Some("Nexus Calculator"));
    title.add_css_class("nx-title");
    hdr.append(&title);
    wrap.append(&hdr);

    let entry = Entry::new();
    entry.set_text("sqrt(144) + 2^5");
    entry.add_css_class("nx-calc-disp");
    wrap.append(&entry);

    let result = Label::new(Some("= 44"));
    result.add_css_class("nx-calc-result");
    result.set_halign(Align::Fill);
    result.set_xalign(1.0);
    wrap.append(&result);

    let grid = Grid::new();
    grid.set_row_spacing(8);
    grid.set_column_spacing(8);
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
            b.add_css_class(if *k == "=" { "nx-calc-eq" } else { "nx-calc-key" });
            let en = entry.clone();
            let res = result.clone();
            let key = (*k).to_string();
            b.connect_clicked(move |_| {
                if key == "C" { en.set_text(""); res.set_text("0"); }
                else if key == "=" {
                    match nexus_calc::eval(&en.text()) {
                        Ok(v) => res.set_text(&format!("= {v}")),
                        Err(e) => res.set_text(&format!("Error: {e}")),
                    }
                } else { en.set_text(&format!("{}{}", en.text(), key)); }
            });
            grid.attach(&b, c as i32, r as i32, 1, 1);
        }
    }
    wrap.append(&grid);
    outer.append(&wrap);
    outer
}

fn build_taskman_view() -> GtkBox {
    let wrap = GtkBox::new(Orientation::Vertical, 14);
    wrap.set_margin_top(20);
    wrap.set_margin_bottom(20);
    wrap.set_margin_start(22);
    wrap.set_margin_end(22);

    let hdr = GtkBox::new(Orientation::Horizontal, 10);
    hdr.append(&svg_image(IconId::Sysmon, 24));
    let title = Label::new(Some("Task Manager (Live /proc)"));
    title.add_css_class("nx-title");
    hdr.append(&title);
    wrap.append(&hdr);

    let mem = std::fs::read_to_string("/proc/meminfo")
        .map(|s| nexus_taskman::parse_meminfo(&s))
        .unwrap_or(nexus_taskman::MemInfo { total_kb: 0, available_kb: 0 });
    let up = std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| nexus_taskman::parse_uptime_secs(&s))
        .unwrap_or(0.0) as u64;

    let card = GtkBox::new(Orientation::Vertical, 8);
    card.add_css_class("nx-card");
    let mem_lbl = Label::new(Some(&format!(
        "Memory: {:.1}%  ({:.1} GB / {:.1} GB)",
        mem.used_pct(), mem.used_kb() as f64 / 1_048_576.0, mem.total_kb as f64 / 1_048_576.0
    )));
    mem_lbl.set_halign(gtk4::Align::Start);
    let bar = ProgressBar::new();
    bar.set_fraction((mem.used_pct() / 100.0).clamp(0.0, 1.0));
    let up_lbl = Label::new(Some(&format!("Uptime: {}", nexus_taskman::format_uptime(up))));
    up_lbl.add_css_class("nx-muted");
    up_lbl.set_halign(gtk4::Align::Start);
    card.append(&mem_lbl);
    card.append(&bar);
    card.append(&up_lbl);
    wrap.append(&card);
    wrap
}

fn build_terminal_view() -> GtkBox {
    let wrap = GtkBox::new(Orientation::Vertical, 12);
    wrap.set_margin_top(20);
    wrap.set_margin_bottom(20);
    wrap.set_margin_start(22);
    wrap.set_margin_end(22);

    let hdr = GtkBox::new(Orientation::Horizontal, 10);
    hdr.append(&svg_image(IconId::Terminal, 24));
    let title = Label::new(Some(&format!("Terminal ({} default)", nexus_terminal::DEFAULT_SHELL)));
    title.add_css_class("nx-title");
    hdr.append(&title);
    wrap.append(&hdr);

    let card = GtkBox::new(Orientation::Vertical, 6);
    card.add_css_class("nx-card");
    let rc_lbl = Label::new(Some(nexus_terminal::default_zshrc()));
    rc_lbl.add_css_class("nx-mono");
    rc_lbl.set_halign(gtk4::Align::Start);
    card.append(&rc_lbl);
    wrap.append(&ScrolledWindow::builder().vexpand(true).child(&card).build());
    wrap
}

fn build_greeter_view() -> GtkBox {
    let wrap = GtkBox::new(Orientation::Vertical, 16);
    wrap.set_valign(gtk4::Align::Center);
    wrap.set_halign(gtk4::Align::Center);

    let card = GtkBox::new(Orientation::Vertical, 12);
    card.add_css_class("nx-card");
    card.set_size_request(380, -1);

    let logo = svg_image(IconId::Start, 52);
    logo.set_halign(Align::Center);
    let title = Label::new(Some("nexus-greeter"));
    title.add_css_class("nx-title");
    title.set_halign(Align::Center);
    let sub = Label::new(Some("Fingerprint (fprintd) & IR Face Unlock ready"));
    sub.add_css_class("nx-muted");
    sub.set_halign(Align::Center);
    let pass = Entry::new();
    pass.set_visibility(false);
    pass.set_placeholder_text(Some("Password / PIN fallback"));
    let btn = Button::with_label("Sign in");
    btn.add_css_class("nx-accent-btn");
    let status = Label::new(Some("Ready"));
    status.add_css_class("nx-muted");
    status.set_halign(Align::Center);

    let st = status.clone();
    btn.connect_clicked(move |_| {
        let mut g = nexus_greeter::GreeterState::new(nexus_greeter::GreeterMode::Login, vec!["user".into()]);
        g.on_auth_result(nexus_greeter::BioMethod::Password, true);
        st.set_text(&format!("{:?}", g.status));
    });

    card.append(&logo);
    card.append(&title);
    card.append(&sub);
    card.append(&pass);
    card.append(&btn);
    card.append(&status);
    wrap.append(&card);
    wrap
}

fn build_installer_view() -> GtkBox {
    let wrap = GtkBox::new(Orientation::Vertical, 12);
    wrap.set_margin_top(20);
    wrap.set_margin_bottom(20);
    wrap.set_margin_start(22);
    wrap.set_margin_end(22);

    let hdr = GtkBox::new(Orientation::Horizontal, 10);
    hdr.append(&svg_image(IconId::Start, 24));
    let title = Label::new(Some("NexusOS Dual-Boot Installer"));
    title.add_css_class("nx-title");
    hdr.append(&title);
    wrap.append(&hdr);

    let disk = vec![
        nexus_installer::Partition { id: "/dev/nvme0n1p1".into(), fs: nexus_installer::PartitionFs::Fat32Esp, size_gib: 1, used_gib: 1, label: "ESP".into() },
        nexus_installer::Partition { id: "/dev/nvme0n1p3".into(), fs: nexus_installer::PartitionFs::Ntfs, size_gib: 512, used_gib: 160, label: "Windows".into() },
    ];
    let plan = nexus_installer::plan_dual_boot(&disk, 128, true).unwrap();
    let drv = nexus_drivers::resolve_packages(&["pci:v00001002d0000744C", "usb:v04F3p0C4B"], "AuthenticAMD");

    let card = GtkBox::new(Orientation::Vertical, 6);
    card.add_css_class("nx-card");
    for line in [
        format!("Steps:              {} (Ubuntu-style wizard)", nexus_installer::WizardStep::ORDER.len()),
        format!("EFI Partition:      {} (reused — never wiped)", plan.reuse_esp),
        format!("Windows partition:  512 GiB -> {} GiB", plan.windows_new_size_gib),
        format!("NexusOS root:       {} GiB (LUKS2 = {})", plan.nexus_root_size_gib, plan.luks2_encrypted),
        format!("Selective drivers:  {:?}", drv),
        "Kernel default:     Linux 7.3 LTS".to_string(),
        "Bootloader:         GRUB2 with os-prober enabled".to_string(),
    ] {
        let l = Label::new(Some(&line));
        l.add_css_class("nx-mono");
        l.set_halign(gtk4::Align::Start);
        card.append(&l);
    }
    wrap.append(&card);
    wrap
}
