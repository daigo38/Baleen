use crate::app::UserEvent;
use crate::app::{event_values, App, ResultMessage};
use serde_json::Value;
use std::sync::atomic::Ordering;
use strata_core::storage::Kind;
use strata_core::{
    cloud_provider_for_path, delete_simulator, epoch, erase_simulator, i18n,
    initial_last_for_schedule, leaf, new_uuid, physical_directory, subpath, Activity, Discovery,
    ExternalStorage, ExternalStorageKind, Failure, Inspector, PlanMetric, Rule, RuleAction,
    RuleTrigger, SamplePoint, StorageItem,
};

impl App {
    pub(crate) fn handle_ipc(&mut self, body: &str) {
        let Ok(value) = serde_json::from_str::<Value>(body) else {
            return;
        };
        let Some(obj) = value.as_object() else {
            return;
        };
        let Some(kind) = obj.get("type").and_then(Value::as_str) else {
            return;
        };
        if kind == "ready" {
            self.ready = true;
            self.begin();
            return;
        }
        if kind == "ui-error" {
            let detail = obj
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let mut values = event_values(kind);
            if !detail.is_empty() {
                values.insert("detail".to_string(), Value::String(detail.clone()));
            }
            self.store.log("Interface error", "error", values);
            if self.testing {
                println!("UI error {detail}");
                self.exit_code = Some(4);
                return;
            }
            if self.dev_mode && !detail.is_empty() {
                eprintln!("Strata UI error: {detail}");
                self.fail(&i18n::pick(
                    format!(
                        "Could not update the display ({detail}). Close and reopen the window once."
                    ),
                    format!("无法更新显示（{detail}）。请关闭并重新打开窗口一次。"),
                    format!(
                        "表示を更新できません（{detail}）。ウインドウを一度閉じて開き直してください。"
                    ),
                ));
                return;
            }
            self.fail(i18n::pick(
                "Could not update the display. Close and reopen the window once.",
                "无法更新显示。请关闭并重新打开窗口一次。",
                "表示を更新できません。ウインドウを一度閉じて開き直してください。",
            ));
            return;
        }
        if !self.loaded {
            return;
        }
        if self.testing && !["review", "inspect", "stop-inspect", "cancel-review"].contains(&kind) {
            return;
        }
        if self.failed_to_load && !["inspect", "stop-inspect", "export", "reveal"].contains(&kind) {
            self.fail(i18n::pick(
                "Settings could not be loaded, so changes are disabled.",
                "无法加载设置，因此已停止更改操作。",
                "設定を読み込めないため、変更操作を停止しました。",
            ));
            return;
        }
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .or_else(|| obj.get("key").and_then(Value::as_str))
            .unwrap_or("")
            .to_string();
        let ids = string_array(obj.get("ids"));
        let parts = string_array(obj.get("components"));
        let result: Result<(), Failure> = (|| {
            match kind {
                "scan" => self.start_scan(),
                "cancel-scan" => {
                    self.pending_scan = false;
                    if let Some(scanner) = &self.scanner {
                        scanner.cancel();
                    }
                }
                "inspect" | "reveal" => {
                    let item = self
                        .scan
                        .as_ref()
                        .and_then(|scan| scan.items.iter().find(|item| item.id == id))
                        .cloned()
                        .ok_or_else(|| {
                            Failure::new(i18n::pick(
                                "Item not found.",
                                "找不到项目。",
                                "項目が見つかりません。",
                            ))
                        })?;
                    if kind == "inspect" {
                        self.inspect(item, parts);
                    } else {
                        let path = Inspector::resolve(&item, &parts)?;
                        strata_platform::reveal_in_file_manager(&path).map_err(|_| {
                            Failure::new(i18n::pick(
                                "Could not open the folder.",
                                "无法打开文件夹。",
                                "フォルダを開けませんでした。",
                            ))
                        })?;
                    }
                }
                "stop-inspect" => {
                    self.contents_id = None;
                    if let Some(flag) = self.inspect_cancel.take() {
                        flag.store(true, Ordering::Relaxed);
                    }
                }
                "review" => self.review(ids),
                "cancel-review" => {
                    self.reviewed.clear();
                    self.review_ticket = None;
                    self.reviewing = false;
                }
                "trash" => self.trash(ids),
                "restore" => self.restore_event(id),
                "purge" => self.confirm_purge(id),
                "sim-erase" | "sim-delete" => {
                    let udid = obj
                        .get("udid")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let name = obj
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let bytes = value_u64(obj.get("bytes")).unwrap_or(0);
                    let booted = obj.get("booted").and_then(Value::as_bool).unwrap_or(false);
                    if self.acting {
                        return Err(Failure::new(i18n::pick(
                            "Another operation is running.",
                            "正在执行其他处理。",
                            "別の処理を実行中です。",
                        )));
                    }
                    self.acting = true;
                    let action = kind.to_string();
                    let proxy = self.proxy.clone();
                    std::thread::spawn(move || {
                        let result = if action == "sim-erase" {
                            erase_simulator(&udid, &name, bytes, booted)
                        } else {
                            delete_simulator(&udid, &name, bytes, booted)
                        }
                        .map_err(|error| error.message);
                        let _ = proxy.send_event(UserEvent::SimulatorActionDone {
                            action,
                            name,
                            result,
                        });
                    });
                }
                "lower" | "reset" | "quit" => {
                    let pid = value_i64(obj.get("pid")).ok_or_else(|| {
                        Failure::new(i18n::pick(
                            "Select a process.",
                            "请选择进程。",
                            "プロセスを選んでください。",
                        ))
                    })? as i32;
                    let start = value_u64(obj.get("start")).ok_or_else(|| {
                        Failure::new(i18n::pick(
                            "Select a process.",
                            "请选择进程。",
                            "プロセスを選んでください。",
                        ))
                    })?;
                    if kind == "reset" {
                        if let Some(limit) = self
                            .limits
                            .iter()
                            .find(|limit| limit.pid == pid && limit.start == start)
                            .cloned()
                        {
                            self.release(&limit)?;
                        } else {
                            let row_present = self
                                .live
                                .as_ref()
                                .map(|live| {
                                    live.rows
                                        .iter()
                                        .any(|row| row.pid == pid && row.start == start)
                                })
                                .unwrap_or(false);
                            if !row_present {
                                return Err(Failure::new(i18n::pick(
                                    "The target process has exited.",
                                    "目标进程已结束。",
                                    "対象のプロセスは終了しました。",
                                )));
                            }
                            return Err(Failure::new(i18n::pick(
                                "This process priority has already been restored.",
                                "此进程的优先级已经恢复。",
                                "このプロセスの優先度はすでに戻っています。",
                            )));
                        }
                    } else {
                        let row = self
                            .live
                            .as_ref()
                            .and_then(|live| {
                                live.rows
                                    .iter()
                                    .find(|row| row.pid == pid && row.start == start)
                            })
                            .cloned()
                            .ok_or_else(|| {
                                Failure::new(i18n::pick(
                                    "The target process has exited.",
                                    "目标进程已结束。",
                                    "対象のプロセスは終了しました。",
                                ))
                            })?;
                        match kind {
                            "lower" => self.throttle(&row, None)?,
                            "quit" => self.quit_process(&row)?,
                            _ => {}
                        }
                    }
                    self.refresh(false, false, false);
                    self.sample();
                    let message = if kind == "quit" {
                        i18n::pick(
                            "Requested a normal quit.",
                            "已请求正常退出。",
                            "通常終了を依頼しました。",
                        )
                    } else if kind == "reset" {
                        i18n::pick(
                            "Restored the priority.",
                            "已恢复优先级。",
                            "優先度を元に戻しました。",
                        )
                    } else {
                        i18n::pick(
                            "Lowered the priority for 10 minutes.",
                            "已降低优先级 10 分钟。",
                            "優先度を10分間下げました。",
                        )
                    };
                    self.emit("done", ResultMessage::new(message, None));
                }
                "export" => {
                    let plan = match obj.get("plan") {
                        None => None,
                        Some(Value::String(raw)) => {
                            Some(PlanMetric::from_raw(raw).ok_or_else(|| {
                                Failure::new(i18n::pick(
                                    "Check the optimization target.",
                                    "请确认优化对象。",
                                    "最適化の対象を確認してください。",
                                ))
                            })?)
                        }
                        Some(_) => {
                            return Err(Failure::new(i18n::pick(
                                "Check the optimization target.",
                                "请确认优化对象。",
                                "最適化の対象を確認してください。",
                            )));
                        }
                    };
                    let format = obj
                        .get("format")
                        .and_then(Value::as_str)
                        .unwrap_or("text")
                        .to_string();
                    let ids_opt = optional_string_array(obj.get("ids"));
                    let axes_opt = optional_string_array(obj.get("axes"));
                    let tokens_opt = optional_string_array(obj.get("processes"));
                    let metric_opt = obj
                        .get("metric")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    self.export(format, ids_opt, axes_opt, tokens_opt, metric_opt, plan)?;
                }
                "copy" => {
                    let text = obj.get("text").and_then(Value::as_str).unwrap_or("");
                    if text.is_empty() || text.chars().count() > 8192 {
                        return Err(Failure::new(i18n::pick(
                            "Check the content to copy.",
                            "请确认要复制的内容。",
                            "コピーする内容を確認してください。",
                        )));
                    }
                    let mut clipboard = arboard::Clipboard::new().map_err(|_| {
                        Failure::new(i18n::pick(
                            "Could not copy to the clipboard.",
                            "无法复制到剪贴板。",
                            "クリップボードにコピーできませんでした。",
                        ))
                    })?;
                    clipboard.set_text(text.to_string()).map_err(|_| {
                        Failure::new(i18n::pick(
                            "Could not copy to the clipboard.",
                            "无法复制到剪贴板。",
                            "クリップボードにコピーできませんでした。",
                        ))
                    })?;
                    self.emit(
                        "message",
                        i18n::pick(
                            "Copied the command.",
                            "已复制命令。",
                            "コマンドをコピーしました。",
                        )
                        .to_string(),
                    );
                }
                "open-url" => {
                    let url = obj.get("url").and_then(Value::as_str).unwrap_or("");
                    if !url.starts_with("https://")
                        || url.len() > 2048
                        || url.chars().any(|c| c.is_control() || c.is_whitespace())
                    {
                        return Err(Failure::new(i18n::pick(
                            "This URL cannot be opened.",
                            "无法打开此 URL。",
                            "開ける URL ではありません。",
                        )));
                    }
                    #[cfg(target_os = "macos")]
                    let status = std::process::Command::new("/usr/bin/open").arg(url).spawn();
                    #[cfg(target_os = "windows")]
                    let status = std::process::Command::new("cmd")
                        .args(["/C", "start", "", url])
                        .spawn();
                    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                    let status = std::process::Command::new("xdg-open").arg(url).spawn();
                    status.map_err(|_| {
                        Failure::new(i18n::pick(
                            "Could not open in the browser.",
                            "无法在浏览器中打开。",
                            "ブラウザで開けませんでした。",
                        ))
                    })?;
                }
                "setting" => self.update_setting(&id, obj.get("value"))?,
                "check-update" => self.start_update_check(),
                "install-update" => self.start_update_install(),
                "add-folder" => self.add_folder(),
                "add-external-storage" => {
                    let kind = match obj.get("kind").and_then(Value::as_str).unwrap_or("ssd") {
                        "cloud" => ExternalStorageKind::Cloud,
                        _ => ExternalStorageKind::Ssd,
                    };
                    let symlink_value = obj.get("symlink").and_then(Value::as_bool);
                    let provided = obj
                        .get("path")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(|value| value.replace('\\', "/"));
                    let raw = match provided {
                        Some(path) => path,
                        None => {
                            let title = if kind == ExternalStorageKind::Ssd {
                                i18n::pick(
                                    "Choose the external SSD destination",
                                    "选择外接 SSD 的保存位置",
                                    "外付け SSD の保存先を選択",
                                )
                            } else {
                                i18n::pick(
                                    "Choose the cloud storage folder",
                                    "选择云存储文件夹",
                                    "クラウドストレージのフォルダを選択",
                                )
                            };
                            let Some(selected) =
                                rfd::FileDialog::new().set_title(title).pick_folder()
                            else {
                                return Ok(());
                            };
                            selected.to_string_lossy().replace('\\', "/")
                        }
                    };
                    let Some(path) = physical_directory(&raw) else {
                        return Err(Failure::new(i18n::pick(
                            "Could not access the selected folder. Check its location and permissions.",
                            "无法访问所选文件夹。请检查位置与访问权限。",
                            "選択したフォルダにアクセスできません。場所とアクセス権を確認してください。",
                        )));
                    };
                    let requested_name = obj
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(str::to_string);
                    let provider = if kind == ExternalStorageKind::Ssd {
                        Some("ssd".to_string())
                    } else {
                        cloud_provider_for_path(&path).map(str::to_string)
                    };
                    let mut config = self.settings.clone();
                    let storage_id = if let Some(existing) = config
                        .external_storages
                        .iter_mut()
                        .find(|storage| storage.path == path)
                    {
                        existing.kind = kind;
                        existing.provider = provider;
                        if let Some(name) = requested_name {
                            existing.name = name;
                        }
                        if let Some(symlink) = symlink_value {
                            existing.symlink = symlink;
                        }
                        existing.id.clone()
                    } else {
                        let name = requested_name.unwrap_or_else(|| {
                            let leaf_name = leaf(&path);
                            if leaf_name.is_empty() {
                                path.clone()
                            } else {
                                leaf_name
                            }
                        });
                        let symlink = symlink_value.unwrap_or(kind == ExternalStorageKind::Ssd);
                        let storage = ExternalStorage {
                            id: new_uuid(),
                            name,
                            kind,
                            path,
                            provider,
                            symlink,
                        };
                        let id = storage.id.clone();
                        config.external_storages.push(storage);
                        id
                    };
                    self.store.write(&config, "settings")?;
                    self.settings = config;
                    self.refresh(false, false, false);
                    self.emit(
                        "message",
                        i18n::pick(
                            "Registered the external storage.",
                            "已登记外部存储。",
                            "外部ストレージを登録しました。",
                        )
                        .to_string(),
                    );
                    self.emit("external-storage-added", storage_id);
                }
                "remove-external-storage" => {
                    if id.is_empty() {
                        return Err(Failure::new(i18n::pick(
                            "External storage not found.",
                            "找不到外部存储。",
                            "外部ストレージが見つかりません。",
                        )));
                    }
                    let mut config = self.settings.clone();
                    let before = config.external_storages.len();
                    config.external_storages.retain(|storage| storage.id != id);
                    if config.external_storages.len() == before {
                        return Err(Failure::new(i18n::pick(
                            "External storage not found.",
                            "找不到外部存储。",
                            "外部ストレージが見つかりません。",
                        )));
                    }
                    self.store.write(&config, "settings")?;
                    self.settings = config;
                    self.refresh(false, false, false);
                }
                "toggle-external-storage-symlink" => {
                    if id.is_empty() {
                        return Err(Failure::new(i18n::pick(
                            "External storage not found.",
                            "找不到外部存储。",
                            "外部ストレージが見つかりません。",
                        )));
                    }
                    let mut config = self.settings.clone();
                    let Some(storage) = config
                        .external_storages
                        .iter_mut()
                        .find(|storage| storage.id == id)
                    else {
                        return Err(Failure::new(i18n::pick(
                            "External storage not found.",
                            "找不到外部存储。",
                            "外部ストレージが見つかりません。",
                        )));
                    };
                    storage.symlink = obj
                        .get("symlink")
                        .and_then(Value::as_bool)
                        .unwrap_or(!storage.symlink);
                    self.store.write(&config, "settings")?;
                    self.settings = config;
                    self.refresh(false, false, false);
                }
                "offload" => {
                    let storage_id = obj.get("storageId").and_then(Value::as_str).unwrap_or("");
                    let Some(destination) = self
                        .settings
                        .external_storages
                        .iter()
                        .find(|storage| storage.id == storage_id)
                        .cloned()
                    else {
                        return Err(Failure::new(i18n::pick(
                            "The offload destination external storage was not found. Check the registered storages.",
                            "找不到转移目标的外部存储。请检查登记信息。",
                            "退避先の外部ストレージが見つかりません。登録を確認してください。",
                        )));
                    };
                    if ids.is_empty() {
                        return Err(Failure::new(i18n::pick(
                            "Select items to offload.",
                            "请选择要转移的项目。",
                            "退避する項目を選択してください。",
                        )));
                    }
                    let mut items: Vec<StorageItem> = Vec::new();
                    for item_id in &ids {
                        if items.iter().any(|existing| &existing.id == item_id) {
                            continue;
                        }
                        let Some(item) = self
                            .scan
                            .as_ref()
                            .and_then(|scan| scan.items.iter().find(|item| &item.id == item_id))
                            .cloned()
                        else {
                            return Err(Failure::new(i18n::pick(
                                "The item was not found. Check the scan results.",
                                "找不到目标。请检查扫描结果。",
                                "対象が見つかりません。スキャン結果を確認してください。",
                            )));
                        };
                        items.push(item);
                    }
                    self.start_offload(items, destination)?;
                }
                "rule" => {
                    let Some(rule_value) = obj.get("rule") else {
                        return Err(Failure::new(i18n::pick(
                            "Select an automation.",
                            "请选择自动化。",
                            "オートメーションを選択してください。",
                        )));
                    };
                    if rule_value.is_null() {
                        return Err(Failure::new(i18n::pick(
                            "Select an automation.",
                            "请选择自动化。",
                            "オートメーションを選択してください。",
                        )));
                    }
                    let mut rule: Rule = serde_json::from_value(rule_value.clone())
                        .map_err(|error| Failure::new(error.to_string()))?;
                    if !rule.valid() {
                        return Err(Failure::new(i18n::pick(
                            "Check the threshold and duration.",
                            "请确认阈值与持续时间。",
                            "しきい値と継続時間を確認してください。",
                        )));
                    }
                    let old = self.rules.iter().find(|item| item.id == rule.id).cloned();
                    let scan_items: Vec<StorageItem> = self
                        .scan
                        .as_ref()
                        .map(|scan| scan.items.clone())
                        .unwrap_or_default();
                    let live_rows = self
                        .live
                        .as_ref()
                        .map(|live| live.rows.clone())
                        .unwrap_or_default();
                    rule.bind(old.as_ref(), &scan_items, &live_rows)?;
                    let schedule_unchanged = old
                        .as_ref()
                        .map(|previous| {
                            previous.trigger == rule.trigger
                                && previous.schedule_kind == rule.schedule_kind
                                && previous.schedule_hour == rule.schedule_hour
                                && previous.schedule_minute == rule.schedule_minute
                                && previous.interval_minutes == rule.interval_minutes
                        })
                        .unwrap_or(false);
                    if schedule_unchanged || rule.trigger != RuleTrigger::Schedule {
                        rule.last = old.as_ref().and_then(|item| item.last);
                    } else {
                        rule.last = initial_last_for_schedule(&rule, epoch());
                    }
                    let mut list: Vec<Rule> = self
                        .rules
                        .iter()
                        .filter(|item| item.id != rule.id)
                        .cloned()
                        .collect();
                    list.insert(0, rule.clone());
                    self.store.write(&list, "rules")?;
                    self.rules = list;
                    self.evaluator.reset(&rule.id);
                    if rule.enabled {
                        self.ensure_agent_running();
                        self.configure_status();
                    }
                    let changed_target = old
                        .as_ref()
                        .map(|previous| {
                            previous.target != rule.target
                                || previous.owner_id != rule.owner_id
                                || previous.action_target != rule.action_target
                                || previous.action_owner != rule.action_owner
                                || previous.action_owner_id != rule.action_owner_id
                        })
                        .unwrap_or(true);
                    if !rule.enabled || changed_target || rule.action != RuleAction::Throttle {
                        self.clear_expired(false, Some(&rule.id));
                    }
                    self.record(Activity::simple(
                        "rule",
                        &rule.title(),
                        if rule.enabled {
                            i18n::pick(
                                "Enabled the automation.",
                                "已启用自动化。",
                                "オートメーションを有効にしました。",
                            )
                        } else {
                            i18n::pick(
                                "Disabled the automation.",
                                "已停止自动化。",
                                "オートメーションを停止しました。",
                            )
                        },
                    ));
                    self.refresh(false, false, false);
                    self.emit(
                        "done",
                        ResultMessage::new(
                            i18n::pick(
                                "Saved the automation.",
                                "已保存自动化。",
                                "オートメーションを保存しました。",
                            ),
                            Some("rules"),
                        ),
                    );
                    if let Some(scan) = self.scan.clone() {
                        self.handle_rules(None, Some(&scan.items));
                    }
                    if let Some(live) = self.live.clone() {
                        self.handle_rules(Some(&live), None);
                    }
                }
                "remove-rule" => {
                    let Some(rule) = self.rules.iter().find(|item| item.id == id).cloned() else {
                        return Err(Failure::new(i18n::pick(
                            "Automation not found.",
                            "找不到自动化。",
                            "オートメーションが見つかりません。",
                        )));
                    };
                    let list: Vec<Rule> = self
                        .rules
                        .iter()
                        .filter(|item| item.id != id)
                        .cloned()
                        .collect();
                    self.store.write(&list, "rules")?;
                    self.rules = list;
                    self.evaluator.reset(&id);
                    self.clear_expired(false, Some(&id));
                    self.record(Activity::simple(
                        "rule",
                        &rule.title(),
                        i18n::pick(
                            "Deleted the automation.",
                            "已删除自动化。",
                            "オートメーションを削除しました。",
                        ),
                    ));
                    self.refresh(false, false, false);
                    self.emit(
                        "done",
                        ResultMessage::new(
                            i18n::pick(
                                "Deleted the automation.",
                                "已删除自动化。",
                                "オートメーションを削除しました。",
                            ),
                            None,
                        ),
                    );
                }
                _ => {}
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.fail(&error.message);
        }
    }

    fn update_setting(&mut self, key: &str, value: Option<&Value>) -> Result<(), Failure> {
        let mut config = self.settings.clone();
        let enabled = matches!(value, Some(Value::Bool(true)));
        if key == "language" {
            let language = value
                .and_then(Value::as_str)
                .filter(|code| matches!(*code, "auto" | "en" | "zh" | "ja"))
                .ok_or_else(|| {
                    Failure::new(i18n::pick(
                        "Unsupported language setting.",
                        "不支持的语言设置。",
                        "対応していない言語設定です。",
                    ))
                })?;
            config.language = language.to_string();
        }
        match key {
            "language" => {}
            "menu" => config.menu = enabled,
            "notify" => {
                if enabled {
                    if !self.testing
                        && strata_platform::notify(
                            "Strata",
                            i18n::pick(
                                "Notifications enabled.",
                                "已启用通知。",
                                "通知を有効にしました。",
                            ),
                        )
                        .is_err()
                    {
                        self.fail(i18n::pick(
                            "Allow Strata notifications in System Settings.",
                            "请在系统设置中允许 Strata 的通知。",
                            "システム設定で Strata の通知を許可してください。",
                        ));
                        return Ok(());
                    }
                    config.notify = true;
                } else {
                    config.notify = false;
                }
            }
            "automatic-folder" => {
                let Some(path) = value.and_then(Value::as_str) else {
                    return Err(Failure::new(i18n::pick(
                        "Rescan the development folders.",
                        "请重新扫描开发文件夹。",
                        "開発フォルダを再スキャンしてください。",
                    )));
                };
                let Some(scan) = &self.scan else {
                    return Err(Failure::new(i18n::pick(
                        "Rescan the development folders.",
                        "请重新扫描开发文件夹。",
                        "開発フォルダを再スキャンしてください。",
                    )));
                };
                let known = scan
                    .discovered_folders
                    .as_ref()
                    .map(|folders| folders.iter().any(|folder| folder == path))
                    .unwrap_or(false)
                    || scan
                        .automatic_folders
                        .as_ref()
                        .map(|folders| folders.iter().any(|folder| folder == path))
                        .unwrap_or(false);
                if !known {
                    return Err(Failure::new(i18n::pick(
                        "Rescan the development folders.",
                        "请重新扫描开发文件夹。",
                        "開発フォルダを再スキャンしてください。",
                    )));
                }
                let mut selected: Vec<String> = config
                    .automatic_selection
                    .clone()
                    .unwrap_or_else(|| scan.automatic_folders.clone().unwrap_or_default());
                if selected.iter().any(|folder| folder == path) {
                    selected.retain(|folder| folder != path);
                } else {
                    if config
                        .folders
                        .iter()
                        .any(|folder| subpath(path, folder) || subpath(folder, path))
                    {
                        return Err(Failure::new(i18n::pick(
                            "This overlaps a folder that is already added.",
                            "与已添加的文件夹重叠。",
                            "追加済みのフォルダと重なります。",
                        )));
                    }
                    selected.push(path.to_string());
                }
                selected.sort();
                selected.dedup();
                config.automatic_selection = Some(selected);
            }
            "linked-folders" => {
                let Some(id) = value.and_then(Value::as_str) else {
                    return Err(Failure::new(i18n::pick(
                        "The link targets have changed. Rescan.",
                        "链接目标已变化。请重新扫描。",
                        "リンク先が変わりました。再スキャンしてください。",
                    )));
                };
                let Some(scan) = &self.scan else {
                    return Err(Failure::new(i18n::pick(
                        "The link targets have changed. Rescan.",
                        "链接目标已变化。请重新扫描。",
                        "リンク先が変わりました。再スキャンしてください。",
                    )));
                };
                let group = scan
                    .linked_folders
                    .as_ref()
                    .and_then(|groups| groups.iter().find(|group| group.id == id))
                    .cloned();
                let mut inputs: Vec<String> = scan.automatic_folders.clone().unwrap_or_default();
                inputs.extend(config.folders.iter().cloned());
                let current = Discovery::linked(&inputs, &[])
                    .into_iter()
                    .find(|group| group.id == id);
                match (group, current) {
                    (Some(group), Some(current)) if current.targets == group.targets => {
                        for target in current.targets {
                            if !config.folders.contains(&target) {
                                config.folders.push(target);
                            }
                        }
                    }
                    _ => {
                        return Err(Failure::new(i18n::pick(
                            "The link targets have changed. Rescan.",
                            "链接目标已变化。请重新扫描。",
                            "リンク先が変わりました。再スキャンしてください。",
                        )));
                    }
                }
            }
            "guardHistory" => config.guard_history = enabled,
            "autoUpdate" => config.auto_update = enabled,
            "interval" => {
                if let Some(number) = value.and_then(Value::as_i64) {
                    if [30, 60, 180, 360, 720, 1440].contains(&number) {
                        config.interval = number;
                    }
                }
            }
            "age" => {
                if let Some(number) = value.and_then(Value::as_i64) {
                    if [7, 14, 30, 60, 90, 180].contains(&number) {
                        config.age = number;
                    }
                }
            }
            "auto-pins" => config.pins = None,
            "pins" => {
                let Some(kinds) = value.and_then(Value::as_array) else {
                    return Ok(());
                };
                let mut parsed: Vec<String> = Vec::new();
                for item in kinds {
                    let Some(raw) = item.as_str() else {
                        return Ok(());
                    };
                    if Kind::from_raw(raw).is_none() {
                        return Ok(());
                    }
                    parsed.push(raw.to_string());
                }
                config.pins = Some(parsed);
            }
            "ignore" => {
                let Some(item) = value.and_then(Value::as_str) else {
                    return Ok(());
                };
                if config.ignore.iter().any(|value| value == item) {
                    config.ignore.retain(|value| value != item);
                } else if self
                    .scan
                    .as_ref()
                    .map(|scan| scan.items.iter().any(|entry| entry.id == item))
                    .unwrap_or(false)
                {
                    config.ignore.push(item.to_string());
                }
            }
            "remove-folder" => {
                let Some(path) = value.and_then(Value::as_str) else {
                    return Ok(());
                };
                config.folders.retain(|folder| folder != path);
            }
            _ => return Ok(()),
        }
        self.store.write(&config, "settings")?;
        self.settings = config;
        if key == "language" {
            i18n::set_locale(i18n::resolve_locale(&self.settings.language));
            self.refresh_language_controls();
            self.relocalize_update();
        } else {
            if key == "menu" && self.settings.menu {
                self.ensure_agent_running();
            }
            self.configure_status();
        }
        if key == "guardHistory" {
            self.guard_points = if self.settings.guard_history {
                SamplePoint::guard_history(None, epoch())
            } else {
                Vec::new()
            };
        }
        self.refresh(false, key == "guardHistory", false);
        if ["remove-folder", "automatic-folder", "linked-folders"].contains(&key) {
            self.rescan_settings();
        }
        Ok(())
    }

    pub(crate) fn rescan_settings(&mut self) {
        if self.scanner.is_some() {
            self.pending_scan = true;
            if let Some(scanner) = &self.scanner {
                scanner.cancel();
            }
        } else {
            self.start_scan();
        }
    }

    pub(crate) fn add_folder(&mut self) {
        let Some(selected) = rfd::FileDialog::new()
            .set_title(i18n::pick(
                "Add to Scan Targets",
                "添加到扫描对象",
                "スキャン対象に追加",
            ))
            .pick_folder()
        else {
            return;
        };
        let raw = selected.to_string_lossy().replace('\\', "/");
        let Some(path) = physical_directory(&raw) else {
            self.fail(i18n::pick(
                "Could not access the selected folder. Check its location and permissions.",
                "无法访问所选文件夹。请检查位置与访问权限。",
                "選択したフォルダにアクセスできません。場所とアクセス権を確認してください。",
            ));
            return;
        };
        let mut config = self.settings.clone();
        let overlaps_scan = self
            .scan
            .as_ref()
            .map(|scan| {
                scan.roots
                    .iter()
                    .any(|root| subpath(&path, root) || subpath(root, &path))
            })
            .unwrap_or(false);
        let overlaps_config = config
            .folders
            .iter()
            .any(|folder| subpath(&path, folder) || subpath(folder, &path));
        if overlaps_scan || overlaps_config {
            self.fail(i18n::pick(
                "The scan range overlaps. Choose a folder that does not overlap existing ranges.",
                "扫描范围重叠。请选择不与现有范围重叠的文件夹。",
                "スキャン範囲が重複します。既存の範囲と重ならないフォルダを選んでください。",
            ));
            return;
        }
        config.folders.push(path);
        if let Err(error) = self.store.write(&config, "settings") {
            self.fail(&error.message);
            return;
        }
        self.settings = config;
        self.refresh(false, false, false);
        self.rescan_settings();
    }
}

fn string_array(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn optional_string_array(value: Option<&Value>) -> Option<Vec<String>> {
    value.and_then(Value::as_array).map(|items| {
        items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect()
    })
}

fn value_i64(value: Option<&Value>) -> Option<i64> {
    let value = value?;
    value
        .as_i64()
        .or_else(|| value.as_u64().map(|number| number as i64))
        .or_else(|| value.as_f64().map(|number| number as i64))
}

fn value_u64(value: Option<&Value>) -> Option<u64> {
    let value = value?;
    value
        .as_u64()
        .or_else(|| value.as_i64().map(|number| number as u64))
        .or_else(|| value.as_f64().map(|number| number as u64))
}
