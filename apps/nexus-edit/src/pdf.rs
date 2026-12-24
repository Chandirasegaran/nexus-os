//! A PDF whose pages are pictures, so that what is printed is shaped exactly as
//! it is on screen, Tamil and emoji included.

use std::io::{self, Write};

/// A4 in points.
pub const PAGE: (f32, f32) = (595.0, 842.0);

pub struct Pdf<W: Write> {
    out: W,
    at: usize,
    /// Where each object starts; the first two are the catalogue and page list.
    offsets: Vec<usize>,
    pages: Vec<usize>,
}

impl<W: Write> Pdf<W> {
    pub fn new(out: W) -> io::Result<Self> {
        let mut p = Self {
            out,
            at: 0,
            offsets: vec![0, 0],
            pages: Vec::new(),
        };
        p.put(b"%PDF-1.5\n%\xE2\xE3\xCF\xD3\n")?;
        Ok(p)
    }

    fn put(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.at += bytes.len();
        self.out.write_all(bytes)
    }

    fn object(&mut self, head: &str, stream: Option<&[u8]>) -> io::Result<usize> {
        self.offsets.push(self.at);
        let n = self.offsets.len();
        self.put(format!("{n} 0 obj\n{head}\n").as_bytes())?;
        if let Some(s) = stream {
            self.put(b"stream\n")?;
            self.put(s)?;
            self.put(b"\nendstream\n")?;
        }
        self.put(b"endobj\n")?;
        Ok(n)
    }

    /// One page filled by an RGB picture of `width` by `height`.
    pub fn page(&mut self, width: u32, height: u32, rgb: &[u8]) -> io::Result<()> {
        let data = miniz_oxide::deflate::compress_to_vec_zlib(rgb, 6);
        let image = self.object(
            &format!(
                "<< /Type /XObject /Subtype /Image /Width {width} /Height {height} \
                 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>",
                data.len()
            ),
            Some(&data),
        )?;
        let draw = format!("q {} 0 0 {} 0 0 cm /I Do Q", PAGE.0, PAGE.1);
        let content = self.object(
            &format!("<< /Length {} >>", draw.len()),
            Some(draw.as_bytes()),
        )?;
        let page = self.object(
            &format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Contents {content} 0 R \
                 /Resources << /XObject << /I {image} 0 R >> >> >>",
                PAGE.0, PAGE.1
            ),
            None,
        )?;
        self.pages.push(page);
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<W> {
        let kids: Vec<String> = self.pages.iter().map(|p| format!("{p} 0 R")).collect();
        for (n, body) in [
            (1, "<< /Type /Catalog /Pages 2 0 R >>".to_owned()),
            (
                2,
                format!(
                    "<< /Type /Pages /Count {} /Kids [{}] >>",
                    kids.len(),
                    kids.join(" ")
                ),
            ),
        ] {
            self.offsets[n - 1] = self.at;
            self.put(format!("{n} 0 obj\n{body}\nendobj\n").as_bytes())?;
        }
        let xref = self.at;
        let count = self.offsets.len() + 1;
        self.put(format!("xref\n0 {count}\n0000000000 65535 f \n").as_bytes())?;
        for o in self.offsets.clone() {
            self.put(format!("{o:010} 00000 n \n").as_bytes())?;
        }
        self.put(
            format!("trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n")
                .as_bytes(),
        )?;
        self.out.flush()?;
        Ok(self.out)
    }
}
