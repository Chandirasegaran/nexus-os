//! Against a real cupsd and `ippeveprinter`, where both are installed (the
//! test containers). Elsewhere this does nothing.

use nexus_print::{Cups, Options, http::Addr, ipp};
use std::{
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

struct Kill(Child);

impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wait(what: &str, mut ok: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ok() {
        assert!(start.elapsed() < Duration::from_secs(40), "{what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn has(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).exists()))
}

fn run(program: &str, args: &[&str]) {
    // Avahi says no when it runs already.
    let _ = Command::new(program).args(args).status();
}

#[test]
fn a_printer_is_added_printed_to_and_removed() {
    // cupsd needs root, which only a container gives.
    if !Path::new("/.dockerenv").exists()
        || !Path::new("/usr/sbin/cupsd").exists()
        || !has("ippeveprinter")
        || !has("avahi-daemon")
    {
        eprintln!("skipped: no cupsd and ippeveprinter in a container");
        return;
    }
    let dir = std::env::temp_dir().join(format!("nx-cups-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for sub in ["root", "spool/tmp", "cache", "state", "printed"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    let d = dir.display();
    let socket = dir.join("cups.sock");
    std::fs::write(
        dir.join("root/cupsd.conf"),
        format!("Listen {}\nBrowsing No\nDefaultAuthType Basic\nLogLevel debug\n<Location />\n  Order allow,deny\n  Allow all\n</Location>\n", socket.display()),
    )
    .unwrap();
    let port = 20000 + std::process::id() % 20000;
    // CUPS leaves out printers of this very computer, so what is "found on the
    // network" comes from a stand-in for its DNS-SD program.
    run("cp", &["-a", "/usr/lib/cups", &format!("{d}/lib")]);
    let finder = dir.join("lib/backend/dnssd");
    std::fs::write(
        &finder,
        format!("#!/bin/sh\necho 'network ipp://localhost:{port}/ipp/print \"Test printer\" \"Test printer\" \"MFG:Test;MDL:Printer;\"'\n"),
    )
    .unwrap();
    std::fs::set_permissions(&finder, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    std::fs::write(
        dir.join("root/cups-files.conf"),
        format!("ServerRoot {d}/root\nRequestRoot {d}/spool\nTempDir {d}/spool/tmp\nCacheDir {d}/cache\nStateDir {d}/state\nErrorLog {d}/error_log\nAccessLog {d}/access_log\nPageLog {d}/page_log\nSystemGroup root\nServerBin {d}/lib\n"),
    )
    .unwrap();
    // Run a copy: a host's AppArmor rules for /usr/sbin/cupsd reach into
    // rootless containers.
    let cupsd = dir.join("cupsd");
    std::fs::copy("/usr/sbin/cupsd", &cupsd).unwrap();
    let _cupsd = Kill(
        Command::new(&cupsd)
            .arg("-f")
            .arg("-c")
            .arg(dir.join("root/cupsd.conf"))
            .arg("-s")
            .arg(dir.join("root/cups-files.conf"))
            .spawn()
            .unwrap(),
    );
    // ippeveprinter and finding printers need DNS-SD: a system bus and Avahi.
    std::fs::create_dir_all("/run/dbus").unwrap();
    std::fs::create_dir_all("/run/avahi-daemon").unwrap();
    if std::os::unix::net::UnixStream::connect("/run/dbus/system_bus_socket").is_err() {
        let _ = std::fs::remove_file("/run/dbus/pid");
        run("dbus-daemon", &["--system", "--fork"]);
    }
    run("avahi-daemon", &["--no-drop-root", "--no-chroot", "-D"]);
    let _printer = Kill(
        Command::new("ippeveprinter")
            .args([
                "-k",
                "-f",
                "image/pwg-raster,image/urf,application/pdf,image/jpeg",
            ])
            .arg("-d")
            .arg(dir.join("printed"))
            .args(["-p", &port.to_string(), "Test printer"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );

    // Straight to the printer, over TCP.
    let direct = Cups::at(Addr::Tcp("localhost".into(), port as u16));
    wait("the printer answers", || {
        let mut m = ipp::Message::request(0x000b);
        let uri = format!("ipp://localhost:{port}/ipp/print");
        m.add(
            ipp::OPERATION,
            "printer-uri",
            ipp::URI,
            ipp::Value::Str(uri),
        );
        direct
            .send(m, "/ipp/print", None, Duration::from_secs(5))
            .is_ok_and(|a| {
                a.groups_of(ipp::PRINTER)
                    .any(|g| g.str("printer-name").is_some())
            })
    });

    let cups = Cups::at(Addr::Unix(socket.clone()));
    wait("cupsd answers", || cups.printers().is_ok());
    assert!(cups.printers().unwrap().is_empty());
    let mut found = None;
    wait("the printer is found", || {
        found = cups
            .devices()
            .unwrap()
            .into_iter()
            .find(|d| d.name.contains("Test printer"));
        found.is_some()
    });
    eprintln!("found: {found:?}");
    let found = found.unwrap();
    cups.add("Found", &found.uri, &found.name, &found.id)
        .unwrap();
    cups.remove("Found").unwrap();
    cups.add(
        "Test",
        &format!("ipp://localhost:{port}/ipp/print"),
        "Test printer",
        "",
    )
    .unwrap();
    cups.set_default("Test").unwrap();
    let p = cups.printers().unwrap().remove(0);
    assert!(p.default && p.state == 3, "{p:?}");
    assert!(p.media.iter().any(|m| m.starts_with("iso_a4")), "{p:?}");
    cups.set_option("Test", "media", "iso_a4_210x297mm")
        .unwrap();
    assert_eq!(
        cups.printers().unwrap()[0].media_default,
        "iso_a4_210x297mm"
    );

    // Waiting while paused, cancelled.
    cups.pause("Test").unwrap();
    assert_eq!(cups.printers().unwrap()[0].state, 5);
    let pdf = b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]>>endobj\ntrailer<</Root 1 0 R>>\n%%EOF\n";
    let options = Options {
        copies: 2,
        media: Some("iso_a4_210x297mm".into()),
        ..Options::default()
    };
    let job = cups
        .print(
            "Test",
            &mut pdf.as_slice(),
            pdf.len() as u64,
            "application/pdf",
            "A page",
            &options,
        )
        .unwrap();
    let jobs = cups.jobs("Test").unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!((jobs[0].id, jobs[0].name.as_str()), (job, "A page"));
    cups.cancel("Test", job).unwrap();
    assert!(cups.jobs("Test").unwrap().is_empty());

    cups.resume("Test").unwrap();
    cups.print(
        "Test",
        &mut pdf.as_slice(),
        pdf.len() as u64,
        "application/pdf",
        "Printed",
        &Options::default(),
    )
    .unwrap();
    wait("the page arrives", || {
        std::fs::read_dir(dir.join("printed")).unwrap().count() > 0
    });
    cups.remove("Test").unwrap();
    assert!(cups.printers().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}
