use crate::assets::Assets;
use crate::updater::{self, Manifest, UpdateEvent, UpdateState};
use ahash::AHashMap;
use serde::Serialize;
use serde_json::{Map, Value};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Instant;
use baleen_core::i18n;
use baleen_core::{
    compact, detect_external_storages, epoch, evidence_for, home, Activity, Advice, AppRequest,
    CapacityHistory, DetectedStorage, DirectoryContents, ExternalStorageKind, Failure,
    FileIdentity, Limit, LiveSample, LocalStore, OffloadOutcome, PressureEvidence, Review, Rule,
    RuleEvaluator, RuntimeIndex, SamplePoint, ScanProgress, ScanResult, Settings, SimulatorDevice,
    StorageItem, SystemProbe, Usage,
};
use baleen_platform::CancelToken;
use tao::event_loop::EventLoopProxy;
use tao::window::Window;
use wry::WebView;

pub enum UserEvent {
    Loaded(Box<Loaded>),
    LoadFailed(String),
    Sample(Box<LiveSample>),
    ScanProgress(ScanProgress),
    ScanFinished {
        result: Box<ScanResult>,
        capacity: CapacityHistory,
        version: Option<FileIdentity>,
    },
    ScanFailed {
        cancelled: bool,
        message: String,
    },
    ReviewReady {
        ticket: String,
        stamp: Option<i64>,
        items: Vec<StorageItem>,
        result: Review,
    },
    AppendHistory {
        event: Activity,
        reply: Sender<Result<(), Failure>>,
    },
    TrashDone {
        moved: Vec<String>,
        failures: Vec<String>,
        history_available: bool,
    },
    TrashFailed(String),
    OffloadDone {
        destination_name: String,
        destination_kind: ExternalStorageKind,
        outcome: OffloadOutcome,
    },
    AutoTrashDone {
        rule_title: String,
        moved_ids: Vec<String>,
        moved_bytes: u64,
        failed: usize,
        history_error: bool,
        error: Option<String>,
    },
    AutoDeleteDone {
        rule_title: String,
        deleted_ids: Vec<String>,
        deleted_bytes: u64,
        failed: usize,
        history_error: bool,
        error: Option<String>,
    },
    CommandDone {
        rule_title: String,
        result: Result<String, String>,
    },
    PurgeDone {
        id: String,
        result: Result<Activity, String>,
    },
    RestoreDone {
        id: String,
        result: Result<Activity, String>,
    },
    SimulatorsLoaded(Vec<SimulatorDevice>),
    SimulatorActionDone {
        action: String,
        name: String,
        result: Result<Activity, String>,
    },
    InspectDone {
        token: String,
        result: Result<DirectoryContents, String>,
    },
    GuardHistory(Vec<SamplePoint>),
    CacheReloaded {
        version: FileIdentity,
        saved: Option<ScanResult>,
        capacity: CapacityHistory,
    },
    CacheFailed {
        version: FileIdentity,
        message: String,
    },
    QuitCheck {
        pid: i32,
        start: u64,
        owner: String,
    },
    Menu(String),
    Ipc(String),
    SelfTestResult(String),
    Update(UpdateEvent),
}

pub struct Loaded {
    pub settings: Settings,
    pub scan_version: Option<FileIdentity>,
    pub saved: Option<ScanResult>,
    pub rules: Vec<Rule>,
    pub records: Vec<Activity>,
    pub limited: Vec<Limit>,
    pub series: Vec<SamplePoint>,
    pub recorded: Usage,
    pub capacity: CapacityHistory,
    pub history: Vec<SamplePoint>,
}

#[derive(Serialize)]
struct Packet<'a, T: Serialize> {
    #[serde(rename = "type")]
    kind: &'a str,
    payload: T,
}

#[derive(Serialize, Clone)]
pub(crate) struct ResultMessage {
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
}

impl ResultMessage {
    pub(crate) fn new(message: impl Into<String>, page: Option<&str>) -> Self {
        Self {
            message: message.into(),
            page: page.map(str::to_string),
        }
    }
}

#[derive(Serialize)]
struct UsageData {
    last: AHashMap<String, i64>,
    counts: AHashMap<String, i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StatePayload {
    home: String,
    chip: String,
    computer: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    computer_icon: Option<String>,
    app_version: String,
    update: UpdateState,
    store_path: String,
    guard_available: bool,
    locale: String,
    settings: Settings,
    rules: Vec<Rule>,
    events: Vec<Activity>,
    limits: Vec<Limit>,
    plans: AHashMap<String, Vec<Advice>>,
    evidence: PressureEvidence,
    usage: UsageData,
    #[serde(skip_serializing_if = "Option::is_none")]
    scan: Option<ScanResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    live: Option<LiveSample>,
    #[serde(skip_serializing_if = "Option::is_none")]
    samples: Option<Vec<SamplePoint>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    guard_points: Option<Vec<SamplePoint>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    icons: Option<AHashMap<String, String>>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    simulators: Vec<SimulatorDevice>,
    detected_storages: Vec<DetectedStorage>,
}

pub struct App {
    pub store: LocalStore,
    pub include_default_roots: bool,
    pub testing: bool,
    pub offscreen: bool,
    pub failed_to_load: bool,
    pub settings: Settings,
    pub rules: Vec<Rule>,
    pub evaluator: RuleEvaluator,
    pub limits: Vec<Limit>,
    pub events: Vec<Activity>,
    pub scan: Option<ScanResult>,
    pub scan_version: Option<FileIdentity>,
    pub last_scan_at: Option<i64>,
    pub runtime_index: RuntimeIndex,
    pub scanner: Option<CancelToken>,
    pub pending_scan: bool,
    pub last_progress: Option<ScanProgress>,
    pub live: Option<LiveSample>,
    pub usage: Usage,
    pub capacity: CapacityHistory,
    pub points: Vec<SamplePoint>,
    pub guard_points: Vec<SamplePoint>,
    pub evidence: PressureEvidence,
    pub advice: Vec<Advice>,
    pub icon_data: AHashMap<String, String>,
    pub simulators: Vec<SimulatorDevice>,
    pub reviewed: Vec<StorageItem>,
    pub reviewing: bool,
    pub acting: bool,
    pub request: Option<AppRequest>,
    pub contents_id: Option<String>,
    pub inspect_cancel: Option<Arc<AtomicBool>>,
    pub pending_error: Option<String>,
    pub ready: bool,
    pub loaded: bool,
    pub last_visible: bool,
    pub last_day: i64,
    pub last_guard: i64,
    pub last_measure: i64,
    pub last_refresh: i64,
    pub last_scan_request: i64,
    pub last_cache_check: i64,
    pub last_usage_save: i64,
    pub usage_dirty: bool,
    pub pending_ui_release: bool,
    pub pending_navigation: Option<String>,
    pub reading: bool,
    pub checking_cache: bool,
    pub review_ticket: Option<String>,
    pub clock_started: bool,
    pub shutting_down: bool,
    pub exit_code: Option<i32>,
    pub window: Option<Window>,
    pub webview: Option<WebView>,
    pub gui_lock: Option<std::fs::File>,
    #[cfg(not(unix))]
    pub gui_lock_platform: Option<baleen_platform::ExclusiveLock>,
    pub assets: Option<Assets>,
    pub tray: Option<tray_icon::TrayIcon>,
    pub app_menu: Option<muda::Menu>,
    pub proxy: EventLoopProxy<UserEvent>,
    pub probe_tx: Sender<RuntimeIndex>,
    pub last_foreground_pid: Option<i32>,
    pub self_test_started: Instant,
    pub self_test_live_at: Option<Instant>,
    pub self_test_checking: bool,
    pub self_test_attempted_at: Option<Instant>,
    pub dev_mode: bool,
    pub assets_fingerprint: Option<u64>,
    pub app_version: String,
    pub app_build: u64,
    pub update: UpdateState,
    pub update_manifest: Option<Manifest>,
    pub update_busy: bool,
    pub update_startup_checked: bool,
}

impl App {
    pub fn new(
        proxy: EventLoopProxy<UserEvent>,
        testing: bool,
        offscreen: bool,
        request: Option<AppRequest>,
    ) -> Self {
        let store = LocalStore::default();
        let state_dir = std::path::Path::new(&store.root).join("state");
        crate::agent::ensure_state_dir(&state_dir);
        let gui_lock = if testing {
            None
        } else {
            crate::agent::acquire_lock_file(&state_dir.join("gui.lock"))
        };
        #[cfg(not(unix))]
        let gui_lock_platform = if testing {
            None
        } else {
            baleen_platform::exclusive_lock(&state_dir.join("gui.lock").to_string_lossy()).ok()
        };
        let (probe_tx, probe_rx) = std::sync::mpsc::channel::<RuntimeIndex>();
        let probe_proxy = proxy.clone();
        std::thread::spawn(move || {
            let mut probe = SystemProbe::new();
            while let Ok(index) = probe_rx.recv() {
                let sample = probe.read(&index);
                if probe_proxy
                    .send_event(UserEvent::Sample(Box::new(sample)))
                    .is_err()
                {
                    break;
                }
            }
        });
        let dev_mode = !testing && std::env::var("BALEEN_DEV").ok().as_deref() == Some("1");
        let (app_version, app_build) = updater::current_version();
        let update = if updater::feed_url().is_some() {
            UpdateState::idle()
        } else {
            UpdateState::unconfigured()
        };
        Self {
            store,
            include_default_roots: true,
            testing,
            offscreen,
            failed_to_load: false,
            settings: Settings::default(),
            rules: Vec::new(),
            evaluator: RuleEvaluator::new(),
            limits: Vec::new(),
            events: Vec::new(),
            scan: None,
            scan_version: None,
            last_scan_at: None,
            runtime_index: RuntimeIndex::new(None),
            scanner: None,
            pending_scan: false,
            last_progress: None,
            live: None,
            usage: Usage::default(),
            capacity: CapacityHistory::default(),
            points: Vec::new(),
            guard_points: Vec::new(),
            evidence: PressureEvidence {
                free_disk: None,
                swap: None,
                normal: 0,
                warning: 0,
                critical: 0,
                groups: Vec::new(),
                source: "Baleen".to_string(),
            },
            advice: Vec::new(),
            icon_data: AHashMap::new(),
            simulators: Vec::new(),
            reviewed: Vec::new(),
            reviewing: false,
            acting: false,
            request,
            contents_id: None,
            inspect_cancel: None,
            pending_error: None,
            ready: false,
            loaded: false,
            last_visible: true,
            last_day: 0,
            last_guard: 0,
            last_measure: 0,
            last_refresh: 0,
            last_scan_request: 0,
            last_cache_check: 0,
            last_usage_save: 0,
            usage_dirty: false,
            pending_ui_release: false,
            pending_navigation: None,
            reading: false,
            checking_cache: false,
            review_ticket: None,
            clock_started: false,
            shutting_down: false,
            exit_code: None,
            window: None,
            webview: None,
            gui_lock,
            #[cfg(not(unix))]
            gui_lock_platform,
            assets: None,
            tray: None,
            app_menu: None,
            proxy,
            probe_tx,
            last_foreground_pid: None,
            self_test_started: Instant::now(),
            self_test_live_at: None,
            self_test_checking: false,
            self_test_attempted_at: None,
            dev_mode,
            assets_fingerprint: None,
            app_version,
            app_build,
            update,
            update_manifest: None,
            update_busy: false,
            update_startup_checked: false,
        }
    }

    pub fn setup(&mut self, event_loop: &tao::event_loop::EventLoop<UserEvent>) {
        if let Ok(Some(saved)) = self.store.read::<Settings>("settings") {
            i18n::set_locale(i18n::resolve_locale(&saved.language));
        }
        self.build_window(event_loop);
        if self.exit_code.is_some() {
            return;
        }
        self.configure_menu();
        self.start_load();
    }

    fn build_window(&mut self, event_loop: &tao::event_loop::EventLoop<UserEvent>) {
        let desired_width = 1340.0_f64;
        let desired_height = 880.0_f64;
        let (width, height) = if self.testing {
            (desired_width, desired_height)
        } else {
            let mut width = desired_width;
            let mut height = desired_height;
            if let Some(monitor) = event_loop.primary_monitor() {
                let scale = monitor.scale_factor();
                let size = monitor.size();
                let screen_width = size.width as f64 / scale;
                let screen_height = size.height as f64 / scale;
                width = width.min(screen_width - 48.0);
                height = height.min(screen_height - 52.0);
            }
            (width.max(960.0), height.max(650.0))
        };
        let mut builder = tao::window::WindowBuilder::new()
            .with_title("Baleen")
            .with_inner_size(tao::dpi::LogicalSize::new(width, height))
            .with_min_inner_size(tao::dpi::LogicalSize::new(960.0, 650.0))
            .with_resizable(true)
            .with_visible(true);
        if self.testing || self.offscreen {
            builder = builder.with_position(tao::dpi::PhysicalPosition::new(-6000, -6000));
        } else if let Some(monitor) = event_loop.primary_monitor() {
            let scale = monitor.scale_factor();
            let size = monitor.size();
            let position = monitor.position();
            let x = position.x + (size.width as f64 - width * scale) as i32 / 2;
            let y = position.y + (size.height as f64 - height * scale) as i32 / 2;
            builder = builder.with_position(tao::dpi::PhysicalPosition::new(
                x.max(position.x),
                y.max(position.y),
            ));
        }
        #[cfg(target_os = "macos")]
        {
            use tao::platform::macos::WindowBuilderExtMacOS;
            builder = builder
                .with_titlebar_transparent(true)
                .with_title_hidden(true)
                .with_fullsize_content_view(true)
                .with_automatic_window_tabbing(false);
        }
        let window = match builder.build(event_loop) {
            Ok(window) => window,
            Err(_) => {
                self.fatal_view(i18n::pick(
                    "Could not load the interface.",
                    "无法加载界面。",
                    "画面を読み込めませんでした。",
                ));
                return;
            }
        };
        let assets = match Assets::resolve() {
            Ok(assets) => assets,
            Err(message) => {
                self.fatal_view(&message);
                return;
            }
        };
        self.assets = Some(assets);
        self.window = Some(window);
        self.attach_webview();
        if self.exit_code.is_some() {
            return;
        }
        if self.testing || self.offscreen {
            if let Some(window) = &self.window {
                window.set_inner_size(tao::dpi::LogicalSize::new(desired_width, desired_height));
                let _ = window.set_outer_position(tao::dpi::PhysicalPosition::new(-6000, -6000));
            }
        }
    }

    fn attach_webview(&mut self) {
        if self.window.is_none() {
            return;
        }
        if self.assets.is_none() {
            match Assets::resolve() {
                Ok(assets) => self.assets = Some(assets),
                Err(message) => {
                    self.fatal_view(&message);
                    return;
                }
            }
        }
        let Some(assets) = self.assets.clone() else {
            return;
        };
        let asset_handler = assets;
        let ipc_proxy = self.proxy.clone();
        let webview_builder = wry::WebViewBuilder::new()
            .with_custom_protocol("baleen".to_string(), move |_id, request| {
                asset_handler.response(&request)
            })
            .with_url("baleen://localhost/index.html")
            .with_incognito(true)
            .with_navigation_handler(|url| is_local_url(&url))
            .with_ipc_handler(move |request: wry::http::Request<String>| {
                let uri = request.uri().to_string();
                if is_local_url(&uri) {
                    let _ = ipc_proxy.send_event(UserEvent::Ipc(request.body().clone()));
                }
            });
        #[cfg(debug_assertions)]
        let webview_builder = webview_builder.with_devtools(true);
        #[cfg(target_os = "windows")]
        let webview_builder = {
            use wry::WebViewBuilderExtWindows;
            webview_builder
                .with_https_scheme(true)
                .with_browser_accelerator_keys(false)
        };
        let built = {
            let Some(window) = self.window.as_ref() else {
                return;
            };
            webview_builder.build(window)
        };
        match built {
            Ok(webview) => {
                self.webview = Some(webview);
                self.ready = false;
            }
            Err(_) => {
                self.fatal_view(i18n::pick(
                    "Could not load the interface.",
                    "无法加载界面。",
                    "画面を読み込めませんでした。",
                ));
            }
        }
    }

    fn start_load(&self) {
        let store = LocalStore::new(self.store.root.clone());
        let proxy = self.proxy.clone();
        let testing = self.testing;
        std::thread::spawn(move || match load_state(&store, testing) {
            Ok(loaded) => {
                let _ = proxy.send_event(UserEvent::Loaded(Box::new(loaded)));
            }
            Err(error) => {
                let _ = proxy.send_event(UserEvent::LoadFailed(error.message));
            }
        });
    }

    pub(crate) fn fatal_view(&mut self, message: &str) {
        self.store.log("Cannot load interface", "error", Map::new());
        if !self.testing {
            let _ = rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("Baleen")
                .set_description(message)
                .set_buttons(rfd::MessageButtons::Ok)
                .show();
        }
        eprintln!("{message}");
        self.exit_code = Some(2);
    }

    pub(crate) fn visible(&self) -> bool {
        if self.testing || self.offscreen {
            return true;
        }
        self.window
            .as_ref()
            .map(|window| window.is_visible() && !window.is_minimized())
            .unwrap_or(false)
    }

    pub(crate) fn emit<T: Serialize>(&mut self, kind: &str, value: T) {
        if !self.ready || !self.loaded || !self.visible() || self.webview.is_none() {
            return;
        }
        let packet = Packet {
            kind,
            payload: value,
        };
        let Ok(mut body) = serde_json::to_string(&packet) else {
            self.store
                .log("Encoding failed", "error", event_values(kind));
            return;
        };
        body = body
            .replace('\u{2028}', "\\u2028")
            .replace('\u{2029}', "\\u2029");
        let script = format!("window.baleenEvent({body});");
        let Some(webview) = &self.webview else {
            return;
        };
        if let Err(error) = webview.evaluate_script(&script) {
            self.store
                .log("UI message failed", "error", event_values(kind));
            if self.testing {
                println!("Failed UI event {kind} {error}");
                self.exit_code = Some(3);
            }
        }
    }

    pub(crate) fn fail(&mut self, message: &str) {
        self.store.log("Request failed", "error", Map::new());
        if self.ready && self.loaded && self.visible() {
            self.emit("failure", message.to_string());
        } else {
            self.pending_error = Some(message.to_string());
        }
    }

    pub(crate) fn refresh(&mut self, all: bool, history: bool, icons: bool) {
        if !self.visible() || !self.ready || self.webview.is_none() {
            return;
        }
        let now = epoch();
        self.evidence = evidence_for(&self.points, &self.guard_points, now);
        let items: &[StorageItem] = self
            .scan
            .as_ref()
            .map(|scan| scan.items.as_slice())
            .unwrap_or(&[]);
        let advice = Advice::make_with_volumes(
            items,
            self.live.as_ref(),
            &self.usage,
            &self.settings,
            &self.evidence,
            &self.events,
            now,
            &self.capacity,
            &self.points,
            self.scan.as_ref().and_then(|scan| scan.previous),
            self.scan
                .as_ref()
                .map(|scan| scan.volumes.as_slice())
                .unwrap_or(&[]),
        );
        self.advice = advice;
        let info = baleen_platform::computer_info();
        let computer = if info.model.is_empty() {
            i18n::pick("This Mac", "这台 Mac", "この Mac").to_string()
        } else {
            info.model.clone()
        };
        let mut data = StatePayload {
            home: home(),
            chip: info.chip,
            computer,
            computer_icon: None,
            app_version: self.app_version.clone(),
            update: self.update.clone(),
            store_path: compact(&self.store.state()),
            guard_available: SamplePoint::guard_directory().is_some(),
            locale: i18n::locale().code().to_string(),
            settings: self.settings.clone(),
            rules: self.rules.clone(),
            events: self.events.clone(),
            limits: self.limits.clone(),
            plans: Advice::grouped(&self.advice),
            evidence: self.evidence.clone(),
            usage: UsageData {
                last: self.usage.last.clone(),
                counts: self.usage.counts(),
            },
            scan: if all { self.scan.clone() } else { None },
            live: if all { self.live.clone() } else { None },
            samples: if all { Some(self.points.clone()) } else { None },
            guard_points: if all {
                Some(self.guard_points.clone())
            } else {
                None
            },
            icons: if all {
                Some(self.icon_data.clone())
            } else {
                None
            },
            simulators: self.simulators.clone(),
            detected_storages: detect_external_storages(),
        };
        if history {
            data.samples = Some(self.points.clone());
            data.guard_points = Some(self.guard_points.clone());
        }
        if icons {
            data.icons = Some(self.icon_data.clone());
        }
        self.emit(if all { "init" } else { "refresh" }, data);
        self.last_refresh = now;
    }

    pub(crate) fn begin(&mut self) {
        if !(self.ready && self.loaded) {
            return;
        }
        if self.visible() {
            self.load_icons();
        }
        if !self.testing {
            self.load_simulators();
        }
        self.refresh(true, false, false);
        if let Some(error) = self.pending_error.take() {
            self.emit("failure", error);
        }
        if let Some(progress) = self.last_progress.clone() {
            self.emit("progress", progress);
        }
        if let Some(page) = self.pending_navigation.take() {
            self.emit("navigate", page);
        }
        if self.clock_started {
            if self.request.is_some() {
                self.show_request();
            }
            return;
        }
        self.sample();
        if !self.testing {
            self.ensure_agent_running();
            self.configure_status();
            let stale_index = self.scan.as_ref().and_then(|scan| scan.index_version)
                != Some(ScanResult::CURRENT_INDEX_VERSION);
            if !self.failed_to_load && stale_index {
                self.start_scan();
            }
        }
        self.clock_started = true;
        if self.request.is_some() {
            self.show_request();
        }
    }

    pub(crate) fn handle_loaded(&mut self, loaded: Loaded) {
        self.settings = loaded.settings;
        i18n::set_locale(i18n::resolve_locale(&self.settings.language));
        self.refresh_language_controls();
        self.relocalize_update();
        self.last_scan_at = loaded.saved.as_ref().map(|scan| scan.at);
        self.scan = loaded.saved;
        self.scan_version = loaded.scan_version;
        self.runtime_index = RuntimeIndex::new(self.scan.as_ref());
        self.capacity = loaded.capacity;
        let mut rules = Vec::new();
        for rule in loaded.rules {
            if rule.valid() {
                rules.push(rule);
            }
        }
        self.rules = rules;
        self.usage = loaded.recorded;
        self.events = loaded.records;
        self.limits = loaded.limited;
        let cutoff = epoch() - 86400;
        self.points = loaded
            .series
            .into_iter()
            .filter(|point| point.at > cutoff)
            .collect();
        self.guard_points = loaded.history;
        self.last_guard = epoch();
        if !self.testing {
            self.recover_limits();
        }
        self.loaded = true;
        self.begin();
    }

    pub(crate) fn handle_load_failed(&mut self, message: String) {
        self.failed_to_load = true;
        self.loaded = true;
        self.fail(&message);
        self.begin();
    }

    pub(crate) fn show(&mut self) {
        if self.window.is_none() || self.testing {
            return;
        }
        let appeared = !self.visible();
        self.pending_ui_release = false;
        if let Some(window) = &self.window {
            window.set_visible(true);
            window.set_minimized(false);
            window.set_focus();
        }
        if self.webview.is_none() {
            self.attach_webview();
        }
        if self.scan.is_none()
            && !self.checking_cache
            && self.scanner.is_none()
            && !self.testing
            && !self.failed_to_load
        {
            if let Some(version) = self.store.scan_version() {
                self.reload_cache(version);
            }
        }
        if appeared && self.settings.guard_history && self.guard_points.is_empty() {
            self.request_guard_history();
        }
        if self.ready && self.loaded {
            self.last_visible = true;
            if !self.testing {
                self.load_simulators();
            }
            self.refresh(true, false, false);
            if let Some(error) = self.pending_error.take() {
                self.emit("failure", error);
            }
        }
    }

    pub(crate) fn close_window(&mut self) {
        if self.testing {
            return;
        }
        #[cfg(target_os = "macos")]
        {
            if let Some(window) = &self.window {
                window.set_visible(false);
            }
            self.last_visible = false;
            if !self.testing && self.agent_running() {
                if !self.acting && !self.reviewing && self.scanner.is_none() {
                    self.request_quit();
                } else {
                    self.pending_ui_release = true;
                }
            } else if self.acting || self.reviewing || self.scanner.is_some() {
                self.pending_ui_release = true;
            } else {
                self.release_ui_memory();
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.request_quit();
        }
    }

    pub(crate) fn needs_scan_in_background(&self) -> bool {
        rules_need_scan_in_background(&self.rules)
    }

    pub(crate) fn navigate(&mut self, page: &str) {
        if self.ready && self.loaded && self.visible() && self.webview.is_some() {
            self.emit("navigate", page.to_string());
        } else {
            self.pending_navigation = Some(page.to_string());
        }
    }

    pub(crate) fn release_ui_memory(&mut self) {
        if !ui_release_safe(
            self.testing,
            self.visible(),
            self.acting,
            self.reviewing,
            self.scanner.is_some(),
        ) {
            return;
        }
        self.pending_ui_release = false;
        self.webview = None;
        self.ready = false;
        self.icon_data.clear();
        self.icon_data.shrink_to_fit();
        self.guard_points.clear();
        self.guard_points.shrink_to_fit();
        self.reviewed.clear();
        self.reviewed.shrink_to_fit();
        self.simulators.clear();
        self.simulators.shrink_to_fit();
        if !self.needs_scan_in_background() {
            self.scan = None;
            self.scan_version = None;
            self.runtime_index = RuntimeIndex::new(None);
        }
    }

    pub(crate) fn request_guard_history(&mut self) {
        self.last_guard = epoch();
        let proxy = self.proxy.clone();
        let now = epoch();
        std::thread::spawn(move || {
            let historic = SamplePoint::guard_history(None, now);
            let _ = proxy.send_event(UserEvent::GuardHistory(historic));
        });
    }

    pub(crate) fn load_simulators(&self) {
        if !self.visible() {
            return;
        }
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let list = baleen_core::list_simulators();
            let _ = proxy.send_event(UserEvent::SimulatorsLoaded(list));
        });
    }

    pub(crate) fn request_quit(&mut self) {
        if self.acting {
            self.emit(
                "message",
                i18n::pick(
                    "Please wait until the current operation finishes.",
                    "请等待当前处理完成。",
                    "処理が終わるまでお待ちください。",
                ),
            );
            self.show();
            return;
        }
        self.shutdown();
        self.exit_code = Some(0);
    }

    pub(crate) fn shutdown(&mut self) {
        if self.shutting_down {
            return;
        }
        self.shutting_down = true;
        if let Some(scanner) = self.scanner.take() {
            scanner.cancel();
        }
        if !self.testing && !self.failed_to_load {
            self.recover_limits();
            let points = self.points.clone();
            self.save(&points, "samples");
            let usage = self.usage.clone();
            self.save(&usage, "usage");
            self.usage_dirty = false;
            self.last_usage_save = epoch();
            self.store.log("Application stopped", "info", Map::new());
        }
        self.gui_lock = None;
        #[cfg(not(unix))]
        {
            self.gui_lock_platform = None;
        }
        self.tray = None;
    }

    pub(crate) fn handle_urls(&mut self, urls: Vec<String>) {
        for url in urls {
            if let Some(request) = AppRequest::parse(&url) {
                self.request = Some(request);
                self.show_request();
            }
        }
    }

    pub(crate) fn show_request(&mut self) {
        if !self.loaded {
            return;
        }
        if !self.ready {
            self.show();
            return;
        }
        let Some(request) = self.request.clone() else {
            return;
        };
        if self.acting || self.reviewing || self.failed_to_load {
            self.request = None;
            self.fail(i18n::pick(
                "Could not start the review. Check the current operations and settings.",
                "无法开始确认。请检查正在进行的处理与设置。",
                "確認を開始できません。進行中の処理と設定を確認してください。",
            ));
            return;
        }
        self.show();
        match &request {
            AppRequest::Plan(metric) => {
                self.request = None;
                self.emit("show-plan", metric.as_str());
                return;
            }
            AppRequest::Process(pid, start) => {
                let stale = match &self.live {
                    None => true,
                    Some(live) => epoch() - live.at > 4,
                };
                if stale {
                    if !self.reading {
                        self.sample();
                    }
                    return;
                }
                self.request = None;
                let row = self
                    .live
                    .as_ref()
                    .and_then(|live| {
                        live.rows
                            .iter()
                            .find(|row| row.pid == *pid && row.start == *start)
                    })
                    .cloned();
                match row {
                    Some(row) => self.emit("inspect-process", row),
                    None => self.fail(i18n::pick(
                        "The target process has exited.",
                        "目标进程已结束。",
                        "対象のプロセスは終了しました。",
                    )),
                }
                return;
            }
            _ => {}
        }
        self.request = None;
        let version = self.store.scan_version();
        match self.store.read::<ScanResult>("scan") {
            Ok(scan) => {
                self.last_scan_at = scan.as_ref().map(|result| result.at);
                self.scan = scan;
                self.scan_version = version;
                self.runtime_index = RuntimeIndex::new(self.scan.as_ref());
                self.refresh(true, false, false);
                match request {
                    AppRequest::Item(id) => {
                        let exists = self
                            .scan
                            .as_ref()
                            .map(|scan| scan.items.iter().any(|item| item.id == id))
                            .unwrap_or(false);
                        if !exists {
                            self.fail(i18n::pick(
                                "The item was not found in the scan results.",
                                "在扫描结果中找不到该项目。",
                                "スキャン結果に項目が見つかりません。",
                            ));
                            return;
                        }
                        self.emit("inspect-item", id);
                    }
                    AppRequest::Review(ids) => {
                        self.emit("reviewing", ids.clone());
                        self.review(ids);
                    }
                    _ => {}
                }
            }
            Err(error) => self.fail(&error.message),
        }
    }

    pub(crate) fn record(&mut self, event: Activity) {
        if let Err(error) = self.append_to_history(event) {
            self.fail(&error.message);
        }
    }

    pub(crate) fn append_to_history(&mut self, event: Activity) -> Result<(), Failure> {
        if self.testing || self.failed_to_load {
            return Err(Failure::new(i18n::pick(
                "Could not save the activity history.",
                "无法保存执行历史。",
                "実行履歴を保存できません。",
            )));
        }
        let mut next = Vec::with_capacity(self.events.len() + 1);
        next.push(event.clone());
        next.extend(self.events.iter().cloned());
        if next.len() > 600 {
            next = next
                .into_iter()
                .enumerate()
                .filter_map(|(index, entry)| {
                    if index < 500 || (entry.record.is_some() && !entry.restored && !entry.purged) {
                        Some(entry)
                    } else {
                        None
                    }
                })
                .collect();
        }
        self.store.write(&next, "history")?;
        self.events = next;
        let mut values = Map::new();
        values.insert("action".to_string(), Value::String(event.action.clone()));
        values.insert("id".to_string(), Value::String(event.id.clone()));
        self.store.log(
            "Recorded action",
            if event.failed { "error" } else { "info" },
            values,
        );
        Ok(())
    }

    pub(crate) fn save<T: Serialize>(&mut self, record: &T, key: &str) {
        if self.testing || self.failed_to_load {
            return;
        }
        if let Err(error) = self.store.write(record, key) {
            self.fail(&error.message);
        }
    }

    pub(crate) fn load_icons(&mut self) {
        let mut urls: AHashMap<String, String> = AHashMap::new();
        let apps_root = format!("{}/Applications/", home());
        if let Some(scan) = &self.scan {
            for item in &scan.items {
                if item.kind == baleen_core::storage::Kind::APPLICATION
                    && item.path.ends_with(".app")
                {
                    if item.path.starts_with("/Applications/") || item.path.starts_with(&apps_root)
                    {
                        urls.insert(item.owner.clone(), item.path.clone());
                    }
                }
            }
        }
        if let Some(xcode) = urls.get("Xcode").cloned() {
            urls.insert(
                "Simulator".to_string(),
                format!("{xcode}/Contents/Developer/Applications/Simulator.app"),
            );
        }
        let live_rows: Vec<(String, Option<String>)> = self
            .live
            .as_ref()
            .map(|live| {
                live.rows
                    .iter()
                    .map(|row| (row.owner.clone(), row.app_path.clone()))
                    .collect()
            })
            .unwrap_or_default();
        for (owner, path) in &live_rows {
            if let Some(path) = path {
                if path.starts_with("/Applications/")
                    || path.starts_with("/System/Applications/")
                    || path.contains(":\\")
                {
                    urls.insert(owner.clone(), path.clone());
                }
            }
        }
        let mut owners: AHashMap<String, u64> = AHashMap::new();
        if let Some(scan) = &self.scan {
            for item in &scan.items {
                *owners.entry(item.owner.clone()).or_insert(0) += item.bytes;
            }
        }
        let mut sorted: Vec<(String, u64)> = owners.into_iter().collect();
        sorted.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let mut names: Vec<String> = sorted.into_iter().take(75).map(|(name, _)| name).collect();
        for (owner, _) in live_rows.iter().take(70) {
            if !names.contains(owner) {
                names.push(owner.clone());
            }
        }
        for name in names {
            if self.icon_data.contains_key(&name) {
                continue;
            }
            let Some(path) = urls.get(&name) else {
                continue;
            };
            if !std::path::Path::new(path).exists() {
                continue;
            }
            if let Some(icon) = baleen_platform::app_icon_png_base64(path) {
                self.icon_data.insert(name, icon);
            }
        }
    }

    pub(crate) fn handle_user_event(&mut self, event: UserEvent) {
        match event {
            UserEvent::Loaded(loaded) => self.handle_loaded(*loaded),
            UserEvent::LoadFailed(message) => self.handle_load_failed(message),
            UserEvent::Sample(sample) => self.accept(*sample),
            UserEvent::ScanProgress(progress) => {
                self.last_progress = Some(progress.clone());
                if self.visible() {
                    self.emit("progress", progress);
                }
            }
            UserEvent::ScanFinished {
                result,
                capacity,
                version,
            } => self.handle_scan_finished(*result, capacity, version),
            UserEvent::ScanFailed { cancelled, message } => {
                if cancelled {
                    self.store.log("Scan cancelled", "info", Map::new());
                    self.emit(
                        "message",
                        i18n::pick(
                            "Scan cancelled. Showing the previous results.",
                            "已取消扫描。正在显示上次的结果。",
                            "スキャンを中止しました。前回の結果を表示しています。",
                        ),
                    );
                } else {
                    self.fail(&message);
                }
                self.finish_scan();
            }
            UserEvent::ReviewReady {
                ticket,
                stamp,
                items,
                result,
            } => self.handle_review_ready(ticket, stamp, items, result),
            UserEvent::AppendHistory { event, reply } => {
                let result = self.append_to_history(event);
                let _ = reply.send(result);
            }
            UserEvent::TrashDone {
                moved,
                failures,
                history_available,
            } => self.handle_trash_done(moved, failures, history_available),
            UserEvent::TrashFailed(message) => {
                self.acting = false;
                self.reviewed.clear();
                self.fail(&message);
            }
            UserEvent::OffloadDone {
                destination_name,
                destination_kind,
                outcome,
            } => self.handle_offload_done(&destination_name, destination_kind, outcome),
            UserEvent::AutoTrashDone {
                rule_title,
                moved_ids,
                moved_bytes,
                failed,
                history_error,
                error,
            } => self.handle_auto_trash_done(
                rule_title,
                moved_ids,
                moved_bytes,
                failed,
                history_error,
                error,
            ),
            UserEvent::AutoDeleteDone {
                rule_title,
                deleted_ids,
                deleted_bytes,
                failed,
                history_error,
                error,
            } => self.handle_auto_delete_done(
                rule_title,
                deleted_ids,
                deleted_bytes,
                failed,
                history_error,
                error,
            ),
            UserEvent::PurgeDone { id, result } => self.handle_purge_done(&id, result),
            UserEvent::CommandDone { rule_title, result } => {
                self.handle_command_done(rule_title, result)
            }
            UserEvent::RestoreDone { id, result } => self.handle_restore_done(&id, result),
            UserEvent::SimulatorsLoaded(list) => {
                if !self.visible() {
                    return;
                }
                self.simulators = list;
                if self.ready {
                    self.refresh(false, false, false);
                }
            }
            UserEvent::SimulatorActionDone {
                action,
                name,
                result,
            } => {
                let _ = (action, name);
                self.acting = false;
                match result {
                    Ok(event) => {
                        let message = event.message.clone();
                        if let Err(error) = self.append_to_history(event) {
                            self.fail(&error.message);
                        } else {
                            if self.visible() {
                                self.emit("done", ResultMessage::new(message, None));
                            }
                            self.refresh(false, false, false);
                        }
                    }
                    Err(message) => self.fail(&message),
                }
                self.load_simulators();
            }
            UserEvent::InspectDone { token, result } => {
                if self.contents_id.as_deref() != Some(token.as_str()) {
                    return;
                }
                match result {
                    Ok(contents) => self.emit("contents", contents),
                    Err(message) => self.fail(&message),
                }
            }
            UserEvent::GuardHistory(history) => {
                if !self.settings.guard_history || !self.visible() {
                    return;
                }
                self.guard_points = history;
                self.refresh(false, true, false);
            }
            UserEvent::CacheReloaded {
                version,
                saved,
                capacity,
            } => self.handle_cache_reloaded(version, saved, capacity),
            UserEvent::CacheFailed { version, message } => {
                self.checking_cache = false;
                self.scan_version = Some(version);
                self.fail(&message);
            }
            UserEvent::QuitCheck { pid, start, owner } => {
                let done = !baleen_core::ProcessPolicy::valid(pid, start);
                let message = if done {
                    i18n::pick("Quit confirmed.", "已确认退出。", "終了を確認しました。")
                } else {
                    i18n::pick(
                        "Still running. Check for save prompts or active operations.",
                        "仍在运行。请检查保存界面或正在进行的处理。",
                        "まだ起動中です。保存画面や実行中の処理を確認してください。",
                    )
                };
                self.record(Activity::simple("quit", &owner, message));
                self.emit("message", format!("{owner} · {message}"));
                self.refresh(false, false, false);
            }
            UserEvent::Menu(id) => self.handle_menu(&id),
            UserEvent::Ipc(body) => self.handle_ipc(&body),
            UserEvent::SelfTestResult(result) => self.handle_self_test_result(&result),
            UserEvent::Update(event) => self.handle_update_event(event),
        }
    }
}

fn load_state(store: &LocalStore, testing: bool) -> Result<Loaded, Failure> {
    if !testing {
        store.prepare()?;
        store.log("Application started", "info", Map::new());
    }
    let settings: Settings = store.read("settings")?.unwrap_or_default();
    let scan_version = store.scan_version();
    let saved: Option<ScanResult> = store.read("scan")?;
    let rules: Vec<Rule> = store.read("rules")?.unwrap_or_default();
    let records: Vec<Activity> = store.read("history")?.unwrap_or_default();
    let limited: Vec<Limit> = store.read("limits")?.unwrap_or_default();
    let series: Vec<SamplePoint> = store.read("samples")?.unwrap_or_default();
    let mut recorded: Usage = store.read("usage")?.unwrap_or_default();
    let now = epoch();
    recorded.trim(now);
    if recorded.since.is_none() {
        recorded.since = Some(now);
        if !testing {
            store.write(&recorded, "usage")?;
        }
    }
    let mut capacity: CapacityHistory = store.read("capacity")?.unwrap_or_default();
    if let Some(saved_scan) = &saved {
        if capacity.record(saved_scan) && !testing {
            store.write(&capacity, "capacity")?;
        }
    }
    let history = if settings.guard_history {
        SamplePoint::guard_history(None, now)
    } else {
        Vec::new()
    };
    Ok(Loaded {
        settings,
        scan_version,
        saved,
        rules,
        records,
        limited,
        series,
        recorded,
        capacity,
        history,
    })
}

fn ui_release_safe(
    testing: bool,
    visible: bool,
    acting: bool,
    reviewing: bool,
    scanning: bool,
) -> bool {
    !testing && !visible && !acting && !reviewing && !scanning
}

fn rules_need_scan_in_background(rules: &[Rule]) -> bool {
    rules.iter().any(Rule::needs_storage_scan)
}

pub(crate) fn is_local_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let prefixes = [
        "baleen://localhost/",
        "http://baleen.localhost/",
        "https://baleen.localhost/",
    ];
    let Some(prefix) = prefixes.iter().find(|prefix| lower.starts_with(**prefix)) else {
        return false;
    };
    let rest = &lower[prefix.len()..];
    rest.is_empty() || rest == "index.html" || rest.starts_with("index.html?")
}

pub(crate) fn event_values(kind: &str) -> Map<String, Value> {
    let mut values = Map::new();
    values.insert("event".to_string(), Value::String(kind.to_string()));
    values
}

#[cfg(test)]
mod tests {
    use super::{rules_need_scan_in_background, ui_release_safe};
    use baleen_core::Rule;

    fn rule(value: serde_json::Value) -> Rule {
        serde_json::from_value(value).expect("valid rule")
    }

    #[test]
    fn ui_release_requires_hidden_idle_state() {
        assert!(ui_release_safe(false, false, false, false, false));
        assert!(!ui_release_safe(true, false, false, false, false));
        assert!(!ui_release_safe(false, true, false, false, false));
        assert!(!ui_release_safe(false, false, true, false, false));
        assert!(!ui_release_safe(false, false, false, true, false));
        assert!(!ui_release_safe(false, false, false, false, true));
    }

    #[test]
    fn background_scan_needed_for_storage_rules_and_trash() {
        let storage = rule(serde_json::json!({
            "id": "storage-alert",
            "trigger": "storage",
            "threshold": 1.0,
            "enabled": true
        }));
        let storage_delta = rule(serde_json::json!({
            "id": "storage-delta",
            "trigger": "storageDelta",
            "threshold": 1.0,
            "enabled": true
        }));
        let trash = rule(serde_json::json!({
            "id": "trash-rule",
            "trigger": "cpu",
            "threshold": 80.0,
            "enabled": true,
            "action": "trash"
        }));
        let delete = rule(serde_json::json!({
            "id": "delete-rule",
            "trigger": "cpu",
            "threshold": 80.0,
            "enabled": true,
            "action": "delete"
        }));
        let notify = rule(serde_json::json!({
            "id": "cpu-alert",
            "trigger": "cpu",
            "threshold": 80.0,
            "enabled": true
        }));
        let disabled = rule(serde_json::json!({
            "id": "disabled",
            "trigger": "storage",
            "threshold": 1.0,
            "enabled": false
        }));

        assert!(rules_need_scan_in_background(&[storage]));
        assert!(rules_need_scan_in_background(&[storage_delta]));
        assert!(rules_need_scan_in_background(&[trash]));
        assert!(rules_need_scan_in_background(&[delete]));
        assert!(!rules_need_scan_in_background(&[notify.clone()]));
        assert!(!rules_need_scan_in_background(&[disabled.clone()]));
        assert!(!rules_need_scan_in_background(&[notify, disabled]));
    }
}
