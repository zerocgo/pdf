#[scarf::bridge]
pub mod pdf {
    use hayro::hayro_interpret::InterpreterSettings;
    use hayro::hayro_syntax::page::Page;
    use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
    use hayro::kurbo::Affine;
    use hayro::vello_cpu::color::palette::css::TRANSPARENT;
    use hayro::vello_cpu::color::{AlphaColor, Srgb};
    use hayro::vello_cpu::peniko::ImageAlphaType;
    use hayro::vello_cpu::{
        Pixmap, PixmapMut, RasterizerSettings, RenderContext, Resources, TargetInit,
    };
    use hayro::{RenderCache, RenderSettings, render_into};
    use scarf::OwnedBytes;

    #[scarf(pod)]
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct PageSize {
        pub width: f32,
        pub height: f32,
    }

    #[scarf(pod)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct RasterInfo {
        pub width: u32,
        pub height: u32,
        pub byte_len: usize,
    }

    #[scarf(record)]
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct RenderOptions {
        pub scale_x: f32,
        pub scale_y: f32,
        pub width: u32,
        pub height: u32,
        pub background_rgba: Option<u32>,
    }

    #[scarf(export)]
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum PdfError {
        Parse(String),
        PageOutOfRange { page: usize, count: usize },
        InvalidDimensions { width: u32, height: u32 },
        BufferTooSmall { need: usize, got: usize },
        Encode(String),
    }

    #[scarf(object)]
    pub struct Document {
        inner: Pdf,
    }

    struct RenderLayout {
        width: u16,
        height: u16,
        byte_len: usize,
        scale_x: f64,
        scale_y: f64,
    }

    impl RenderLayout {
        fn raster_info(&self) -> RasterInfo {
            RasterInfo {
                width: u32::from(self.width),
                height: u32::from(self.height),
                byte_len: self.byte_len,
            }
        }
    }

    fn format_load_error(err: LoadPdfError) -> PdfError {
        let msg = match err {
            LoadPdfError::Invalid => "invalid PDF document".to_string(),
            LoadPdfError::Decryption(DecryptionError::MissingIDEntry) => {
                "encrypted PDF is missing trailer ID entry".to_string()
            }
            LoadPdfError::Decryption(DecryptionError::PasswordProtected) => {
                "PDF is password-protected or password is incorrect".to_string()
            }
            LoadPdfError::Decryption(DecryptionError::InvalidEncryption) => {
                "PDF has invalid encryption dictionary".to_string()
            }
            LoadPdfError::Decryption(DecryptionError::UnsupportedAlgorithm) => {
                "PDF uses an unsupported encryption algorithm".to_string()
            }
        };
        PdfError::Parse(msg)
    }

    fn normalize_scale(value: f32) -> f64 {
        if value > 0.0 && value.is_finite() {
            f64::from(value)
        } else {
            1.0
        }
    }

    fn to_u16_dim(value: f64) -> Option<u16> {
        if !value.is_finite() || value < 1.0 || value > f64::from(u16::MAX) {
            return None;
        }
        let rounded = value.ceil();
        if rounded > f64::from(u16::MAX) {
            return None;
        }
        Some(rounded as u16)
    }

    fn compute_layout(page: &Page<'_>, opts: RenderOptions) -> Result<RenderLayout, PdfError> {
        let (page_w, page_h) = page.render_dimensions();
        let sw = f64::from(page_w);
        let sh = f64::from(page_h);
        if !sw.is_finite() || !sh.is_finite() || sw <= 0.0 || sh <= 0.0 {
            return Err(PdfError::InvalidDimensions {
                width: 0,
                height: 0,
            });
        }

        let (width, height, scale_x, scale_y) = match (opts.width, opts.height) {
            (0, 0) => {
                let sx = normalize_scale(opts.scale_x);
                let sy = normalize_scale(opts.scale_y);
                let w_f = (sw * sx).ceil().max(1.0);
                let h_f = (sh * sy).ceil().max(1.0);
                let (Some(w), Some(h)) = (to_u16_dim(w_f), to_u16_dim(h_f)) else {
                    return Err(PdfError::InvalidDimensions {
                        width: w_f.min(f64::from(u32::MAX)) as u32,
                        height: h_f.min(f64::from(u32::MAX)) as u32,
                    });
                };
                (w, h, sx, sy)
            }
            (w_req, 0) => {
                let sx = f64::from(w_req) / sw;
                let h_f = (sh * sx).ceil().max(1.0);
                let (Ok(w), Some(h)) = (u16::try_from(w_req), to_u16_dim(h_f)) else {
                    return Err(PdfError::InvalidDimensions {
                        width: w_req,
                        height: h_f.min(f64::from(u32::MAX)) as u32,
                    });
                };
                (w, h, sx, sx)
            }
            (0, h_req) => {
                let sy = f64::from(h_req) / sh;
                let w_f = (sw * sy).ceil().max(1.0);
                let (Some(w), Ok(h)) = (to_u16_dim(w_f), u16::try_from(h_req)) else {
                    return Err(PdfError::InvalidDimensions {
                        width: w_f.min(f64::from(u32::MAX)) as u32,
                        height: h_req,
                    });
                };
                (w, h, sy, sy)
            }
            (w_req, h_req) => {
                let (Ok(w), Ok(h)) = (u16::try_from(w_req), u16::try_from(h_req)) else {
                    return Err(PdfError::InvalidDimensions {
                        width: w_req,
                        height: h_req,
                    });
                };
                (w, h, f64::from(w) / sw, f64::from(h) / sh)
            }
        };

        let byte_len = usize::from(width)
            .checked_mul(usize::from(height))
            .and_then(|px| px.checked_mul(4))
            .ok_or(PdfError::InvalidDimensions {
                width: u32::from(width),
                height: u32::from(height),
            })?;

        Ok(RenderLayout {
            width,
            height,
            byte_len,
            scale_x,
            scale_y,
        })
    }

    fn background_color(rgba: Option<u32>) -> AlphaColor<Srgb> {
        match rgba {
            Some(v) => {
                let [r, g, b, a] = v.to_be_bytes();
                AlphaColor::from_rgba8(r, g, b, a)
            }
            None => TRANSPARENT,
        }
    }

    fn build_render_context(page: &Page<'_>, layout: &RenderLayout) -> RenderContext {
        let mut ctx = RenderContext::new(layout.width, layout.height);
        let transform = Affine::scale_non_uniform(layout.scale_x, layout.scale_y)
            * Affine::new(page.initial_transform(true).as_coeffs());
        let cache = RenderCache::new();
        let interpreter_settings = InterpreterSettings::default();
        let render_settings = RenderSettings::default();
        render_into(
            page,
            &cache,
            &interpreter_settings,
            &render_settings,
            &mut ctx,
            transform,
        );
        ctx.flush();
        ctx
    }

    impl Document {
        fn page(&self, page_index: usize) -> Result<&Page<'_>, PdfError> {
            let pages = self.inner.pages();
            pages.get(page_index).ok_or(PdfError::PageOutOfRange {
                page: page_index,
                count: pages.len(),
            })
        }

        fn render_pixmap(
            &self,
            page_index: usize,
            opts: RenderOptions,
        ) -> Result<Pixmap, PdfError> {
            let page = self.page(page_index)?;
            let layout = compute_layout(page, opts)?;
            let ctx = build_render_context(page, &layout);
            let mut pixmap = Pixmap::new(layout.width, layout.height);
            ctx.render_with(
                &mut pixmap,
                &mut Resources::default(),
                RasterizerSettings {
                    target_init: TargetInit::Clear(background_color(opts.background_rgba)),
                    ..Default::default()
                },
            );
            Ok(pixmap)
        }

        #[scarf(export)]
        pub fn open(data: &[u8]) -> Result<Self, PdfError> {
            let inner = Pdf::new(data.to_vec()).map_err(format_load_error)?;
            Ok(Self { inner })
        }

        #[scarf(export)]
        pub fn open_with_password(data: &[u8], password: &str) -> Result<Self, PdfError> {
            let inner =
                Pdf::new_with_password(data.to_vec(), password).map_err(format_load_error)?;
            Ok(Self { inner })
        }

        #[scarf(export)]
        pub fn page_count(&self) -> usize {
            self.inner.pages().len()
        }

        #[scarf(export)]
        pub fn page_size(&self, page_index: usize) -> Result<PageSize, PdfError> {
            let (width, height) = self.page(page_index)?.render_dimensions();
            Ok(PageSize { width, height })
        }

        #[scarf(export)]
        pub fn measure_page(
            &self,
            page_index: usize,
            opts: RenderOptions,
        ) -> Result<RasterInfo, PdfError> {
            let page = self.page(page_index)?;
            Ok(compute_layout(page, opts)?.raster_info())
        }

        #[scarf(export)]
        pub fn render_page_rgba(
            &self,
            page_index: usize,
            opts: RenderOptions,
        ) -> Result<OwnedBytes, PdfError> {
            let pixmap = self.render_pixmap(page_index, opts)?;
            Ok(OwnedBytes::new(
                pixmap.take_rgba8(ImageAlphaType::AlphaPremultiplied),
            ))
        }

        #[scarf(export)]
        pub fn render_page_rgba_into(
            &self,
            page_index: usize,
            opts: RenderOptions,
            dst: &mut [u8],
        ) -> Result<RasterInfo, PdfError> {
            let page = self.page(page_index)?;
            let layout = compute_layout(page, opts)?;
            if dst.len() < layout.byte_len {
                return Err(PdfError::BufferTooSmall {
                    need: layout.byte_len,
                    got: dst.len(),
                });
            }
            let target = &mut dst[..layout.byte_len];
            let pixmap = PixmapMut::new(layout.width, layout.height, target).ok_or(
                PdfError::InvalidDimensions {
                    width: u32::from(layout.width),
                    height: u32::from(layout.height),
                },
            )?;
            let ctx = build_render_context(page, &layout);
            ctx.render_with(
                pixmap,
                &mut Resources::default(),
                RasterizerSettings {
                    target_init: TargetInit::Clear(background_color(opts.background_rgba)),
                    ..Default::default()
                },
            );
            Ok(layout.raster_info())
        }

        #[scarf(export)]
        pub fn render_page_png(
            &self,
            page_index: usize,
            opts: RenderOptions,
        ) -> Result<OwnedBytes, PdfError> {
            let pixmap = self.render_pixmap(page_index, opts)?;
            let png = pixmap
                .into_png()
                .map_err(|e| PdfError::Encode(e.to_string()))?;
            Ok(OwnedBytes::new(png))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::pdf::{Document, PageSize, PdfError, RenderOptions};

    fn build_sample_pdf() -> Vec<u8> {
        let page0_stream = "1 0 0 rg 0 0 16 16 re f 0 1 0 rg 16 0 16 16 re f\n";
        let page1_stream = "0 0 1 rg 0 0 10 10 re f\n";

        let objects = [
            "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_string(),
            "2 0 obj\n<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >>\nendobj\n".to_string(),
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 32 16] /Contents 4 0 R >>\nendobj\n"
                .to_string(),
            format!(
                "4 0 obj\n<< /Length {} >>\nstream\n{page0_stream}endstream\nendobj\n",
                page0_stream.len()
            ),
            "5 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 20 10] /Contents 6 0 R >>\nendobj\n"
                .to_string(),
            format!(
                "6 0 obj\n<< /Length {} >>\nstream\n{page1_stream}endstream\nendobj\n",
                page1_stream.len()
            ),
        ];

        let mut out = String::from("%PDF-1.4\n");
        let mut offsets = Vec::with_capacity(objects.len());
        for obj in &objects {
            offsets.push(out.len());
            out.push_str(obj);
        }

        let xref_offset = out.len();
        let _ = writeln!(out, "xref\n0 {}", objects.len() + 1);
        out.push_str("0000000000 65535 f \n");
        for offset in offsets {
            let _ = writeln!(out, "{offset:010} 00000 n ");
        }
        let _ = write!(
            out,
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
            objects.len() + 1
        );
        out.into_bytes()
    }

    fn default_opts() -> RenderOptions {
        RenderOptions {
            scale_x: 1.0,
            scale_y: 1.0,
            width: 0,
            height: 0,
            background_rgba: None,
        }
    }

    #[test]
    fn document_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Document>();
    }

    #[test]
    fn renders_colored_rectangles_and_measures_pages() {
        let pdf_bytes = build_sample_pdf();
        let doc = Document::open(&pdf_bytes).unwrap();
        assert_eq!(doc.page_count(), 2);
        assert_eq!(
            doc.page_size(0).unwrap(),
            PageSize {
                width: 32.0,
                height: 16.0,
            }
        );
        assert_eq!(
            doc.page_size(1).unwrap(),
            PageSize {
                width: 20.0,
                height: 10.0,
            }
        );

        let info = doc.measure_page(0, default_opts()).unwrap();
        assert_eq!((info.width, info.height, info.byte_len), (32, 16, 2048));

        let rgba = doc.render_page_rgba(0, default_opts()).unwrap();
        assert_eq!(rgba.len(), 2048);
        let left_px = (8 * 32 + 4) * 4;
        let right_px = (8 * 32 + 24) * 4;
        assert_eq!(&rgba[left_px..left_px + 4], &[255, 0, 0, 255]);
        assert_eq!(&rgba[right_px..right_px + 4], &[0, 255, 0, 255]);

        let mut buf = vec![0u8; 20 * 10 * 4];
        let mut bg_opts = default_opts();
        bg_opts.background_rgba = Some(0x1122_33ff);
        let info1 = doc.render_page_rgba_into(1, bg_opts, &mut buf).unwrap();
        assert_eq!((info1.width, info1.height, info1.byte_len), (20, 10, 800));
        let blue_px = (5 * 20 + 4) * 4;
        let bg_px = (5 * 20 + 15) * 4;
        assert_eq!(&buf[blue_px..blue_px + 4], &[0, 0, 255, 255]);
        assert_eq!(&buf[bg_px..bg_px + 4], &[0x11, 0x22, 0x33, 0xff]);

        let png = doc.render_page_png(0, default_opts()).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    }

    #[test]
    fn explicit_dimensions_and_errors() {
        let pdf_bytes = build_sample_pdf();
        let doc = Document::open_with_password(&pdf_bytes, "").unwrap();

        let fit_w = doc
            .measure_page(
                0,
                RenderOptions {
                    scale_x: 0.0,
                    scale_y: 0.0,
                    width: 64,
                    height: 0,
                    background_rgba: None,
                },
            )
            .unwrap();
        assert_eq!((fit_w.width, fit_w.height), (64, 32));

        let fit_h = doc
            .measure_page(
                0,
                RenderOptions {
                    scale_x: 0.0,
                    scale_y: 0.0,
                    width: 0,
                    height: 32,
                    background_rgba: None,
                },
            )
            .unwrap();
        assert_eq!((fit_h.width, fit_h.height), (64, 32));

        assert_eq!(
            doc.page_size(2),
            Err(PdfError::PageOutOfRange { page: 2, count: 2 })
        );

        let mut tiny = [0u8; 8];
        assert_eq!(
            doc.render_page_rgba_into(0, default_opts(), &mut tiny),
            Err(PdfError::BufferTooSmall { need: 2048, got: 8 })
        );

        assert!(matches!(
            doc.measure_page(
                0,
                RenderOptions {
                    scale_x: 1.0,
                    scale_y: 1.0,
                    width: 70_000,
                    height: 0,
                    background_rgba: None,
                }
            ),
            Err(PdfError::InvalidDimensions { .. })
        ));

        assert!(matches!(
            Document::open(b"not a pdf"),
            Err(PdfError::Parse(_))
        ));
    }
}
