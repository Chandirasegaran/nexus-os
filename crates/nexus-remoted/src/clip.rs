//! The clipboard, text only, both ways.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ironrdp_cliprdr::{
    backend::{ClipboardMessage, CliprdrBackend, CliprdrBackendFactory},
    pdu::{
        ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags, FileContentsRequest,
        FileContentsResponse, FormatDataRequest, FormatDataResponse, LockDataId,
        OwnedFormatDataResponse,
    },
};
use ironrdp_server::{CliprdrServerFactory, ServerEvent, ServerEventSender};
use nexus_ipc::remote::Act;
use tokio::sync::mpsc::UnboundedSender;

use crate::link::Acts;

/// The most text passed either way.
const LIMIT: usize = nexus_ipc::remote::LINE / 8;

#[derive(Debug, Default)]
struct Shared {
    /// Copied on this computer.
    text: Option<String>,
    server: Option<UnboundedSender<ServerEvent>>,
}

#[derive(Clone)]
pub struct Clipboard {
    shared: Arc<Mutex<Shared>>,
    acts: Acts,
}

impl std::fmt::Debug for Clipboard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // What is on it is nobody's business in a log.
        f.write_str("Clipboard")
    }
}

impl Clipboard {
    pub fn new(acts: Acts) -> Self {
        Self {
            shared: Arc::default(),
            acts,
        }
    }

    fn shared(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn tell(&self, message: ClipboardMessage) {
        if let Some(server) = &self.shared().server {
            let _ = server.send(ServerEvent::Clipboard(message));
        }
    }

    /// Say what can be pasted over there.
    fn offer(&self) {
        let formats = match self.shared().text {
            Some(_) => vec![ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT)],
            None => Vec::new(),
        };
        self.tell(ClipboardMessage::SendInitiateCopy(formats));
    }

    /// The window manager says what was copied here; empty takes it back.
    pub fn copied(&self, text: String) {
        self.shared().text = Some(text).filter(|t| !t.is_empty() && t.len() <= LIMIT);
        self.offer();
    }

    /// Nothing of one connection is offered to the next.
    pub fn forget(&self) {
        self.shared().text = None;
    }
}

ironrdp_core::impl_as_any!(Clipboard);

impl CliprdrBackend for Clipboard {
    fn max_message_size(&self) -> Option<usize> {
        // Twice the text in UTF-16, and the header.
        Some(LIMIT * 2 + 1024)
    }
    fn temporary_directory(&self) -> &str {
        ".cliprdr"
    }
    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::empty()
    }
    fn on_ready(&mut self) {}
    fn on_request_format_list(&mut self) {
        self.offer();
    }
    fn on_process_negotiated_capabilities(&mut self, _: ClipboardGeneralCapabilityFlags) {}
    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        if formats
            .iter()
            .any(|f| f.id == ClipboardFormatId::CF_UNICODETEXT)
        {
            self.tell(ClipboardMessage::SendInitiatePaste(
                ClipboardFormatId::CF_UNICODETEXT,
            ));
        }
    }
    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        let text = self.shared().text.clone();
        let response = match text {
            Some(text) if request.format == ClipboardFormatId::CF_UNICODETEXT => {
                OwnedFormatDataResponse::new_unicode_string(
                    &text.replace("\r\n", "\n").replace('\n', "\r\n"),
                )
            }
            _ => OwnedFormatDataResponse::new_error(),
        };
        self.tell(ClipboardMessage::SendFormatData(response));
    }
    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        if response.is_error() || response.data().len() > LIMIT * 2 {
            return;
        }
        if let Ok(text) = response.to_unicode_string()
            && text.len() <= LIMIT
        {
            self.acts.send(Act::Clipboard {
                text: text.replace("\r\n", "\n"),
            });
        }
    }
    fn on_file_contents_request(&mut self, _: FileContentsRequest) {}
    fn on_file_contents_response(&mut self, _: FileContentsResponse<'_>) {}
    fn on_lock(&mut self, _: LockDataId) {}
    fn on_unlock(&mut self, _: LockDataId) {}
}

impl CliprdrBackendFactory for Clipboard {
    fn build_cliprdr_backend(&self) -> Box<dyn CliprdrBackend> {
        Box::new(self.clone())
    }
}

impl ServerEventSender for Clipboard {
    fn set_sender(&mut self, sender: UnboundedSender<ServerEvent>) {
        self.shared().server = Some(sender);
    }
}

impl CliprdrServerFactory for Clipboard {}
