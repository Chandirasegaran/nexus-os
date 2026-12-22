use nexus_apps::parse_dpkg_query;
use shell_core::OS_NAME;

fn main() {
    let out = std::process::Command::new("dpkg-query")
        .args(["-W", "-f=${Package}\t${Version}\t${Installed-Size}\t${binary:Summary}\n"])
        .output();
    match out {
        Ok(o) => {
            let apps = parse_dpkg_query(&String::from_utf8_lossy(&o.stdout));
            println!("{OS_NAME} Apps Manager — {} installed .deb packages detected", apps.len());
        }
        Err(_) => println!("{OS_NAME} Apps Manager ready (dpkg-query unavailable)"),
    }
}
