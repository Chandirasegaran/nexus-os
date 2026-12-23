use crate::core::image as raster;
use crate::core::{Rectangle, Size};
use crate::graphics;

use rustc_hash::{FxHashMap, FxHashSet};
use std::cell::RefCell;
use std::collections::hash_map;

#[derive(Debug)]
pub struct Pipeline {
    cache: RefCell<Cache>,
}

impl Pipeline {
    pub fn new() -> Self {
        Self {
            cache: RefCell::new(Cache::default()),
        }
    }

    pub fn load(
        &self,
        handle: &raster::Handle,
    ) -> Result<raster::Allocation, raster::Error> {
        let mut cache = self.cache.borrow_mut();
        let image = cache.allocate(handle)?;

        #[allow(unsafe_code)]
        Ok(unsafe {
            raster::allocate(handle, Size::new(image.width(), image.height()))
        })
    }

    pub fn dimensions(&self, handle: &raster::Handle) -> Option<Size<u32>> {
        let mut cache = self.cache.borrow_mut();
        let image = cache.allocate(handle).ok()?;

        Some(Size::new(image.width(), image.height()))
    }

    pub fn draw(
        &mut self,
        handle: &raster::Handle,
        filter_method: raster::FilterMethod,
        bounds: Rectangle,
        opacity: f32,
        pixels: &mut tiny_skia::PixmapMut<'_>,
        transform: tiny_skia::Transform,
        clip_mask: Option<&tiny_skia::Mask>,
    ) {
        let mut cache = self.cache.borrow_mut();

        let Ok(image) = cache.allocate(handle) else {
            return;
        };

        let width_scale = bounds.width / image.width() as f32;
        let height_scale = bounds.height / image.height() as f32;

        let transform = transform.pre_scale(width_scale, height_scale);

        let quality = match filter_method {
            raster::FilterMethod::Linear => tiny_skia::FilterQuality::Bilinear,
            raster::FilterMethod::Nearest => tiny_skia::FilterQuality::Nearest,
        };

        pixels.draw_pixmap(
            (bounds.x / width_scale) as i32,
            (bounds.y / height_scale) as i32,
            image,
            &tiny_skia::PixmapPaint {
                quality,
                opacity,
                ..Default::default()
            },
            transform,
            clip_mask,
        );
    }

    /// NexusOS: an opaque image that lands pixel for pixel is copied row by
    /// row, inside `clip`, instead of going through the blend pipeline and a
    /// clip mask. Returns `false`, having drawn nothing, for any other image.
    pub fn blit(
        &self,
        handle: &raster::Handle,
        bounds: Rectangle,
        clip: Rectangle,
        pixels: &mut tiny_skia::PixmapMut<'_>,
    ) -> bool {
        let mut cache = self.cache.borrow_mut();

        if cache.allocate(handle).is_err() {
            return false;
        }

        let Some(Some(entry)) = cache.entries.get(&handle.id()) else {
            return false;
        };

        let aligned = |v: f32| (v - v.round()).abs() < 0.02;

        if !entry.opaque
            || !aligned(bounds.x)
            || !aligned(bounds.y)
            || (bounds.width - entry.width as f32).abs() >= 0.02
            || (bounds.height - entry.height as f32).abs() >= 0.02
        {
            return false;
        }

        let (x, y) = (bounds.x.round() as i64, bounds.y.round() as i64);
        let stride = pixels.width() as i64;

        let left = x.max(clip.x.round() as i64).max(0);
        let top = y.max(clip.y.round() as i64).max(0);
        let right = (x + i64::from(entry.width))
            .min((clip.x + clip.width).round() as i64)
            .min(stride);
        let bottom = (y + i64::from(entry.height))
            .min((clip.y + clip.height).round() as i64)
            .min(i64::from(pixels.height()));

        if left < right {
            let target: &mut [u32] = bytemuck::cast_slice_mut(pixels.data_mut());
            let length = (right - left) as usize;

            for row in top..bottom {
                let from = ((row - y) * i64::from(entry.width) + left - x) as usize;
                let to = (row * stride + left) as usize;

                target[to..to + length]
                    .copy_from_slice(&entry.pixels[from..from + length]);
            }
        }

        true
    }

    pub fn trim_cache(&mut self) {
        self.cache.borrow_mut().trim();
    }
}

#[derive(Debug, Default)]
struct Cache {
    entries: FxHashMap<raster::Id, Option<Entry>>,
    hits: FxHashSet<raster::Id>,
}

impl Cache {
    pub fn allocate(
        &mut self,
        handle: &raster::Handle,
    ) -> Result<tiny_skia::PixmapRef<'_>, raster::Error> {
        let id = handle.id();

        if let hash_map::Entry::Vacant(entry) = self.entries.entry(id) {
            let image = match graphics::image::load(handle) {
                Ok(image) => image,
                Err(error) => {
                    let _ = entry.insert(None);

                    return Err(error);
                }
            };

            if image.width() == 0 || image.height() == 0 {
                return Err(raster::Error::Empty);
            }

            let mut buffer =
                vec![0u32; image.width() as usize * image.height() as usize];
            // NexusOS: opaque pixels need no premultiplying, and an image made
            // only of them can be copied straight to the screen (`blit`).
            let mut opaque = true;

            for (to, pixel) in buffer.iter_mut().zip(image.pixels()) {
                let [r, g, b, a] = pixel.0;

                *to = if a == u8::MAX {
                    u32::from_ne_bytes([b, g, r, a])
                } else {
                    opaque = false;
                    bytemuck::cast(
                        tiny_skia::ColorU8::from_rgba(b, g, r, a).premultiply(),
                    )
                };
            }

            let _ = entry.insert(Some(Entry {
                width: image.width(),
                height: image.height(),
                pixels: buffer,
                opaque,
            }));
        }

        let _ = self.hits.insert(id);

        Ok(self
            .entries
            .get(&id)
            .unwrap()
            .as_ref()
            .map(|entry| {
                tiny_skia::PixmapRef::from_bytes(
                    bytemuck::cast_slice(&entry.pixels),
                    entry.width,
                    entry.height,
                )
                .expect("Build pixmap from image bytes")
            })
            .expect("Image should be allocated"))
    }

    fn trim(&mut self) {
        self.entries.retain(|key, _| self.hits.contains(key));
        self.hits.clear();
    }
}

#[derive(Debug)]
struct Entry {
    width: u32,
    height: u32,
    pixels: Vec<u32>,
    opaque: bool,
}
