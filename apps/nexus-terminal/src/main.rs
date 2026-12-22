use nexus_terminal::{TerminalBuffer, DEFAULT_SHELL};
use shell_core::OS_NAME;

fn main() {
    let tb = TerminalBuffer::default();
    println!("{OS_NAME} Terminal ready — default shell={DEFAULT_SHELL}, scrollback={}", tb.max_scrollback);
}
