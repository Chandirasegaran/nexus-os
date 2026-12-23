//! `nexus-msg '{"cmd":"windows"}'`, or a short form such as `nexus-msg windows`.

use nexus_ipc::{Client, Request};

const USAGE: &str = "usage: nexus-msg <json | windows | outputs | stats | subscribe | \
reload-config | action NAME | focus ID | close ID | minimize ID | restore ID | workspace N>";

fn parse(args: &[String]) -> Option<Request> {
    let arg = |i: usize| args.get(i);
    let id = || arg(1)?.parse::<u64>().ok();
    Some(match arg(0)?.as_str() {
        s if s.starts_with('{') => serde_json::from_str(s).ok()?,
        "windows" => Request::Windows,
        "outputs" => Request::Outputs,
        "stats" => Request::Stats,
        "subscribe" => Request::Subscribe,
        "reload-config" => Request::ReloadConfig,
        "action" => Request::Action {
            name: arg(1)?.clone(),
        },
        "focus" => Request::Focus { id: id()? },
        "close" => Request::Close { id: id()? },
        "minimize" => Request::Minimize { id: id()? },
        "restore" => Request::Restore { id: id()? },
        "workspace" => Request::SwitchWorkspace {
            index: arg(1)?.parse().ok()?,
        },
        _ => return None,
    })
}

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(request) = parse(&args) else {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };
    let mut client = Client::connect()?;
    client.send(&request)?;
    while let Some(line) = client.line()? {
        println!("{line}");
        if request != Request::Subscribe {
            break;
        }
    }
    Ok(())
}
