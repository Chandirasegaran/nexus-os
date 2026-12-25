//! Microphone and camera through PipeWire: a running capture stream linked to
//! a microphone or a camera.

use super::{Action, Hub, Kind, Use, now, program};
use crate::{asker, capture::Result};
use pipewire::{self as pw, spa, types::ObjectType};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Default, Clone)]
struct Node {
    props: HashMap<String, String>,
    running: bool,
}

impl Node {
    fn muted(&self) -> bool {
        self.props.get("nexus.muted").is_some_and(|m| m == "true")
    }

    /// What a person calls it.
    fn name(&self) -> String {
        ["node.description", "node.nick"]
            .iter()
            .find_map(|k| self.props.get(*k).filter(|v| !v.is_empty()))
            .cloned()
            .unwrap_or_default()
    }
}

#[derive(Default)]
struct Graph {
    nodes: HashMap<u32, Node>,
    /// Client id to the process the server saw connect.
    clients: HashMap<u32, u32>,
    /// Link id to (from node, to node).
    links: HashMap<u32, (u32, u32)>,
}

fn owned(dict: &spa::utils::dict::DictRef) -> HashMap<String, String> {
    dict.iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
}

/// What reads from what.
fn source_kind(node: &Node) -> Option<Kind> {
    let get = |k: &str| node.props.get(k).map_or("", String::as_str);
    let class = get("media.class");
    if class.starts_with("Audio/Source") || class == "Audio/Duplex" {
        Some(Kind::Microphone)
    } else if class.starts_with("Video/Source") && get("node.name") != "nexus-screencast" {
        Some(Kind::Camera)
    } else {
        // A screen share is listed by the portal; what plays out of the
        // speakers is not the microphone.
        None
    }
}

/// A program listening, not a level meter or a part of the sound system.
fn is_app(node: &Node) -> bool {
    let get = |k: &str| node.props.get(k).map_or("", String::as_str);
    get("media.class").starts_with("Stream/Input/")
        && get("stream.monitor") != "true"
        && !node.props.contains_key("node.link-group")
}

impl Graph {
    fn uses(&self, kind: Kind) -> Vec<Use> {
        let mut out = Vec::new();
        for (&id, node) in &self.nodes {
            if !node.running || !is_app(node) {
                continue;
            }
            let source = self.links.values().find_map(|&(from, to)| {
                let n = self.nodes.get(&from)?;
                (to == id && source_kind(n) == Some(kind)).then_some((from, n))
            });
            let Some((source_id, source)) = source else {
                continue;
            };
            let get = |k: &str| node.props.get(k).map_or("", String::as_str);
            let seen = get("client.id")
                .parse()
                .ok()
                .and_then(|c: u32| self.clients.get(&c).copied())
                .unwrap_or(0);
            // Sound programs arrive through pipewire-pulse, which says whom
            // it speaks for.
            let pid = match program(seen) {
                Some(p) if !p.starts_with("pipewire") => seen,
                _ => get("application.process.id").parse().unwrap_or(seen),
            };
            // Our own: the volume page's meters.
            if program(pid).is_some_and(|p| p == "nexus-shell") {
                continue;
            }
            let mut asker = asker::named(pid, get("application.id"));
            let declared = get("application.name");
            if asker.name == "A program" && !declared.is_empty() {
                asker.name = declared.to_owned();
            }
            // The program's own switch, or the microphone's: with the key.
            let own = get("nexus.muted") == "true";
            let whole = source.muted();
            let muted = kind == Kind::Microphone && (own || whole);
            let mut actions = Vec::new();
            if kind == Kind::Microphone {
                let node = if whole && !own { source_id } else { id };
                actions.push(Action::Mute { node, muted });
            }
            if pid > 1 {
                actions.push(Action::Close { pid });
            }
            out.push(Use {
                kind,
                key: format!("{}-{id}", kind.word()),
                app_id: asker.app_id,
                name: asker.name,
                pid,
                since: now(),
                target: source.name(),
                muted,
                actions,
            });
        }
        out
    }
}

pub fn run(hub: Arc<Hub>) -> Result<()> {
    pw::init();
    let mut pause = 1;
    loop {
        let began = Instant::now();
        if let Err(err) = session(&hub) {
            eprintln!("in-use marks, PipeWire: {err}");
        }
        hub.set(Kind::Microphone, Vec::new());
        hub.set(Kind::Camera, Vec::new());
        // The service was started again, or it fell. A server that keeps
        // falling is asked less and less often.
        if began.elapsed() > Duration::from_secs(20) {
            pause = 1;
        }
        std::thread::sleep(Duration::from_secs(pause));
        pause = (pause * 2).min(30);
        wait_for_server()?;
    }
}

/// Sleep until PipeWire can be reached. Under systemd its socket stays while
/// the service is started again, so a new file alone must not be waited for.
fn wait_for_server() -> Result<()> {
    use rustix::fs::inotify::{self, WatchFlags};
    let dir = std::env::var_os("XDG_RUNTIME_DIR").ok_or("no runtime directory")?;
    let fd = nexus_config::notifier()?;
    inotify::add_watch(&fd, std::path::Path::new(&dir), WatchFlags::CREATE)?;
    // Asked only now that a new file cannot be missed.
    if std::os::unix::net::UnixStream::connect(std::path::Path::new(&dir).join("pipewire-0")).is_ok()
    {
        return Ok(());
    }
    let mut buffer = [std::mem::MaybeUninit::uninit(); 4096];
    let mut reader = inotify::Reader::new(&fd, &mut buffer);
    loop {
        let event = reader.next()?;
        if event
            .file_name()
            .is_some_and(|n| n.to_bytes() == b"pipewire-0")
        {
            // It listens a moment after the socket appears.
            std::thread::sleep(Duration::from_millis(500));
            return Ok(());
        }
    }
}

/// Keeps a bound object and its listener alive.
type Bound = (Box<dyn pw::proxy::ProxyT>, Box<dyn pw::proxy::Listener>);

fn session(hub: &Arc<Hub>) -> Result<()> {
    let mainloop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&mainloop, None)?;
    let core = context.connect_rc(None)?;
    let registry = core.get_registry_rc()?;
    let graph = Rc::new(RefCell::new(Graph::default()));
    let bound: Rc<RefCell<HashMap<u32, Bound>>> = Rc::default();

    let publish: Rc<dyn Fn()> = Rc::new({
        let (graph, hub) = (graph.clone(), hub.clone());
        move || {
            let graph = graph.borrow();
            hub.set(Kind::Microphone, graph.uses(Kind::Microphone));
            hub.set(Kind::Camera, graph.uses(Kind::Camera));
        }
    });

    let _core_listener = core
        .add_listener_local()
        .error({
            let mainloop = mainloop.clone();
            move |id, _, _, _| {
                if id == 0 {
                    mainloop.quit();
                }
            }
        })
        .register();

    let _registry_listener = registry
        .add_listener_local()
        .global({
            let (graph, bound, publish) = (graph.clone(), bound.clone(), publish.clone());
            let registry = registry.clone();
            move |global| {
                let Some(props) = global.props else { return };
                let id = global.id;
                match global.type_ {
                    ObjectType::Client => {
                        if let Some(pid) =
                            props.get("pipewire.sec.pid").and_then(|p| p.parse().ok())
                        {
                            graph.borrow_mut().clients.insert(id, pid);
                        }
                    }
                    ObjectType::Link => {
                        // Which nodes it joins is only in its own information.
                        let Ok(link) = registry.bind::<pw::link::Link, _>(global) else {
                            return;
                        };
                        let listener = link
                            .add_listener_local()
                            .info({
                                let (graph, publish) = (graph.clone(), publish.clone());
                                move |info| {
                                    let ends = (info.output_node_id(), info.input_node_id());
                                    let new = graph.borrow_mut().links.insert(id, ends);
                                    if new != Some(ends) {
                                        publish();
                                    }
                                }
                            })
                            .register();
                        bound
                            .borrow_mut()
                            .insert(id, (Box::new(link), Box::new(listener)));
                    }
                    ObjectType::Node => {
                        let Ok(node) = registry.bind::<pw::node::Node, _>(global) else {
                            return;
                        };
                        graph.borrow_mut().nodes.insert(
                            id,
                            Node {
                                props: owned(props),
                                running: false,
                            },
                        );
                        node.subscribe_params(&[spa::param::ParamType::Props]);
                        let listener = node
                            .add_listener_local()
                            .info({
                                let (graph, publish) = (graph.clone(), publish.clone());
                                move |info| {
                                    {
                                        let mut graph = graph.borrow_mut();
                                        let n = graph.nodes.entry(id).or_default();
                                        if let Some(props) = info.props() {
                                            n.props.extend(owned(props));
                                        }
                                        n.running =
                                            matches!(info.state(), pw::node::NodeState::Running);
                                    }
                                    publish();
                                }
                            })
                            .param({
                                let (graph, publish) = (graph.clone(), publish.clone());
                                move |_, _, _, _, pod| {
                                    let Some(muted) = pod.and_then(muted_in) else {
                                        return;
                                    };
                                    graph
                                        .borrow_mut()
                                        .nodes
                                        .entry(id)
                                        .or_default()
                                        .props
                                        .insert("nexus.muted".into(), muted.to_string());
                                    publish();
                                }
                            })
                            .register();
                        bound
                            .borrow_mut()
                            .insert(id, (Box::new(node), Box::new(listener)));
                    }
                    _ => {}
                }
            }
        })
        .global_remove({
            let (graph, bound, publish) = (graph.clone(), bound.clone(), publish.clone());
            move |id| {
                bound.borrow_mut().remove(&id);
                let changed = {
                    let mut g = graph.borrow_mut();
                    g.clients.remove(&id);
                    g.links.remove(&id).is_some() | g.nodes.remove(&id).is_some()
                };
                if changed {
                    publish();
                }
            }
        })
        .register();
    mainloop.run();
    Err("the server went away".into())
}

/// The mute switch in a node's `Props`, if it has one.
fn muted_in(pod: &spa::pod::Pod) -> Option<bool> {
    pod.as_object()
        .ok()?
        .find_prop(spa::utils::Id(spa::sys::SPA_PROP_mute))?
        .value()
        .get_bool()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(pairs: &[(&str, &str)]) -> Node {
        Node {
            props: pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            running: true,
        }
    }

    #[test]
    fn only_a_running_capture_of_a_microphone_or_camera_counts() {
        let mut g = Graph::default();
        g.nodes.insert(1, node(&[("media.class", "Audio/Source")]));
        g.nodes.insert(2, node(&[("media.class", "Audio/Sink")]));
        g.nodes.insert(
            3,
            node(&[
                ("media.class", "Stream/Input/Audio"),
                ("application.name", "Rec"),
            ]),
        );
        g.links.insert(10, (2, 3));
        assert!(g.uses(Kind::Microphone).is_empty(), "a sink monitor");
        g.links.insert(10, (1, 3));
        assert_eq!(g.uses(Kind::Microphone)[0].name, "Rec");
        // Muted with the key: the button must free the microphone itself.
        let mute = |g: &mut Graph, id: u32, on: &str| {
            if let Some(n) = g.nodes.get_mut(&id) {
                n.props.insert("nexus.muted".into(), on.into());
            }
        };
        let is = |g: &Graph, node, muted| {
            let u = &g.uses(Kind::Microphone)[0];
            assert_eq!((u.muted, &u.actions[0]), (muted, &Action::Mute { node, muted }));
        };
        is(&g, 3, false);
        mute(&mut g, 1, "true");
        is(&g, 1, true);
        mute(&mut g, 3, "true");
        is(&g, 3, true);
        mute(&mut g, 1, "false");
        is(&g, 3, true);
        mute(&mut g, 3, "false");
        is(&g, 3, false);
        assert!(g.uses(Kind::Camera).is_empty());
        if let Some(n) = g.nodes.get_mut(&3) {
            n.running = false;
        }
        assert!(g.uses(Kind::Microphone).is_empty(), "paused");
        if let Some(n) = g.nodes.get_mut(&3) {
            n.running = true;
            n.props.insert("stream.monitor".into(), "true".into());
        }
        assert!(g.uses(Kind::Microphone).is_empty(), "a level meter");
    }
}
