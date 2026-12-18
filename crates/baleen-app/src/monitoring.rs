use crate::app::{App, UserEvent};
use serde_json::{Map, Value};
use std::time::{Duration, Instant};
use baleen_core::{
    auto_scan_trigger, epoch, i18n, leaf, run_automation_script, Activity, CapacityHistory,
    Failure, FileIdentity, Limit, LiveSample, LocalStore, ProcessPolicy, Rule, RuleAction,
    RuleTrigger, RuntimeIndex, SamplePoint, ScanProgress, ScanResult, StorageItem, StorageScanner,
};

impl App {
    pub(crate) fn tick(&mut self) {
        self.check_dev_assets();
        let instant = Instant::now();
        if self.testing {
            if instant.duration_since(self.self_test_started) >= Duration::from_secs(60) {
                println!("Timeout waiting for Baleen");
                self.exit_code = Some(6);
                return;
            }
            if self.ready && self.loaded && self.failed_to_load {
                println!("State could not be loaded");
                self.exit_code = Some(2);
                return;
            }
            self.maybe_self_test_check(instant);
        }
        if !self.clock_started {
            return;
        }
        let t = epoch();
        if t / 86400 != self.last_day {
            if !self.testing {
                self.store.rotate();
                self.usage.trim(t);
            }
            self.last_day = t / 86400;
        }
        let visible = self.visible();
        if self.pending_ui_release
            && !visible
            && !self.acting
            && !self.reviewing
            && self.scanner.is_none()
        {
            if !self.testing && self.agent_running() {
                self.request_quit();
                return;
            }
            self.release_ui_memory();
        }
        let monitoring = self.settings.menu
            || self.rules.iter().any(|rule| rule.enabled)
            || !self.limits.is_empty();
        if !visible && !monitoring && (self.testing || self.failed_to_load) {
            self.last_visible = false;
            return;
        }
        let appeared = visible && !self.last_visible;
        let rate: i64 = if visible {
            3
        } else if monitoring {
            10
        } else {
            30
        };
        if !self.reading && (t - self.last_measure >= rate || t < self.last_measure || appeared) {
            self.sample();
        }
        if appeared {
            self.refresh(true, false, false);
        }
        self.last_visible = visible;
        if self.testing || self.failed_to_load {
            return;
        }
        if !self.dev_mode
            && self.ready
            && self.loaded
            && self.settings.auto_update
            && !self.update_startup_checked
        {
            self.update_startup_checked = true;
            if !self.update_busy && crate::updater::feed_url().is_some() {
                self.start_update_check();
            }
        }
        if usage_save_due(self.usage_dirty, t, self.last_usage_save) {
            let usage = self.usage.clone();
            self.save(&usage, "usage");
            self.usage_dirty = false;
            self.last_usage_save = t;
        }
        if (visible || self.needs_scan_in_background())
            && t - self.last_cache_check >= 5
            && self.scanner.is_none()
            && !self.acting
            && !self.checking_cache
            && !self.reviewing
        {
            self.last_cache_check = t;
            if let Some(version) = self.store.scan_version() {
                if self.scan_version != Some(version) {
                    self.reload_cache(version);
                }
            }
        }
        let guard_stale = t - self.last_guard >= 300 || t < self.last_guard;
        if self.settings.guard_history
            && ((visible && guard_stale)
                || (appeared
                    && self.guard_points.is_empty()
                    && (t - self.last_guard >= 5 || t < self.last_guard)))
        {
            self.request_guard_history();
        }
        if !self.acting && self.scanner.is_none() {
            let has_storage_rule = self.rules.iter().any(Rule::needs_storage_scan);
            let scan_at = self.scan.as_ref().map(|scan| scan.at).or(self.last_scan_at);
            let trigger = auto_scan_trigger(
                t,
                scan_at,
                self.last_scan_request,
                has_storage_rule,
                self.settings.interval,
            );
            if trigger.is_some() {
                self.start_scan();
            }
        }
        self.check_foreground();
    }

    fn check_dev_assets(&mut self) {
        if !self.dev_mode || self.webview.is_none() {
            return;
        }
        let Some(current) = self.assets.as_ref().and_then(|assets| assets.fingerprint()) else {
            return;
        };
        let changed = self.assets_fingerprint.is_some() && self.assets_fingerprint != Some(current);
        self.assets_fingerprint = Some(current);
        if changed {
            if let Some(webview) = &self.webview {
                self.ready = false;
                let _ = webview.evaluate_script("window.location.reload()");
            }
        }
    }

    fn maybe_self_test_check(&mut self, now: Instant) {
        if self.failed_to_load || !self.ready || !self.loaded || self.self_test_checking {
            return;
        }
        let Some(live_at) = self.self_test_live_at else {
            return;
        };
        if now.duration_since(live_at) < Duration::from_millis(1000) {
            return;
        }
        if let Some(last) = self.self_test_attempted_at {
            if now.duration_since(last) < Duration::from_millis(800) {
                return;
            }
        }
        let has_scan = self
            .scan
            .as_ref()
            .map(|scan| !scan.items.is_empty())
            .unwrap_or(false);
        let script = format!(
            r#"(() => {{
  const count = selector => document.querySelectorAll(selector).length
  if (count('.metric') !== 3 || count('.brand') !== 1 || !document.styleSheets.length) return false
  if ({has_scan} && count('.node') < 2) return false
  document.querySelector('[data-action="metric"][data-value="memory"]').click()
  if (!count('.plot') || !count('.node')) return false
  document.querySelector('[data-action="page"][data-value="plan"]').click()
  if (count('[role="tab"]') !== 3 || !count('#plan-content.memory')) return false
  for (const metric of ['cpu', 'storage']) {{
    document.getElementById('plan-tab-' + metric).click()
    if (!count('#plan-content.' + metric)) return false
  }}
  document.querySelector('[data-action="page"][data-value="rules"]').click()
  return count('.rule-template') === 6
}})()"#
        );
        self.self_test_checking = true;
        self.self_test_attempted_at = Some(now);
        let proxy = self.proxy.clone();
        let Some(webview) = &self.webview else {
            self.self_test_checking = false;
            return;
        };
        if webview
            .evaluate_script_with_callback(&script, move |result| {
                let _ = proxy.send_event(UserEvent::SelfTestResult(result));
            })
            .is_err()
        {
            self.self_test_checking = false;
        }
    }

    pub(crate) fn handle_self_test_result(&mut self, result: &str) {
        self.self_test_checking = false;
        if result == "true" {
            println!("Baleen UI, resources, live metrics, plans and rules OK");
            self.exit_code = Some(0);
            return;
        }
        if result == "false"
            && self
                .self_test_live_at
                .map(|at| at.elapsed() < Duration::from_secs(3))
                .unwrap_or(false)
        {
            return;
        }
        println!("Baleen controls unavailable: {result}");
        self.exit_code = Some(5);
    }

    pub(crate) fn check_foreground(&mut self) {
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
        if self
            .limits
            .iter()
            .any(|limit| limit.rule.is_some() && limit.owner == name)
        {
            self.clear_expired(false, None);
        }
    }

    pub(crate) fn sample(&mut self) {
        if self.reading {
            return;
        }
        self.reading = true;
        self.last_measure = epoch();
        let index = self.runtime_index.clone();
        if self.probe_tx.send(index).is_err() {
            self.reading = false;
        }
    }

    pub(crate) fn accept(&mut self, mut data: LiveSample) {
        self.reading = false;
        data.identify_apps(&self.limits);
        let first = self.live.is_none();
        let old_cpu_none = self
            .live
            .as_ref()
            .map(|live| live.cpu.is_none())
            .unwrap_or(true);
        let readings_changed = (old_cpu_none != data.cpu.is_none())
            || self.live.as_ref().map(|live| live.pressure) != Some(data.pressure);
        let at = data.at;
        self.live = Some(data.clone());
        if first {
            if self.visible() {
                self.load_icons();
            }
            self.self_test_live_at = Some(Instant::now());
        }
        if self.visible() {
            self.emit("sample", data.clone());
        }
        if self.request.is_some() {
            self.show_request();
        }
        if !self.testing && !self.failed_to_load {
            self.update_status_tray(&data);
            let last_point = self.points.last().map(|point| point.at).unwrap_or(0);
            if data.cpu.is_some() && at - last_point >= 60 {
                self.points.retain(|point| point.at > at - 86400);
                let mut point = SamplePoint::from_live(&data);
                if let Some(front) = baleen_platform::frontmost_app() {
                    if let Some(row) = data.rows.iter().find(|row| row.pid == front.pid) {
                        point.front = Some(row.owner.clone());
                    }
                }
                self.points.push(point);
                let points = self.points.clone();
                self.save(&points, "samples");
                if self.visible() {
                    self.refresh(false, true, false);
                }
            }
            self.handle_rules(Some(&data), None);
            self.clear_expired(false, None);
        }
        if self.visible()
            && (first
                || (readings_changed && at > self.last_refresh)
                || at - self.last_refresh > 30)
        {
            self.refresh(false, false, first);
        }
    }

    pub(crate) fn reload_cache(&mut self, version: FileIdentity) {
        self.checking_cache = true;
        let store = LocalStore::new(self.store.root.clone());
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let result: Result<(Option<ScanResult>, CapacityHistory), Failure> = (|| {
                let saved: Option<ScanResult> = store.read("scan")?;
                let capacity = match &saved {
                    Some(scan) => store.record_capacity(scan)?,
                    None => CapacityHistory::default(),
                };
                Ok((saved, capacity))
            })();
            match result {
                Ok((saved, capacity)) => {
                    let _ = proxy.send_event(UserEvent::CacheReloaded {
                        version,
                        saved,
                        capacity,
                    });
                }
                Err(error) => {
                    let _ = proxy.send_event(UserEvent::CacheFailed {
                        version,
                        message: error.message,
                    });
                }
            }
        });
    }

    pub(crate) fn handle_cache_reloaded(
        &mut self,
        version: FileIdentity,
        saved: Option<ScanResult>,
        capacity: CapacityHistory,
    ) {
        self.checking_cache = false;
        if self.acting
            || self.reviewing
            || self.scanner.is_some()
            || self.store.scan_version() != Some(version)
        {
            return;
        }
        self.last_scan_at = saved.as_ref().map(|scan| scan.at);
        let Some(saved) = saved else {
            return;
        };
        self.scan = Some(saved);
        self.scan_version = Some(version);
        self.runtime_index = RuntimeIndex::new(self.scan.as_ref());
        self.capacity = capacity;
        self.reviewed.clear();
        if self.visible() {
            self.load_icons();
            if let Some(scan) = self.scan.clone() {
                self.emit("scan", scan);
            }
        }
        if let Some(scan) = self.scan.clone() {
            self.handle_rules(None, Some(&scan.items));
        }
        if self.visible() {
            self.refresh(false, false, true);
        } else {
            self.release_ui_memory();
        }
    }

    pub(crate) fn start_scan(&mut self) {
        if self.testing || self.failed_to_load || self.acting || self.scanner.is_some() {
            return;
        }
        let mut worker = StorageScanner::new();
        let token = worker.cancel_token();
        self.scanner = Some(token);
        self.last_scan_request = epoch();
        let config = self.settings.clone();
        let include_defaults = self.include_default_roots;
        self.reviewed.clear();
        self.store.log("Scan started", "info", Map::new());
        let store = LocalStore::new(self.store.root.clone());
        let proxy = self.proxy.clone();
        let progress_proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let result: Result<(ScanResult, CapacityHistory, Option<FileIdentity>), Failure> =
                (|| {
                    let lease = store.acquire_scan()?;
                    let old: Option<ScanResult> = store.read("scan")?;
                    let mut result = worker.run(&config, include_defaults, &mut |progress| {
                        let _ = progress_proxy.send_event(UserEvent::ScanProgress(progress));
                    })?;
                    result.compare_with(old.as_ref());
                    if worker.cancelled() {
                        return Err(Failure::new(i18n::pick(
                            "Scan cancelled.",
                            "已取消扫描。",
                            "スキャンを中止しました。",
                        )));
                    }
                    store.write(&result, "scan")?;
                    let capacity = store.record_capacity(&result)?;
                    let version = store.scan_version();
                    let mut values = Map::new();
                    values.insert("durationMs".to_string(), Value::from(result.elapsed));
                    values.insert("files".to_string(), Value::from(result.files));
                    values.insert("skipped".to_string(), Value::from(result.skipped));
                    store.log("Scan completed", "info", values);
                    drop(lease);
                    Ok((result, capacity, version))
                })();
            match result {
                Ok((result, capacity, version)) => {
                    let _ = proxy.send_event(UserEvent::ScanFinished {
                        result: Box::new(result),
                        capacity,
                        version,
                    });
                }
                Err(error) => {
                    let cancelled = worker.cancelled();
                    if cancelled {
                        store.log("Scan cancelled", "info", Map::new());
                    }
                    let _ = proxy.send_event(UserEvent::ScanFailed {
                        cancelled,
                        message: error.message,
                    });
                }
            }
        });
    }

    pub(crate) fn handle_scan_finished(
        &mut self,
        result: ScanResult,
        capacity: CapacityHistory,
        version: Option<FileIdentity>,
    ) {
        self.last_scan_at = Some(result.at);
        self.scan = Some(result);
        self.runtime_index = RuntimeIndex::new(self.scan.as_ref());
        self.scan_version = version;
        self.capacity = capacity;
        self.finish_scan();
        if self.visible() {
            self.load_icons();
            if let Some(scan) = self.scan.clone() {
                self.emit("scan", scan);
            }
        }
        if let Some(scan) = self.scan.clone() {
            self.handle_rules(None, Some(&scan.items));
        }
        if self.visible() {
            self.refresh(false, false, true);
        } else {
            self.release_ui_memory();
        }
    }

    pub(crate) fn finish_scan(&mut self) {
        self.last_progress = None;
        self.scanner = None;
        if self.visible() {
            self.emit("progress", Option::<ScanProgress>::None);
        }
        if self.pending_scan {
            self.pending_scan = false;
            self.start_scan();
        }
    }

    pub(crate) fn handle_rules(
        &mut self,
        sample: Option<&LiveSample>,
        items: Option<&[StorageItem]>,
    ) {
        if self.testing || self.failed_to_load {
            return;
        }
        let now = epoch();
        let mut updated = false;
        for index in 0..self.rules.len() {
            let rule: Rule = self.rules[index].clone();
            if !rule.enabled {
                continue;
            }
            let Some(mut message) = self
                .evaluator
                .check(&rule, sample, items, &self.points, now)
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
                                " 正在前台使用，因此未更改优先级。",
                                " 前面で使用中のため優先度は変更していません。",
                            ));
                        } else {
                            let candidates: Vec<_> = snapshot
                                .rows
                                .iter()
                                .filter(|row| {
                                    rule.matches_action_row(row) && row.adjustable && !row.limited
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
                                                " 已降低优先级 10 分钟。",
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
                                " 正在前台使用，因此跳过了退出。",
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
                                    " No process could be quit.",
                                    " 找不到可退出的进程。",
                                    " 終了できるプロセスが見つかりませんでした。",
                                ));
                            } else {
                                let mut quit_any = false;
                                let mut last_error: Option<String> = None;
                                for row in rows {
                                    match self.quit_process(&row) {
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
                                        " No process could be quit.",
                                        " 找不到可退出的进程。",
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
                            " Skipped automatic cleanup because another operation is running.",
                            " 正在执行其他处理，因此跳过了自动整理。",
                            " 別の処理が実行中のため自動整理を見送りました。",
                        ));
                    } else {
                        let matched: Vec<StorageItem> = self
                            .scan
                            .as_ref()
                            .map(|scan| {
                                scan.items
                                    .iter()
                                    .filter(|item| rule.matches_action_item(item, now))
                                    .cloned()
                                    .collect()
                            })
                            .unwrap_or_default();
                        if matched.is_empty() {
                            message.push_str(i18n::pick(
                                " No items could be moved to Trash.",
                                " 没有可移到废纸篓的目标。",
                                " ゴミ箱へ移動できる対象はありませんでした。",
                            ));
                        } else {
                            let count = matched.len();
                            self.auto_trash(rule.title(), matched);
                            message.push_str(&i18n::pick(
                                format!(" Started moving {count} items to Trash."),
                                format!(" 已开始将 {count} 项移到废纸篓。"),
                                format!(" 対象 {count} 件のゴミ箱への移動を開始しました。"),
                            ));
                        }
                    }
                }
                RuleAction::Delete => {
                    if self.acting || self.scanner.is_some() {
                        message.push_str(i18n::pick(
                            " Skipped automatic deletion because another operation is running.",
                            " 正在执行其他处理，因此跳过了自动删除。",
                            " 別の処理が実行中のため自動削除を見送りました。",
                        ));
                    } else {
                        let matched: Vec<StorageItem> = self
                            .scan
                            .as_ref()
                            .map(|scan| {
                                scan.items
                                    .iter()
                                    .filter(|item| rule.matches_action_item(item, now))
                                    .cloned()
                                    .collect()
                            })
                            .unwrap_or_default();
                        if matched.is_empty() {
                            message.push_str(i18n::pick(
                                " No items could be permanently deleted.",
                                " 没有可彻底删除的目标。",
                                " 完全に削除できる対象はありませんでした。",
                            ));
                        } else {
                            let count = matched.len();
                            self.auto_delete(rule.title(), matched);
                            message.push_str(&i18n::pick(
                                format!(" Started permanently deleting {count} items."),
                                format!(" 已开始彻底删除 {count} 项。"),
                                format!(" 対象 {count} 件の完全削除を開始しました。"),
                            ));
                        }
                    }
                }
                RuleAction::Command => {
                    let script = rule.action_command.clone().unwrap_or_default();
                    if script.trim().is_empty() {
                        message.push_str(i18n::pick(
                            " No code to run.",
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
                            let pairs: Vec<(&str, &str)> = envs
                                .iter()
                                .map(|(key, value)| (*key, value.as_str()))
                                .collect();
                            let result = run_automation_script(&script, &pairs, 60)
                                .map_err(|error| error.message);
                            let _ = proxy.send_event(UserEvent::CommandDone { rule_title, result });
                        });
                        command_spawned = true;
                    }
                }
            }
            self.rules[index].last = Some(now);
            if !command_spawned {
                self.record(Activity::simple("alert", &rule.title(), &message));
                if self.visible() {
                    self.emit("message", format!("{} · {}", rule.title(), message));
                }
                self.notify(&rule.title(), &message);
            }
            updated = true;
        }
        if updated {
            let rules = self.rules.clone();
            self.save(&rules, "rules");
            if self.visible() {
                self.refresh(false, false, false);
            }
        }
    }

    pub(crate) fn handle_command_done(
        &mut self,
        rule_title: String,
        result: Result<String, String>,
    ) {
        let (text, failed) = match result {
            Ok(output) if output.trim().is_empty() => (
                i18n::pick("Code executed.", "已执行代码。", "コードを実行しました。").to_string(),
                false,
            ),
            Ok(output) => (
                i18n::pick(
                    format!("Code executed: {}", output.trim()),
                    format!("已执行代码：{}", output.trim()),
                    format!("コードを実行しました: {}", output.trim()),
                ),
                false,
            ),
            Err(error)
                if error.starts_with("コード")
                    || error.starts_with("Could not")
                    || error.starts_with("Code execution")
                    || error.starts_with("无法")
                    || error.starts_with("代码") =>
            {
                (error, true)
            }
            Err(error) => (
                i18n::pick(
                    format!("Code execution failed: {error}"),
                    format!("代码执行失败：{error}"),
                    format!("コードの実行に失敗しました: {error}"),
                ),
                true,
            ),
        };
        self.record(Activity::new(
            "command",
            &rule_title,
            &text,
            None,
            None,
            failed,
            epoch(),
        ));
        if self.visible() {
            self.emit("message", format!("{rule_title} · {text}"));
        }
        self.notify(&rule_title, &text);
        self.refresh(false, false, false);
    }

    pub(crate) fn notify(&mut self, title: &str, body: &str) {
        if !self.settings.notify || self.testing {
            return;
        }
        if baleen_platform::notify(title, body).is_err() {
            self.fail(i18n::pick(
                "Could not send the notification. Check notification permissions in System Settings.",
                "无法发送通知。请在系统设置中检查通知权限。",
                "通知を送れません。システム設定で通知の許可を確認してください。",
            ));
        }
    }

    pub(crate) fn clear_expired(&mut self, all: bool, rule: Option<&str>) {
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
                if let Err(error) = self.release(&limit) {
                    self.fail(&error.message);
                }
            }
        }
        if prior != self.limits && self.visible() {
            self.refresh(false, false, false);
        }
    }

    pub(crate) fn recover_limits(&mut self) {
        self.clear_expired(true, None);
    }

    pub(crate) fn release(&mut self, limit: &Limit) -> Result<(), Failure> {
        let active = limit.active();
        ProcessPolicy::restore(limit)?;
        self.limits.retain(|item| item != limit);
        let limits = self.limits.clone();
        self.save(&limits, "limits");
        self.record(Activity::simple(
            "reset",
            &limit.owner,
            if active {
                i18n::pick(
                    "Restored the priority.",
                    "已恢复优先级。",
                    "優先度を元に戻しました。",
                )
            } else {
                i18n::pick(
                    "The target exited or the priority was cleared.",
                    "目标已结束或优先级已解除。",
                    "対象が終了したか、優先度が解除されました。",
                )
            },
        ));
        Ok(())
    }

    pub(crate) fn throttle(
        &mut self,
        row: &baleen_core::RuntimeRow,
        rule: Option<&Rule>,
    ) -> Result<(), Failure> {
        if self
            .limits
            .iter()
            .any(|limit| limit.pid == row.pid && limit.start == row.start)
        {
            return Err(Failure::new(i18n::pick(
                "Already lowered the priority.",
                "已经降低了优先级。",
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
        let prefix = if rule.is_none() {
            ""
        } else {
            i18n::pick(
                "Applied the automation and ",
                "应用自动化，",
                "オートメーションを適用し、",
            )
        };
        let summary = i18n::pick(
            format!(
                "{prefix}lowered the priority of {} (PID {}) for 10 minutes.",
                row.name, row.pid
            ),
            format!(
                "{prefix}已将 {}（PID {}）的优先级降低 10 分钟。",
                row.name, row.pid
            ),
            format!(
                "{prefix}{}（PID {}）の優先度を10分間下げました。",
                row.name, row.pid
            ),
        );
        self.record(Activity::simple("lower", &row.owner, &summary));
        Ok(())
    }

    pub(crate) fn quit_process(&mut self, row: &baleen_core::RuntimeRow) -> Result<(), Failure> {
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
                "Could not request a normal quit. Check the app state.",
                "无法请求正常退出。请检查应用状态。",
                "通常終了を依頼できません。アプリの状態を確認してください。",
            )));
        }
        baleen_platform::terminate_app(row.pid).map_err(|_| {
            Failure::new(i18n::pick(
                "Could not request a normal quit. Check the app state.",
                "无法请求正常退出。请检查应用状态。",
                "通常終了を依頼できません。アプリの状態を確認してください。",
            ))
        })?;
        self.record(Activity::simple(
            "quit",
            &row.owner,
            i18n::pick(
                "Requested a normal quit. A confirmation prompt may appear if there is unsaved work.",
                "已请求正常退出。如有未保存的工作，可能会弹出确认界面。",
                "通常終了を依頼しました。未保存の作業があると確認画面が開く場合があります。",
            ),
        ));
        let proxy = self.proxy.clone();
        let pid = row.pid;
        let start = row.start;
        let owner = row.owner.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(4));
            let _ = proxy.send_event(UserEvent::QuitCheck { pid, start, owner });
        });
        Ok(())
    }
}

fn usage_save_due(dirty: bool, now: i64, last_save: i64) -> bool {
    dirty && (now - last_save >= 60 || now < last_save)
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
