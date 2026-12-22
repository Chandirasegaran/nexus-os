use nexus_settings::UserSettings;
use shell_core::OS_NAME;

fn main() {
    let s = UserSettings::default();
    println!("{OS_NAME} Settings — theme={:?}, shell={}, align={:?}", s.appearance, s.default_shell, s.taskbar_align);
}
