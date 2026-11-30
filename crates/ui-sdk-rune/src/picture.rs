use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer};
use rune::{Cx, El, Env, Runtime};

use crate::error::RuneBridgeError;

/// Dimensions, appearance, and optional custom font settings for offscreen PNG capture.
#[derive(Debug, Clone, PartialEq)]
pub struct CaptureOptions {
    pub width: u32,
    pub height: u32,
    pub dark: bool,
    pub scale: f32,
    pub fonts: Vec<&'static [u8]>,
    pub families: Option<(&'static str, &'static str)>,
}

impl CaptureOptions {
    #[must_use]
    pub const fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            dark: false,
            scale: 1.0,
            fonts: Vec::new(),
            families: None,
        }
    }

    #[must_use]
    pub const fn with_dark(mut self, dark: bool) -> Self {
        self.dark = dark;
        self
    }

    #[must_use]
    pub const fn with_scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    #[must_use]
    pub fn with_fonts(mut self, fonts: impl IntoIterator<Item = &'static [u8]>) -> Self {
        self.fonts = fonts.into_iter().collect();
        self
    }

    #[must_use]
    pub const fn with_families(mut self, sans: &'static str, mono: &'static str) -> Self {
        self.families = Some((sans, mono));
        self
    }
}

/// Encodes tightly packed RGBA8 pixels into PNG bytes (matching `rune::render::write_png`).
pub fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, RuneBridgeError> {
    if width == 0 || height == 0 {
        return Err(RuneBridgeError::InvalidDimensions { width, height });
    }
    let expected = usize::try_from(width)
        .ok()
        .and_then(|w| usize::try_from(height).ok().and_then(|h| w.checked_mul(h)))
        .and_then(|px| px.checked_mul(4))
        .ok_or(RuneBridgeError::InvalidDimensions { width, height })?;
    if rgba.len() != expected {
        return Err(RuneBridgeError::PixelBufferMismatch { expected, actual: rgba.len() });
    }

    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        let mut writer = enc.write_header().map_err(|err| RuneBridgeError::PngEncode(err.to_string()))?;
        writer.write_image_data(rgba).map_err(|err| RuneBridgeError::PngEncode(err.to_string()))?;
    }
    Ok(out)
}

/// Reusable headless GPU + `rune::render::Renderer` for `/picture` offscreen PNG captures.
pub struct OffscreenCapturer {
    gpu: Gpu,
    renderer: Renderer,
    target: Option<Offscreen>,
}

impl OffscreenCapturer {
    /// Initializes a headless Rune GPU device and offscreen renderer.
    pub fn new() -> Result<Self, RuneBridgeError> {
        let gpu = Gpu::try_new(Gpu::instance(), None).map_err(RuneBridgeError::Gpu)?;
        let renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
        Ok(Self { gpu, renderer, target: None })
    }

    /// Renders an existing [`Runtime`] offscreen and returns encoded PNG bytes.
    pub fn capture_runtime<S: 'static>(&mut self, rt: &mut Runtime<S>, width: u32, height: u32) -> Result<Vec<u8>, RuneBridgeError> {
        if width == 0 || height == 0 {
            return Err(RuneBridgeError::InvalidDimensions { width, height });
        }

        let needs_new_target = self.target.as_ref().is_none_or(|t| t.width != width || t.height != height);
        if needs_new_target {
            self.target = Some(Offscreen::new(&self.gpu.device, width, height));
        }

        let target = self.target.as_ref().ok_or(RuneBridgeError::InvalidDimensions { width, height })?;

        rt.frame(0.0);
        self.renderer.render_runtime_to_offscreen(&self.gpu.device, &self.gpu.queue, target, rt);
        let rgba = target.read(&self.gpu.device);
        encode_rgba_png(width, height, &rgba)
    }

    /// Builds a headless [`Runtime`] for `state` and `view`, renders one settled frame offscreen,
    /// and returns encoded PNG bytes.
    pub fn capture_view<S: 'static>(&mut self, state: S, view: fn(&S, &mut Cx<S>) -> El, options: CaptureOptions) -> Result<Vec<u8>, RuneBridgeError> {
        if options.width == 0 || options.height == 0 {
            return Err(RuneBridgeError::InvalidDimensions {
                width: options.width,
                height: options.height,
            });
        }
        let scale = if options.scale.is_finite() && options.scale > 0.0 { options.scale } else { 1.0 };
        let logical_w = (options.width as f32) / scale;
        let logical_h = (options.height as f32) / scale;
        let mut rt = Runtime::new(state, view, (logical_w, logical_h), Env::new(options.dark, scale));
        let previous_families = options.families.map(|_| {
            let (sans, mono) = rt.font_families();
            (sans.to_owned(), mono.to_owned())
        });
        for font in &options.fonts {
            rt.add_font(*font);
        }
        if let Some((sans, mono)) = options.families {
            rt.set_font_families(sans, mono);
        }
        rt.frame(0.0);
        rt.settle_all();
        let result = self.capture_runtime(&mut rt, options.width, options.height);
        if let Some((sans, mono)) = previous_families {
            rt.set_font_families(&sans, &mono);
        }
        result
    }
}

/// One-shot helper that initializes a headless GPU, renders `view(&state, cx)` offscreen, and
/// returns PNG bytes.
pub fn render_view_png<S: 'static>(state: S, view: fn(&S, &mut Cx<S>) -> El, options: CaptureOptions) -> Result<Vec<u8>, RuneBridgeError> {
    let mut capturer = OffscreenCapturer::new()?;
    capturer.capture_view(state, view, options)
}

#[cfg(test)]
mod tests {
    use rune::{Cx, El, el, text};

    use super::{CaptureOptions, OffscreenCapturer};

    #[test]
    fn capture_options_builders_store_fonts_and_families() {
        static FAKE_FONT: &[u8] = b"not-a-real-font";
        let opts = CaptureOptions::new(640, 480)
            .with_dark(true)
            .with_scale(2.0)
            .with_fonts([FAKE_FONT])
            .with_families("Geist", "ui-monospace");
        assert_eq!(opts.width, 640);
        assert_eq!(opts.height, 480);
        assert!(opts.dark);
        assert_eq!(opts.scale, 2.0);
        assert_eq!(opts.fonts.len(), 1);
        assert_eq!(opts.families, Some(("Geist", "ui-monospace")));
    }

    #[test]
    fn capture_view_with_families_restores_thread_defaults() {
        fn view(_: &(), _cx: &mut Cx<()>) -> El {
            el().child(text("Hello Geist"))
        }

        let Ok(mut capturer) = OffscreenCapturer::new() else {
            return;
        };
        let opts = CaptureOptions::new(160, 80).with_families("Geist", "ui-monospace");
        let png = capturer.capture_view((), view, opts).expect("capture PNG");
        assert!(png.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]));

        let rt = rune::Runtime::new((), view, (160.0, 80.0), rune::Env::new(false, 1.0));
        assert_ne!(rt.font_families().0, "Geist", "capture_view must restore previous thread-local font families");
    }
}
