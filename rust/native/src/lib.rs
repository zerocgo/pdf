#[scarf::bridge]
pub mod pdf {
    use std::any::Any;
    use std::future::Future;
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
    use std::pin::Pin;
    use std::sync::{Arc, Mutex, PoisonError};
    use std::task::{Context as TaskContext, Poll, Waker};

    use hayro::hayro_interpret::font::{Glyph, GlyphRun};
    use hayro::hayro_interpret::hayro_cmap::{BfString, WritingMode};
    use hayro::hayro_interpret::{
        BlendMode, ClipPath, Context as InterpretContext, Device, DrawMode, DrawProps, Image,
        ImageDrawProps, InterpreterCache, InterpreterSettings, SoftMask, interpret_page,
    };
    use hayro::hayro_syntax::page::{Page, Rotation};
    use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
    use hayro::kurbo::{Affine, BezPath, Point, Rect};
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
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct DocumentInfo {
        pub page_count: usize,
        pub title: Option<String>,
        pub author: Option<String>,
        pub subject: Option<String>,
        pub creator: Option<String>,
        pub producer: Option<String>,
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
        inner: Arc<Pdf>,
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

    type TaskOutcome<T> = Result<T, Box<dyn Any + Send + 'static>>;

    struct TaskState<T> {
        outcome: Option<TaskOutcome<T>>,
        waker: Option<Waker>,
    }

    struct BlockingTask<F, T> {
        job: Option<F>,
        state: Arc<Mutex<TaskState<T>>>,
    }

    impl<F, T> Unpin for BlockingTask<F, T> {}

    impl<F, T> BlockingTask<F, T>
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        fn new(job: F) -> Self {
            Self {
                job: Some(job),
                state: Arc::new(Mutex::new(TaskState {
                    outcome: None,
                    waker: None,
                })),
            }
        }
    }

    impl<F, T> Future for BlockingTask<F, T>
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        type Output = T;

        fn poll(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Self::Output> {
            {
                let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(outcome) = st.outcome.take() {
                    return match outcome {
                        Ok(val) => Poll::Ready(val),
                        Err(payload) => resume_unwind(payload),
                    };
                }
                st.waker = Some(cx.waker().clone());
            }

            if let Some(job) = self.job.take() {
                let state = Arc::clone(&self.state);
                std::thread::spawn(move || {
                    let outcome = catch_unwind(AssertUnwindSafe(job));
                    let waker = {
                        let mut st = state.lock().unwrap_or_else(PoisonError::into_inner);
                        st.outcome = Some(outcome);
                        st.waker.take()
                    };
                    if let Some(waker) = waker {
                        waker.wake();
                    }
                });
            }

            Poll::Pending
        }
    }

    fn pdf_doc_encoding_char(b: u8) -> Option<char> {
        match b {
            0x00..=0x17 | 0x20..=0x7E | 0xA1..=0xFF => Some(char::from(b)),
            0x18 => Some('\u{02D8}'),
            0x19 => Some('\u{02C7}'),
            0x1A => Some('\u{02C6}'),
            0x1B => Some('\u{02D9}'),
            0x1C => Some('\u{02DD}'),
            0x1D => Some('\u{02DB}'),
            0x1E => Some('\u{02DA}'),
            0x1F => Some('\u{02DC}'),
            0x7F | 0x9F => None,
            0x80 => Some('\u{2022}'),
            0x81 => Some('\u{2020}'),
            0x82 => Some('\u{2021}'),
            0x83 => Some('\u{2026}'),
            0x84 => Some('\u{2014}'),
            0x85 => Some('\u{2013}'),
            0x86 => Some('\u{0192}'),
            0x87 => Some('\u{2044}'),
            0x88 => Some('\u{2039}'),
            0x89 => Some('\u{203A}'),
            0x8A => Some('\u{2212}'),
            0x8B => Some('\u{2030}'),
            0x8C => Some('\u{201E}'),
            0x8D => Some('\u{201C}'),
            0x8E => Some('\u{201D}'),
            0x8F => Some('\u{2018}'),
            0x90 => Some('\u{2019}'),
            0x91 => Some('\u{201A}'),
            0x92 => Some('\u{2122}'),
            0x93 => Some('\u{FB01}'),
            0x94 => Some('\u{FB02}'),
            0x95 => Some('\u{0141}'),
            0x96 => Some('\u{0152}'),
            0x97 => Some('\u{0160}'),
            0x98 => Some('\u{0178}'),
            0x99 => Some('\u{017D}'),
            0x9A => Some('\u{0131}'),
            0x9B => Some('\u{0142}'),
            0x9C => Some('\u{0153}'),
            0x9D => Some('\u{0161}'),
            0x9E => Some('\u{017E}'),
            0xA0 => Some('\u{20AC}'),
        }
    }

    pub(crate) fn decode_pdf_text_string(bytes: &[u8]) -> String {
        if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
            let (chunks, _) = rest.as_chunks::<2>();
            let units = chunks.iter().map(|&pair| u16::from_be_bytes(pair));
            return char::decode_utf16(units)
                .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect();
        }
        if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
            return String::from_utf8_lossy(rest).into_owned();
        }
        bytes
            .iter()
            .filter_map(|&b| pdf_doc_encoding_char(b))
            .collect()
    }

    fn decode_optional_meta(raw: Option<&[u8]>) -> Option<String> {
        raw.map(decode_pdf_text_string)
    }

    fn glyph_advance_width(glyph: &Glyph<'_>) -> Option<f32> {
        match glyph {
            Glyph::Outline(g) => g.advance_width(),
            Glyph::Type3(g) => g.advance_width(),
        }
    }

    enum GlyphText {
        Char(char),
        String(String),
    }

    impl GlyphText {
        fn from_glyph(glyph: &Glyph<'_>) -> Option<Self> {
            match glyph.as_unicode() {
                Some(BfString::Char('\0')) => None,
                Some(BfString::Char(ch)) => Some(Self::Char(ch)),
                Some(BfString::String(s)) => {
                    let cleaned: String = s.chars().filter(|&c| c != '\0').collect();
                    if cleaned.is_empty() {
                        None
                    } else {
                        Some(Self::String(cleaned))
                    }
                }
                None => {
                    let code = glyph.char_code();
                    if (0x20..=0x7E).contains(&code) {
                        char::from_u32(code).map(Self::Char)
                    } else {
                        None
                    }
                }
            }
        }

        fn starts_with_whitespace(&self) -> bool {
            match self {
                Self::Char(ch) => ch.is_whitespace(),
                Self::String(s) => s.chars().next().is_some_and(char::is_whitespace),
            }
        }

        fn push_to(&self, dst: &mut String) {
            match self {
                Self::Char(ch) => dst.push(*ch),
                Self::String(s) => dst.push_str(s),
            }
        }
    }

    #[derive(Clone, Copy)]
    struct GlyphCursor {
        end_x: f64,
        end_y: f64,
        origin_x: f64,
        origin_y: f64,
        font_size: f64,
    }

    struct TextExtractor {
        out: String,
        last_pos: Option<GlyphCursor>,
        last_fill_run: Option<(f64, f64, usize)>,
    }

    impl TextExtractor {
        fn new() -> Self {
            Self {
                out: String::new(),
                last_pos: None,
                last_fill_run: None,
            }
        }

        fn finish(mut self) -> String {
            while self.out.ends_with([' ', '\t']) {
                self.out.pop();
            }
            self.out
        }
    }

    impl<'a> Device<'a> for TextExtractor {
        fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
        fn push_clip_path(&mut self, _: &ClipPath) {}
        fn push_clip_rect(&mut self, _: &Rect) {}
        fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
        fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
        fn pop_clip(&mut self) {}
        fn pop_transparency_group(&mut self) {}
        fn draw_rect(&mut self, _: &Rect, _: DrawProps<'a>, _: &DrawMode) {}

        fn draw_glyph_run(
            &mut self,
            glyph_run: &GlyphRun<'_, 'a>,
            props: DrawProps<'a>,
            draw_mode: &DrawMode,
        ) {
            let glyphs = glyph_run.glyphs();
            let Some(first) = glyphs.first() else {
                return;
            };
            let first_origin = (props.transform * first.transform()) * Point::ORIGIN;
            let run_sig = (first_origin.x, first_origin.y, glyphs.len());
            if matches!(draw_mode, DrawMode::Stroke(_))
                && let Some((lx, ly, llen)) = self.last_fill_run
                && llen == run_sig.2
                && (lx - run_sig.0).abs() < 1e-3
                && (ly - run_sig.1).abs() < 1e-3
            {
                self.last_fill_run = None;
                return;
            }
            if matches!(draw_mode, DrawMode::Fill(_)) {
                self.last_fill_run = Some(run_sig);
            } else {
                self.last_fill_run = None;
            }

            let vertical = glyph_run.writing_mode() == WritingMode::Vertical;

            for glyph in glyphs {
                let full = props.transform * glyph.transform();
                let origin = full * Point::ORIGIN;
                let em_y = ((full * Point::new(0.0, 1000.0)) - origin).hypot();
                let em_x = ((full * Point::new(1000.0, 0.0)) - origin).hypot();
                let font_size = em_y.max(em_x).max(1.0);
                let adv = f64::from(glyph_advance_width(glyph).unwrap_or(500.0));
                let end = if vertical {
                    full * Point::new(0.0, -adv)
                } else {
                    full * Point::new(adv, 0.0)
                };

                let Some(text) = GlyphText::from_glyph(glyph) else {
                    continue;
                };

                if let Some(prev) = self.last_pos {
                    let line_scale = prev.font_size.max(font_size);
                    let (line_delta, word_gap) = if vertical {
                        ((origin.x - prev.origin_x).abs(), origin.y - prev.end_y)
                    } else {
                        ((origin.y - prev.origin_y).abs(), origin.x - prev.end_x)
                    };

                    if line_delta > line_scale * 0.5 {
                        while self.out.ends_with(' ') {
                            self.out.pop();
                        }
                        if !self.out.is_empty() && !self.out.ends_with('\n') {
                            self.out.push('\n');
                        }
                    } else if (word_gap > line_scale * 0.2 || word_gap < -line_scale * 0.5)
                        && !text.starts_with_whitespace()
                        && !self.out.is_empty()
                        && !self.out.ends_with([' ', '\n'])
                    {
                        self.out.push(' ');
                    }
                }

                if !(text.starts_with_whitespace() && self.out.ends_with('\n')) {
                    text.push_to(&mut self.out);
                }

                self.last_pos = Some(GlyphCursor {
                    end_x: end.x,
                    end_y: end.y,
                    origin_x: origin.x,
                    origin_y: origin.y,
                    font_size,
                });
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

    fn get_page(pdf: &Pdf, page_index: usize) -> Result<&Page<'_>, PdfError> {
        let pages = pdf.pages();
        pages.get(page_index).ok_or(PdfError::PageOutOfRange {
            page: page_index,
            count: pages.len(),
        })
    }

    fn render_pixmap_from_pdf(
        pdf: &Pdf,
        page_index: usize,
        opts: RenderOptions,
    ) -> Result<Pixmap, PdfError> {
        let page = get_page(pdf, page_index)?;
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

    fn render_rgba_from_pdf(
        pdf: &Pdf,
        page_index: usize,
        opts: RenderOptions,
    ) -> Result<OwnedBytes, PdfError> {
        let pixmap = render_pixmap_from_pdf(pdf, page_index, opts)?;
        Ok(OwnedBytes::new(
            pixmap.take_rgba8(ImageAlphaType::AlphaPremultiplied),
        ))
    }

    fn render_png_from_pdf(
        pdf: &Pdf,
        page_index: usize,
        opts: RenderOptions,
    ) -> Result<OwnedBytes, PdfError> {
        let pixmap = render_pixmap_from_pdf(pdf, page_index, opts)?;
        let png = pixmap
            .into_png()
            .map_err(|e| PdfError::Encode(e.to_string()))?;
        Ok(OwnedBytes::new(png))
    }

    impl Document {
        fn page(&self, page_index: usize) -> Result<&Page<'_>, PdfError> {
            get_page(&self.inner, page_index)
        }

        #[scarf(export)]
        pub fn open(data: &[u8]) -> Result<Self, PdfError> {
            let inner = Pdf::new(data.to_vec()).map_err(format_load_error)?;
            Ok(Self {
                inner: Arc::new(inner),
            })
        }

        #[scarf(export)]
        pub fn open_with_password(data: &[u8], password: &str) -> Result<Self, PdfError> {
            let inner =
                Pdf::new_with_password(data.to_vec(), password).map_err(format_load_error)?;
            Ok(Self {
                inner: Arc::new(inner),
            })
        }

        #[scarf(export)]
        pub fn page_count(&self) -> usize {
            self.inner.pages().len()
        }

        #[scarf(export)]
        pub fn info(&self) -> DocumentInfo {
            let meta = self.inner.metadata();
            DocumentInfo {
                page_count: self.inner.pages().len(),
                title: decode_optional_meta(meta.title.as_deref()),
                author: decode_optional_meta(meta.author.as_deref()),
                subject: decode_optional_meta(meta.subject.as_deref()),
                creator: decode_optional_meta(meta.creator.as_deref()),
                producer: decode_optional_meta(meta.producer.as_deref()),
            }
        }

        #[scarf(export)]
        pub fn page_size(&self, page_index: usize) -> Result<PageSize, PdfError> {
            let (width, height) = self.page(page_index)?.render_dimensions();
            Ok(PageSize { width, height })
        }

        #[scarf(export)]
        pub fn page_rotation(&self, page_index: usize) -> Result<u16, PdfError> {
            let deg = match self.page(page_index)?.rotation() {
                Rotation::None => 0,
                Rotation::Horizontal => 90,
                Rotation::Flipped => 180,
                Rotation::FlippedHorizontal => 270,
            };
            Ok(deg)
        }

        #[scarf(export)]
        pub fn extract_page_text(&self, page_index: usize) -> Result<String, PdfError> {
            let page = self.page(page_index)?;
            let (page_w, page_h) = page.render_dimensions();
            let target = Rect::new(0.0, 0.0, f64::from(page_w), f64::from(page_h));
            let initial_transform = Affine::new(page.initial_transform(true).as_coeffs());
            let cache = InterpreterCache::new();
            let mut ctx = InterpretContext::new(
                initial_transform,
                target,
                &cache,
                page.xref(),
                InterpreterSettings::default(),
            );
            let mut extractor = TextExtractor::new();
            interpret_page(page, &mut ctx, &mut extractor);
            Ok(extractor.finish())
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
            render_rgba_from_pdf(&self.inner, page_index, opts)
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
            render_png_from_pdf(&self.inner, page_index, opts)
        }

        #[scarf(export)]
        pub async fn render_page_rgba_async(
            &self,
            page_index: usize,
            opts: RenderOptions,
        ) -> Result<OwnedBytes, PdfError> {
            let pdf = Arc::clone(&self.inner);
            BlockingTask::new(move || render_rgba_from_pdf(&pdf, page_index, opts)).await
        }

        #[scarf(export)]
        pub async fn render_page_png_async(
            &self,
            page_index: usize,
            opts: RenderOptions,
        ) -> Result<OwnedBytes, PdfError> {
            let pdf = Arc::clone(&self.inner);
            BlockingTask::new(move || render_png_from_pdf(&pdf, page_index, opts)).await
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;
    use std::future::Future;
    use std::pin::pin;
    use std::sync::{Arc, Condvar, Mutex};
    use std::task::{Context, Poll, Wake, Waker};

    use super::pdf::{
        Document, DocumentInfo, PageSize, PdfError, RenderOptions, decode_pdf_text_string,
    };

    struct BlockOnWaker {
        ready: Mutex<bool>,
        condvar: Condvar,
    }

    impl Wake for BlockOnWaker {
        fn wake(self: Arc<Self>) {
            let mut ready = self.ready.lock().unwrap();
            *ready = true;
            self.condvar.notify_one();
        }
    }

    fn block_on<F: Future>(fut: F) -> F::Output {
        let state = Arc::new(BlockOnWaker {
            ready: Mutex::new(false),
            condvar: Condvar::new(),
        });
        let waker = Waker::from(Arc::clone(&state));
        let mut cx = Context::from_waker(&waker);
        let mut fut = pin!(fut);
        loop {
            match fut.as_mut().poll(&mut cx) {
                Poll::Ready(out) => return out,
                Poll::Pending => {
                    let mut ready = state.ready.lock().unwrap();
                    while !*ready {
                        ready = state.condvar.wait(ready).unwrap();
                    }
                    *ready = false;
                }
            }
        }
    }

    fn assemble_pdf(objects: &[String], info_ref: Option<usize>) -> Vec<u8> {
        let mut out = String::from("%PDF-1.4\n");
        let mut offsets = Vec::with_capacity(objects.len());
        for obj in objects {
            offsets.push(out.len());
            out.push_str(obj);
        }

        let xref_offset = out.len();
        let _ = writeln!(out, "xref\n0 {}", objects.len() + 1);
        out.push_str("0000000000 65535 f \n");
        for offset in offsets {
            let _ = writeln!(out, "{offset:010} 00000 n ");
        }
        let info_entry = match info_ref {
            Some(id) => format!(" /Info {id} 0 R"),
            None => String::new(),
        };
        let _ = write!(
            out,
            "trailer\n<< /Size {} /Root 1 0 R{info_entry} >>\nstartxref\n{xref_offset}\n%%EOF\n",
            objects.len() + 1
        );
        out.into_bytes()
    }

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
        assemble_pdf(&objects, None)
    }

    fn build_rich_pdf() -> Vec<u8> {
        let text_stream = concat!(
            "BT /F1 12 Tf 10 60 Td (Hello ZeroCGO) Tj ",
            "0 -18 Td [(Line) -250 (Two)] TJ ET\n"
        );
        let objects = [
            "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_string(),
            "2 0 obj\n<< /Type /Pages /Kids [3 0 R 6 0 R 7 0 R 8 0 R] /Count 4 >>\nendobj\n"
                .to_string(),
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>\nendobj\n"
                .to_string(),
            format!(
                "4 0 obj\n<< /Length {} >>\nstream\n{text_stream}endstream\nendobj\n",
                text_stream.len()
            ),
            "5 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_string(),
            "6 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 50] /Rotate 90 >>\nendobj\n"
                .to_string(),
            "7 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 50] /Rotate 180 >>\nendobj\n"
                .to_string(),
            "8 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 50] /Rotate 270 >>\nendobj\n"
                .to_string(),
            // /Title uses UTF-16BE BOM ("ZeroCGO Café"), /Author uses PDFDocEncoding
            "9 0 obj\n<< /Title <FEFF005A00650072006F00430047004F002000430061006600E9> /Author (Ray & Ekesti) /Subject (PDF Bindings) /Creator (zerocgo-pdf) /Producer (hayro) >>\nendobj\n"
                .to_string(),
        ];
        assemble_pdf(&objects, Some(9))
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
    fn decodes_pdf_text_strings() {
        assert_eq!(decode_pdf_text_string(b"Plain ASCII"), "Plain ASCII");
        // PDFDocEncoding: 0xA0 = Euro, 0x84 = em-dash, 0x8D/0x8E = curly quotes
        assert_eq!(
            decode_pdf_text_string(&[0xA0, b'1', 0x84, 0x8D, b'A', 0x8E]),
            "\u{20AC}1\u{2014}\u{201C}A\u{201D}"
        );
        // UTF-16BE BOM: "Hi 😀"
        let utf16be = [
            0xFE, 0xFF, 0x00, b'H', 0x00, b'i', 0x00, b' ', 0xD8, 0x3D, 0xDE, 0x00,
        ];
        assert_eq!(decode_pdf_text_string(&utf16be), "Hi \u{1F600}");
        // UTF-8 BOM (PDF 2.0)
        assert_eq!(
            decode_pdf_text_string(b"\xEF\xBB\xBFUTF-8 \xE2\x9C\x93"),
            "UTF-8 \u{2713}"
        );
    }

    #[test]
    fn extracts_metadata_rotation_and_text() {
        let doc = Document::open(&build_rich_pdf()).unwrap();
        assert_eq!(
            doc.info(),
            DocumentInfo {
                page_count: 4,
                title: Some("ZeroCGO Caf\u{00E9}".to_string()),
                author: Some("Ray & Ekesti".to_string()),
                subject: Some("PDF Bindings".to_string()),
                creator: Some("zerocgo-pdf".to_string()),
                producer: Some("hayro".to_string()),
            }
        );

        assert_eq!(doc.page_rotation(0).unwrap(), 0);
        assert_eq!(doc.page_rotation(1).unwrap(), 90);
        assert_eq!(doc.page_rotation(2).unwrap(), 180);
        assert_eq!(doc.page_rotation(3).unwrap(), 270);
        assert_eq!(
            doc.page_rotation(4),
            Err(PdfError::PageOutOfRange { page: 4, count: 4 })
        );

        let text = doc.extract_page_text(0).unwrap();
        assert_eq!(text, "Hello ZeroCGO\nLine Two");
        assert_eq!(doc.extract_page_text(1).unwrap(), "");
        assert_eq!(
            doc.extract_page_text(4),
            Err(PdfError::PageOutOfRange { page: 4, count: 4 })
        );

        // Document without /Info yields None for all optional metadata fields.
        let minimal = Document::open(&build_sample_pdf()).unwrap();
        assert_eq!(
            minimal.info(),
            DocumentInfo {
                page_count: 2,
                title: None,
                author: None,
                subject: None,
                creator: None,
                producer: None,
            }
        );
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

        // Async rendering matches synchronous rendering.
        let async_rgba = block_on(doc.render_page_rgba_async(0, default_opts())).unwrap();
        assert_eq!(&*async_rgba, &*rgba);
        let async_png = block_on(doc.render_page_png_async(0, default_opts())).unwrap();
        assert_eq!(&async_png[..8], b"\x89PNG\r\n\x1a\n");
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
