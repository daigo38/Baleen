use baleen_platform::tray_glyph::tray_icon_rgba;
use crate::lock;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;
use baleen_core::{
    auto_scan_trigger, epoch, home, i18n, leaf, number, run_automation_script, Activity,
    DeleteAction, DeleteOutcome, Failure, FileIdentity, Limit, LiveSample, LocalStore,
    ProcessPolicy, Rule, RuleAction, RuleEvaluator, RuleTrigger, RuntimeIndex, RuntimeRow,
    SamplePoint, ScanResult, Settings, StorageItem, StorageScanner, SystemProbe, TrashAction,
    TrashOutcome, Usage,
};
use baleen_platform::CancelToken;
use tao::event_loop::EventLoopProxy;
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

const SETTINGS_POLL_SECS: i64 = 5;
const TRAY_REFRESH_SECS: i64 = 10;
const SAMPLE_SECS: i64 = 10;
const IDLE_SAMPLE_SECS: i64 = 30;

pub enum AgentEvent {
    Menu(String),
    ScanFinished {
        result: Box<ScanResult>,
        version: Option<FileIdentity>,
    },
    ScanFailed {
        cancelled: bool,
        message: String,
    },
    TrashFinished {
        rule_title: String,
        outcome: Result<TrashOutcome, String>,
    },
    DeleteFinished {
        rule_title: String,
        outcome: Result<DeleteOutcome, String>,
    },
    CommandDone {
        rule_title: String,
        result: Result<String, String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStamp {
    modified: Option<SystemTime>,
    len: u64,
}

#[derive(Clone, Copy)]
struct TrayReading {
    used: u64,
    physical: u64,
    cpu: Option<f64>,
    free: u64,
}

pub struct Agent {
    store: LocalStore,
    proxy: EventLoopProxy<AgentEvent>,
    settings: Settings,
    rules: Vec<Rule>,
    evaluator: RuleEvaluator,
    limits: Vec<Limit>,
    points: Vec<SamplePoint>,
    usage: Usage,
    usage_dirty: bool,
    live: Option<LiveSample>,
    scan: Option<ScanResult>,
    scan_version: Option<FileIdentity>,
    runtime_index: RuntimeIndex,
    probe: SystemProbe,
    scanner: Option<CancelToken>,
    acting: bool,
    tray: Option<TrayIcon>,
    reading: Option<TrayReading>,
    last_tray_at: i64,
    last_sample_at: i64,
    last_point_at: i64,
    last_usage_save: i64,
    last_scan_at: Option<i64>,
    last_scan_request: i64,
    last_foreground_pid: Option<i32>,
    last_settings_check: i64,
    last_day: i64,
    settings_stamp: Option<FileStamp>,
    rules_stamp: Option<FileStamp>,
    gui_held: bool,
    pub shutting_down: bool,
    pub exit_code: Option<i32>,
}

impl Agent {
    pub fn new(store: LocalStore, proxy: EventLoopProxy<AgentEvent>) -> Self {
        let now = epoch();
        let settings = store.read::<Settings>("settings").ok().flatten().unwrap_or_default();
        baleen_core::i18n::set_locale(baleen_core::i18n::resolve_locale(&settings.language));
        let rules = store
            .read::<Vec<Rule>>("rules")
            .ok()
            .flatten()
            .unwrap_or_default()
            .into_iter()
            .filter(Rule::valid)
            .collect();
        let limits = store.read::<Vec<Limit>>("limits").ok().flatten().unwrap_or_default();
        let mut usage = store.read::<Usage>("usage").ok().flatten().unwrap_or_default();
        usage.trim(now);
        let mut usage_dirty = false;
        if usage.since.is_none() {
            usage.since = Some(now);
            usage_dirty = true;
        }
        let points: Vec<SamplePoint> = store
            .read::<Vec<SamplePoint>>("samples")
            .ok()
            .flatten()
            .unwrap_or_default()
            .into_iter()
            .filter(|point| point.at > now - 86400)
            .collect();
        let last_point_at = points.last().map(|point| point.at).unwrap_or(0);
        let settings_path = state_path(&store, "settings.json");
        let rules_path = state_path(&store, "rules.json");
        let gui_held = lock::is_lock_held(&state_path(&store, "gui.lock"));
        let last_scan_at = scan_modified_secs(&store);
        let mut agent = Self {
            store,
            proxy,
            settings,
            rules,
            evaluator: RuleEvaluator::new(),
            limits,
            points,
            usage,
            usage_dirty,
            live: None,
            scan: None,
            scan_version: None,
            runtime_index: RuntimeIndex::new(None),
            probe: SystemProbe::new(),
            scanner: None,
            acting: false,
            tray: None,
            reading: None,
            last_tray_at: 0,
            last_sample_at: 0,
            last_point_at,
            last_usage_save: now,
            last_scan_at,
            last_scan_request: 0,
            last_foreground_pid: None,
            last_settings_check: now,
            last_day: now / 86400,
            settings_stamp: file_stamp(&settings_path),
            rules_stamp: file_stamp(&rules_path),
            gui_held,
            shutting_down: false,
            exit_code: None,
        };
        agent.configure_tray();
        agent
            .store
            .log("Agent started", "info", Map::new());
        agent
    }

    fn state_file(&self, name: &str) -> PathBuf {
        Path::new(&self.store.state()).join(name)
    }

    fn settings_path(&self) -> PathBuf {
        self.state_file("settings.json")
    }

    fn rules_path(&self) -> PathBuf {
        self.state_file("rules.json")
    }

    fn gui_lock_path(&self) -> PathBuf {
        self.state_file("gui.lock")
    }

    pub fn tick(&mut self) {
        let now = epoch();
        if now / 86400 != self.last_day {
            self.store.rotate();
            self.usage.trim(now);
            self.last_day = now / 86400;
        }
        self.maybe_reload_files(now);
        let held = lock::is_lock_held(&self.gui_lock_path());
        if held != self.gui_held {
            self.gui_held = held;
            if held {
                self.flush_usage(now);
                if let Some(scanner) = &self.scanner {
                    scanner.cancel();
                }
                self.scan = None;
                self.scan_version = None;
                self.runtime_index = RuntimeIndex::new(None);
                self.limits.clear();
            } else {
                self.reload_from_disk(now);
            }
        }
        if self.gui_held {
            if self.last_tray_at == 0
                || now < self.last_tray_at
                || now - self.last_tray_at >= TRAY_REFRESH_SECS
            {
                self.last_tray_at = now;
                self.update_tray_light();
            }
            return;
        }
        let monitoring = self.settings.menu
            || self.rules.iter().any(|rule| rule.enabled)
            || !self.limits.is_empty();
        let rate = if monitoring {
            SAMPLE_SECS
        } else {
            IDLE_SAMPLE_SECS
        };
        if self.last_sample_at == 0
            || now < self.last_sample_at
            || now - self.last_sample_at >= rate
        {
            self.last_sample_at = now;
            self.full_sample(now);
        }
        self.check_foreground();
        if !self.acting && !self.limits.is_empty() {
            self.clear_expired(false, None);
        }
        if usage_save_due(self.usage_dirty, now, self.last_usage_save) {
            self.flush_usage(now);
        }
        self.maybe_auto_scan(now);
    }

    pub fn handle_event(&mut self, event: AgentEvent) {
        match event {
            AgentEvent::Menu(id) => match id.as_str() {
                "show" => launch_gui(),
                "rescan" => {
                    if !self.acting {
                        self.start_scan();
                    }
                }
                "quit" => {
                    self.shutdown();
                    self.exit_code = Some(0);
                }
                _ => {}
            },
            AgentEvent::ScanFinished { result, version } => {
                self.handle_scan_finished(*result, version)
            }
            AgentEvent::ScanFailed { cancelled, message } => {
                self.scanner = None;
                if cancelled {
                    self.store.log("Scan cancelled", "info", Map::new());
                } else {
                    let mut values = Map::new();
                    values.insert("error".to_string(), Value::String(message));
                    self.store.log("Scan failed", "error", values);
                }
            }
            AgentEvent::TrashFinished {
                rule_title,
                outcome,
            } => self.handle_trash_finished(rule_title, outcome),
            AgentEvent::DeleteFinished {
                rule_title,
                outcome,
            } => self.handle_delete_finished(rule_title, outcome),
            AgentEvent::CommandDone {
                rule_title,
                result,
            } => self.handle_command_done(rule_title, result),
        }
    }

    pub fn shutdown(&mut self) {
        if self.shutting_down {
            return;
        }
        self.shutting_down = true;
        if let Some(scanner) = self.scanner.take() {
            scanner.cancel();
        }
        if !self.gui_held {
            self.clear_expired(true, None);
            if self.usage_dirty {
                let _ = self.store.write(&self.usage, "usage");
                self.usage_dirty = false;
            }
            let _ = self.store.write(&self.points, "samples");
            self.store.log("Agent stopped", "info", Map::new());
        }
        self.tray = None;
    }

    fn flush_usage(&mut self, now: i64) {
        if !self.usage_dirty {
            return;
        }
        if let Err(error) = self.store.write(&self.usage, "usage") {
            let mut values = Map::new();
            values.insert("error".to_string(), Value::String(error.message));
            self.store.log("Cannot write usage", "error", values);
        }
        self.usage_dirty = false;
        self.last_usage_save = now;
    }

    fn reload_from_disk(&mut self, now: i64) {
        let previous_locale = i18n::locale();
        self.settings = self
            .store
            .read::<Settings>("settings")
            .ok()
            .flatten()
            .unwrap_or_default();
        baleen_core::i18n::set_locale(baleen_core::i18n::resolve_locale(&self.settings.language));
        let locale_changed = i18n::locale() != previous_locale;
        self.rules = self
            .store
            .read::<Vec<Rule>>("rules")
            .ok()
            .flatten()
            .unwrap_or_default()
            .into_iter()
            .filter(Rule::valid)
            .collect();
        self.evaluator = RuleEvaluator::new();
        self.limits = self
            .store
            .read::<Vec<Limit>>("limits")
            .ok()
            .flatten()
            .unwrap_or_default();
        self.usage = self
            .store
            .read::<Usage>("usage")
            .ok()
            .flatten()
            .unwrap_or_default();
        self.usage.trim(now);
        if self.usage.since.is_none() {
            self.usage.since = Some(now);
            self.usage_dirty = true;
        } else {
            self.usage_dirty = false;
        }
        self.points = self
            .store
            .read::<Vec<SamplePoint>>("samples")
            .ok()
            .flatten()
            .unwrap_or_default()
            .into_iter()
            .filter(|point| point.at > now - 86400)
            .collect();
        self.last_point_at = self.points.last().map(|point| point.at).unwrap_or(0);
        self.last_scan_at = scan_modified_secs(&self.store);
        self.scan = None;
        self.scan_version = None;
        self.runtime_index = RuntimeIndex::new(None);
        let settings_path = self.settings_path();
        let rules_path = self.rules_path();
        self.settings_stamp = file_stamp(&settings_path);
        self.rules_stamp = file_stamp(&rules_path);
        self.last_settings_check = now;
        self.last_usage_save = now;
        self.last_sample_at = 0;
        if locale_changed {
            self.tray = None;
        }
        self.configure_tray();
    }

    fn maybe_reload_files(&mut self, now: i64) {
        if self.last_settings_check != 0
            && now >= self.last_settings_check
            && now - self.last_settings_check < SETTINGS_POLL_SECS
        {
            return;
        }
        self.last_settings_check = now;
        let settings_path = self.settings_path();
        let settings_stamp = file_stamp(&settings_path);
        if settings_stamp != self.settings_stamp {
            if let Ok(loaded) = self.store.read::<Settings>("settings") {
                let previous_locale = i18n::locale();
                self.settings = loaded.unwrap_or_default();
                self.settings_stamp = settings_stamp;
                baleen_core::i18n::set_locale(baleen_core::i18n::resolve_locale(
                    &self.settings.language,
                ));
                if i18n::locale() != previous_locale {
                    self.tray = None;
                }
                self.configure_tray();
            }
        }
        let rules_path = self.rules_path();
        let rules_stamp = file_stamp(&rules_path);
        if rules_stamp != self.rules_stamp {
            if let Ok(loaded) = self.store.read::<Vec<Rule>>("rules") {
                let loaded: Vec<Rule> = loaded
                    .unwrap_or_default()
                    .into_iter()
                    .filter(Rule::valid)
                    .collect();
                let old = std::mem::take(&mut self.rules);
                let mut changed_ids: Vec<String> = Vec::new();
                for rule in &old {
                    let same = loaded
                        .iter()
                        .any(|candidate| candidate.id == rule.id && candidate == rule);
                    if !same {
                        self.evaluator.reset(&rule.id);
                        if !self.gui_held && !self.acting {
                            changed_ids.push(rule.id.clone());
                        }
                    }
                }
                for rule in &loaded {
                    let same = old
                        .iter()
                        .any(|previous| previous.id == rule.id && previous == rule);
                    if !same {
                        self.evaluator.reset(&rule.id);
                    }
                }
                self.rules = loaded;
                self.rules_stamp = rules_stamp;
                if !self.needs_scan()
                    && (self.scan.is_some() || self.scan_version.is_some())
                {
                    self.scan = None;
                    self.scan_version = None;
                    self.runtime_index = RuntimeIndex::new(None);
                }
                for id in changed_ids {
                    self.clear_expired(false, Some(&id));
                }
            }
        }
    }

    fn save_rules(&mut self) {
        if let Err(error) = self.store.write(&self.rules, "rules") {
            let mut values = Map::new();
            values.insert("error".to_string(), Value::String(error.message));
            self.store.log("Cannot write rules", "error", values);
            return;
        }
        let path = self.rules_path();
        self.rules_stamp = file_stamp(&path);
    }

    fn configure_tray(&mut self) {
        if !self.settings.menu {
            self.tray = None;
            return;
        }
        if self.tray.is_some() {
            return;
        }
        let menu = muda::Menu::new();
        let show_label = i18n::pick("Show Baleen", "显示 Baleen", "Baleen を表示");
        let rescan_label = i18n::pick("Rescan", "重新扫描", "再スキャン");
        let quit_label = i18n::pick("Quit", "退出", "終了");
        let show = muda::MenuItem::with_id("show", show_label, true, None);
        let rescan = muda::MenuItem::with_id("rescan", rescan_label, true, None);
        let quit = muda::MenuItem::with_id("quit", quit_label, true, None);
        let _ = menu.append(&show);
        let _ = menu.append(&rescan);
        let _ = menu.append(&muda::PredefinedMenuItem::separator());
        let _ = menu.append(&quit);
        let size = 44u32;
        let Ok(icon) = Icon::from_rgba(tray_icon_rgba(size), size, size) else {
            return;
        };
        let builder = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("Baleen")
            .with_menu_on_left_click(true);
        #[cfg(target_os = "macos")]
        let builder = builder.with_icon_templated(icon);
        #[cfg(not(target_os = "macos"))]
        let builder = builder.with_icon(icon);
        match builder.build() {
            Ok(tray) => {
                self.tray = Some(tray);
                if let Some(reading) = self.reading {
                    self.apply_tray_reading(reading);
                }
            }
            Err(error) => {
                let mut values = Map::new();
                values.insert("error".to_string(), Value::String(error.to_string()));
                self.store.log("Cannot create tray icon", "error", values);
            }
        }
    }

    fn update_tray_light(&mut self) {
        let ram = baleen_platform::memory_snapshot();
        let free = baleen_platform::volume_info(&home())
            .map(|volume| volume.free)
            .unwrap_or_else(|| self.live.as_ref().map(|live| live.free).unwrap_or(0));
        let reading = TrayReading {
            used: ram.used,
            physical: ram.physical,
            cpu: self.live.as_ref().and_then(|live| live.cpu),
            free,
        };
        self.reading = Some(reading);
        self.apply_tray_reading(reading);
    }

    fn update_tray_sample(&mut self, sample: &LiveSample) {
        let reading = TrayReading {
            used: sample.used,
            physical: sample.physical,
            cpu: sample.cpu,
            free: sample.free,
        };
        self.reading = Some(reading);
        self.apply_tray_reading(reading);
    }

    fn apply_tray_reading(&self, reading: TrayReading) {
        let Some(tray) = &self.tray else {
            return;
        };
        #[cfg(target_os = "macos")]
        {
            let ram = reading.used as f64 / reading.physical.max(1) as f64 * 100.0;
            tray.set_title(Some(format!(" {:.0}%", ram)));
        }
        let cpu = reading.cpu.unwrap_or(0.0) as i64;
        let used = number(reading.used);
        let free = number(reading.free);
        let tooltip = i18n::pick(
            format!("Memory {used} · CPU {cpu}% · Free {free}"),
            format!("内存 {used} · CPU {cpu}% · 可用 {free}"),
            format!("メモリ {used} ・ CPU {cpu}% ・ 空き {free}"),
        );
        let _ = tray.set_tooltip(Some(tooltip));
    }

    fn needs_scan(&self) -> bool {
        self.rules.iter().any(Rule::needs_storage_scan)
            || self.rules.iter().any(|rule| {
                rule.enabled && (rule.owner_id.is_some() || rule.action_owner_id.is_some())
            })
    }

    fn ensure_scan_loaded(&mut self) {
        if !self.needs_scan() {
            if self.scan.is_some() || self.scan_version.is_some() {
                self.scan = None;
                self.scan_version = None;
                self.runtime_index = RuntimeIndex::new(None);
            }
            return;
        }
        let version = self.store.scan_version();
        if self.scan_version == version && (self.scan.is_some() || version.is_none()) {
            return;
        }
        match self.store.read::<ScanResult>("scan") {
            Ok(scan) => {
                self.scan = scan;
                self.scan_version = version;
                let index = RuntimeIndex::new(self.scan.as_ref());
                self.runtime_index = index;
            }
            Err(_) => {
                self.scan = None;
                self.scan_version = version;
                self.runtime_index = RuntimeIndex::new(None);
            }
        }
    }

    fn full_sample(&mut self, _now: i64) {
        if self.needs_scan() {
            self.ensure_scan_loaded();
        }
        let mut sample = self.probe.read(&self.runtime_index);
        sample.identify_apps(&self.limits);
        self.live = Some(sample.clone());
        self.update_tray_sample(&sample);
        if !self.gui_held {
            if sample.cpu.is_some() {
                let at = sample.at;
                if at - self.last_point_at >= 60 || at < self.last_point_at {
                    self.points.retain(|point| point.at > at - 86400);
                    let mut point = SamplePoint::from_live(&sample);
                    if let Some(front) = baleen_platform::frontmost_app() {
                        if let Some(row) = sample.rows.iter().find(|row| row.pid == front.pid) {
                            point.front = Some(row.owner.clone());
                        }
                    }
                    let point_at = point.at;
                    self.points.push(point);
                    if let Err(error) = self.store.write(&self.points, "samples") {
                        let mut values = Map::new();
                        values.insert("error".to_string(), Value::String(error.message));
                        self.store.log("Cannot write samples", "error", values);
                    }
                    self.last_point_at = point_at;
                }
            }
            if !self.acting {
                let scan = self.scan.take();
                let items = scan.as_ref().map(|result| result.items.as_slice());
                self.handle_rules(Some(&sample), items);
                self.scan = scan;
            }
        }
    }

    fn check_foreground(&mut self) {
        let Some(app) = baleen_platform::frontmost_app() else {
            return;
        };
        if app.pid == std::process::id() as i32 {
            self.last_foreground_pid = Some(app.pid);
            return;
        }
        if self.last_foreground_pid == Some(app.pid) {
            return;
        }
        self.last_foreground_pid = Some(app.pid);
        if app.activation_policy != 0 || app.terminated {
            return;
        }
        let base = if let Some(path) = &app.path {
            let name = leaf(path);
            if let Some(stem) = name.strip_suffix(".app") {
                stem.to_string()
            } else if app.name.is_empty() {
                name
            } else {
                app.name.clone()
            }
        } else {
            app.name.clone()
        };
        if base.is_empty() {
            return;
        }
        let name = self
            .live
            .as_ref()
            .and_then(|live| live.rows.iter().find(|row| row.pid == app.pid))
            .map(|row| row.owner.clone())
            .unwrap_or(base);
        self.usage.activate(&name, epoch());
        self.usage_dirty = true;
    }

    fn maybe_auto_scan(&mut self, now: i64) {
        if self.acting || self.scanner.is_some() {
            return;
        }
        let has_storage_rule = self.rules.iter().any(Rule::needs_storage_scan);
        let trigger = auto_scan_trigger(
            now,
            self.last_scan_at,
            self.last_scan_request,
            has_storage_rule,
            self.settings.interval,
        );
        if trigger.is_some() {
            self.start_scan();
        }
    }

    fn start_scan(&mut self) {
        if self.acting || self.scanner.is_some() {
            return;
        }
        let mut worker = StorageScanner::new();
        let token = worker.cancel_token();
        self.scanner = Some(token);
        self.last_scan_request = epoch();
        let config = self.settings.clone();
        let store = LocalStore::new(self.store.root.clone());
        let proxy = self.proxy.clone();
        self.store.log("Scan started", "info", Map::new());
        std::thread::spawn(move || {
            let result: Result<(ScanResult, Option<FileIdentity>), Failure> = (|| {
                let lease = store.acquire_scan()?;
                let old: Option<ScanResult> = store.read("scan")?;
                let mut result = worker.run(&config, true, &mut |_progress| {})?;
                result.compare_with(old.as_ref());
                if worker.cancelled() {
                    return Err(Failure::new(i18n::pick(
                        "Scan cancelled.",
                        "已取消扫描。",
                        "スキャンを中止しました。",
                    )));
                }
                store.write(&result, "scan")?;
                store.record_capacity(&result)?;
                let version = store.scan_version();
                let mut values = Map::new();
                values.insert("durationMs".to_string(), Value::from(result.elapsed));
                values.insert("files".to_string(), Value::from(result.files));
                values.insert("skipped".to_string(), Value::from(result.skipped));
                store.log("Scan completed", "info", values);
                drop(lease);
                Ok((result, version))
            })();
            match result {
                Ok((result, version)) => {
                    let _ = proxy.send_event(AgentEvent::ScanFinished {
                        result: Box::new(result),
                        version,
                    });
                }
                Err(error) => {
                    let cancelled = worker.cancelled();
                    if cancelled {
                        store.log("Scan cancelled", "info", Map::new());
                    }
                    let _ = proxy.send_event(AgentEvent::ScanFailed {
                        cancelled,
                        message: error.message,
                    });
                }
            }
        });
    }

    fn handle_scan_finished(&mut self, result: ScanResult, version: Option<FileIdentity>) {
        self.scanner = None;
        self.last_scan_at = Some(result.at);
        self.scan_version = version;
        if self.gui_held {
            self.scan = None;
            self.runtime_index = RuntimeIndex::new(None);
            return;
        }
        if self.needs_scan() {
            self.scan = Some(result);
            let index = RuntimeIndex::new(self.scan.as_ref());
            self.runtime_index = index;
            if !self.acting {
                let scan = self.scan.take();
                let items = scan.as_ref().map(|result| result.items.as_slice());
                self.handle_rules(None, items);
                self.scan = scan;
            }
            if !self.needs_scan() {
                self.scan = None;
                self.scan_version = None;
                self.runtime_index = RuntimeIndex::new(None);
            }
        } else {
            self.scan = None;
            self.scan_version = None;
            self.runtime_index = RuntimeIndex::new(None);
        }
    }

    fn handle_rules(&mut self, sample: Option<&LiveSample>, items: Option<&[StorageItem]>) {
        if self.shutting_down || self.gui_held {
            return;
        }
        let now = epoch();
        let mut updated = false;
        for index in 0..self.rules.len() {
            let rule = self.rules[index].clone();
            if !rule.enabled {
                continue;
            }
            let Some(mut message) = self.evaluator.check(&rule, sample, items, &self.points, now)
            else {
                continue;
            };
            let mut command_spawned = false;
            match rule.action {
                RuleAction::Notify => {}
                RuleAction::Throttle => {
                    let snapshot = sample.cloned().or_else(|| self.live.clone());
                    if let Some(snapshot) = snapshot {
                        let front = baleen_platform::frontmost_app().map(|app| app.pid);
                        let active = snapshot
                            .rows
                            .iter()
                            .any(|row| rule.matches_action_row(row) && Some(row.pid) == front);
                        if active {
                            message.push_str(i18n::pick(
                                " Priority was not changed because it is in use in the foreground.",
                                " 因在前台使用，未更改优先级。",
                                " 前面で使用中のため優先度は変更していません。",
                            ));
                        } else {
                            let candidates: Vec<_> = snapshot
                                .rows
                                .iter()
                                .filter(|row| {
                                    rule.matches_action_row(row)
                                        && row.adjustable
                                        && !row.limited
                                })
                                .cloned()
                                .collect();
                            let memory_trigger = matches!(
                                rule.trigger,
                                RuleTrigger::MemoryFree
                                    | RuleTrigger::MemoryDelta
                                    | RuleTrigger::Pressure
                            );
                            let candidate = if memory_trigger {
                                candidates.into_iter().max_by_key(|row| row.memory)
                            } else {
                                let by_cpu = candidates
                                    .iter()
                                    .filter(|row| row.cpu.unwrap_or(0.0) > 0.0)
                                    .max_by(|left, right| {
                                        left.cpu
                                            .unwrap_or(0.0)
                                            .partial_cmp(&right.cpu.unwrap_or(0.0))
                                            .unwrap_or(std::cmp::Ordering::Equal)
                                    })
                                    .cloned();
                                if by_cpu.is_some() {
                                    by_cpu
                                } else if !matches!(rule.trigger, RuleTrigger::Cpu) {
                                    candidates.into_iter().max_by_key(|row| row.memory)
                                } else {
                                    None
                                }
                            };
                            if let Some(row) = candidate {
                                let already = self.limits.iter().any(|limit| {
                                    limit.owner == row.owner
                                        || limit.rule.as_deref() == Some(rule.id.as_str())
                                });
                                if !already {
                                    match self.throttle(&row, Some(&rule)) {
                                        Ok(()) => {
                                            message.push_str(i18n::pick(
                                                " Priority lowered for 10 minutes.",
                                                " 已将优先级降低 10 分钟。",
                                                " 優先度を10分間下げました。",
                                            ));
                                        }
                                        Err(error) => {
                                            message.push(' ');
                                            message.push_str(&error.message);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                RuleAction::Quit => {
                    let snapshot = sample.cloned().or_else(|| self.live.clone());
                    if let Some(snapshot) = snapshot {
                        let front = baleen_platform::frontmost_app().map(|app| app.pid);
                        let active = snapshot
                            .rows
                            .iter()
                            .any(|row| rule.matches_action_row(row) && Some(row.pid) == front);
                        if active {
                            message.push_str(i18n::pick(
                                " Skipped quitting because it is in use in the foreground.",
                                " 因在前台使用，已跳过退出。",
                                " 前面で使用中のため終了を見送りました。",
                            ));
                        } else {
                            let mut seen: Vec<i32> = Vec::new();
                            let rows: Vec<_> = snapshot
                                .rows
                                .iter()
                                .filter(|row| {
                                    rule.matches_action_row(row)
                                        && row.terminable
                                        && !seen.contains(&row.pid)
                                        && {
                                            seen.push(row.pid);
                                            true
                                        }
                                })
                                .cloned()
                                .collect();
                            if rows.is_empty() {
                                message.push_str(i18n::pick(
                                    " No process that can be quit was found.",
                                    " 未找到可以退出的进程。",
                                    " 終了できるプロセスが見つかりませんでした。",
                                ));
                            } else {
                                let mut quit_any = false;
                                let mut last_error: Option<String> = None;
                                for row in rows {
                                    match self.quit_rule_row(&row) {
                                        Ok(()) => quit_any = true,
                                        Err(error) => last_error = Some(error.message),
                                    }
                                }
                                if quit_any {
                                    message.push_str(i18n::pick(
                                        " Requested a normal quit.",
                                        " 已请求正常退出。",
                                        " 通常終了を依頼しました。",
                                    ));
                                } else if let Some(error) = last_error {
                                    message.push(' ');
                                    message.push_str(&error);
                                } else {
                                    message.push_str(i18n::pick(
                                        " No process that can be quit was found.",
                                        " 未找到可以退出的进程。",
                                        " 終了できるプロセスが見つかりませんでした。",
                                    ));
                                }
                            }
                        }
                    }
                }
                RuleAction::Trash => {
                    if self.acting || self.scanner.is_some() {
                        message.push_str(i18n::pick(
                            " Skipped automatic cleanup because another operation is in progress.",
                            " 因其他操作正在执行，已跳过自动整理。",
                            " 別の処理が実行中のため自動整理を見送りました。",
                        ));
                    } else {
                        let matched: Vec<StorageItem> = items
                            .unwrap_or(&[])
                            .iter()
                            .filter(|item| rule.matches_action_item(item, now))
                            .cloned()
                            .collect();
                        if matched.is_empty() {
                            message.push_str(i18n::pick(
                                " No items were eligible to move to the Trash.",
                                " 没有可移到废纸篓的对象。",
                                " ゴミ箱へ移動できる対象はありませんでした。",
                            ));
                        } else {
                            let count = matched.len();
                            self.start_trash(rule.clone(), matched);
                            message.push_str(&i18n::pick(
                                format!(" Started moving {count} items to the Trash."),
                                format!(" 已开始将 {count} 个对象移到废纸篓。"),
                                format!(" 対象 {count} 件のゴミ箱への移動を開始しました。"),
                            ));
                        }
                    }
                }
                RuleAction::Delete => {
                    if self.acting || self.scanner.is_some() {
                        message.push_str(i18n::pick(
                            " Skipped automatic deletion because another operation is in progress.",
                            " 因其他操作正在执行，已跳过自动删除。",
                            " 別の処理が実行中のため自動削除を見送りました。",
                        ));
                    } else {
                        let matched: Vec<StorageItem> = items
                            .unwrap_or(&[])
                            .iter()
                            .filter(|item| rule.matches_action_item(item, now))
                            .cloned()
                            .collect();
                        if matched.is_empty() {
                            message.push_str(i18n::pick(
                                " No items were eligible for permanent deletion.",
                                " 没有可彻底删除的对象。",
                                " 完全に削除できる対象はありませんでした。",
                            ));
                        } else {
                            let count = matched.len();
                            self.start_delete(rule.clone(), matched);
                            message.push_str(&i18n::pick(
                                format!(" Started permanently deleting {count} items."),
                                format!(" 已开始彻底删除 {count} 个对象。"),
                                format!(" 対象 {count} 件の完全削除を開始しました。"),
                            ));
                        }
                    }
                }
                RuleAction::Command => {
                    let script = rule.action_command.clone().unwrap_or_default();
                    if script.trim().is_empty() {
                        message.push_str(i18n::pick(
                            " There is no code to run.",
                            " 没有要执行的代码。",
                            " 実行するコードがありません。",
                        ));
                    } else {
                        let envs = rule.automation_env(&message);
                        let rule_title = rule.title();
                        let proxy = self.proxy.clone();
                        message.push_str(i18n::pick(
                            " Running code.",
                            " 正在执行代码。",
                            " コードを実行しています。",
                        ));
                        std::thread::spawn(move || {
                            let pairs: Vec<(&str, &str)> =
                                envs.iter().map(|(key, value)| (*key, value.as_str())).collect();
                            let result = run_automation_script(&script, &pairs, 60)
                                .map_err(|error| error.message);
                            let _ = proxy.send_event(AgentEvent::CommandDone { rule_title, result });
                        });
                        command_spawned = true;
                    }
                }
            }
            self.rules[index].last = Some(now);
            if !command_spawned {
                self.record(Activity::simple("alert", &rule.title(), &message));
                self.notify(&rule.title(), &message);
            }
            updated = true;
        }
        if updated {
            self.save_rules();
        }
    }

    fn start_trash(&mut self, rule: Rule, items: Vec<StorageItem>) {
        if items.is_empty() || self.acting {
            return;
        }
        self.acting = true;
        let store = LocalStore::new(self.store.root.clone());
        let version = self.scan_version;
        let proxy = self.proxy.clone();
        let rule_title = rule.title();
        std::thread::spawn(move || {
            let outcome: Result<TrashOutcome, String> = (|| {
                let lease = store.acquire_scan().map_err(|error| error.message)?;
                if store.scan_version() != version {
                    return Err(i18n::pick(
                        "Skipped automatic cleanup because another scan completed.",
                        "因另一项扫描已完成，已跳过自动整理。",
                        "別のスキャンが完了したため自動整理を見送りました。",
                    )
                    .to_string());
                }
                let outcome = TrashAction::new()
                    .move_items(&items, |event| append_history(&store, event.clone()));
                drop(lease);
                Ok(outcome)
            })();
            let _ = proxy.send_event(AgentEvent::TrashFinished {
                rule_title,
                outcome,
            });
        });
    }

    fn start_delete(&mut self, rule: Rule, items: Vec<StorageItem>) {
        if items.is_empty() || self.acting {
            return;
        }
        self.acting = true;
        let store = LocalStore::new(self.store.root.clone());
        let version = self.scan_version;
        let proxy = self.proxy.clone();
        let rule_title = rule.title();
        std::thread::spawn(move || {
            let outcome: Result<DeleteOutcome, String> = (|| {
                let lease = store.acquire_scan().map_err(|error| error.message)?;
                if store.scan_version() != version {
                    return Err(i18n::pick(
                        "Skipped automatic deletion because another scan completed.",
                        "因另一项扫描已完成，已跳过自动删除。",
                        "別のスキャンが完了したため自動削除を見送りました。",
                    )
                    .to_string());
                }
                let outcome = DeleteAction::new()
                    .delete_items(&items, |event| append_history(&store, event.clone()));
                drop(lease);
                Ok(outcome)
            })();
            let _ = proxy.send_event(AgentEvent::DeleteFinished {
                rule_title,
                outcome,
            });
        });
    }

    fn handle_delete_finished(
        &mut self,
        rule_title: String,
        outcome: Result<DeleteOutcome, String>,
    ) {
        self.acting = false;
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(message) => {
                let text = i18n::pick(
                    format!("Could not perform automatic deletion. {message}"),
                    format!("无法执行自动删除。{message}"),
                    format!("自動削除を実行できませんでした。{message}"),
                );
                self.record(Activity::new(
                    "delete",
                    &rule_title,
                    &text,
                    None,
                    None,
                    true,
                    epoch(),
                ));
                self.notify(&rule_title, &text);
                return;
            }
        };
        if !outcome.deleted_ids.is_empty() {
            if let Some(scan) = &mut self.scan {
                scan.comparison = None;
                scan.items
                    .retain(|item| !outcome.deleted_ids.contains(&item.id));
            }
            if let Some(scan) = &self.scan {
                let _ = self.store.write(scan, "scan");
                self.scan_version = self.store.scan_version();
                let index = RuntimeIndex::new(self.scan.as_ref());
                self.runtime_index = index;
            }
        }
        let deleted = outcome.deleted_ids.len();
        let deleted_bytes = number(outcome.deleted_bytes);
        let text = if outcome.history_error {
            i18n::pick(
                format!("Permanently deleted {deleted} items, but stopped the remaining work because history could not be written."),
                format!("已彻底删除 {deleted} 个对象，但无法写入历史记录，因此中止了剩余处理。"),
                format!("{deleted} 件を完全に削除しましたが、履歴に書き込めないため残りの処理を中止しました。"),
            )
        } else if outcome.failed == 0 {
            i18n::pick(
                format!("Permanently deleted {deleted} items ({deleted_bytes})."),
                format!("已彻底删除 {deleted} 个对象（{deleted_bytes}）。"),
                format!("{deleted} 件を完全に削除しました（{deleted_bytes}）。"),
            )
        } else {
            let failed = outcome.failed;
            i18n::pick(
                format!("Permanently deleted {deleted} items and skipped {failed} items."),
                format!("已彻底删除 {deleted} 个对象，跳过 {failed} 个。"),
                format!("{deleted} 件を完全に削除し、{failed} 件を見送りました。"),
            )
        };
        if outcome.history_error {
            self.record(Activity::new(
                "delete",
                &rule_title,
                &text,
                None,
                None,
                true,
                epoch(),
            ));
        } else {
            self.record(Activity::simple("delete", &rule_title, &text));
        }
        self.notify(&rule_title, &text);
        if deleted > 0 && !self.gui_held {
            self.start_scan();
        }
        if !self.acting && !self.limits.is_empty() {
            self.clear_expired(false, None);
        }
    }

    fn handle_trash_finished(
        &mut self,
        rule_title: String,
        outcome: Result<TrashOutcome, String>,
    ) {
        self.acting = false;
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(message) => {
                let text = i18n::pick(
                    format!("Could not perform automatic cleanup. {message}"),
                    format!("无法执行自动整理。{message}"),
                    format!("自動整理を実行できませんでした。{message}"),
                );
                self.record(Activity::new(
                    "trash",
                    &rule_title,
                    &text,
                    None,
                    None,
                    true,
                    epoch(),
                ));
                self.notify(&rule_title, &text);
                return;
            }
        };
        if !outcome.moved_ids.is_empty() {
            if let Some(scan) = &mut self.scan {
                scan.comparison = None;
                scan.items
                    .retain(|item| !outcome.moved_ids.contains(&item.id));
            }
            if let Some(scan) = &self.scan {
                let _ = self.store.write(scan, "scan");
                self.scan_version = self.store.scan_version();
                let index = RuntimeIndex::new(self.scan.as_ref());
                self.runtime_index = index;
            }
        }
        let moved = outcome.moved_ids.len();
        let moved_bytes = number(outcome.moved_bytes);
        let text = if outcome.history_error {
            i18n::pick(
                format!("Moved {moved} items to the Trash, but stopped the remaining work because history could not be written."),
                format!("已将 {moved} 个对象移到废纸篓，但无法写入历史记录，因此中止了剩余处理。"),
                format!("{moved} 件をゴミ箱に移動しましたが、履歴に書き込めないため残りの処理を中止しました。"),
            )
        } else if outcome.failed == 0 {
            i18n::pick(
                format!("Moved {moved} items to the Trash ({moved_bytes})."),
                format!("已将 {moved} 个对象移到废纸篓（{moved_bytes}）。"),
                format!("{moved} 件をゴミ箱に移動しました（{moved_bytes}）。"),
            )
        } else {
            let failed = outcome.failed;
            i18n::pick(
                format!("Moved {moved} items to the Trash and skipped {failed} items."),
                format!("已将 {moved} 个对象移到废纸篓，跳过 {failed} 个。"),
                format!("{moved} 件をゴミ箱に移動し、{failed} 件を見送りました。"),
            )
        };
        if outcome.history_error {
            self.record(Activity::new(
                "trash",
                &rule_title,
                &text,
                None,
                None,
                true,
                epoch(),
            ));
        } else {
            self.record(Activity::simple("trash", &rule_title, &text));
        }
        self.notify(&rule_title, &text);
        if moved > 0 && !self.gui_held {
            self.start_scan();
        }
        if !self.acting && !self.limits.is_empty() {
            self.clear_expired(false, None);
        }
    }

    fn handle_command_done(&mut self, rule_title: String, result: Result<String, String>) {
        let (text, failed) = match result {
            Ok(output) if output.trim().is_empty() => (
                i18n::pick("Code executed.", "已执行代码。", "コードを実行しました。").to_string(),
                false,
            ),
            Ok(output) => (
                i18n::pick(
                    format!("Code executed: {}", output.trim()),
                    format!("已执行代码: {}", output.trim()),
                    format!("コードを実行しました: {}", output.trim()),
                ),
                false,
            ),
            Err(error) if is_code_execution_failure(&error) => (error, true),
            Err(error) => (
                i18n::pick(
                    format!("Failed to run code: {error}"),
                    format!("代码执行失败: {error}"),
                    format!("コードの実行に失敗しました: {error}"),
                ),
                true,
            ),
        };
        if failed {
            self.record(Activity::new(
                "command",
                &rule_title,
                &text,
                None,
                None,
                true,
                epoch(),
            ));
        } else {
            self.record(Activity::simple("command", &rule_title, &text));
        }
        self.notify(&rule_title, &text);
    }

    fn notify(&self, title: &str, body: &str) {
        if !self.settings.notify {
            return;
        }
        if let Err(error) = baleen_platform::notify(title, body) {
            let mut values = Map::new();
            values.insert("error".to_string(), Value::String(error.to_string()));
            self.store.log("Cannot notify", "error", values);
        }
    }

    fn record(&mut self, event: Activity) {
        if let Err(error) = append_history(&self.store, event) {
            let mut values = Map::new();
            values.insert("error".to_string(), Value::String(error.message));
            self.store.log("Cannot record action", "error", values);
        }
    }

    fn throttle(
        &mut self,
        row: &RuntimeRow,
        rule: Option<&Rule>,
    ) -> Result<(), Failure> {
        if self
            .limits
            .iter()
            .any(|limit| limit.pid == row.pid && limit.start == row.start)
        {
            return Err(Failure::new(i18n::pick(
                "Priority is already lowered.",
                "已降低优先级。",
                "すでに優先度を下げています。",
            )));
        }
        let limit = ProcessPolicy::lower(row, 600, rule.map(|rule| rule.id.as_str()))?;
        let mut next = self.limits.clone();
        next.push(limit.clone());
        if let Err(error) = self.store.write(&next, "limits") {
            let _ = ProcessPolicy::restore(&limit);
            return Err(error);
        }
        self.limits.push(limit);
        let text = if rule.is_none() {
            i18n::pick(
                format!(
                    "Lowered the priority of {} (PID {}) for 10 minutes.",
                    row.name, row.pid
                ),
                format!(
                    "已将 {}（PID {}）的优先级降低 10 分钟。",
                    row.name, row.pid
                ),
                format!("{}（PID {}）の優先度を10分間下げました。", row.name, row.pid),
            )
        } else {
            i18n::pick(
                format!(
                    "Applied automation and lowered the priority of {} (PID {}) for 10 minutes.",
                    row.name, row.pid
                ),
                format!(
                    "已应用自动化，并将 {}（PID {}）的优先级降低 10 分钟。",
                    row.name, row.pid
                ),
                format!(
                    "オートメーションを適用し、{}（PID {}）の優先度を10分間下げました。",
                    row.name, row.pid
                ),
            )
        };
        self.record(Activity::simple("lower", &row.owner, &text));
        Ok(())
    }

    fn release(&mut self, limit: &Limit) -> Result<(), Failure> {
        let active = limit.active();
        ProcessPolicy::restore(limit)?;
        self.limits.retain(|item| item != limit);
        if let Err(error) = self.store.write(&self.limits, "limits") {
            return Err(error);
        }
        self.record(Activity::simple(
            "reset",
            &limit.owner,
            if active {
                i18n::pick(
                    "Restored the original priority.",
                    "已恢复原来的优先级。",
                    "優先度を元に戻しました。",
                )
            } else {
                i18n::pick(
                    "The target exited or its priority was released.",
                    "对象已退出或优先级已解除。",
                    "対象が終了したか、優先度が解除されました。",
                )
            },
        ));
        Ok(())
    }

    fn clear_expired(&mut self, all: bool, rule: Option<&str>) {
        if self.limits.is_empty() {
            return;
        }
        let foreground = baleen_platform::frontmost_app().map(|app| app.pid);
        let name = foreground.and_then(|pid| {
            self.live.as_ref().and_then(|live| {
                live.rows
                    .iter()
                    .find(|row| row.pid == pid)
                    .map(|row| row.owner.clone())
            })
        });
        let prior = self.limits.clone();
        let now = epoch();
        for limit in &prior {
            let matching_rule = rule
                .map(|rule| limit.rule.as_deref() == Some(rule))
                .unwrap_or(false);
            let front = limit.rule.is_some()
                && (name.as_deref() == Some(limit.owner.as_str())
                    || self
                        .live
                        .as_ref()
                        .map(|live| {
                            live.rows.iter().any(|row| {
                                Some(row.pid) == foreground
                                    && limit.owner_id.is_some()
                                    && row
                                        .classification
                                        .as_ref()
                                        .map(|classification| {
                                            Some(classification.id.as_str())
                                                == limit.owner_id.as_deref()
                                        })
                                        .unwrap_or(false)
                            })
                        })
                        .unwrap_or(false));
            if all || matching_rule || limit.until <= now || !limit.active() || front {
                if let Err(error) = self.release(limit) {
                    let mut values = Map::new();
                    values.insert("error".to_string(), Value::String(error.message));
                    self.store.log("Cannot restore priority", "error", values);
                }
            }
        }
    }

    fn quit_rule_row(&mut self, row: &RuntimeRow) -> Result<(), Failure> {
        let app = baleen_platform::running_apps()
            .into_iter()
            .find(|app| app.pid == row.pid && !app.terminated);
        let valid = row.terminable && ProcessPolicy::valid(row.pid, row.start);
        let matching = app
            .as_ref()
            .map(|app| baleen_core::is_terminable_app(app) && app.path == row.app_path)
            .unwrap_or(false);
        if !valid || !matching {
            return Err(Failure::new(i18n::pick(
                "Could not request a normal quit. Check the app's state.",
                "无法请求正常退出。请检查应用状态。",
                "通常終了を依頼できません。アプリの状態を確認してください。",
            )));
        }
        baleen_platform::terminate_app(row.pid).map_err(|_| {
            Failure::new(i18n::pick(
                "Could not request a normal quit. Check the app's state.",
                "无法请求正常退出。请检查应用状态。",
                "通常終了を依頼できません。アプリの状態を確認してください。",
            ))
        })?;
        self.record(Activity::simple(
            "quit",
            &row.owner,
            i18n::pick(
                "Requested a normal quit. A confirmation prompt may appear if there is unsaved work.",
                "已请求正常退出。如果有未保存的工作，可能会打开确认窗口。",
                "通常終了を依頼しました。未保存の作業があると確認画面が開く場合があります。",
            ),
        ));
        Ok(())
    }
}

fn state_path(store: &LocalStore, name: &str) -> PathBuf {
    Path::new(&store.state()).join(name)
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let metadata = std::fs::metadata(path).ok()?;
    Some(FileStamp {
        modified: metadata.modified().ok(),
        len: metadata.len(),
    })
}

fn scan_modified_secs(store: &LocalStore) -> Option<i64> {
    let path = state_path(store, "scan.json");
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    modified
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_secs() as i64)
}

fn append_history(store: &LocalStore, event: Activity) -> Result<(), Failure> {
    let action = event.action.clone();
    let id = event.id.clone();
    let failed = event.failed;
    let mut next: Vec<Activity> = store.read("history")?.unwrap_or_default();
    next.insert(0, event);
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
    store.write(&next, "history")?;
    let mut values = Map::new();
    values.insert("action".to_string(), Value::String(action));
    values.insert("id".to_string(), Value::String(id));
    store.log(
        "Recorded action",
        if failed { "error" } else { "info" },
        values,
    );
    Ok(())
}

fn usage_save_due(dirty: bool, now: i64, last_save: i64) -> bool {
    dirty && (now - last_save >= 60 || now < last_save)
}

fn is_code_execution_failure(error: &str) -> bool {
    error.starts_with("Code execution failed")
        || error.starts_with("代码执行失败")
        || error.starts_with("コードの実行に失敗しました")
}

fn launch_gui() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(parent) = exe.parent() else {
        return;
    };
    #[cfg(target_os = "macos")]
    {
        let in_bundle = parent.file_name().and_then(|name| name.to_str()) == Some("MacOS")
            && parent
                .parent()
                .and_then(|path| path.file_name())
                .and_then(|name| name.to_str())
                == Some("Contents");
        if in_bundle {
            if let Some(bundle) = parent.parent().and_then(|contents| contents.parent()) {
                let _ = Command::new("/usr/bin/open")
                    .arg("-a")
                    .arg(bundle)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn();
                return;
            }
        }
    }
    let sibling = parent.join(if cfg!(target_os = "windows") {
        "Baleen.exe"
    } else {
        "Baleen"
    });
    if !sibling.is_file() {
        return;
    }
    let _ = Command::new(sibling)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::usage_save_due;

    #[test]
    fn usage_save_debounces_and_handles_clock_rollback() {
        assert!(!usage_save_due(false, 1000, 0));
        assert!(usage_save_due(true, 1000, 0));
        assert!(!usage_save_due(true, 1059, 1000));
        assert!(usage_save_due(true, 1060, 1000));
        assert!(usage_save_due(true, 500, 1000));
    }
}
