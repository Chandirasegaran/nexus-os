//! One connection from start to end. It waits for the network or for the
//! window and does nothing otherwise.

use super::{
    Area, CLIP_LIMIT, Command, End, Event, MAX_SIDE, MIN_SIDE, Screen, Target, Trust, clip, sound,
    tls,
};
use iced::futures::channel::mpsc::UnboundedSender as Events;
use ironrdp::{
    cliprdr::{CliprdrClient, pdu::ClipboardFormat, pdu::ClipboardFormatId},
    connector::{
        self, ClientConnector, ClientConnectorState, ServerName,
        connection_activation::ConnectionActivationState,
    },
    core::WriteBuf,
    displaycontrol::{client::DisplayControlClient, pdu::MonitorLayoutEntry},
    dvc::DrdynvcClient,
    input,
    pdu::{
        gcc, nego,
        rdp::{capability_sets, client_info},
    },
    session::{ActiveStage, ActiveStageBuilder, ActiveStageOutput, image::DecodedImage},
    svc::SvcProcessorMessages,
};
use ironrdp_tokio::{FramedWrite as _, NetworkClient, TokioFramed};
use std::{
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};
use tokio::{net::TcpStream, sync::mpsc as channel};
use tokio_rustls::client::TlsStream;

/// Connecting, TLS and signing in together.
const HANDSHAKE: Duration = Duration::from_secs(15);

type Stream = TokioFramed<TlsStream<TcpStream>>;

/// Only NTLM is used, which asks no other server.
struct NoKerberos;

impl NetworkClient for NoKerberos {
    async fn send(
        &mut self,
        _: &connector::sspi::generator::NetworkRequest,
    ) -> connector::ConnectorResult<Vec<u8>> {
        Err(connector::general_err!("Kerberos is not set up"))
    }
}

pub fn run(
    target: Target,
    screen: Arc<Mutex<Screen>>,
    events: Events<Event>,
    mut inbox: channel::UnboundedReceiver<Command>,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            let _ = events.unbounded_send(Event::Ended(End::Closed(e.to_string())));
            return;
        }
    };
    let end = runtime.block_on(async {
        let (asked, asks) = mpsc::channel();
        let opened = tokio::select! {
            o = tokio::time::timeout(HANDSHAKE, open(&target, asked)) => {
                o.unwrap_or_else(|_| Err(End::Unreachable("It did not answer.".into())))
            }
            () = leaving(&mut inbox) => Err(End::Left),
        };
        match opened {
            Ok(session) => session.serve(&screen, &events, &mut inbox, &asks).await,
            Err(end) => end,
        }
    });
    let _ = events.unbounded_send(Event::Ended(end));
}

async fn leaving(inbox: &mut channel::UnboundedReceiver<Command>) {
    while !matches!(inbox.recv().await, Some(Command::Leave) | None) {}
}

struct Session {
    framed: Stream,
    stage: ActiveStage,
    image: DecodedImage,
    activation: connector::connection_activation::ConnectionActivationFactory,
    asks_clipboard: bool,
}

fn config(target: &Target) -> connector::Config {
    let (width, height) =
        MonitorLayoutEntry::adjust_display_size(u32::from(target.width), u32::from(target.height));
    #[allow(deprecated)]
    connector::Config {
        desktop_size: connector::DesktopSize {
            width: u16::try_from(width).unwrap_or(1024),
            height: u16::try_from(height).unwrap_or(768),
        },
        monitor_layout: None,
        desktop_scale_factor: target.scale.clamp(100, 500),
        desktop_physical_size: None,
        desktop_orientation: None,
        device_scale_factor: None,
        monitor_extended_layout: None,
        relative_mouse_input: false,
        // Network Level Authentication where the other side has it, TLS where
        // not. The old RDP security is never offered.
        enable_tls: true,
        enable_credssp: true,
        enable_standard_rdp_security: false,
        credentials: connector::Credentials::UsernamePassword {
            username: target.user.clone(),
            password: target.password.clone(),
        },
        domain: target.domain.clone(),
        client_build: 0,
        client_name: "NexusOS".into(),
        keyboard_type: gcc::KeyboardType::IBM_ENHANCED,
        keyboard_subtype: 0,
        keyboard_functional_keys_count: 12,
        keyboard_layout: 0x409,
        connection_type: gcc::ConnectionType::Lan,
        ime_file_name: String::new(),
        bitmap: None,
        dig_product_id: String::new(),
        client_dir: String::new(),
        alternate_shell: String::new(),
        work_dir: String::new(),
        remote_application_mode: false,
        rail_support_level: capability_sets::RailSupportLevel::empty(),
        platform: capability_sets::MajorPlatformType::UNIX,
        hardware_id: None,
        request_data: None,
        // With TLS alone the password goes with the sign-in request.
        autologon: true,
        enable_audio_playback: target.sound,
        enable_audio_capture: false,
        redirect_multiple_audio_devices: false,
        audio_playback_mode: Some(if target.sound {
            connector::AudioPlaybackMode::Client
        } else {
            connector::AudioPlaybackMode::Disabled
        }),
        performance_flags: client_info::PerformanceFlags::default(),
        license_cache: None,
        timezone_info: client_info::TimezoneInfo::default(),
        dynamic_time_zone: None,
        compression_type: None,
        enable_server_pointer: true,
        pointer_software_rendering: true,
        multitransport_flags: None,
        support_dyn_vc_gfx_protocol: false,
        rdp_version: gcc::RdpVersion::V5_PLUS,
    }
}

async fn open(target: &Target, asks: mpsc::Sender<clip::Ask>) -> Result<Session, End> {
    let tcp = TcpStream::connect((target.host.as_str(), target.port))
        .await
        .map_err(|e| End::Unreachable(e.to_string()))?;
    let _ = tcp.set_nodelay(true);
    let local = tcp
        .local_addr()
        .map_err(|e| End::Unreachable(e.to_string()))?;

    let mut connector = ClientConnector::new(config(target), local);
    let dynamic =
        DrdynvcClient::new().with_dynamic_channel(DisplayControlClient::new(|_| Ok(Vec::new())));
    connector.attach_static_channel(dynamic);
    if target.clipboard {
        connector.attach_static_channel(CliprdrClient::new(Box::new(clip::Text(asks))));
    }
    if target.sound {
        connector.attach_static_channel(ironrdp::rdpsnd::client::Rdpsnd::new(Box::new(
            sound::Player::default(),
        )));
        // Windows sends no sound without the drive channel, even an empty one.
        connector.attach_static_channel(ironrdp::rdpdr::Rdpdr::new(
            Box::new(ironrdp::rdpdr::NoopRdpdrBackend),
            "NexusOS".into(),
        ));
    }

    let closed = |e: String| End::Closed(e);
    let mut framed = TokioFramed::new(tcp);
    let upgrade = ironrdp_tokio::connect_begin(&mut framed, &mut connector)
        .await
        .map_err(|e| closed(e.report().to_string()))?;
    let nla = matches!(
        connector.state,
        ClientConnectorState::EnhancedSecurityUpgrade { selected_protocol }
            if selected_protocol.intersects(
                nego::SecurityProtocol::HYBRID | nego::SecurityProtocol::HYBRID_EX,
            )
    );
    let (tcp, extra) = framed.into_inner();
    // Bytes before the handshake would be someone else's words read as the
    // server's.
    if !extra.is_empty() {
        return Err(closed("The answer was not as expected.".into()));
    }
    let (tls, fingerprint, key) = tls::upgrade(tcp, &target.host).await.map_err(closed)?;

    // Nothing secret has been sent up to here.
    let seen = Trust { fingerprint, nla };
    match &target.trust {
        Some(t) if t.fingerprint == seen.fingerprint && (!t.nla || seen.nla) => {}
        trust => {
            return Err(End::Certificate {
                changed: trust.is_some(),
                seen,
            });
        }
    }

    let upgraded = ironrdp_tokio::mark_as_upgraded(upgrade, &mut connector);
    let mut framed = TokioFramed::new(tls);
    let outcome = ironrdp_tokio::connect_finalize(
        upgraded,
        connector,
        &mut framed,
        &mut NoKerberos,
        ServerName::new(target.host.clone()),
        key,
        None,
    )
    .await
    .map_err(|e| {
        use connector::ConnectorErrorKind as Kind;
        match e.kind() {
            Kind::Credssp(_) | Kind::AccessDenied => End::Refused,
            // A server that dislikes the name or password often just hangs up
            // while signing in.
            _ if nla && e.report().to_string().contains("CredSSP") => End::Refused,
            _ => End::Closed(e.report().to_string()),
        }
    })?;
    let result = outcome
        .into_connected()
        .map_err(|e| End::Closed(e.report().to_string()))?;

    let size = result.desktop_size;
    let image = picture(size.width, size.height)?;
    let stage = ActiveStageBuilder {
        static_channels: result.static_channels,
        user_channel_id: result.user_channel_id,
        io_channel_id: result.io_channel_id,
        message_channel_id: result.message_channel_id,
        share_id: result.share_id,
        compression_type: result.compression_type,
        enable_server_pointer: result.enable_server_pointer,
        pointer_software_rendering: result.pointer_software_rendering,
    }
    .build();
    Ok(Session {
        framed,
        stage,
        image,
        activation: result.activation_factory,
        asks_clipboard: target.clipboard,
    })
}

/// The picture to decode into, if the size the server names is sane.
fn picture(width: u16, height: u16) -> Result<DecodedImage, End> {
    let sane = MIN_SIDE..=MAX_SIDE;
    if !sane.contains(&width) || !sane.contains(&height) {
        return Err(End::Closed(format!(
            "The other side named an impossible size, {width} by {height}."
        )));
    }
    Ok(DecodedImage::new(
        ironrdp::graphics::image_processing::PixelFormat::RgbA32,
        width,
        height,
    ))
}

impl Session {
    async fn serve(
        mut self,
        screen: &Mutex<Screen>,
        events: &Events<Event>,
        inbox: &mut channel::UnboundedReceiver<Command>,
        asks: &mpsc::Receiver<clip::Ask>,
    ) -> End {
        let _ = events.unbounded_send(Event::Connected);
        let mut keyboard = input::Database::new();
        // What was copied here, for when the other side asks.
        let mut copied = String::new();
        loop {
            let outputs = tokio::select! {
                pdu = self.framed.read_pdu() => {
                    let (action, frame) = match pdu {
                        Ok(p) => p,
                        Err(e) => return End::Closed(e.to_string()),
                    };
                    let at = self.framed.last_read_at();
                    self.stage.process(&mut self.image, action, &frame, at)
                }
                command = inbox.recv() => {
                    let operations = match command {
                        Some(Command::Input(o)) => keyboard.apply(o),
                        Some(Command::Release) => keyboard.release_all(),
                        Some(Command::Resize { width, height, scale }) => {
                            if let Err(e) = self.resize(width, height, scale).await {
                                return e;
                            }
                            continue;
                        }
                        Some(Command::Clipboard(text)) => {
                            if text.len() > CLIP_LIMIT || text == copied {
                                continue;
                            }
                            copied = text;
                            if let Err(e) = self.clipboard(clip::Ask::Advertise, &copied).await {
                                return e;
                            }
                            continue;
                        }
                        Some(Command::Leave) | None => {
                            if let Ok(out) = self.stage.graceful_shutdown() {
                                for o in out {
                                    if let ActiveStageOutput::ResponseFrame(f) = o {
                                        let _ = self.framed.write_all(&f).await;
                                    }
                                }
                            }
                            return End::Left;
                        }
                    };
                    self.stage.process_fastpath_input(&mut self.image, &operations)
                }
            };
            let outputs = match outputs {
                Ok(o) => o,
                Err(e) => return End::Closed(e.report().to_string()),
            };
            for output in outputs {
                match output {
                    ActiveStageOutput::ResponseFrame(frame) => {
                        if let Err(e) = self.framed.write_all(&frame).await {
                            return End::Closed(e.to_string());
                        }
                    }
                    ActiveStageOutput::GraphicsUpdate(r) => {
                        self.show(
                            screen,
                            events,
                            Area {
                                x: r.left,
                                y: r.top,
                                width: (r.right.saturating_sub(r.left)).saturating_add(1),
                                height: (r.bottom.saturating_sub(r.top)).saturating_add(1),
                            },
                        );
                    }
                    ActiveStageOutput::DeactivateAll => {
                        if let Err(end) = self.reactivate().await {
                            return end;
                        }
                    }
                    ActiveStageOutput::Terminate(reason) => {
                        return End::Closed(reason.description());
                    }
                    _ => {}
                }
            }
            while let Ok(ask) = asks.try_recv() {
                if let clip::Ask::Got(text) = ask {
                    copied.clone_from(&text);
                    let _ = events.unbounded_send(Event::Clipboard(text));
                } else if let Err(e) = self.clipboard(ask, &copied).await {
                    return e;
                }
            }
        }
    }

    fn show(&self, screen: &Mutex<Screen>, events: &Events<Event>, area: Area) {
        let Ok(mut screen) = screen.lock() else {
            return;
        };
        if screen.take(
            self.image.data(),
            self.image.width(),
            self.image.height(),
            area,
        ) {
            let _ = events.unbounded_send(Event::Picture);
        }
    }

    async fn resize(&mut self, width: u16, height: u16, scale: u32) -> Result<(), End> {
        let (width, height) =
            MonitorLayoutEntry::adjust_display_size(u32::from(width), u32::from(height));
        if (width, height)
            == (
                u32::from(self.image.width()),
                u32::from(self.image.height()),
            )
        {
            return Ok(());
        }
        // A server without the channel keeps its size.
        match self
            .stage
            .encode_resize(width, height, Some(scale.clamp(100, 500)), None)
        {
            Some(Ok(frame)) => self.write(&frame).await,
            _ => Ok(()),
        }
    }

    async fn write(&mut self, frame: &[u8]) -> Result<(), End> {
        self.framed
            .write_all(frame)
            .await
            .map_err(|e| End::Closed(e.to_string()))
    }

    async fn clipboard(&mut self, ask: clip::Ask, copied: &str) -> Result<(), End> {
        if !self.asks_clipboard {
            return Ok(());
        }
        let Some(channel) = self.stage.get_svc_processor_mut::<CliprdrClient>() else {
            return Ok(());
        };
        let messages: Result<SvcProcessorMessages<_>, _> = match ask {
            clip::Ask::Advertise => {
                let formats: &[ClipboardFormat] = if copied.is_empty() {
                    &[]
                } else {
                    &[ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT)]
                };
                channel.initiate_copy(formats)
            }
            clip::Ask::Fetch => channel.initiate_paste(ClipboardFormatId::CF_UNICODETEXT),
            clip::Ask::Give(format) => {
                use ironrdp::cliprdr::pdu::OwnedFormatDataResponse as Response;
                channel.submit_format_data(if format == ClipboardFormatId::CF_UNICODETEXT {
                    Response::new_unicode_string(&clip::to_windows(copied))
                } else {
                    Response::new_error()
                })
            }
            clip::Ask::Got(_) => return Ok(()),
        };
        // Refused while the channel is still starting; it asks again itself.
        let Ok(messages) = messages else {
            return Ok(());
        };
        match self.stage.process_svc_processor_messages(messages) {
            Ok(frame) => self.write(&frame).await,
            Err(e) => Err(End::Closed(e.report().to_string())),
        }
    }

    /// The server starts over, after a change of size.
    async fn reactivate(&mut self) -> Result<(), End> {
        let mut sequence = self.activation.create();
        let mut buffer = WriteBuf::new();
        let step = async {
            loop {
                let written = ironrdp_tokio::single_sequence_step_read(
                    &mut self.framed,
                    &mut sequence,
                    &mut buffer,
                )
                .await
                .map_err(|e| End::Closed(e.report().to_string()))?;
                if written.size().is_some() {
                    self.framed
                        .write_all(buffer.filled())
                        .await
                        .map_err(|e| End::Closed(e.to_string()))?;
                }
                if let ConnectionActivationState::Finalized {
                    desktop_size,
                    share_id,
                    enable_server_pointer,
                    pointer_software_rendering,
                    ..
                } = sequence.connection_activation_state()
                {
                    return Ok((
                        desktop_size,
                        share_id,
                        enable_server_pointer,
                        pointer_software_rendering,
                    ));
                }
            }
        };
        let (size, share, pointer, software) = tokio::time::timeout(HANDSHAKE, step)
            .await
            .map_err(|_| End::Closed("It stopped answering.".into()))??;
        self.image = picture(size.width, size.height)?;
        let chunk = self.stage.static_channel_chunk_size();
        self.stage.reactivate(
            sequence.io_channel_id(),
            sequence.user_channel_id(),
            share,
            pointer,
            software,
            chunk,
        );
        Ok(())
    }
}
