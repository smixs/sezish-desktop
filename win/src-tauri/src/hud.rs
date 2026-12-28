//! On-screen dictation indicator: a small transparent always-on-top window at
//! the bottom (or top) centre of the monitor the user works on. It never takes focus
//! (`focusable(false)` = `WS_EX_NOACTIVATE`) and ignores the cursor, so the
//! text being dictated into keeps the caret. Pure Tauri, no WinAPI (ADR-0001).
//!
//! Everything here is best-effort: if the window cannot be built the tray icon
//! still shows the phase, and every failure goes to the field log.

use crate::tray::TrayPhase;
use sez_asr_local::LiveText;
use sez_core::wave::{decibels, rms, AutoLevel, WaveIntensity};
use tauri::{
    AppHandle, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};

pub const LABEL: &str = "hud";
/// Logical window size; the page draws a 44 px circle inside a glow margin.
const SIZE: f64 = 72.0;
/// Logical distance from the bottom edge of the work area (above the taskbar).
const BOTTOM_MARGIN: f64 = 80.0;
/// Logical distance from the top edge in the top placement (Mac `topGap`).
const TOP_GAP: f64 = 10.0;
/// Notice pill width estimate: per character of text, plus the padding and the
/// error mark, capped so a long line never spans the screen.
pub const NOTICE_CHAR_PX: f64 = 7.4;
pub const NOTICE_PADDING_PX: f64 = 64.0;
pub const NOTICE_MAX_PX: f64 = 420.0;

/// Widest the pill gets while it shows the words being spoken (Mac `liveMaxWidth`).
const LIVE_MAX_PX: f64 = 460.0;
/// The window is this wide for the whole recording: the page animates the pill inside it,
/// and what is around the pill is transparent and lets the clicks through.
const RECORDING_PX: f64 = LIVE_MAX_PX + SIZE - 44.0;
/// Characters of live text sent to the page: more than the pill can show (Mac `liveCharacters`).
const LIVE_CHARACTERS: usize = 120;

/// Where the indicator sits: above the taskbar (default) or under the top edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HudPlacement {
    #[default]
    Bottom,
    Top,
}

impl HudPlacement {
    pub fn name(self) -> &'static str {
        match self {
            Self::Bottom => "bottom",
            Self::Top => "top",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Bottom, Self::Top]
            .into_iter()
            .find(|placement| placement.name() == name)
    }
}

impl serde::Serialize for HudPlacement {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

pub struct Hud {
    window: WebviewWindow,
    style: std::sync::Mutex<(HudPlacement, WaveIntensity)>,
    /// Bumped by every notice and every show, so a notice's timer only hides
    /// the pill it put up.
    generation: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// Whether a recording is on screen; the engine's words are dropped otherwise.
    listening: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Hud {
    pub fn create(app: &AppHandle) -> tauri::Result<Self> {
        let builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("hud.html".into()))
            .title("sezish")
            .inner_size(SIZE, SIZE)
            .decorations(false)
            .shadow(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .focusable(false)
            .focused(false)
            .resizable(false)
            .visible(false);
        // `transparent` is gated out of the macOS build (dev host only) — the
        // shipped binary is Windows, where a transparent WebView2 window is plain.
        #[cfg(not(target_os = "macos"))]
        let builder = builder.transparent(true);
        let window = builder.build()?;
        window.set_ignore_cursor_events(true)?;
        Ok(Self {
            window,
            style: std::sync::Mutex::new((HudPlacement::Bottom, WaveIntensity::Lively)),
            generation: Default::default(),
            listening: Default::default(),
        })
    }

    pub fn set_style(&self, placement: HudPlacement, intensity: WaveIntensity) {
        *self
            .style
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = (placement, intensity);
    }

    fn current_style(&self) -> (HudPlacement, WaveIntensity) {
        *self
            .style
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Where the mic level goes; cloned into the realtime capture tap.
    pub fn level_sink(&self) -> LevelSink {
        LevelSink {
            window: self.window.clone(),
            feed: Default::default(),
        }
    }

    /// Where the words being spoken go; cloned into the local engine.
    pub fn live_sink(&self) -> LiveSink {
        LiveSink {
            window: self.window.clone(),
            listening: self.listening.clone(),
        }
    }

    /// Shows the indicator on recording, morphs it on transcribing, hides on idle.
    pub fn set_phase(&self, phase: TrayPhase) {
        use std::sync::atomic::Ordering;
        self.listening.store(false, Ordering::Release);
        let result = match phase {
            TrayPhase::Idle => self.window.hide(),
            TrayPhase::Recording => {
                self.generation.fetch_add(1, Ordering::AcqRel);
                let (_, intensity) = self.current_style();
                self.place()
                    .and_then(|()| self.window.set_ignore_cursor_events(true))
                    .and_then(|()| self.window.eval(wave_script(intensity)))
                    .and_then(|()| self.window.eval(phase_script(phase)))
                    .and_then(|()| {
                        self.listening.store(true, Ordering::Release);
                        self.window.show()
                    })
            }
            TrayPhase::Transcribing => self.window.eval(phase_script(phase)),
        };
        if let Err(error) = result {
            crate::obs::log(&format!("hud {phase:?} failed: {error}"));
        }
    }

    /// The circle widens into a pill with `text` for `duration`, then the HUD
    /// goes away. A clickable pill (something to fix in Settings) takes the
    /// click; `on_click` is the page's call back into `hud_notice_clicked`.
    pub fn notice(&self, text: &str, duration: std::time::Duration, clickable: bool) {
        use std::sync::atomic::Ordering;
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        let (placement, _) = self.current_style();
        let result = (|| -> tauri::Result<()> {
            if let Some((area, scale)) = self.work_area()? {
                let (x, y, width) = notice_frame(area, scale, placement, text.chars().count());
                let height = (SIZE * scale).round() as u32;
                self.window
                    .set_size(PhysicalSize::new(width.max(1) as u32, height))?;
                self.window.set_position(PhysicalPosition::new(x, y))?;
            }
            self.window.set_ignore_cursor_events(!clickable)?;
            self.window
                .eval(notice_script(text, duration.as_millis() as u64, clickable))?;
            self.window.show()
        })();
        if let Err(error) = result {
            crate::obs::log(&format!("hud notice failed: {error}"));
            return;
        }
        let window = self.window.clone();
        let current = self.generation.clone();
        std::thread::spawn(move || {
            // The page fades the pill out over its last 200 ms.
            std::thread::sleep(duration + std::time::Duration::from_millis(200));
            if current.load(Ordering::Acquire) == generation {
                let _ = window.hide();
                let _ = window.set_ignore_cursor_events(true);
            }
        });
    }

    /// The monitor the user works on: the one under the foreground window,
    /// else the primary. Plugged and unplugged displays are re-read every time.
    fn work_area(&self) -> tauri::Result<Option<(WorkArea, f64)>> {
        let monitor = match crate::platform::foreground_window_center() {
            Some((x, y)) => self.window.monitor_from_point(x, y)?,
            None => None,
        };
        let Some(monitor) = monitor.or(self.window.primary_monitor()?) else {
            return Ok(None);
        };
        let area = monitor.work_area();
        Ok(Some((
            WorkArea {
                x: area.position.x,
                y: area.position.y,
                width: area.size.width as i32,
                height: area.size.height as i32,
            },
            monitor.scale_factor(),
        )))
    }

    fn place(&self) -> tauri::Result<()> {
        let Some((area, scale)) = self.work_area()? else {
            return Ok(());
        };
        let (placement, _) = self.current_style();
        let (x, y, width) = frame(area, scale, placement, RECORDING_PX);
        let height = (SIZE * scale).round() as u32;
        self.window
            .set_size(PhysicalSize::new(width.max(1) as u32, height))?;
        self.window.set_position(PhysicalPosition::new(x, y))
    }
}

/// The capture tap's handle on the HUD: turns mic blocks into levels and
/// hands every twelfth-of-a-second one to the page.
#[derive(Clone)]
pub struct LevelSink {
    window: WebviewWindow,
    feed: std::sync::Arc<std::sync::Mutex<LevelFeed>>,
}

impl LevelSink {
    pub fn restart(&self) {
        self.feed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .restart();
    }

    pub fn push(&self, samples: &[i16]) {
        let level = self
            .feed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(samples);
        if let Some(level) = level {
            let _ = self.window.eval(level_script(level));
        }
    }
}

/// The local engine's handle on the HUD: the words of the take being recorded.
#[derive(Clone)]
pub struct LiveSink {
    window: WebviewWindow,
    listening: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl LiveSink {
    pub fn show(&self, text: &LiveText) {
        if text.is_empty() || !self.listening.load(std::sync::atomic::Ordering::Acquire) {
            return;
        }
        let _ = self.window.eval(live_script(&text.tail(LIVE_CHARACTERS)));
    }
}

pub fn notice_text(
    notice: sez_core::feedback::HudNotice,
    language: crate::settings::AppLanguage,
) -> &'static str {
    use crate::settings::AppLanguage::{Ru, Uz};
    use sez_core::feedback::HudNotice::{MicFailed, ModelMissing, NoText, PasteManually};
    match (notice, language) {
        (PasteManually, Ru) => "Текст в буфере — вставьте Ctrl+V",
        (NoText, Ru) => "Не расслышал — запись в истории",
        (MicFailed, Ru) => "Микрофон не записал — открыть настройки",
        (ModelMissing, Ru) => "Модель не скачана — открыть настройки",
        (PasteManually, Uz) => "Matn buferda — Ctrl+V bilan qoʼying",
        (NoText, Uz) => "Eshitilmadi — yozuv tarixda",
        (MicFailed, Uz) => "Mikrofon yozmadi — sozlamalarni ochish",
        (ModelMissing, Uz) => "Model yuklanmagan — sozlamalarni ochish",
    }
}

/// Monitor work area in physical pixels (excludes the taskbar).
#[derive(Clone, Copy, Debug)]
pub struct WorkArea {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Top-left corner for a `size` px square window: horizontally centred,
/// `BOTTOM_MARGIN` (scaled) above the bottom of the work area, clamped inside it.
pub fn origin(area: WorkArea, size: i32, scale: f64) -> (i32, i32) {
    let margin = (BOTTOM_MARGIN * scale).round() as i32;
    let x = area.x + ((area.width - size) / 2).max(0);
    let y = area.y + (area.height - size - margin).max(0);
    (x, y)
}

/// Top-left corner for a `size` px square window in `placement`.
pub fn placed(area: WorkArea, size: i32, scale: f64, placement: HudPlacement) -> (i32, i32) {
    match placement {
        HudPlacement::Bottom => origin(area, size, scale),
        HudPlacement::Top => {
            let gap = (TOP_GAP * scale).round() as i32;
            (area.x + ((area.width - size) / 2).max(0), area.y + gap)
        }
    }
}

/// Window frame for a notice pill of `chars` characters: (x, y, width), the
/// same vertical spot and centre as the circle, height unchanged.
pub fn notice_frame(
    area: WorkArea,
    scale: f64,
    placement: HudPlacement,
    chars: usize,
) -> (i32, i32, i32) {
    let logical = (chars as f64 * NOTICE_CHAR_PX + NOTICE_PADDING_PX).min(NOTICE_MAX_PX);
    frame(area, scale, placement, logical)
}

/// Window frame `logical` px wide: (x, y, width), centred where the circle is and never
/// wider than the work area.
fn frame(area: WorkArea, scale: f64, placement: HudPlacement, logical: f64) -> (i32, i32, i32) {
    let width = ((logical * scale).round() as i32).min(area.width);
    let size = (SIZE * scale).round() as i32;
    let (_, y) = placed(area, size, scale, placement);
    (area.x + ((area.width - width) / 2).max(0), y, width)
}

/// Mic blocks in, a 0…1 level out about twelve times a second (Mac
/// `AudioLevelMeter`): hex's auto level learns this microphone and this room
/// and is kept across takes; only the output starts at rest on a new take.
#[derive(Debug, Default)]
pub struct LevelFeed {
    auto: AutoLevel,
    /// Seconds of audio since the last emitted level.
    pending: f32,
    started: bool,
}

impl LevelFeed {
    /// One level per this much audio.
    const INTERVAL: f32 = 1.0 / 12.0;

    pub fn restart(&mut self) {
        self.pending = 0.0;
        self.started = false;
    }

    /// Learns from a block of 16 kHz samples; Some(level) when it is time to
    /// tell the page.
    pub fn push(&mut self, samples: &[i16]) -> Option<f32> {
        let dt = samples.len() as f32 / 16_000.0;
        let level = self.auto.step(decibels(rms(samples)), dt.min(0.25));
        self.pending += dt;
        if self.started && self.pending + 1e-4 < Self::INTERVAL {
            return None;
        }
        self.started = true;
        self.pending = 0.0;
        Some(level)
    }
}

pub fn level_script(level: f32) -> String {
    format!("window.sezishLevel&&window.sezishLevel({level:.3})")
}

pub fn live_script(text: &LiveText) -> String {
    let word = |text: &str| serde_json::Value::String(text.to_owned());
    format!(
        "window.sezishLive&&window.sezishLive({},{})",
        word(&text.stable),
        word(&text.tentative)
    )
}

/// Hands the page the numbers of one wave strength (`WaveIntensity`).
pub fn wave_script(intensity: WaveIntensity) -> String {
    format!(
        "window.sezishWave&&window.sezishWave({})",
        serde_json::json!({
            "swing": intensity.swing(),
            "base": intensity.base_frequency(),
            "gain": intensity.speed_gain(),
            "attack": seconds(intensity.attack()),
            "release": seconds(intensity.release()),
            "minScale": WaveIntensity::MINIMUM_SCALE,
        })
    )
}

/// f32 seconds as the short decimal they were written as, not 0.05000000074.
fn seconds(value: f32) -> f64 {
    (f64::from(value) * 1e4).round() / 1e4
}

pub fn notice_script(text: &str, duration_ms: u64, clickable: bool) -> String {
    format!(
        "window.sezishNotice&&window.sezishNotice({},{duration_ms},{clickable})",
        serde_json::Value::String(text.to_owned())
    )
}

/// JS that tells the page which phase to draw; a no-op until the page has loaded.
pub fn phase_script(phase: TrayPhase) -> &'static str {
    match phase {
        TrayPhase::Idle => "window.sezishPhase&&window.sezishPhase('idle')",
        TrayPhase::Recording => "window.sezishPhase&&window.sezishPhase('recording')",
        TrayPhase::Transcribing => "window.sezishPhase&&window.sezishPhase('transcribing')",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tray::TrayPhase;

    #[test]
    fn origin_centers_horizontally_and_sits_above_the_taskbar() {
        // 1920x1040 work area (taskbar takes 40 px), 72 px window, 100% scale.
        let (x, y) = origin(
            WorkArea {
                x: 0,
                y: 0,
                width: 1920,
                height: 1040,
            },
            72,
            1.0,
        );
        assert_eq!((x, y), (924, 1040 - 72 - 80));
    }

    #[test]
    fn origin_scales_the_bottom_margin_with_dpi() {
        // 200% scale: the window is 144 physical px and the margin 160.
        let (x, y) = origin(
            WorkArea {
                x: 0,
                y: 0,
                width: 3840,
                height: 2000,
            },
            144,
            2.0,
        );
        assert_eq!((x, y), (1848, 2000 - 144 - 160));
    }

    #[test]
    fn origin_honours_the_monitor_offset() {
        // Secondary monitor placed left of the primary: negative origin.
        let (x, y) = origin(
            WorkArea {
                x: -1000,
                y: 200,
                width: 1000,
                height: 800,
            },
            72,
            1.0,
        );
        assert_eq!((x, y), (-1000 + 464, 200 + 800 - 72 - 80));
    }

    #[test]
    fn origin_never_leaves_the_work_area_on_tiny_screens() {
        let (x, y) = origin(
            WorkArea {
                x: 0,
                y: 0,
                width: 60,
                height: 100,
            },
            72,
            1.0,
        );
        assert_eq!((x, y), (0, 0));
    }

    #[test]
    fn phase_scripts_call_the_page_hook_with_the_phase_name() {
        assert_eq!(
            phase_script(TrayPhase::Recording),
            "window.sezishPhase&&window.sezishPhase('recording')"
        );
        assert_eq!(
            phase_script(TrayPhase::Transcribing),
            "window.sezishPhase&&window.sezishPhase('transcribing')"
        );
        assert_eq!(
            phase_script(TrayPhase::Idle),
            "window.sezishPhase&&window.sezishPhase('idle')"
        );
    }

    #[test]
    fn the_top_placement_sits_just_under_the_screen_edge() {
        // Mac `HUDGeometry.topGap` = 10 pt; Windows has no menu bar above it.
        let area = WorkArea {
            x: 0,
            y: 0,
            width: 1920,
            height: 1040,
        };
        assert_eq!(placed(area, 72, 1.0, HudPlacement::Top), (924, 10));
        assert_eq!(
            placed(area, 72, 1.0, HudPlacement::Bottom),
            origin(area, 72, 1.0)
        );
        let shifted = WorkArea { y: 300, ..area };
        assert_eq!(placed(shifted, 144, 2.0, HudPlacement::Top), (888, 320));
    }

    #[test]
    fn placements_have_stable_names_for_settings() {
        assert_eq!(HudPlacement::default(), HudPlacement::Bottom);
        for placement in [HudPlacement::Bottom, HudPlacement::Top] {
            assert_eq!(HudPlacement::from_name(placement.name()), Some(placement));
        }
        assert_eq!(HudPlacement::from_name("notch"), None);
    }

    /// The mic tap delivers ~10 ms blocks; the page gets a level ~12 times a
    /// second, like the Mac meter.
    #[test]
    fn the_level_feed_emits_about_twelve_times_a_second() {
        let mut feed = LevelFeed::default();
        let block = vec![4_000i16; 160]; // 10 ms
        let emitted = (0..100).filter_map(|_| feed.push(&block)).count();
        assert!((11..=13).contains(&emitted), "{emitted}");
    }

    #[test]
    fn the_level_feed_tells_speech_from_the_room() {
        let mut feed = LevelFeed::default();
        let speech: Vec<i16> = (0..1_360)
            .map(|i| (6_000.0 * (i as f32 * 0.35).sin()) as i16)
            .collect();
        let room = vec![20i16; 1_360];
        let mut last_speech = 0.0;
        let mut last_room = 1.0;
        for _ in 0..24 {
            if let Some(level) = feed.push(&speech) {
                last_speech = level;
            }
            if let Some(level) = feed.push(&room) {
                last_room = level;
            }
        }
        assert!(last_speech > 0.8, "{last_speech}");
        assert!(last_room < 0.1, "{last_room}");
    }

    #[test]
    fn a_new_take_starts_the_level_at_rest() {
        let mut feed = LevelFeed::default();
        feed.push(&vec![8_000i16; 1_360]);
        feed.restart();
        let first = feed.push(&vec![0i16; 1_360]).expect("first block emits");
        assert_eq!(first, 0.0);
    }

    #[test]
    fn scripts_pass_values_to_the_page() {
        assert_eq!(
            level_script(0.5),
            "window.sezishLevel&&window.sezishLevel(0.500)"
        );
        assert_eq!(
            live_script(&LiveText {
                stable: "скажи \"да\"".to_owned(),
                tentative: " и".to_owned(),
            }),
            "window.sezishLive&&window.sezishLive(\"скажи \\\"да\\\"\",\" и\")"
        );
        assert_eq!(
            wave_script(sez_core::wave::WaveIntensity::Lively),
            "window.sezishWave&&window.sezishWave({\"attack\":0.05,\"base\":1.3,\"gain\":1.2,\"minScale\":0.25,\"release\":0.22,\"swing\":0.85})"
        );
        assert_eq!(
            notice_script("Текст в буфере — \"Ctrl+V\"", 2_000, false),
            "window.sezishNotice&&window.sezishNotice(\"Текст в буфере — \\\"Ctrl+V\\\"\",2000,false)"
        );
    }

    /// Mac `hud*` strings, with Ctrl+V for ⌘V.
    #[test]
    fn notice_texts_follow_the_mac_wording() {
        use crate::settings::AppLanguage;
        use sez_core::feedback::HudNotice;
        assert_eq!(
            notice_text(HudNotice::PasteManually, AppLanguage::Ru),
            "Текст в буфере — вставьте Ctrl+V"
        );
        assert_eq!(
            notice_text(HudNotice::NoText, AppLanguage::Ru),
            "Не расслышал — запись в истории"
        );
        assert_eq!(
            notice_text(HudNotice::MicFailed, AppLanguage::Ru),
            "Микрофон не записал — открыть настройки"
        );
        assert_eq!(
            notice_text(HudNotice::ModelMissing, AppLanguage::Uz),
            "Model yuklanmagan — sozlamalarni ochish"
        );
        assert_eq!(
            notice_text(HudNotice::PasteManually, AppLanguage::Uz),
            "Matn buferda — Ctrl+V bilan qoʼying"
        );
    }

    /// The pill needs room the 72 px circle does not: the window widens to the
    /// text and stays centred where the circle was.
    #[test]
    fn the_notice_window_widens_around_the_same_centre() {
        let area = WorkArea {
            x: 0,
            y: 0,
            width: 1920,
            height: 1040,
        };
        let (x, y, width) = notice_frame(area, 1.0, HudPlacement::Bottom, 20);
        assert_eq!(
            width,
            (20.0 * NOTICE_CHAR_PX + NOTICE_PADDING_PX).round() as i32
        );
        assert_eq!(x, (1920 - width) / 2);
        assert_eq!(y, origin(area, 72, 1.0).1);
        let (_, _, capped) = notice_frame(area, 1.0, HudPlacement::Bottom, 500);
        assert_eq!(capped, NOTICE_MAX_PX as i32);
    }

    /// The window has room for the widest pill and its glow, around the circle's centre, and
    /// a screen narrower than that is not outgrown.
    #[test]
    fn the_recording_window_fits_the_widest_pill() {
        let area = WorkArea {
            x: 100,
            y: 0,
            width: 1920,
            height: 1040,
        };
        assert_eq!(
            frame(area, 1.0, HudPlacement::Bottom, RECORDING_PX),
            (100 + (1920 - 488) / 2, origin(area, 72, 1.0).1, 488)
        );
        let narrow = WorkArea { width: 800, ..area };
        assert_eq!(
            frame(narrow, 2.0, HudPlacement::Bottom, RECORDING_PX),
            (100, origin(narrow, 144, 2.0).1, 800)
        );
    }
}
