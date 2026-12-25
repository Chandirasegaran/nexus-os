//! The clipboard channel, text only. The channel calls in here while the
//! session handles a packet; what has to be sent back goes through the
//! session's own list.

use super::CLIP_LIMIT;
use ironrdp::cliprdr::{
    backend::CliprdrBackend,
    pdu::{
        ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags, FileContentsRequest,
        FileContentsResponse, FormatDataRequest, FormatDataResponse, LockDataId,
    },
};
use std::sync::mpsc::Sender;

#[derive(Debug)]
pub enum Ask {
    /// Say what is on the clipboard here.
    Advertise,
    /// The other side has text; fetch it.
    Fetch,
    /// The other side wants the text in this format.
    Give(ClipboardFormatId),
    /// The text arrived.
    Got(String),
}

#[derive(Debug)]
pub struct Text(pub Sender<Ask>);

impl Text {
    fn ask(&self, ask: Ask) {
        // The session owns the other end as long as the channel lives.
        let _ = self.0.send(ask);
    }
}

ironrdp::core::impl_as_any!(Text);

impl CliprdrBackend for Text {
    fn max_message_size(&self) -> Option<usize> {
        // Twice the text in UTF-16, and the header.
        Some(CLIP_LIMIT * 2 + 1024)
    }
    fn temporary_directory(&self) -> &str {
        ".cliprdr"
    }
    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::empty()
    }
    fn on_ready(&mut self) {}
    fn on_request_format_list(&mut self) {
        self.ask(Ask::Advertise);
    }
    fn on_process_negotiated_capabilities(&mut self, _: ClipboardGeneralCapabilityFlags) {}
    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        if formats
            .iter()
            .any(|f| f.id == ClipboardFormatId::CF_UNICODETEXT)
        {
            self.ask(Ask::Fetch);
        }
    }
    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        self.ask(Ask::Give(request.format));
    }
    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        if response.is_error() || response.data().len() > CLIP_LIMIT * 2 {
            return;
        }
        if let Ok(text) = response.to_unicode_string() {
            self.ask(Ask::Got(from_windows(&text)));
        }
    }
    fn on_file_contents_request(&mut self, _: FileContentsRequest) {}
    fn on_file_contents_response(&mut self, _: FileContentsResponse<'_>) {}
    fn on_lock(&mut self, _: LockDataId) {}
    fn on_unlock(&mut self, _: LockDataId) {}
}

pub fn to_windows(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

pub fn from_windows(text: &str) -> String {
    text.replace("\r\n", "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_ends() {
        assert_eq!(to_windows("a\nb\r\nc"), "a\r\nb\r\nc");
        assert_eq!(from_windows("a\r\nb"), "a\nb");
    }
}
