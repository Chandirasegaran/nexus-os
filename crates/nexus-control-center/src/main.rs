use nexus_control_center::ControlCenterState;
use shell_core::OS_NAME;

fn main() {
    let cc = ControlCenterState::default();
    println!(
        "{OS_NAME} control-center — wifi={}, vol={}%, bri={}%, accent={}",
        cc.wifi, cc.volume, cc.brightness, cc.accent_hex
    );
}
