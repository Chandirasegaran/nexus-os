//! The host: follows the items of the watcher, fetches what each shows, and
//! passes clicks and menus on. All on the bus's own thread; a slow or dead
//! program never holds anything up.

use crate::{ANSWER, Icon, clip, icon, menu, watcher};
use async_io::Timer;
use futures_lite::{StreamExt, future};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};
use zbus::{Connection, MatchRule, MessageStream, message::Type, zvariant::OwnedValue};

const ITEM: &str = "org.kde.StatusNotifierItem";
const MENU: &str = "com.canonical.dbusmenu";
/// Changes of one item are taken no more often than this.
const PACE: Duration = Duration::from_millis(100);
const NAME: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Passive,
    Active,
    NeedsAttention,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// The bus name and path: what a command names it by.
    pub key: String,
    /// What the person's choices are remembered by.
    pub program: String,
    /// Shown on hover and in the list.
    pub name: String,
    pub status: Status,
    /// The attention icon while it asks for attention.
    pub icon: Option<Icon>,
    /// It asks for attention and has no icon of its own for that.
    pub dot: bool,
    /// Left click shows the menu.
    pub menu_only: bool,
    pub has_menu: bool,
}

#[derive(Debug, Clone)]
pub enum Event {
    /// The items as they are now, in the order they came.
    Items(Vec<Item>),
    /// The menu of an item; `None` when the program did not answer.
    Menu(String, Option<Vec<menu::Entry>>),
    /// The program wants its menu shown instead of a window.
    ShowMenu(String),
}

#[derive(Debug, Clone)]
pub enum Command {
    /// Left click, at a place of the screen. `token` lets its window come forward.
    Activate(String, i32, i32, Option<String>),
    Secondary(String, i32, i32, Option<String>),
    /// Right click on an item without a menu of its own.
    ContextMenu(String, i32, i32),
    Scroll(String, i32, bool),
    OpenMenu(String),
    /// A submenu is about to be shown.
    OpenSub(String, i32),
    Click(String, i32, Option<String>),
    CloseMenu(String),
}

/// Call `f`, or give up after [`ANSWER`].
async fn in_time<T>(f: impl Future<Output = zbus::Result<T>>) -> zbus::Result<T> {
    future::or(f, async {
        Timer::after(ANSWER).await;
        Err(zbus::Error::Failure("no answer".into()))
    })
    .await
}

struct Known {
    seq: u64,
    service: String,
    path: String,
    menu: Option<String>,
    theme: Option<String>,
    item: Option<Item>,
    dirty: bool,
    busy: bool,
    last: Option<Instant>,
    process: Option<String>,
}

#[derive(Default)]
struct State {
    items: HashMap<String, Known>,
    next: u64,
    /// The item whose menu is open.
    open: Option<String>,
    sent: Vec<Item>,
}

struct Ctx {
    bus: Connection,
    state: Mutex<State>,
    dirs: Vec<PathBuf>,
    send: Box<dyn Fn(Event) + Send + Sync>,
}

impl Ctx {
    fn publish(&self) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        let mut now: Vec<(u64, &Item)> = state
            .items
            .values()
            .filter_map(|k| Some((k.seq, k.item.as_ref()?)))
            .filter(|(_, i)| i.status != Status::Passive)
            .collect();
        now.sort_by_key(|(seq, _)| *seq);
        let now: Vec<Item> = now.into_iter().map(|(_, i)| i.clone()).collect();
        // Only what really changed is drawn again.
        if now != state.sent {
            state.sent.clone_from(&now);
            drop(state);
            (self.send)(Event::Items(now));
        }
    }

    fn at(&self, key: &str) -> Option<(String, String, Option<String>)> {
        let state = self.state.lock().ok()?;
        let k = state.items.get(key)?;
        Some((k.service.clone(), k.path.clone(), k.menu.clone()))
    }

    async fn call<B>(
        &self,
        service: &str,
        path: &str,
        iface: &str,
        method: &str,
        body: &B,
    ) -> zbus::Result<zbus::Message>
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        in_time(
            self.bus
                .call_method(Some(service), path, Some(iface), method, body),
        )
        .await
    }

    /// The process behind a bus name, for programs that give no id.
    async fn process(&self, service: &str) -> Option<String> {
        let reply = self
            .call(
                "org.freedesktop.DBus",
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "GetConnectionUnixProcessID",
                &(service,),
            )
            .await
            .ok()?;
        let pid: u32 = reply.body().deserialize().ok()?;
        let name = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
        Some(clip(&name, NAME))
    }

    fn add(self: &Arc<Self>, key: &str) {
        let Some(r) = watcher::spelled(key, "") else {
            return;
        };
        {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            if state.items.contains_key(key) || state.items.len() >= 64 {
                return;
            }
            state.next += 1;
            let seq = state.next;
            state.items.insert(
                key.to_owned(),
                Known {
                    seq,
                    service: r.service,
                    path: r.path,
                    menu: None,
                    theme: None,
                    item: None,
                    dirty: false,
                    busy: false,
                    last: None,
                    process: None,
                },
            );
        }
        self.touch(key);
    }

    fn remove(&self, key: &str) {
        if let Ok(mut state) = self.state.lock() {
            state.items.remove(key);
        }
        self.publish();
    }

    fn clear(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.items.clear();
        }
        self.publish();
    }

    /// Something of the item changed: fetch it, at most ten times a second.
    fn touch(self: &Arc<Self>, key: &str) {
        {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            let Some(k) = state.items.get_mut(key) else {
                return;
            };
            k.dirty = true;
            if std::mem::replace(&mut k.busy, true) {
                return;
            }
        }
        let ctx = self.clone();
        let key = key.to_owned();
        self.bus
            .executor()
            .spawn(async move { ctx.follow(key).await }, "tray item")
            .detach();
    }

    async fn follow(self: Arc<Self>, key: String) {
        loop {
            let wait = {
                let Ok(mut state) = self.state.lock() else {
                    return;
                };
                let Some(k) = state.items.get_mut(&key) else {
                    return;
                };
                if !k.dirty {
                    k.busy = false;
                    return;
                }
                k.last.map(|l| PACE.saturating_sub(l.elapsed()))
            };
            if let Some(wait) = wait.filter(|w| !w.is_zero()) {
                Timer::after(wait).await;
            }
            if let Ok(mut state) = self.state.lock()
                && let Some(k) = state.items.get_mut(&key)
            {
                k.dirty = false;
                k.last = Some(Instant::now());
            }
            self.fetch(&key).await;
            self.publish();
        }
    }

    async fn fetch(&self, key: &str) {
        let Some((service, path, _)) = self.at(key) else {
            return;
        };
        let all = self
            .call(
                &service,
                &path,
                "org.freedesktop.DBus.Properties",
                "GetAll",
                &(ITEM,),
            )
            .await
            .and_then(|m| m.body().deserialize::<HashMap<String, OwnedValue>>());
        // A program that does not answer keeps what it showed before.
        let Ok(mut all) = all else { return };
        let mut take = |k: &str| all.remove(k);
        let text = |v: Option<OwnedValue>| {
            v.and_then(|v| String::try_from(v).ok())
                .filter(|s| s.len() <= 4096)
        };
        let id = text(take("Id")).unwrap_or_default();
        let title = text(take("Title")).unwrap_or_default();
        let status = match text(take("Status")).as_deref() {
            Some("Passive") => Status::Passive,
            Some("NeedsAttention") => Status::NeedsAttention,
            _ => Status::Active,
        };
        let theme = text(take("IconThemePath")).filter(|p| !p.is_empty());
        let icon_name = text(take("IconName")).unwrap_or_default();
        let attention_name = text(take("AttentionIconName")).unwrap_or_default();
        let maps = |v: Option<OwnedValue>| {
            v.and_then(|v| Vec::<icon::Pixmap>::try_from(v).ok())
                .unwrap_or_default()
        };
        let icon_maps = maps(take("IconPixmap"));
        let attention_maps = maps(take("AttentionIconPixmap"));
        let tooltip = take("ToolTip")
            .and_then(|v| <(String, Vec<icon::Pixmap>, String, String)>::try_from(v).ok())
            .map(|t| t.2)
            .unwrap_or_default();
        let menu_only = take("ItemIsMenu").and_then(|v| bool::try_from(v).ok()) == Some(true);
        let menu = take("Menu")
            .and_then(|v| zbus::zvariant::OwnedObjectPath::try_from(v).ok())
            .map(|p| p.to_string())
            .filter(|p| p != "/NO_DBUSMENU" && p != "/");

        let picture = |name: &str, maps: &[icon::Pixmap]| {
            icon::find(name, theme.as_deref(), &self.dirs)
                .or_else(|| icon::from_pixmaps(maps, icon::WANTED))
        };
        let attention = (status == Status::NeedsAttention)
            .then(|| picture(&attention_name, &attention_maps))
            .flatten();
        let dot = status == Status::NeedsAttention && attention.is_none();
        let shown = attention.or_else(|| picture(&icon_name, &icon_maps));

        // Ids that every program of a kind shares tell nothing.
        let shared =
            id.is_empty() || id.starts_with("chrome_status_icon") || id.starts_with("tray-icon");
        let process = {
            let kept = self
                .state
                .lock()
                .ok()
                .and_then(|s| s.items.get(key)?.process.clone());
            match kept {
                Some(p) => Some(p),
                None => self.process(&service).await,
            }
        };
        let program = if shared {
            process.clone().unwrap_or_else(|| clip(&title, NAME))
        } else {
            clip(&id, NAME)
        };
        let name = [clip(&tooltip, NAME), clip(&title, NAME)]
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if shared {
                    program.clone()
                } else {
                    clip(&id, NAME)
                }
            });
        let item = Item {
            key: key.to_owned(),
            program,
            name,
            status,
            icon: shown,
            dot,
            menu_only: menu_only && menu.is_some(),
            has_menu: menu.is_some(),
        };
        if let Ok(mut state) = self.state.lock()
            && let Some(k) = state.items.get_mut(key)
        {
            k.menu = menu;
            k.theme = theme;
            k.process = process;
            k.item = Some(item);
        }
    }

    async fn layout(&self, key: &str, show: i32) {
        let Some((service, _, Some(path))) = self.at(key) else {
            (self.send)(Event::Menu(key.to_owned(), None));
            return;
        };
        // Some fill a menu only when told it is about to be seen.
        let about = self
            .call(&service, &path, MENU, "AboutToShow", &(show,))
            .await;
        if matches!(&about, Err(zbus::Error::Failure(_))) {
            (self.send)(Event::Menu(key.to_owned(), None));
            return;
        }
        let names: [&str; 0] = [];
        let layout = self
            .call(
                &service,
                &path,
                MENU,
                "GetLayout",
                &(0i32, -1i32, &names[..]),
            )
            .await
            .and_then(|m| m.body().deserialize::<(u32, menu::Node)>());
        let theme = self
            .state
            .lock()
            .ok()
            .and_then(|s| s.items.get(key)?.theme.clone());
        let lines = layout
            .ok()
            .map(|(_, root)| menu::read(&root, theme.as_deref(), &self.dirs));
        (self.send)(Event::Menu(key.to_owned(), lines));
    }

    async fn menu_event(&self, key: &str, id: i32, kind: &str) {
        let Some((service, _, Some(path))) = self.at(key) else {
            return;
        };
        let time = std::time::UNIX_EPOCH
            .elapsed()
            .map_or(0, |t| t.as_secs() as u32);
        let data = zbus::zvariant::Value::I32(0);
        if let Err(err) = self
            .call(&service, &path, MENU, "Event", &(id, kind, data, time))
            .await
        {
            eprintln!("nexus-shell: tray menu: {err}");
        }
    }

    async fn token(&self, service: &str, path: &str, token: Option<&str>) {
        if let Some(token) = token {
            // Programs that do not know it say so; that is fine.
            let _ = self
                .call(service, path, ITEM, "ProvideXdgActivationToken", &(token,))
                .await;
        }
    }

    async fn run(&self, command: Command) {
        let key = match &command {
            Command::Activate(k, ..)
            | Command::Secondary(k, ..)
            | Command::ContextMenu(k, ..)
            | Command::Scroll(k, ..)
            | Command::OpenMenu(k)
            | Command::OpenSub(k, _)
            | Command::Click(k, ..)
            | Command::CloseMenu(k) => k.clone(),
        };
        let Some((service, path, menu)) = self.at(&key) else {
            return;
        };
        match command {
            Command::Activate(_, x, y, token) => {
                self.token(&service, &path, token.as_deref()).await;
                let done = self.call(&service, &path, ITEM, "Activate", &(x, y)).await;
                // Programs with only a menu have no such thing to do.
                if let Err(zbus::Error::MethodError(..)) = done
                    && menu.is_some()
                {
                    (self.send)(Event::ShowMenu(key));
                }
            }
            Command::Secondary(_, x, y, token) => {
                self.token(&service, &path, token.as_deref()).await;
                let _ = self
                    .call(&service, &path, ITEM, "SecondaryActivate", &(x, y))
                    .await;
            }
            Command::ContextMenu(_, x, y) => {
                let _ = self
                    .call(&service, &path, ITEM, "ContextMenu", &(x, y))
                    .await;
            }
            Command::Scroll(_, delta, horizontal) => {
                let way = if horizontal { "horizontal" } else { "vertical" };
                let _ = self
                    .call(&service, &path, ITEM, "Scroll", &(delta, way))
                    .await;
            }
            Command::OpenMenu(_) => {
                if let Ok(mut state) = self.state.lock() {
                    state.open = Some(key.clone());
                }
                self.layout(&key, 0).await;
                self.menu_event(&key, 0, "opened").await;
            }
            Command::OpenSub(_, id) => self.layout(&key, id).await,
            Command::Click(_, id, token) => {
                self.token(&service, &path, token.as_deref()).await;
                self.menu_event(&key, id, "clicked").await;
            }
            Command::CloseMenu(_) => {
                if let Ok(mut state) = self.state.lock() {
                    state.open = None;
                }
                self.menu_event(&key, 0, "closed").await;
            }
        }
    }

    /// Signals of one interface, from anyone.
    async fn signals(&self, iface: &'static str) -> zbus::Result<MessageStream> {
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .interface(iface)?
            .build();
        MessageStream::for_match_rule(rule, &self.bus, Some(256)).await
    }

    /// Who a signal's sender is: items are named by well-known or unique name.
    async fn owner(&self, name: &str) -> String {
        if name.starts_with(':') {
            return name.to_owned();
        }
        let reply = self
            .call(
                "org.freedesktop.DBus",
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "GetNameOwner",
                &(name,),
            )
            .await;
        reply
            .ok()
            .and_then(|m| m.body().deserialize::<String>().ok())
            .unwrap_or_default()
    }

    /// The items of the signal's sender and path.
    async fn from(&self, message: &zbus::Message, menu: bool) -> Vec<String> {
        let header = message.header();
        let (Some(sender), Some(path)) = (header.sender(), header.path()) else {
            return Vec::new();
        };
        let candidates: Vec<(String, String)> = match self.state.lock() {
            Ok(state) => state
                .items
                .iter()
                .filter(|(_, k)| {
                    let own = if menu {
                        k.menu.as_deref()
                    } else {
                        Some(k.path.as_str())
                    };
                    own == Some(path.as_str())
                })
                .map(|(key, k)| (key.clone(), k.service.clone()))
                .collect(),
            Err(_) => Vec::new(),
        };
        let mut out = Vec::new();
        for (key, service) in candidates {
            if self.owner(&service).await == sender.as_str() {
                out.push(key);
            }
        }
        out
    }

    async fn read_watcher(self: &Arc<Self>) {
        let reply = self
            .call(
                watcher::NAME,
                watcher::PATH,
                "org.freedesktop.DBus.Properties",
                "Get",
                &(watcher::NAME, "RegisteredStatusNotifierItems"),
            )
            .await;
        let list = reply
            .ok()
            .and_then(|m| m.body().deserialize::<OwnedValue>().ok())
            .and_then(|v| Vec::<String>::try_from(v).ok());
        let Some(list) = list else { return };
        let host = format!("org.kde.StatusNotifierHost-{}", std::process::id());
        let _ = self.bus.request_name(host.as_str()).await;
        let _ = self
            .call(
                watcher::NAME,
                watcher::PATH,
                watcher::NAME,
                "RegisterStatusNotifierHost",
                &(host.as_str(),),
            )
            .await;
        for key in list {
            self.add(&key);
        }
    }
}

async fn serve(ctx: Arc<Ctx>) -> zbus::Result<()> {
    let mut watch = ctx.signals(watcher::NAME).await?;
    let mut items = ctx.signals(ITEM).await?;
    let mut menus = ctx.signals(MENU).await?;
    let owners = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.freedesktop.DBus")?
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg(0, watcher::NAME)?
        .build();
    let mut owners = MessageStream::for_match_rule(owners, &ctx.bus, None).await?;

    let c = ctx.clone();
    ctx.bus
        .executor()
        .spawn(
            async move {
                while let Some(Ok(m)) = owners.next().await {
                    let Ok((_, _, new)) = m.body().deserialize::<(String, String, String)>() else {
                        continue;
                    };
                    c.clear();
                    if !new.is_empty() {
                        c.read_watcher().await;
                    }
                }
            },
            "tray watcher name",
        )
        .detach();
    let c = ctx.clone();
    ctx.bus
        .executor()
        .spawn(
            async move {
                while let Some(Ok(m)) = watch.next().await {
                    let header = m.header();
                    let Ok(key) = m.body().deserialize::<String>() else {
                        continue;
                    };
                    match header.member().map(|m| m.as_str()) {
                        Some("StatusNotifierItemRegistered") => c.add(&key),
                        Some("StatusNotifierItemUnregistered") => c.remove(&key),
                        _ => {}
                    }
                }
            },
            "tray list",
        )
        .detach();
    let c = ctx.clone();
    ctx.bus
        .executor()
        .spawn(
            async move {
                while let Some(m) = items.next().await {
                    let Ok(m) = m else { continue };
                    for key in c.from(&m, false).await {
                        c.touch(&key);
                    }
                }
            },
            "tray signals",
        )
        .detach();
    let c = ctx.clone();
    ctx.bus
        .executor()
        .spawn(
            async move {
                while let Some(m) = menus.next().await {
                    let Ok(m) = m else { continue };
                    let open = c.state.lock().ok().and_then(|s| s.open.clone());
                    if let Some(open) = open
                        && c.from(&m, true).await.contains(&open)
                    {
                        c.layout(&open, 0).await;
                        // Not more than ten times a second.
                        Timer::after(PACE).await;
                    }
                }
            },
            "tray menu signals",
        )
        .detach();
    ctx.read_watcher().await;
    Ok(())
}

/// The handle of the running host.
#[derive(Debug, Clone)]
pub struct Host(mpsc::Sender<Command>);

impl Host {
    pub fn send(&self, command: Command) {
        let _ = self.0.send(command);
    }

    /// Start on a thread of its own. `events` is called from there.
    pub fn start(events: impl Fn(Event) + Send + Sync + 'static) -> Host {
        let (tx, rx) = mpsc::channel::<Command>();
        let spawned = std::thread::Builder::new()
            .name("tray".into())
            .spawn(move || {
                let bus = zbus::block_on(Connection::session());
                let bus = match bus {
                    Ok(bus) => bus,
                    Err(err) => {
                        eprintln!("nexus-shell: no app tray: {err}");
                        return;
                    }
                };
                let ctx = Arc::new(Ctx {
                    bus,
                    state: Mutex::default(),
                    dirs: nexus_launcher::data_dirs(),
                    send: Box::new(events),
                });
                if let Err(err) = zbus::block_on(serve(ctx.clone())) {
                    eprintln!("nexus-shell: no app tray: {err}");
                    return;
                }
                while let Ok(command) = rx.recv() {
                    let c = ctx.clone();
                    ctx.bus
                        .executor()
                        .spawn(async move { c.run(command).await }, "tray command")
                        .detach();
                }
            });
        if let Err(err) = spawned {
            eprintln!("nexus-shell: no app tray: {err}");
        }
        Host(tx)
    }
}
