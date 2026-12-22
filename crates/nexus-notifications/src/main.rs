use nexus_notifications::{NotificationCenter, Urgency};
use shell_core::OS_NAME;

fn main() {
    let mut nc = NotificationCenter::default();
    nc.push(OS_NAME, "Ready", "Notifications daemon online.", Urgency::Normal, 3000);
    println!("{OS_NAME} notifications ready — active={}, unread={}", nc.active_toasts.len(), nc.unread_count());
}
