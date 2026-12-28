use crate::dictionary::{dictionary_path, Entry, PersonalDictionary, Problem};
use crate::dto::{
    DictationEntryDto, DictationOutcomeDto, ModelStatusDto, OnboardingDto, SettingsDto,
    UpdateCheckDto,
};
use crate::error::AppError;
use crate::hotkey::HotkeyAdapter;
use crate::model_idle::ModelIdlePolicy;
use crate::platform::{
    autostart_enabled, copy_text, open_history_folder, set_autostart, system_locale,
    PlatformInserter, SystemClock,
};
use crate::settings::{
    effective_transcription_mode, resolve_system_language, settings_path, AppLanguage,
    HotkeyPreference, OpenAiModel, Settings, TranscriptionPreference,
};
use crate::tray::{TrayPhase, TrayUi};
use async_trait::async_trait;
use sez_asr_cloud::gemini::{GeminiMode, GeminiTranscriber};
use sez_asr_cloud::openai::OpenAiTranscriber;
use sez_asr_cloud::CloudTranscriber;
use sez_asr_local::{AsrModel, LocalEngine, ModelDownloader, ModelStore};
use sez_audio::CpalMic;
use sez_core::feedback::{HudNotice, SoundEvent};
use sez_core::{Clock, Coordinator, History, HistoryEntry, SezError, State, Transcriber};
use sez_history::FileHistory;
use sez_hotkey::{Command, HotkeyMode, Shortcut};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as SyncMutex, MutexGuard};
use std::time::{Duration, Instant, UNIX_EPOCH};
use tauri::{AppHandle, Manager};
use tauri_plugin_updater::UpdaterExt;
use tokio::sync::Mutex;

const MODEL_IDLE_TIMEOUT: Duration = Duration::from_secs(60 * 60);
const MODEL_IDLE_POLL: Duration = Duration::from_secs(30);

type AppCoordinator = Coordinator<CpalMic, SpellingTranscriber, PlatformInserter, SharedHistory>;

enum ActiveTranscriber {
    Cloud(CloudTranscriber),
    Local(LocalEngine),
    OpenAi(OpenAiTranscriber),
    Gemini(GeminiTranscriber),
}

#[async_trait]
impl Transcriber for ActiveTranscriber {
    fn warmup(&self) {
        match self {
            Self::Cloud(transcriber) => transcriber.warmup(),
            Self::Local(transcriber) => transcriber.warmup(),
            Self::OpenAi(transcriber) => transcriber.warmup(),
            Self::Gemini(transcriber) => transcriber.warmup(),
        }
    }

    async fn transcribe(&self, samples: &[i16]) -> Result<String, SezError> {
        match self {
            Self::Cloud(transcriber) => Transcriber::transcribe(transcriber, samples).await,
            Self::Local(transcriber) => Transcriber::transcribe(transcriber, samples).await,
            Self::OpenAi(transcriber) => Transcriber::transcribe(transcriber, samples).await,
            Self::Gemini(transcriber) => Transcriber::transcribe(transcriber, samples).await,
        }
    }
}

/// The personal dictionary, shared with the live coordinator so an edit works from
/// the next dictation. `None`: the file is damaged and stays untouched.
#[derive(Clone)]
struct SharedDictionary(Arc<SyncMutex<Option<PersonalDictionary>>>);

impl SharedDictionary {
    fn load() -> Self {
        let dictionary = PersonalDictionary::load(&dictionary_path())
            .inspect_err(|error| crate::obs::log(&format!("dictionary not loaded: {error}")))
            .ok();
        Self(Arc::new(SyncMutex::new(dictionary)))
    }

    fn apply(&self, text: &str) -> String {
        lock_recover(&self.0)
            .as_ref()
            .map_or_else(|| text.to_owned(), |dictionary| dictionary.apply(text))
    }

    fn entries(&self) -> Result<Vec<Entry>, AppError> {
        lock_recover(&self.0)
            .as_ref()
            .map(|dictionary| dictionary.entries().to_vec())
            .ok_or_else(damaged_dictionary)
    }

    fn change(
        &self,
        action: impl FnOnce(&mut PersonalDictionary) -> Result<(), Problem>,
    ) -> Result<Vec<Entry>, AppError> {
        let mut guard = lock_recover(&self.0);
        let dictionary = guard.as_mut().ok_or_else(damaged_dictionary)?;
        action(dictionary)?;
        Ok(dictionary.entries().to_vec())
    }
}

fn damaged_dictionary() -> AppError {
    AppError::not_ready("the dictionary file could not be opened")
}

/// Any engine with the personal dictionary applied to its transcript, so history
/// and the inserted text get the same spelling (Mac `DictationCoordinator.end`).
struct SpellingTranscriber {
    engine: ActiveTranscriber,
    dictionary: SharedDictionary,
}

#[async_trait]
impl Transcriber for SpellingTranscriber {
    fn warmup(&self) {
        self.engine.warmup();
    }

    async fn transcribe(&self, samples: &[i16]) -> Result<String, SezError> {
        let text = self.engine.transcribe(samples).await?;
        Ok(self.dictionary.apply(&text))
    }
}

#[derive(Clone)]
struct SharedHistory {
    inner: Arc<Mutex<FileHistory>>,
}

impl SharedHistory {
    fn new(history: FileHistory) -> Self {
        Self {
            inner: Arc::new(Mutex::new(history)),
        }
    }

    async fn recent_three(&self) -> Result<Vec<DictationEntryDto>, AppError> {
        self.newest(3).await
    }

    /// Newest first, as the store keeps them.
    async fn newest(&self, limit: usize) -> Result<Vec<DictationEntryDto>, AppError> {
        let history = self.inner.lock().await;
        history
            .recent()
            .await?
            .into_iter()
            .take(limit)
            .map(history_dto)
            .collect()
    }
}

#[async_trait]
impl History for SharedHistory {
    async fn record(&mut self, text: &str, audio: &[i16]) -> Result<(), SezError> {
        self.inner.lock().await.record(text, audio).await
    }

    async fn recent(&self) -> Result<Vec<HistoryEntry>, SezError> {
        self.inner.lock().await.recent().await
    }
}

struct RuntimeState {
    settings: Settings,
    coordinator: Option<AppCoordinator>,
    coordinator_mode: Option<TranscriptionPreference>,
    /// The local model the coordinator runs on, shared for «Распознать заново» so a
    /// retry never loads a second copy. Dropped together with the coordinator.
    local_engine: Option<LocalEngine>,
}

struct CloudCredentials {
    endpoint: String,
    key: String,
}

enum HotkeyEvent {
    Command(Command),
    Cancel,
}

pub struct AppController {
    app: AppHandle,
    tray: TrayUi,
    runtime: Mutex<RuntimeState>,
    settings_path: PathBuf,
    history_path: PathBuf,
    history: SharedHistory,
    dictionary: SharedDictionary,
    /// The store of the model the settings currently point at. Swapped whole when
    /// the user picks the other model; both bundles share one directory.
    model_store: SyncMutex<ModelStore>,
    model_status: SyncMutex<ModelStatusDto>,
    model_idle: SyncMutex<ModelIdlePolicy>,
    clock: Arc<SystemClock>,
    recording: Arc<AtomicBool>,
    /// When the current dictation started recording, for the summary line in `end`.
    recording_since: SyncMutex<Option<Instant>>,
    /// Armed right before the mic starts; the audio tap takes it on the first
    /// captured sample and logs the offset. `begin ok` no longer marks the real
    /// start of capture, so this is the only line that does.
    capture_armed: Arc<SyncMutex<Option<Instant>>>,
    hotkey: SyncMutex<Option<HotkeyAdapter>>,
    cloud_credentials: Option<CloudCredentials>,
    /// The HUD's wave input, fed by the capture tap in every mode.
    level: Option<crate::hud::LevelSink>,
    /// The HUD's line of words, fed by the local engine.
    live: Option<crate::hud::LiveSink>,
    /// The first-run tour while its window is open.
    onboarding: SyncMutex<Option<crate::onboarding::Flow>>,
}

impl AppController {
    pub async fn new(app: AppHandle, tray: TrayUi) -> Result<Arc<Self>, AppError> {
        let settings_path = settings_path();
        let history_path = data_root().join("DictationHistory");
        let settings = Settings::load(&settings_path);
        let history = SharedHistory::new(FileHistory::new(&history_path)?);
        let model_store = ModelStore::for_model(settings.local_model, None);
        let model_status = if model_store.is_ready() {
            ModelStatusDto::Ready
        } else {
            ModelStatusDto::Missing
        };
        let level = tray.level_sink();
        let live = tray.live_sink();
        let controller = Arc::new(Self {
            app,
            tray,
            runtime: Mutex::new(RuntimeState {
                settings,
                coordinator: None,
                coordinator_mode: None,
                local_engine: None,
            }),
            settings_path,
            history_path,
            history,
            dictionary: SharedDictionary::load(),
            model_store: SyncMutex::new(model_store),
            model_status: SyncMutex::new(model_status),
            model_idle: SyncMutex::new(ModelIdlePolicy::new(MODEL_IDLE_TIMEOUT)),
            clock: Arc::new(SystemClock::new()),
            recording: Arc::new(AtomicBool::new(false)),
            recording_since: SyncMutex::new(None),
            capture_armed: Arc::new(SyncMutex::new(None)),
            hotkey: SyncMutex::new(None),
            cloud_credentials: baked_cloud_credentials(),
            level,
            live,
            onboarding: SyncMutex::new(None),
        });

        sez_asr_local::set_logger(crate::obs::log);
        {
            let mut runtime = controller.runtime.lock().await;
            controller.rebuild_locked(&mut runtime, false)?;
        }
        controller.install_hotkey().await?;
        controller.refresh_tray().await;
        controller.start_model_idle_monitor();
        Ok(controller)
    }

    fn model_store(&self) -> ModelStore {
        lock_recover(&self.model_store).clone()
    }

    pub fn is_recording(&self) -> bool {
        self.recording.load(Ordering::Acquire)
    }

    pub async fn begin(&self) -> Result<(), AppError> {
        let mut runtime = self.runtime.lock().await;
        if runtime
            .coordinator
            .as_ref()
            .is_some_and(|coordinator| coordinator.state() != State::Idle)
        {
            return Err(AppError::busy("dictation is already active"));
        }
        let sound = (runtime.settings.play_sounds, runtime.settings.sound_volume);
        let language = self.language_of(&runtime.settings);
        if runtime.coordinator.is_none() {
            // Rebuilding reloads the local model, which takes seconds on a cold disk
            // cache; the tray says busy instead of looking asleep.
            self.tray.set_phase(&self.app, TrayPhase::Transcribing);
            let rebuilt = self.rebuild_locked(&mut runtime, true);
            if rebuilt.is_err() || runtime.coordinator.is_none() {
                self.tray.set_phase(&self.app, TrayPhase::Idle);
            }
            if let Err(error) = rebuilt {
                // A rebuild fails here only on a local model that is missing or broken;
                // the pill sends the user to Settings either way.
                play_if(sound, SoundEvent::Error);
                self.tray.hud_notice(HudNotice::ModelMissing, language);
                return Err(error);
            }
        }
        self.tray.set_hud_style(
            runtime.settings.hud_placement,
            runtime.settings.wave_intensity,
        );
        let Some(coordinator) = runtime.coordinator.as_mut() else {
            play_if(sound, SoundEvent::Error);
            self.tray.hud_notice(HudNotice::ModelMissing, language);
            return Err(AppError::not_ready(
                "Local model is required. Download it from the sezish tray menu.",
            ));
        };

        *lock_recover(&self.capture_armed) = Some(Instant::now());
        if let Some(level) = &self.level {
            level.restart();
        }
        coordinator.begin().await;
        if coordinator.state() != State::Recording {
            self.recording.store(false, Ordering::Release);
            self.tray.set_phase(&self.app, TrayPhase::Idle);
            play_if(sound, SoundEvent::Error);
            self.tray.hud_notice(HudNotice::MicFailed, language);
            return Err(AppError::not_ready(
                "Could not start microphone capture. Check Windows microphone permission.",
            ));
        }

        self.recording.store(true, Ordering::Release);
        *lock_recover(&self.recording_since) = Some(Instant::now());
        if runtime.coordinator_mode == Some(TranscriptionPreference::Local) {
            lock_recover(&self.model_idle).on_active();
        }
        drop(runtime);
        self.tray.set_phase(&self.app, TrayPhase::Recording);
        self.play_sound(SoundEvent::Start).await;
        Ok(())
    }

    pub async fn end(&self) -> Result<DictationOutcomeDto, AppError> {
        self.recording.store(false, Ordering::Release);
        let recorded_for = lock_recover(&self.recording_since)
            .take()
            .map(|since| since.elapsed());
        let mut runtime = self.runtime.lock().await;
        let sound = (runtime.settings.play_sounds, runtime.settings.sound_volume);
        let language = self.language_of(&runtime.settings);
        let Some(coordinator) = runtime.coordinator.as_mut() else {
            self.tray.set_phase(&self.app, TrayPhase::Idle);
            return Ok(DictationOutcomeDto::Ignored);
        };
        if coordinator.state() != State::Recording {
            self.tray.set_phase(&self.app, TrayPhase::Idle);
            return Ok(DictationOutcomeDto::Ignored);
        }

        self.tray.set_phase(&self.app, TrayPhase::Transcribing);
        play_if(sound, SoundEvent::Stop);
        let released_at = Instant::now();
        let outcome = coordinator.end().await;
        if let Some(ending) = SoundEvent::after(&outcome) {
            play_if(sound, ending);
        }
        crate::obs::log(&format!(
            "dictation end: audio={} total={:.1}s outcome={outcome:?}",
            recorded_for.map_or_else(
                || "unknown".to_owned(),
                |audio| format!("{:.1}s", audio.as_secs_f64())
            ),
            released_at.elapsed().as_secs_f64()
        ));
        let used_mode = runtime.coordinator_mode;
        if used_mode == Some(TranscriptionPreference::Local) {
            lock_recover(&self.model_idle).on_idle(self.clock.as_ref());
        }
        self.apply_pending_mode_locked(&mut runtime)?;
        drop(runtime);
        self.tray.set_phase(&self.app, TrayPhase::Idle);
        // After Idle: the pill puts the HUD back up for its own few seconds.
        if let Some(notice) = HudNotice::after(&outcome) {
            self.tray.hud_notice(notice, language);
        }
        self.refresh_recent().await;
        self.refresh_model_menu().await;
        Ok(outcome.into())
    }

    pub async fn cancel(&self) -> Result<(), AppError> {
        self.recording.store(false, Ordering::Release);
        let mut runtime = self.runtime.lock().await;
        let sound = (runtime.settings.play_sounds, runtime.settings.sound_volume);
        if let Some(coordinator) = runtime.coordinator.as_mut() {
            if coordinator.state() == State::Recording {
                self.tray.set_phase(&self.app, TrayPhase::Transcribing);
                coordinator.cancel().await;
                play_if(sound, SoundEvent::Cancel);
                if runtime.coordinator_mode == Some(TranscriptionPreference::Local) {
                    lock_recover(&self.model_idle).on_idle(self.clock.as_ref());
                }
                self.apply_pending_mode_locked(&mut runtime)?;
            }
        }
        drop(runtime);
        self.tray.set_phase(&self.app, TrayPhase::Idle);
        self.refresh_model_menu().await;
        Ok(())
    }

    pub async fn settings(&self) -> Result<SettingsDto, AppError> {
        let runtime = self.runtime.lock().await;
        self.settings_dto(&runtime.settings)
    }

    pub async fn set_hotkey_mode(&self, mode: HotkeyPreference) -> Result<SettingsDto, AppError> {
        if self.is_recording() {
            let _ = self.end().await?;
        }
        {
            let mut runtime = self.runtime.lock().await;
            runtime.settings.hotkey_mode = mode;
            runtime.settings.save(&self.settings_path)?;
        }
        if let Some(hotkey) = lock_recover(&self.hotkey).as_ref() {
            hotkey
                .set_mode(hotkey_mode(mode))
                .map_err(|error| AppError::platform(error.to_string()))?;
        }
        self.settings().await
    }

    pub async fn set_hotkey_key(&self, shortcut: Shortcut) -> Result<SettingsDto, AppError> {
        if self.is_recording() {
            let _ = self.end().await?;
        }
        {
            let mut runtime = self.runtime.lock().await;
            runtime.settings.shortcut = shortcut.clone();
            runtime.settings.save(&self.settings_path)?;
        }
        if let Some(hotkey) = lock_recover(&self.hotkey).as_ref() {
            hotkey
                .set_shortcut(shortcut)
                .map_err(|error| AppError::platform(error.to_string()))?;
        }
        self.settings().await
    }

    /// Silence the global hook while the settings UI records a new shortcut, so the
    /// keys being pressed to record don't also trigger dictation.
    pub fn begin_hotkey_capture(&self) -> Result<(), AppError> {
        if let Some(hotkey) = lock_recover(&self.hotkey).as_ref() {
            hotkey
                .suspend()
                .map_err(|error| AppError::platform(error.to_string()))?;
        }
        Ok(())
    }

    pub fn end_hotkey_capture(&self) -> Result<(), AppError> {
        if let Some(hotkey) = lock_recover(&self.hotkey).as_ref() {
            hotkey
                .resume()
                .map_err(|error| AppError::platform(error.to_string()))?;
        }
        Ok(())
    }

    pub async fn set_transcription_mode(
        &self,
        mode: TranscriptionPreference,
    ) -> Result<SettingsDto, AppError> {
        {
            let mut runtime = self.runtime.lock().await;
            runtime.settings.transcription_mode = mode;
            runtime.settings.save(&self.settings_path)?;
            self.apply_pending_mode_locked(&mut runtime)?;
        }
        self.refresh_model_menu().await;
        self.settings().await
    }

    /// Switching the model is switching engines: the coordinator is dropped and
    /// rebuilt exactly the way a transcription-mode change does it, and the new
    /// bundle is downloaded on demand from the same status UI.
    pub async fn set_local_model(&self, model: AsrModel) -> Result<SettingsDto, AppError> {
        {
            let mut runtime = self.runtime.lock().await;
            if runtime.settings.local_model != model {
                runtime.settings.local_model = model;
                runtime.settings.save(&self.settings_path)?;
                let store = ModelStore::for_model(model, None);
                let ready = store.is_ready();
                *lock_recover(&self.model_store) = store;
                self.set_model_status(if ready {
                    ModelStatusDto::Ready
                } else {
                    ModelStatusDto::Missing
                });
                let idle = runtime
                    .coordinator
                    .as_ref()
                    .is_none_or(|coordinator| coordinator.state() == State::Idle);
                if idle {
                    runtime.coordinator = None;
                    runtime.local_engine = None;
                    runtime.coordinator_mode = None;
                    self.rebuild_locked(&mut runtime, false)?;
                }
            }
        }
        self.refresh_model_menu().await;
        self.settings().await
    }

    pub async fn set_language(
        &self,
        language: Option<AppLanguage>,
    ) -> Result<SettingsDto, AppError> {
        {
            let mut runtime = self.runtime.lock().await;
            runtime.settings.language = language;
            runtime.settings.save(&self.settings_path)?;
        }
        self.refresh_language().await;
        self.settings().await
    }

    pub async fn set_play_sounds(&self, enabled: bool) -> Result<SettingsDto, AppError> {
        {
            let mut runtime = self.runtime.lock().await;
            runtime.settings.play_sounds = enabled;
            runtime.settings.save(&self.settings_path)?;
        }
        self.settings().await
    }

    /// A new key or model is a new engine even when the mode stays OpenAI.
    pub async fn set_openai(
        &self,
        key: Option<String>,
        model: Option<OpenAiModel>,
    ) -> Result<SettingsDto, AppError> {
        {
            let mut runtime = self.runtime.lock().await;
            if let Some(key) = key {
                runtime.settings.set_openai_api_key(&key);
            }
            if let Some(model) = model {
                runtime.settings.openai_model = model;
            }
            runtime.settings.save(&self.settings_path)?;
            if runtime.coordinator_mode == Some(TranscriptionPreference::Openai) {
                runtime.coordinator_mode = None;
            }
            self.apply_pending_mode_locked(&mut runtime)?;
        }
        self.refresh_model_menu().await;
        self.settings().await
    }

    /// A new key or mode is a new engine even when the mode stays Gemini.
    pub async fn set_gemini(
        &self,
        key: Option<String>,
        smart_mode: Option<bool>,
    ) -> Result<SettingsDto, AppError> {
        {
            let mut runtime = self.runtime.lock().await;
            if let Some(key) = key {
                runtime.settings.set_gemini_api_key(&key);
            }
            if let Some(smart_mode) = smart_mode {
                runtime.settings.gemini_smart_mode = smart_mode;
            }
            runtime.settings.save(&self.settings_path)?;
            if runtime.coordinator_mode == Some(TranscriptionPreference::Gemini) {
                runtime.coordinator_mode = None;
            }
            self.apply_pending_mode_locked(&mut runtime)?;
        }
        self.refresh_model_menu().await;
        self.settings().await
    }

    /// Takes effect on the next dictation, where the HUD is placed anew.
    pub async fn set_hud_placement(
        &self,
        placement: crate::hud::HudPlacement,
    ) -> Result<SettingsDto, AppError> {
        {
            let mut runtime = self.runtime.lock().await;
            runtime.settings.hud_placement = placement;
            runtime.settings.save(&self.settings_path)?;
        }
        self.settings().await
    }

    pub async fn set_wave_intensity(
        &self,
        intensity: sez_core::wave::WaveIntensity,
    ) -> Result<SettingsDto, AppError> {
        {
            let mut runtime = self.runtime.lock().await;
            runtime.settings.wave_intensity = intensity;
            runtime.settings.save(&self.settings_path)?;
        }
        self.settings().await
    }

    /// Saved and heard at once, like the Mac slider on release.
    pub async fn set_sound_volume(&self, percent: u8) -> Result<SettingsDto, AppError> {
        {
            let mut runtime = self.runtime.lock().await;
            runtime.settings.sound_volume = percent.min(100);
            runtime.settings.save(&self.settings_path)?;
        }
        self.play_sound(SoundEvent::Done).await;
        self.settings().await
    }

    fn language_of(&self, settings: &Settings) -> AppLanguage {
        settings
            .language
            .unwrap_or_else(|| resolve_system_language(&system_locale()))
    }

    async fn play_sound(&self, event: SoundEvent) {
        let runtime = self.runtime.lock().await;
        play_if(
            (runtime.settings.play_sounds, runtime.settings.sound_volume),
            event,
        );
    }

    pub async fn set_autostart(&self, enabled: bool) -> Result<SettingsDto, AppError> {
        set_autostart(enabled)?;
        self.settings().await
    }

    pub async fn recent_dictations(&self) -> Result<Vec<DictationEntryDto>, AppError> {
        self.history.recent_three().await
    }

    /// Everything the store keeps, for the History page of the settings window.
    pub async fn history_entries(&self) -> Result<Vec<DictationEntryDto>, AppError> {
        self.history.newest(usize::MAX).await
    }

    pub async fn copy_history_entry(&self, index: u32) -> Result<(), AppError> {
        let entries = self.history_entries().await?;
        let entry = entries
            .get(usize::try_from(index).map_err(|_| AppError::invalid("index is too large"))?)
            .ok_or_else(|| AppError::invalid("history index is outside the list"))?;
        copy_text(&entry.text)
    }

    /// «Распознать заново» (Mac History): the take's audio through the engine chosen
    /// now; the new text replaces the old one, and is copied to be pasted.
    pub async fn retry_history_entry(&self, index: u32) -> Result<String, AppError> {
        let index = usize::try_from(index).map_err(|_| AppError::invalid("index is too large"))?;
        let samples = self.history.inner.lock().await.samples(index)?;
        let transcriber = {
            let mut runtime = self.runtime.lock().await;
            let effective = self.effective_mode(&runtime.settings);
            if effective == TranscriptionPreference::Local && runtime.local_engine.is_none() {
                self.rebuild_locked(&mut runtime, true)?;
            }
            self.retry_transcriber(&runtime, effective)?
        };
        let text = match transcriber {
            // The batch path: the dictation stream of the live coordinator stays untouched.
            ActiveTranscriber::Local(local) => tauri::async_runtime::spawn_blocking(move || {
                tauri::async_runtime::block_on(local.transcribe_recording(&samples))
            })
            .await
            .map_err(|error| AppError::internal(error.to_string()))?
            .map_err(|error| AppError::platform(error.to_string()))?,
            other => Transcriber::transcribe(&other, &samples)
                .await
                .map_err(|error| AppError::platform(error.to_string()))?,
        };
        let text = self.dictionary.apply(text.trim());
        if text.is_empty() {
            return Err(AppError::invalid("no speech recognised in this take"));
        }
        self.history.inner.lock().await.update_text(index, &text)?;
        copy_text(&text)?;
        self.refresh_recent().await;
        Ok(text)
    }

    pub fn dictionary_entries(&self) -> Result<Vec<Entry>, AppError> {
        self.dictionary.entries()
    }

    pub fn save_dictionary_entry(
        &self,
        word: &str,
        aliases: &[String],
        replacing: Option<&str>,
    ) -> Result<Vec<Entry>, AppError> {
        self.dictionary
            .change(|dictionary| dictionary.save(word, aliases, replacing, &dictionary_path()))
    }

    pub fn remove_dictionary_entry(&self, id: &str) -> Result<Vec<Entry>, AppError> {
        self.dictionary
            .change(|dictionary| dictionary.remove(id, &dictionary_path()))
    }

    fn retry_transcriber(
        &self,
        runtime: &RuntimeState,
        effective: TranscriptionPreference,
    ) -> Result<ActiveTranscriber, AppError> {
        let settings = &runtime.settings;
        Ok(match effective {
            TranscriptionPreference::Cloud => {
                let credentials = self.cloud_credentials.as_ref().ok_or_else(|| {
                    AppError::not_ready("cloud credentials are unavailable in this build")
                })?;
                ActiveTranscriber::Cloud(CloudTranscriber::new(
                    credentials.endpoint.clone(),
                    credentials.key.clone(),
                ))
            }
            TranscriptionPreference::Openai => ActiveTranscriber::OpenAi(OpenAiTranscriber::new(
                settings.openai_api_key.clone().unwrap_or_default(),
                settings.openai_model.name(),
            )),
            TranscriptionPreference::Gemini => {
                let mode = if settings.gemini_smart_mode {
                    GeminiMode::Smart
                } else {
                    GeminiMode::Verbatim
                };
                ActiveTranscriber::Gemini(GeminiTranscriber::new(
                    settings.gemini_api_key.clone().unwrap_or_default(),
                    mode,
                ))
            }
            TranscriptionPreference::Local => ActiveTranscriber::Local(
                runtime
                    .local_engine
                    .clone()
                    .ok_or_else(|| AppError::not_ready("local model is not loaded"))?,
            ),
        })
    }

    /// «Послушать»: the take's WAV through the system player of short sounds.
    pub async fn play_history_entry(&self, index: u32) -> Result<(), AppError> {
        let index = usize::try_from(index).map_err(|_| AppError::invalid("index is too large"))?;
        let path = self.history.inner.lock().await.audio_path(index)?;
        crate::sounds::play_file(&path)
    }

    pub async fn copy_dictation(&self, index: u32) -> Result<(), AppError> {
        let entries = self.recent_dictations().await?;
        let entry = entries
            .get(usize::try_from(index).map_err(|_| AppError::invalid("index is too large"))?)
            .ok_or_else(|| AppError::invalid("dictation index is outside the recent list"))?;
        copy_text(&entry.text)
    }

    pub fn model_download_status(&self) -> ModelStatusDto {
        lock_recover(&self.model_status).clone()
    }

    pub fn download_model(self: &Arc<Self>) -> Result<(), AppError> {
        {
            let mut status = lock_recover(&self.model_status);
            if matches!(
                *status,
                ModelStatusDto::Downloading { .. } | ModelStatusDto::Ready
            ) {
                return Ok(());
            }
            if self.model_store().is_ready() {
                *status = ModelStatusDto::Ready;
                return Ok(());
            }
            *status = ModelStatusDto::Downloading { fraction: 0.0 };
        }
        self.refresh_model_menu_without_wait();

        let controller = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            let result = controller.run_model_download().await;
            controller.finish_model_download(result).await;
        });
        Ok(())
    }

    // ------------------------------------------------------------ onboarding --

    fn onboarding_engine(settings: &Settings) -> crate::onboarding::Engine {
        if settings.transcription_mode == TranscriptionPreference::Local {
            crate::onboarding::Engine::Local
        } else {
            crate::onboarding::Engine::Cloud
        }
    }

    fn onboarding_model(&self) -> crate::onboarding::Model {
        use crate::onboarding::Model;
        if self.model_store().is_ready() {
            return Model::Ready;
        }
        match self.model_download_status() {
            ModelStatusDto::Downloading { fraction } => Model::Downloading(fraction),
            ModelStatusDto::Failed { .. } => Model::Failed,
            ModelStatusDto::Ready => Model::Ready,
            ModelStatusDto::Missing => Model::Missing,
        }
    }

    /// The tour opens at launch only when dictation could not work yet (Mac).
    pub async fn onboarding_needed(&self) -> bool {
        let engine = Self::onboarding_engine(&self.runtime.lock().await.settings);
        crate::onboarding::Flow::needed(
            crate::platform::microphone_access(),
            engine,
            self.onboarding_model(),
            self.cloud_credentials.is_some(),
        )
    }

    /// A fresh tour; also «Пройти настройку заново» from the settings window.
    pub async fn start_onboarding(&self) {
        let engine = Self::onboarding_engine(&self.runtime.lock().await.settings);
        *lock_recover(&self.onboarding) = Some(crate::onboarding::Flow::new(
            crate::platform::microphone_access(),
            engine,
            self.onboarding_model(),
            self.cloud_credentials.is_some(),
        ));
    }

    /// One input from the tour window (`poll` every second while it is open), and
    /// whatever the flow asks for in return.
    pub async fn onboarding_action(
        self: &Arc<Self>,
        action: crate::onboarding::Input,
    ) -> Result<OnboardingDto, AppError> {
        use crate::onboarding::{Effect, Engine, Input};
        let inputs = match action {
            // The poll reads both: Windows' switch and the download.
            Input::Status(_) => vec![
                Input::Status(crate::platform::microphone_access()),
                Input::Model(self.onboarding_model()),
            ],
            other => vec![other],
        };
        let mut effects = Vec::new();
        {
            let mut guard = lock_recover(&self.onboarding);
            let flow = guard
                .as_mut()
                .ok_or_else(|| AppError::not_ready("onboarding is not running"))?;
            for input in inputs {
                effects.push(flow.on(input));
            }
        }
        if let Input::ChooseEngine(engine) = action {
            let mode = match engine {
                Engine::Local => TranscriptionPreference::Local,
                Engine::Cloud => TranscriptionPreference::Cloud,
            };
            self.set_transcription_mode(mode).await?;
        }
        let mut advance_soon = false;
        for effect in effects {
            match effect {
                Effect::None => {}
                Effect::RequestMicrophone | Effect::OpenMicrophoneSettings => {
                    crate::platform::open_url("ms-settings:privacy-microphone")?;
                }
                Effect::DownloadModel => {
                    self.set_transcription_mode(TranscriptionPreference::Local)
                        .await?;
                    self.download_model()?;
                }
                Effect::AdvanceSoon => advance_soon = true,
                Effect::Finish => {
                    if let Some(window) = self.app.get_webview_window("onboarding") {
                        let _ = window.close();
                    }
                }
            }
        }
        Ok(self.onboarding_view(advance_soon))
    }

    pub fn onboarding_view(&self, advance_soon: bool) -> OnboardingDto {
        let guard = lock_recover(&self.onboarding);
        let flow = guard.as_ref();
        OnboardingDto {
            running: flow.is_some(),
            step: flow.map(|flow| flow.step()),
            microphone: flow.map(|flow| flow.row()),
            engine: flow.map(|flow| flow.engine()),
            model: flow.map(|flow| flow.model()),
            engine_ready: flow.is_some_and(|flow| flow.engine_ready()),
            cloud_baked: self.cloud_credentials.is_some(),
            advance_soon,
        }
    }

    pub fn open_history_folder(&self) -> Result<(), AppError> {
        open_history_folder(&self.history_path)
    }

    pub async fn update_check(&self) -> Result<UpdateCheckDto, AppError> {
        let dictation_active = {
            let runtime = self.runtime.lock().await;
            runtime
                .coordinator
                .as_ref()
                .is_some_and(|coordinator| coordinator.state() != State::Idle)
        };
        if dictation_active {
            return Err(AppError::busy(
                "Finish the current dictation before installing an update.",
            ));
        }

        crate::obs::log("checking for updates");
        let updater = self
            .app
            .updater()
            .map_err(|error| updater_error("initialize updater", error))?;
        let Some(update) = updater
            .check()
            .await
            .map_err(|error| updater_error("check for updates", error))?
        else {
            crate::obs::log("update check complete: latest version");
            return Ok(UpdateCheckDto {
                available: false,
                message: "You're on the latest version.".to_owned(),
            });
        };

        let version = update.version.clone();
        crate::obs::log(&format!("update {version} available; downloading"));
        let mut downloaded = 0_u64;
        let mut last_percent = None;
        update
            .download_and_install(
                |chunk_size, total_size| {
                    downloaded = downloaded.saturating_add(chunk_size as u64);
                    if let Some(total_size) = total_size.filter(|total| *total > 0) {
                        let percent = downloaded.saturating_mul(100) / total_size;
                        if last_percent != Some(percent) {
                            crate::obs::log(&format!("downloading update {version}: {percent}%"));
                            last_percent = Some(percent);
                        }
                    }
                },
                || crate::obs::log("update download complete; installing"),
            )
            .await
            .map_err(|error| updater_error("download and install update", error))?;

        crate::obs::log("update installed; restarting");
        self.app.restart()
    }

    pub async fn handle_recent_menu(&self, index: usize) {
        let result = self.recent_dictations().await.and_then(|entries| {
            let entry = entries
                .get(index)
                .ok_or_else(|| AppError::invalid("recent dictation no longer exists"))?;
            if entry.text.is_empty() {
                self.open_history_folder()
            } else {
                copy_text(&entry.text)
            }
        });
        let _ = result;
    }

    fn effective_mode(&self, settings: &Settings) -> TranscriptionPreference {
        effective_transcription_mode(
            settings.transcription_mode,
            self.cloud_credentials.is_some(),
            settings.openai_api_key.is_some(),
            settings.gemini_api_key.is_some(),
        )
    }

    fn settings_dto(&self, settings: &Settings) -> Result<SettingsDto, AppError> {
        let effective = self.effective_mode(settings);
        let resolved = settings
            .language
            .unwrap_or_else(|| resolve_system_language(&system_locale()));
        Ok(SettingsDto {
            hotkey_mode: settings.hotkey_mode,
            shortcut: settings.shortcut.clone(),
            transcription_mode: settings.transcription_mode,
            effective_transcription_mode: effective,
            local_model: settings.local_model,
            language: settings.language,
            resolved_language: resolved,
            play_sounds: settings.play_sounds,
            sound_volume: settings.sound_volume,
            openai_api_key_set: settings.openai_api_key.is_some(),
            openai_model: settings.openai_model.name(),
            gemini_api_key_set: settings.gemini_api_key.is_some(),
            gemini_smart_mode: settings.gemini_smart_mode,
            hud_placement: settings.hud_placement.name(),
            wave_intensity: settings.wave_intensity.name(),
            cloud_available: self.cloud_credentials.is_some(),
            autostart_enabled: autostart_enabled()?,
        })
    }

    fn rebuild_locked(&self, runtime: &mut RuntimeState, load_local: bool) -> Result<(), AppError> {
        if runtime
            .coordinator
            .as_ref()
            .is_some_and(|coordinator| coordinator.state() != State::Idle)
        {
            return Ok(());
        }
        let effective = self.effective_mode(&runtime.settings);
        let transcriber = match effective {
            TranscriptionPreference::Cloud => {
                let credentials = self.cloud_credentials.as_ref().ok_or_else(|| {
                    AppError::not_ready("cloud credentials are unavailable in this build")
                })?;
                ActiveTranscriber::Cloud(CloudTranscriber::new(
                    credentials.endpoint.clone(),
                    credentials.key.clone(),
                ))
            }
            TranscriptionPreference::Openai => {
                let key = runtime
                    .settings
                    .openai_api_key
                    .clone()
                    .ok_or_else(|| AppError::not_ready("OpenAI key is not set"))?;
                ActiveTranscriber::OpenAi(OpenAiTranscriber::new(
                    key,
                    runtime.settings.openai_model.name(),
                ))
            }
            TranscriptionPreference::Gemini => {
                let key = runtime
                    .settings
                    .gemini_api_key
                    .clone()
                    .ok_or_else(|| AppError::not_ready("Gemini key is not set"))?;
                let mode = if runtime.settings.gemini_smart_mode {
                    GeminiMode::Smart
                } else {
                    GeminiMode::Verbatim
                };
                ActiveTranscriber::Gemini(GeminiTranscriber::new(key, mode))
            }
            TranscriptionPreference::Local if !self.model_store().is_ready() => {
                runtime.coordinator = None;
                runtime.local_engine = None;
                runtime.coordinator_mode = None;
                self.set_model_status(ModelStatusDto::Missing);
                return Ok(());
            }
            TranscriptionPreference::Local if !load_local => {
                runtime.coordinator = None;
                runtime.local_engine = None;
                runtime.coordinator_mode = None;
                return Ok(());
            }
            TranscriptionPreference::Local => {
                let model = runtime.settings.local_model;
                let store = self.model_store();
                let load_started = Instant::now();
                match LocalEngine::load(&store, model) {
                    Ok(transcriber) => {
                        crate::obs::log(&format!(
                            "model load ok in {}ms ({})",
                            load_started.elapsed().as_millis(),
                            model.as_str()
                        ));
                        self.set_model_status(ModelStatusDto::Ready);
                        lock_recover(&self.model_idle).on_loaded();
                        if let Some(live) = self.live.clone() {
                            transcriber.set_on_text(Arc::new(move |text| live.show(&text)));
                        }
                        ActiveTranscriber::Local(transcriber)
                    }
                    Err(error) => {
                        let message = format!("Local model could not be loaded: {error}");
                        crate::obs::log(&format!(
                            "model load failed in {}ms: {error}",
                            load_started.elapsed().as_millis()
                        ));
                        self.set_model_status(ModelStatusDto::Failed {
                            message: message.clone(),
                        });
                        runtime.coordinator = None;
                        runtime.local_engine = None;
                        runtime.coordinator_mode = None;
                        return Err(AppError::not_ready(message));
                    }
                }
            }
        };

        if effective != TranscriptionPreference::Local {
            lock_recover(&self.model_idle).mark_unloaded();
        }
        let clock: Arc<dyn Clock> = self.clock.clone();
        let mut mic = CpalMic::new(clock);
        // The local model runs the recording chunk by chunk while the user is still
        // speaking, so releasing the hotkey only leaves the tail to transcribe.
        let local = match &transcriber {
            ActiveTranscriber::Local(local) => Some(local.clone()),
            ActiveTranscriber::Cloud(_)
            | ActiveTranscriber::OpenAi(_)
            | ActiveTranscriber::Gemini(_) => None,
        };
        let level = self.level.clone();
        let armed = self.capture_armed.clone();
        mic.set_tap(Arc::new(move |samples: &[i16]| {
            if let Some(begin) = lock_recover(&armed).take() {
                crate::obs::log(&format!(
                    "capture first sample +{}ms",
                    begin.elapsed().as_millis()
                ));
            }
            if let Some(local) = &local {
                local.feed(samples);
            }
            if let Some(level) = &level {
                level.push(samples);
            }
        }));
        runtime.local_engine = match &transcriber {
            ActiveTranscriber::Local(local) => Some(local.clone()),
            _ => None,
        };
        runtime.coordinator = Some(Coordinator::new(
            mic,
            SpellingTranscriber {
                engine: transcriber,
                dictionary: self.dictionary.clone(),
            },
            PlatformInserter::new(),
            self.history.clone(),
        ));
        runtime.coordinator_mode = Some(effective);
        Ok(())
    }

    fn apply_pending_mode_locked(&self, runtime: &mut RuntimeState) -> Result<(), AppError> {
        let desired = self.effective_mode(&runtime.settings);
        let idle = runtime
            .coordinator
            .as_ref()
            .is_none_or(|coordinator| coordinator.state() == State::Idle);
        if idle && runtime.coordinator_mode != Some(desired) {
            self.rebuild_locked(runtime, false)?;
        }
        Ok(())
    }

    async fn install_hotkey(self: &Arc<Self>) -> Result<(), AppError> {
        let (mode, shortcut) = {
            let runtime = self.runtime.lock().await;
            (
                hotkey_mode(runtime.settings.hotkey_mode),
                runtime.settings.shortcut.clone(),
            )
        };
        let clock: Arc<dyn Clock> = self.clock.clone();
        let (event_tx, mut event_rx) = tokio::sync::mpsc::unbounded_channel();
        let command_tx = event_tx.clone();
        crate::obs::log(&format!(
            "install_hotkey mode={mode:?} shortcut={shortcut:?}"
        ));
        let hotkey = HotkeyAdapter::spawn(
            mode,
            shortcut,
            clock,
            Arc::clone(&self.recording),
            move |command| {
                crate::obs::log(&format!("hook command: {command:?}"));
                let _ = command_tx.send(HotkeyEvent::Command(command));
            },
            move || {
                let _ = event_tx.send(HotkeyEvent::Cancel);
            },
        )
        .map_err(|error| AppError::platform(error.to_string()))?;
        *lock_recover(&self.hotkey) = Some(hotkey);

        let controller = Arc::downgrade(self);
        tauri::async_runtime::spawn(async move {
            while let Some(event) = event_rx.recv().await {
                let Some(controller) = controller.upgrade() else {
                    break;
                };
                match event {
                    HotkeyEvent::Command(Command::Start) => {
                        crate::obs::log("hotkey Start -> begin");
                        match controller.begin().await {
                            Ok(()) => crate::obs::log("begin ok (recording)"),
                            Err(e) => crate::obs::log(&format!("begin err: {e:?}")),
                        }
                    }
                    HotkeyEvent::Command(Command::Stop) => {
                        crate::obs::log("hotkey Stop -> end");
                        match controller.end().await {
                            Ok(o) => crate::obs::log(&format!("end ok: {o:?}")),
                            Err(e) => crate::obs::log(&format!("end err: {e:?}")),
                        }
                    }
                    HotkeyEvent::Command(Command::None) => {}
                    HotkeyEvent::Cancel => {
                        crate::obs::log("hotkey Cancel");
                        let _ = controller.cancel().await;
                    }
                }
            }
        });
        Ok(())
    }

    fn start_model_idle_monitor(self: &Arc<Self>) {
        let controller = Arc::downgrade(self);
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::time::sleep(MODEL_IDLE_POLL).await;
                let Some(controller) = controller.upgrade() else {
                    break;
                };
                controller.unload_idle_model().await;
            }
        });
    }

    async fn unload_idle_model(&self) {
        let mut runtime = self.runtime.lock().await;
        let local_is_idle = runtime.coordinator_mode == Some(TranscriptionPreference::Local)
            && runtime
                .coordinator
                .as_ref()
                .is_some_and(|coordinator| coordinator.state() == State::Idle);
        if !local_is_idle {
            return;
        }
        let idle_for = lock_recover(&self.model_idle).idle_for(self.clock.as_ref());
        if lock_recover(&self.model_idle).unload_if_idle(self.clock.as_ref()) {
            runtime.coordinator = None;
            runtime.local_engine = None;
            runtime.coordinator_mode = None;
            crate::obs::log(&format!(
                "model unload (idle {:.0}s)",
                idle_for.unwrap_or_default().as_secs_f64()
            ));
        }
    }

    async fn run_model_download(&self) -> Result<(), String> {
        let store = self.model_store();
        let files = store
            .missing_files()
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let total = files.iter().map(|file| file.size).sum::<u64>().max(1);
        let mut completed = 0_u64;
        let downloader = ModelDownloader::new();
        for file in files {
            downloader
                .download(&file, &store)
                .await
                .map_err(|error| error.to_string())?;
            completed = completed.saturating_add(file.size);
            self.set_model_status(ModelStatusDto::Downloading {
                fraction: (completed as f64 / total as f64).clamp(0.0, 1.0),
            });
            self.refresh_model_menu().await;
        }
        if store.is_ready() {
            Ok(())
        } else {
            Err("Model download did not complete every required file.".to_owned())
        }
    }

    async fn finish_model_download(&self, result: Result<(), String>) {
        match result {
            Ok(()) => self.set_model_status(ModelStatusDto::Ready),
            Err(message) => self.set_model_status(ModelStatusDto::Failed { message }),
        }
        self.refresh_model_menu().await;
    }

    fn set_model_status(&self, status: ModelStatusDto) {
        *lock_recover(&self.model_status) = status;
    }

    async fn refresh_tray(&self) {
        self.tray.set_phase(&self.app, TrayPhase::Idle);
        self.refresh_language().await;
    }

    /// The whole menu in the language of the settings; the phase stays as it is.
    async fn refresh_language(&self) {
        let language = {
            let runtime = self.runtime.lock().await;
            self.language_of(&runtime.settings)
        };
        self.tray.set_language(&self.app, language);
        self.refresh_recent().await;
        self.refresh_model_menu().await;
    }

    async fn refresh_recent(&self) {
        if let Ok(entries) = self.recent_dictations().await {
            self.tray.set_recent(&entries);
        }
    }

    async fn refresh_model_menu(&self) {
        let (effective, model, language) = {
            let runtime = self.runtime.lock().await;
            (
                self.effective_mode(&runtime.settings),
                runtime.settings.local_model,
                runtime
                    .settings
                    .language
                    .unwrap_or_else(|| resolve_system_language(&system_locale())),
            )
        };
        self.tray
            .set_model(&self.model_download_status(), effective, model, language);
    }

    fn refresh_model_menu_without_wait(self: &Arc<Self>) {
        let controller = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            controller.refresh_model_menu().await;
        });
    }
}

fn history_dto(entry: HistoryEntry) -> Result<DictationEntryDto, AppError> {
    let seconds = entry
        .recorded_at
        .duration_since(UNIX_EPOCH)
        .map_err(|error| AppError::internal(error.to_string()))?
        .as_secs();
    Ok(DictationEntryDto {
        text: entry.text,
        recorded_at: i64::try_from(seconds)
            .map_err(|_| AppError::internal("history timestamp is out of range"))?,
    })
}

fn data_root() -> PathBuf {
    dirs::data_dir().unwrap_or_default().join("sezish")
}

fn lock_recover<T>(mutex: &SyncMutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn baked_cloud_credentials() -> Option<CloudCredentials> {
    let endpoint = env!("SEZISH_BAKED_CLOUD_ENDPOINT").trim();
    let key = env!("SEZISH_BAKED_CLOUD_KEY").trim();
    if endpoint.is_empty()
        || key.is_empty()
        || !(endpoint.starts_with("https://") || endpoint.starts_with("http://"))
    {
        return None;
    }
    Some(CloudCredentials {
        endpoint: endpoint.to_owned(),
        key: key.to_owned(),
    })
}

fn hotkey_mode(mode: HotkeyPreference) -> HotkeyMode {
    match mode {
        HotkeyPreference::Hold => HotkeyMode::Hold,
        HotkeyPreference::Toggle => HotkeyMode::Toggle,
    }
}

fn updater_error(step: &str, error: impl std::fmt::Display) -> AppError {
    let message = format!("Could not {step}: {error}");
    crate::obs::log(&message);
    AppError::platform(message)
}

/// The sound settings at the moment of the event: (enabled, volume percent).
fn play_if((enabled, percent): (bool, u8), event: SoundEvent) {
    if enabled {
        crate::sounds::play(event, percent);
    }
}
