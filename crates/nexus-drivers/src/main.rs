use nexus_drivers::resolve_packages;
use shell_core::OS_NAME;

fn main() {
    let sample = ["pci:v00001002d0000744C", "usb:v04F3p0C4B"];
    println!(
        "{OS_NAME} driver matcher — sample packages: {:?}",
        resolve_packages(&sample, "AuthenticAMD")
    );
}
