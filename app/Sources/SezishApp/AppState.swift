import AppKit
import ApplicationServices
import AVFoundation
import Foundation
import Observation
import SezishAsr
import SezishCore

/// Single source of truth for the menu bar UI. MainActor-isolated by the target default.
/// Owns the model lifecycle, the push-to-talk pipeline, and the recording overlay.
@Observable
final class AppState {
    enum Status: Equatable {
        case idle
        case recordingMeeting
        case processingMeeting

        /// 1:1 translation for the detector decision; the decision itself —
        /// what wins over what — lives in `MeetingDetectorStatus.resolve`.
        var detectorAppStatus: MeetingAppStatus {
            if self == .recordingMeeting { return .recording }
            if self == .processingMeeting { return .processing }
            return .idle
        }
    }

    /// Lifecycle of the on-disk ASR model.
    enum ModelPhase: Equatable {
        case missing
        case downloading(Double) // fraction 0...1
        case ready
        case failed(String)
    }

    var status: Status = .idle
    /// Set while a meeting recording runs; drives the panel timer.
    var meetingStartDate: Date?
    // Setter is used from the AppStateHistory.swift extension (same module).
    var dictations: [DictationRecord] = []
    var cancelledDictations: [DictationRecord] = []
    @ObservationIgnored let cancelledHistory: DictationHistory?
    var useWindowVocabulary = UserDefaults.standard.bool(forKey: "useWindowVocabulary") {
        didSet { UserDefaults.standard.set(useWindowVocabulary, forKey: "useWindowVocabulary") }
    }
    var keepCancelled = UserDefaults.standard.bool(forKey: "keepCancelled") {
        didSet { UserDefaults.standard.set(keepCancelled, forKey: "keepCancelled") }
    }
    /// The dictation being recognised again, if any: one retry at a time, and the
    /// menu draws a spinner in place of its ↻.
    var retryingDictation: UUID?
    /// Meetings whose stems are parked for a retry; drives the menu row.
    var pendingMeetings: [URL] = []
    var isRetryingMeetings = false
    /// The stems folder being recognised right now: a batch retry walks the list
    /// one meeting at a time, and only that row may spin.
    var retryingMeeting: URL?
    /// The meetings folder as the History tab lists it. Filled on demand (the tab
    /// reads it when it appears) and after anything that writes a meeting.
    var meetings: [MeetingEntry] = []
    // Setter is used from the AppState+Model.swift extension (same module).
    var modelPhase: ModelPhase = .missing
    let settings: AppSettings

    /// Mirror of `settings.transcriptionMode` (AppSettings is not `@Observable`),
    /// so the popup and settings redraw when the mode changes.
    var transcriptionMode: TranscriptionMode = .cloud

    /// Mirror of `settings.effectiveTranscriptionMode`: a chosen mode whose credential
    /// is missing runs as another one, and the UI must follow what dictation really does.
    /// Kept as a mirror (not a computed read of `settings`) for the same observability reason.
    private(set) var effectiveTranscriptionMode: TranscriptionMode = .cloud

    /// Mirror of `settings.localModel` (same observability reason).
    var localModel: AsrModel = .default

    /// Models whose files are fully on disk — drives the "delete the unused one" row.
    var installedModels: Set<AsrModel> = []

    /// Mirror of `settings.autoRecordMeetings` (same observability reason).
    var autoRecordMeetings = false

    /// The detector's latest tick, as published; the decision itself is rebuilt
    /// at render time, when the app status is known. Mirrored from
    /// `MeetingDetector.onStatus`.
    var meetingDetectorFacts: MeetingDetectorFacts?

    /// One-line hint under the meeting button; nil before the first tick. The
    /// "off" case is gated by the menu (`autoRecordMeetings`).
    var detectorStatusLine: String? {
        guard let facts = meetingDetectorFacts else { return nil }
        return meetingStatusLine(
            MeetingDetectorStatus.resolve(
                appStatus: status.detectorAppStatus,
                debounce: facts.debounce,
                candidateName: facts.candidateName,
                deniedNames: facts.deniedNames,
                at: facts.at
            ),
            text: strings.meetingStatusText
        )
    }

    /// Mirror of `settings.playSounds` (same observability reason).
    var soundsEnabled = true

    /// UI language; mirrored from settings for the same observability reason.
    var language: AppLanguage = .ru
    var strings: Strings { .forLanguage(language) }

    /// Whether dictation currently depends on the local model — the popup shows the
    /// download section only then. Reads the observed mirror so views track it.
    var usesLocalTranscription: Bool { effectiveTranscriptionMode == .local }

    /// The active push-to-talk shortcut. A stored, observed property (not a computed view over
    /// `AppSettings`, which isn't `@Observable`) so the settings UI redraws when it changes.
    var currentShortcut: Shortcut = .defaultShortcut

    /// Mirror of `settings.hotkeyMode` (same observability reason): hold vs toggle.
    var hotkeyMode: HotkeyMode = .hold

    /// Permission state, mirrored into stored observed properties so the settings UI redraws
    /// live. The 1 s permission poll keeps them fresh even while the app was never focused.
    var accessibilityTrusted = false
    var microphoneAuthorized = false

    /// Set when Accessibility is granted but the event tap still refuses to install — the only
    /// known cure is a relaunch (the OS hasn't propagated the new TCC grant to this process).
    var needsRestart = false
    /// Who holds Secure Input (the hotkey is dead meanwhile): nil when nobody,
    /// "" when macOS does not say. Read by the 1 s permission poll.
    var secureInputHolder: String?

    // `internal` (not `private`) so the model extension in a sibling file can reach them;
    // the app is a single-module executable, so this stays module-private in practice.
    /// Store of the selected `localModel`; rebuilt by `setLocalModel` (sibling file).
    @ObservationIgnored var modelStore: ModelStore
    @ObservationIgnored let downloader = ModelDownloader()
    @ObservationIgnored let history: DictationHistory?
    @ObservationIgnored let notifier = Notifier()
    @ObservationIgnored var summaryGate = SummaryRunGate()
    @ObservationIgnored var coordinator: DictationCoordinator?
    /// The transcriber the coordinator uses; shared with the meeting pipeline so a
    /// local model is never loaded twice.
    @ObservationIgnored var activeTranscriber: Transcriber?
    @ObservationIgnored var downloadTask: Task<Void, Never>?

    @ObservationIgnored private let overlay = RecordingOverlay()
    @ObservationIgnored let meetingRecorder = MeetingRecorder()
    /// Live meeting transcription (local model, chunked); nil while no meeting runs.
    @ObservationIgnored var meetingTranscription: MeetingTranscriptionPipeline?
    /// The one loaded copy of the local model (~600 MB), shared by dictation and every
    /// meeting job; in cloud dictation it leaves with the last meeting job.
    @ObservationIgnored var localEngine = LocalEngineSlot<AsrModel, any Transcriber>()
    @ObservationIgnored let recordingPanel = RecordingPanel()
    @ObservationIgnored let sounds = SoundPlayer()
    @ObservationIgnored var meetingDetector: MeetingDetector?
    /// Auto-stop applies only to auto-started recordings; manual ones end manually.
    @ObservationIgnored var meetingWasAutoStarted = false
    /// The app the system stem is scoped to, decided once when the meeting starts:
    /// nil means no call app was identifiable and the tap recorded everything.
    /// Read by the mic device (A4) and the file name (A7); cleared in `finishMeeting`.
    @ObservationIgnored var meetingCallApp: MeetingCallApp?
    /// The silence and ceiling nets for the recording in flight; armed with the
    /// recording and dropped with it.
    @ObservationIgnored var meetingAutoStop: MeetingAutoStop?
    /// The 1 Hz poll that feeds them — alive only while a meeting is recorded.
    @ObservationIgnored var meetingStopPoll: Timer?
    /// Fed by the mic tap during dictation; drives the overlay's wave.
    @ObservationIgnored let levelMeter = AudioLevelMeter()
    @ObservationIgnored private var shortcutMonitor: ShortcutMonitor?
    /// Turns the monitor's raw press/release edges into start/stop per the current mode.
    @ObservationIgnored private var hotkeyInterpreter: HotkeyModeInterpreter?
    @ObservationIgnored private var permissionPoll: Timer?
    /// The settings window's section, here so the menu's «Встречи…» can open it there.
    static let version = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "dev"
    static let seenVersionKey = "releaseNotesSeenVersion"
    var settingsPane = SettingsPane.initial(version: AppState.version,
        seen: UserDefaults.standard.string(forKey: AppState.seenVersionKey))
    static let dictionaryURL = URL.applicationSupportDirectory
        .appendingPathComponent("sezish/PersonalDictionary.json")
    // Keep a damaged or unreadable file untouched until it can be recovered.
    var personalDictionary = try? PersonalDictionary(contentsOf: AppState.dictionaryURL)
    /// The first-run tour; fed by the permission poll while it is open.
    @ObservationIgnored let onboardingWindow = OnboardingWindow()

    init() {
        settings = AppSettings(defaults: .standard, bakedCloud: Self.bakedCloudCredentials())
        transcriptionMode = settings.transcriptionMode
        effectiveTranscriptionMode = settings.effectiveTranscriptionMode
        localModel = settings.localModel
        modelStore = ModelStore(model: settings.localModel)
        // Two languages on the Mac (the phone speaks five): a system set to anything
        // but Uzbek is read in Russian, exactly as before `AppLanguage` grew.
        language = settings.appLanguage ?? (AppLanguage.systemDefault() == .uz ? .uz : .ru)
        currentShortcut = settings.shortcut ?? .defaultShortcut
        hotkeyMode = settings.hotkeyMode
        accessibilityTrusted = AXIsProcessTrusted()
        microphoneAuthorized = AVCaptureDevice.authorizationStatus(for: .audio) == .authorized
        history = Self.historyDirectory.flatMap { try? DictationHistory(directory: $0) }
        cancelledHistory = Self.historyDirectory.flatMap {
            try? DictationHistory(directory: $0.appendingPathComponent("Cancelled", isDirectory: true))
        }
        dictations = history?.records ?? []
        cancelledDictations = cancelledHistory?.records ?? []

        autoRecordMeetings = settings.autoRecordMeetings
        soundsEnabled = settings.playSounds
        sounds.volume = Float(settings.soundVolume)
        levelMeter.intensity = settings.waveIntensity
        overlay.placement = settings.hudPlacement
        notifier.onSummaryRetry = { [weak self] md in self?.retrySummary(meetingMd: md) }
        // Only while this session's capture is broken: a restart banner left in
        // Notification Center by an earlier session must not kill a live recording.
        notifier.onRestart = { [weak self] in
            guard let self, self.meetingRecorder.captureBroken else { return }
            self.relaunch()
        }
        notifier.prepare()
        salvageOrphanedMeetingsAtLaunch()
        // Stems parked by an earlier session; the salvage task refreshes this
        // again when it finishes, in case it parked more.
        pendingMeetings = MeetingSalvage.discoverStems(in: MeetingRecorder.meetingsDirectory)
        installMeetingDetector()
        // modelPhase tracks only the LOCAL model; cloud readiness is coordinator != nil.
        if modelStore.isComplete {
            modelPhase = .ready
        }
        refreshInstalledModels()
        rebuildCoordinator()
        hotkeyInterpreter = HotkeyModeInterpreter(
            mode: hotkeyMode,
            isRecording: { [weak self] in self?.coordinator?.state == .recording }
        )
        installShortcutMonitor()
        startPermissionPoll()
        nameSummarizedMeetings()
    }

    func setWaveIntensity(_ intensity: WaveIntensity) {
        levelMeter.intensity = intensity
        settings.waveIntensity = intensity
    }

    func setHUDPlacement(_ placement: HUDPlacement) {
        overlay.placement = placement
        settings.hudPlacement = placement
    }

    func setSoundsEnabled(_ enabled: Bool) {
        soundsEnabled = enabled
        settings.playSounds = enabled
    }

    /// Stores the volume and plays the start sound at it, so the slider is heard.
    func setSoundVolume(_ volume: Double) {
        settings.soundVolume = volume
        sounds.volume = Float(settings.soundVolume)
        if soundsEnabled { sounds.play(.start) }
    }

    /// "Клавишу блокирует Терминал" for the menu and General.
    var secureInputLine: String? {
        guard let holder = secureInputHolder else { return nil }
        return holder.isEmpty ? strings.secureInputUnknown : String(format: strings.secureInputBy, holder)
    }

    func playSound(_ event: SoundEvent) {
        if soundsEnabled { sounds.play(event) }
    }

    /// Persists the language choice; views re-render off the observed mirror.
    func setLanguage(_ new: AppLanguage) {
        guard new != language else { return }
        language = new
        settings.appLanguage = new
    }

    /// Persists the mode choice and swaps the dictation pipeline.
    func setTranscriptionMode(_ mode: TranscriptionMode) {
        guard mode != transcriptionMode else { return }
        settings.transcriptionMode = mode
        refreshModeMirrors()
        rebuildCoordinator()
    }

    /// Both mirrors come from the same read: the chosen mode and the one it degrades to
    /// must never describe two different moments.
    func refreshModeMirrors() {
        transcriptionMode = settings.transcriptionMode
        effectiveTranscriptionMode = settings.effectiveTranscriptionMode
    }

    /// Cloud credentials baked into Info.plist by `make bundle` (absent in plain
    /// `swift build`, where the defaults override is the only way in).
    private static func bakedCloudCredentials() -> CloudCredentials? {
        guard let info = Bundle.main.infoDictionary,
              let raw = info["SezishCloudEndpoint"] as? String,
              let endpoint = URL(string: raw),
              let apiKey = info["SezishCloudKey"] as? String, !apiKey.isEmpty
        else { return nil }
        return CloudCredentials(endpoint: endpoint, apiKey: apiKey)
    }

    // MARK: - Gemini

    /// The user's own Google key. Written on every keystroke of the settings field, so the
    /// rebuild deliberately skips the warmup: a socket per typed character would hit Google
    /// with dozens of half-keys. The first take opens the session itself (`begin()`).
    func setGeminiApiKey(_ key: String) {
        settings.geminiApiKey = key
        refreshModeMirrors()
        rebuildCoordinator(warmup: false)
    }

    func setOpenAIApiKey(_ key: String) {
        settings.openaiApiKey = key
        refreshModeMirrors()
        rebuildCoordinator(warmup: false)
    }

    func setOpenAIModel(_ model: OpenAIModel) {
        settings.openaiModel = model
        rebuildCoordinator(warmup: false)
    }

    func setGeminiSmartMode(_ on: Bool) {
        settings.geminiSmartMode = on
        rebuildCoordinator()
    }

    // MARK: - Meeting recording

    var isRecordingMeeting: Bool { status == .recordingMeeting }

    func toggleMeetingRecording() {
        switch status {
        case .recordingMeeting: stopMeetingRecording(reason: .manual)
        case .idle: startMeetingRecording(source: .manual)
        case .processingMeeting: break
        }
    }

    // MARK: - Hotkey

    /// Persists the new push-to-talk shortcut and live-swaps it on the running tap. The tap's
    /// event mask is identical for every shortcut, so `updateShortcut` re-targets it in place
    /// rather than tearing down a working tap (matches the ported VoiceInk model).
    func setShortcut(_ new: Shortcut) {
        guard new != currentShortcut else { return }
        currentShortcut = new
        settings.shortcut = new
        shortcutMonitor?.updateShortcut(new)
    }

    /// Persists the hold/toggle choice. A latched toggle take is ended cleanly first, so the
    /// user is never stranded with a recording that the new mode's gestures can't stop.
    func setHotkeyMode(_ mode: HotkeyMode) {
        guard mode != hotkeyMode else { return }
        if coordinator?.state == .recording { stopDictation() }
        hotkeyMode = mode
        settings.hotkeyMode = mode
        hotkeyInterpreter?.mode = mode
        hotkeyInterpreter?.reset()
    }

    /// Registers the app in the Accessibility list (prompt) and opens the pane.
    func openAccessibilitySettings() {
        let options = ["AXTrustedCheckOptionPrompt": true] as CFDictionary
        _ = AXIsProcessTrustedWithOptions(options)
        if let url = URL(string:
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility") {
            NSWorkspace.shared.open(url)
        }
    }

    /// Prompts for Microphone access, or opens the privacy pane if already denied
    /// (`requestAccess` only shows a prompt while status is `.notDetermined`).
    func requestMicrophone() {
        switch AVCaptureDevice.authorizationStatus(for: .audio) {
        case .notDetermined:
            AVCaptureDevice.requestAccess(for: .audio) { [weak self] granted in
                Task { @MainActor in self?.microphoneAuthorized = granted }
            }
        default:
            if let url = URL(string:
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone") {
                NSWorkspace.shared.open(url)
            }
        }
    }

    /// Relaunches the app: spawns a fresh instance via `open -n`, then quits this one. Used to
    /// recover when the event tap won't install despite an Accessibility grant, and from the
    /// banner after a meeting capture had to be abandoned (CoreAudio broken in this process).
    func relaunch() {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/open")
        process.arguments = ["-n", Bundle.main.bundlePath]
        try? process.run()
        NSApp.terminate(nil)
    }

    /// (Re)installs the event tap for `currentShortcut`. No-op without Accessibility; when
    /// trusted but the tap still won't create, flags `needsRestart` so the UI can offer a
    /// relaunch. Idempotent: any existing tap is torn down first.
    private func installShortcutMonitor() {
        shortcutMonitor?.stopMonitoring()
        shortcutMonitor = nil
        guard AXIsProcessTrusted() else { return }
        let monitor = ShortcutMonitor(shortcut: currentShortcut)
        monitor.onPressed = { [weak self] in self?.handleHotkeyPressed() }
        monitor.onReleased = { [weak self] in self?.handleHotkeyReleased() }
        monitor.onEscapeCancel = { [weak self] in self?.cancelDictation() }
        do {
            try monitor.startMonitoring()
            shortcutMonitor = monitor
            needsRestart = false
        } catch {
            shortcutMonitor = nil
            needsRestart = true
        }
    }

    /// Polls permission state every second (two cheap status calls) so the observed flags stay
    /// live even when unfocused. On the false→true Accessibility edge it re-creates the tap at
    /// once (the Handy pattern), so the hotkey works the instant the grant lands — no restart.
    private func startPermissionPoll() {
        permissionPoll = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.pollPermissions() }
        }
    }

    private func pollPermissions() {
        let trusted = AXIsProcessTrusted()
        if trusted != accessibilityTrusted {
            accessibilityTrusted = trusted
            if trusted { installShortcutMonitor() } // grant just landed → bring the tap up now
        } else if trusted, shortcutMonitor == nil, !needsRestart {
            installShortcutMonitor() // trusted, tap missing, not yet given up → retry once
        }

        let micAuthorized = AVCaptureDevice.authorizationStatus(for: .audio) == .authorized
        if micAuthorized != microphoneAuthorized { microphoneAuthorized = micAuthorized }
        let holder = SecureInputProbe.holder()
        if holder != secureInputHolder { secureInputHolder = holder }
        onboardingWindow.controller?.tick()
    }

    // MARK: - Onboarding

    /// Opens the tour at launch when dictation could not work yet (or right after
    /// a relaunch the tour started). True when it opened, so Settings stays shut.
    func presentOnboardingAtLaunch() -> Bool {
        guard OnboardingController.neededAtLaunch(self) else { return false }
        onboardingWindow.show(appState: self)
        return true
    }

    /// "Run setup again" from Settings, or bringing an open tour forward.
    func showOnboarding() {
        onboardingWindow.show(appState: self)
    }

    // MARK: - Dictation pipeline

    private func handleHotkeyPressed() {
        switch hotkeyInterpreter?.keyPressed() {
        case .start: startDictation()
        case .stop: stopDictation()
        default: break
        }
    }

    private func handleHotkeyReleased() {
        switch hotkeyInterpreter?.keyReleased() {
        case .start: startDictation()
        case .stop: stopDictation()
        default: break
        }
    }

    private func startDictation() {
        // Only reachable in local mode without a downloaded model: cloud mode builds
        // its coordinator unconditionally when credentials exist.
        guard let coordinator else {
            showNotice(.modelMissing)
            return
        }
        coordinator.begin(vocabulary: useWindowVocabulary ? WindowReader.capture() : nil)
        if coordinator.state == .recording {
            shortcutMonitor?.isEscapeArmed = true
            overlay.show(meter: levelMeter)
            playSound(.start)
        } else {
            showNotice(.micFailed)
        }
    }

    /// A take that went wrong: the error sound and a pill on the HUD. The fixable
    /// ones open Settings on click; General shows the permissions on top.
    private func showNotice(_ notice: HUDNotice) {
        playSound(.error)
        let text = switch notice {
        case .pasteManually: strings.hudPasteManually
        case .noText: strings.hudNoText
        case .micFailed: strings.hudMicFailed
        case .modelMissing: strings.hudModelMissing
        }
        overlay.showNotice(text, duration: notice.duration, meter: levelMeter,
                           onClick: notice.opensSettings ? { [weak self] in
                               self?.settingsPane = .general
                               NotificationCenter.default.post(name: .sezishShowSettings, object: nil)
                           } : nil)
    }

    private func stopDictation() {
        shortcutMonitor?.isEscapeArmed = false
        levelMeter.reset()
        guard let coordinator, coordinator.state == .recording else {
            overlay.hide()
            return
        }
        // The HUD stays up as a spinner until the transcript lands (or fails).
        overlay.beginTranscribing()
        playSound(.stop)
        Task {
            let outcome = await coordinator.end()
            self.refreshDictations()
            if let notice = HUDNotice.after(outcome) {
                self.showNotice(notice) // plays the error sound itself
            } else {
                self.overlay.hide()
                if let ending = SoundEvent.after(outcome) { self.playSound(ending) }
            }
        }
    }

    /// Esc during recording. Fires synchronously inside the tap callback, so it only does the
    /// cheap parts here. Clear the press before its release can queue an ordinary paste.
    private func cancelDictation() {
        shortcutMonitor?.isEscapeArmed = false
        overlay.hide()
        levelMeter.reset()
        guard let coordinator, coordinator.state == .recording else { return }
        hotkeyInterpreter?.reset()
        playSound(.cancel)
        let destination = keepCancelled ? cancelledHistory : nil
        Task {
            // Share the resident local model, including in cloud dictation mode.
            // No installed model means discard as before, never upload on Escape.
            let local = destination == nil ? nil : pinMeetingEngine()
            defer { if local != nil { unpinMeetingEngine() } }
            await coordinator.cancel(recoverInto: destination, using: local)
            cancelledDictations = destination?.records ?? cancelledDictations
        }
    }

    // Model download + activation lives in AppState+Model.swift.
    static var historyDirectory: URL? {
        FileManager.default
            .urls(for: .applicationSupportDirectory, in: .userDomainMask).first?
            .appendingPathComponent("sezish/DictationHistory", isDirectory: true)
    }
}
