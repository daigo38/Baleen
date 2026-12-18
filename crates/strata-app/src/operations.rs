use crate::app::{App, ResultMessage, UserEvent};
use ahash::AHashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use strata_core::{
    compact, epoch, i18n, new_uuid, number, Activity, CleanupService, DeleteAction,
    ExternalStorage, ExternalStorageKind, Failure, Inspector, LocalStore, OffloadOutcome,
    OffloadService, PlanMetric, ProcessDimension, Report, ReportOptions, Review, StorageDimension,
    StorageItem,
};

impl App {
    pub(crate) fn review(&mut self, ids: Vec<String>) {
        if ids.is_empty() || self.scanner.is_some() || self.acting || self.reviewing {
            self.fail(i18n::pick(
                "Wait for the scan or current operation to finish, then try again.",
                "请在扫描或正在进行的处理结束后再试。",
                "スキャンまたは実行中の処理が終わってからお試しください。",
            ));
            return;
        }
        let keys: AHashSet<String> = ids.iter().cloned().collect();
        let items: Vec<StorageItem> = self
            .scan
            .as_ref()
            .map(|scan| {
                scan.items
                    .iter()
                    .filter(|item| keys.contains(&item.id))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        if keys.len() != items.len() {
            self.fail(i18n::pick(
                "The item was not found. Check the scan results.",
                "找不到目标。请检查扫描结果。",
                "対象が見つかりません。スキャン結果を確認してください。",
            ));
            return;
        }
        self.reviewed.clear();
        let ticket = new_uuid();
        self.review_ticket = Some(ticket.clone());
        self.reviewing = true;
        let stamp = self.scan.as_ref().map(|scan| scan.at);
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let result = CleanupService::new().review(&items);
            let _ = proxy.send_event(UserEvent::ReviewReady {
                ticket,
                stamp,
                items,
                result,
            });
        });
    }

    pub(crate) fn handle_review_ready(
        &mut self,
        ticket: String,
        stamp: Option<i64>,
        items: Vec<StorageItem>,
        result: Review,
    ) {
        if self.review_ticket.as_deref() != Some(ticket.as_str()) {
            return;
        }
        self.review_ticket = None;
        self.reviewing = false;
        if self.scan.as_ref().map(|scan| scan.at) != stamp || self.scanner.is_some() {
            self.fail(i18n::pick(
                "The measurements have changed. Select the items again.",
                "测量结果已变化。请重新选择目标。",
                "計測結果が変わりました。対象を選び直してください。",
            ));
            return;
        }
        let allowed = result.can_proceed && result.allowed();
        self.reviewed = if allowed { items } else { Vec::new() };
        self.emit("review", result);
    }

    pub(crate) fn trash(&mut self, ids: Vec<String>) {
        let matches_reviewed = !ids.is_empty()
            && ids.len() == self.reviewed.len()
            && ids
                .iter()
                .zip(self.reviewed.iter())
                .all(|(left, right)| left == &right.id);
        if self.acting
            || self.reviewing
            || self.scanner.is_some()
            || !matches_reviewed
            || self.testing
        {
            self.fail(i18n::pick(
                "Review the items and their impact again.",
                "请再次确认目标与影响。",
                "対象と影響をもう一度確認してください。",
            ));
            return;
        }
        self.acting = true;
        let files = std::mem::take(&mut self.reviewed);
        let store = LocalStore::new(self.store.root.clone());
        let version = self.scan_version;
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let lease = match store.acquire_scan() {
                Ok(lease) => lease,
                Err(error) => {
                    let _ = proxy.send_event(UserEvent::TrashFailed(error.message));
                    return;
                }
            };
            if store.scan_version() != version {
                let _ = proxy.send_event(UserEvent::TrashFailed(
                    i18n::pick(
                        "Another scan has completed. Review the items again.",
                        "另一项扫描已完成。请重新确认目标。",
                        "別のスキャンが完了しました。対象を再確認してください。",
                    )
                    .to_string(),
                ));
                return;
            }
            let cleaner = CleanupService::new();
            let mut moved: Vec<String> = Vec::new();
            let mut failures: Vec<String> = Vec::new();
            let mut history_available = true;
            for item in files {
                let journal_proxy = proxy.clone();
                let result = cleaner.send_with_journal(&item, |event| {
                    let (reply, receiver) = std::sync::mpsc::channel();
                    if journal_proxy
                        .send_event(UserEvent::AppendHistory {
                            event: event.clone(),
                            reply,
                        })
                        .is_err()
                    {
                        return Err(Failure::new(i18n::pick(
                            "Could not save the history.",
                            "无法保存历史。",
                            "履歴を保存できません。",
                        )));
                    }
                    match receiver.recv() {
                        Ok(Ok(())) => Ok(()),
                        Ok(Err(error)) => Err(error),
                        Err(_) => Err(Failure::new(i18n::pick(
                            "Could not save the history.",
                            "无法保存历史。",
                            "履歴を保存できません。",
                        ))),
                    }
                });
                match result {
                    Ok(_) => {
                        moved.push(item.id.clone());
                    }
                    Err(error) => {
                        failures.push(error.message.clone());
                        let event = Activity::new(
                            "trash",
                            &item.name,
                            &error.message,
                            None,
                            None,
                            true,
                            epoch(),
                        );
                        let (reply, receiver) = std::sync::mpsc::channel();
                        let sent = proxy
                            .send_event(UserEvent::AppendHistory { event, reply })
                            .is_ok();
                        let stored = sent && matches!(receiver.recv(), Ok(Ok(())));
                        if !stored {
                            history_available = false;
                            break;
                        }
                    }
                }
            }
            drop(lease);
            let _ = proxy.send_event(UserEvent::TrashDone {
                moved,
                failures,
                history_available,
            });
        });
    }

    pub(crate) fn start_offload(
        &mut self,
        items: Vec<StorageItem>,
        destination: ExternalStorage,
    ) -> Result<(), Failure> {
        if items.is_empty() {
            return Err(Failure::new(i18n::pick(
                "Select items to offload.",
                "请选择要转移的项目。",
                "退避する項目を選択してください。",
            )));
        }
        if self.acting || self.reviewing {
            return Err(Failure::new(i18n::pick(
                "Another operation is running.",
                "正在执行其他处理。",
                "別の処理を実行中です。",
            )));
        }
        if self.scanner.is_some() {
            return Err(Failure::new(i18n::pick(
                "Try again after the scan finishes.",
                "请在扫描结束后再试。",
                "スキャンが終わってからお試しください。",
            )));
        }
        if self.testing {
            return Err(Failure::new(i18n::pick(
                "This operation is not available.",
                "此操作不可用。",
                "この操作は利用できません。",
            )));
        }
        self.acting = true;
        let destination_name = destination.name.clone();
        let destination_kind = destination.kind.clone();
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let outcome = OffloadService::new().offload_items(&items, &destination, |event| {
                let (reply, receiver) = std::sync::mpsc::channel();
                if proxy
                    .send_event(UserEvent::AppendHistory {
                        event: event.clone(),
                        reply,
                    })
                    .is_err()
                {
                    return Err(Failure::new(i18n::pick(
                        "Could not save the history.",
                        "无法保存历史。",
                        "履歴を保存できません。",
                    )));
                }
                match receiver.recv() {
                    Ok(Ok(())) => Ok(()),
                    Ok(Err(error)) => Err(error),
                    Err(_) => Err(Failure::new(i18n::pick(
                        "Could not save the history.",
                        "无法保存历史。",
                        "履歴を保存できません。",
                    ))),
                }
            });
            let _ = proxy.send_event(UserEvent::OffloadDone {
                destination_name,
                destination_kind,
                outcome,
            });
        });
        Ok(())
    }

    pub(crate) fn handle_offload_done(
        &mut self,
        destination_name: &str,
        destination_kind: ExternalStorageKind,
        outcome: OffloadOutcome,
    ) {
        self.acting = false;
        if !outcome.moved_ids.is_empty() {
            if let Some(scan) = &mut self.scan {
                scan.comparison = None;
                scan.items
                    .retain(|item| !outcome.moved_ids.contains(&item.id));
            }
            if let Some(scan) = self.scan.clone() {
                self.save(&scan, "scan");
                self.scan_version = self.store.scan_version();
                self.emit("scan", scan);
            }
        }
        self.refresh(false, false, false);
        let moved = outcome.moved_ids.len();
        let failed = outcome.failed;
        let message = if outcome.history_error {
            i18n::pick(
                format!(
                    "Could not write to the history, so the remaining offload was stopped. {moved} items were offloaded."
                ),
                format!(
                    "无法写入历史，因此已中止剩余的转移。已转移 {moved} 项。"
                ),
                format!(
                    "履歴に書き込めなかったため、残りの退避を中止しました。{} 件を退避しました。",
                    moved
                ),
            )
        } else if destination_kind == ExternalStorageKind::Cloud && moved > 0 {
            if outcome.pending_sync == 0 && outcome.evicted > 0 && failed == 0 {
                i18n::pick(
                    format!(
                        "{moved} items offloaded to {destination_name} and local copies released ({}).",
                        number(outcome.moved_bytes)
                    ),
                    format!(
                        "已将 {moved} 项转移到 {destination_name}，并释放了本地副本（{}）。",
                        number(outcome.moved_bytes)
                    ),
                    format!(
                        "{} 件を{}へ退避し、ローカル複製を解放しました（{}）。",
                        moved,
                        destination_name,
                        number(outcome.moved_bytes)
                    ),
                )
            } else if failed == 0 {
                i18n::pick(
                    format!(
                        "{moved} items moved to {destination_name} ({}). Local copies will be released once upload completes, increasing internal SSD free space.",
                        number(outcome.moved_bytes)
                    ),
                    format!(
                        "已将 {moved} 项移动到 {destination_name}（{}）。上传完成后释放本地副本，可增加内置 SSD 的可用空间。",
                        number(outcome.moved_bytes)
                    ),
                    format!(
                        "{} 件を{}へ移動しました（{}）。アップロード完了後にローカル複製が解放されると内蔵 SSD の空きが増えます。",
                        moved,
                        destination_name,
                        number(outcome.moved_bytes)
                    ),
                )
            } else {
                i18n::pick(
                    format!(
                        "{moved} items moved to {destination_name} ({}). Free space increases after upload completes. {failed} items could not be offloaded.",
                        number(outcome.moved_bytes)
                    ),
                    format!(
                        "已将 {moved} 项移动到 {destination_name}（{}）。上传完成后可用空间会增加。{failed} 项无法转移。",
                        number(outcome.moved_bytes)
                    ),
                    format!(
                        "{} 件を{}へ移動しました（{}）。アップロード完了後に空きが増えます。{} 件は退避できませんでした。",
                        moved,
                        destination_name,
                        number(outcome.moved_bytes),
                        failed
                    ),
                )
            }
        } else if moved == 0 && failed > 0 {
            outcome.failures.first().cloned().unwrap_or_else(|| {
                i18n::pick("Could not offload.", "无法转移。", "退避できませんでした。").to_string()
            })
        } else if failed == 0 {
            i18n::pick(
                format!(
                    "{moved} items offloaded to {destination_name} ({}).",
                    number(outcome.moved_bytes)
                ),
                format!(
                    "已将 {moved} 项转移到 {destination_name}（{}）。",
                    number(outcome.moved_bytes)
                ),
                format!(
                    "{} 件を{}へ退避しました（{}）。",
                    moved,
                    destination_name,
                    number(outcome.moved_bytes)
                ),
            )
        } else {
            i18n::pick(
                format!(
                    "{moved} items offloaded to {destination_name} ({}). {failed} items could not be offloaded.",
                    number(outcome.moved_bytes)
                ),
                format!(
                    "已将 {moved} 项转移到 {destination_name}（{}）。{failed} 项无法转移。",
                    number(outcome.moved_bytes)
                ),
                format!(
                    "{} 件を{}へ退避しました（{}）。{} 件は退避できませんでした。",
                    moved,
                    destination_name,
                    number(outcome.moved_bytes),
                    failed
                ),
            )
        };
        self.emit("done", ResultMessage::new(message, None));
    }

    pub(crate) fn auto_trash(&mut self, rule_title: String, items: Vec<StorageItem>) {
        if items.is_empty() || self.acting || self.scanner.is_some() || self.testing {
            return;
        }
        self.acting = true;
        let total = items.len();
        let store = LocalStore::new(self.store.root.clone());
        let version = self.scan_version;
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let lease = match store.acquire_scan() {
                Ok(lease) => lease,
                Err(error) => {
                    let _ = proxy.send_event(UserEvent::AutoTrashDone {
                        rule_title,
                        moved_ids: Vec::new(),
                        moved_bytes: 0,
                        failed: total,
                        history_error: false,
                        error: Some(error.message),
                    });
                    return;
                }
            };
            if store.scan_version() != version {
                let _ = proxy.send_event(UserEvent::AutoTrashDone {
                    rule_title,
                    moved_ids: Vec::new(),
                    moved_bytes: 0,
                    failed: total,
                    history_error: false,
                    error: Some(
                        i18n::pick(
                            "Skipped automatic cleanup because another scan has completed.",
                            "由于另一项扫描已完成，已跳过自动整理。",
                            "別のスキャンが完了したため自動整理を見送りました。",
                        )
                        .to_string(),
                    ),
                });
                return;
            }
            let cleaner = CleanupService::new();
            let mut moved_ids: Vec<String> = Vec::new();
            let mut moved_bytes: u64 = 0;
            let mut failed = 0usize;
            let mut history_error = false;
            for item in items {
                let journal_proxy = proxy.clone();
                let result = cleaner.send_with_journal(&item, |event| {
                    let (reply, receiver) = std::sync::mpsc::channel();
                    if journal_proxy
                        .send_event(UserEvent::AppendHistory {
                            event: event.clone(),
                            reply,
                        })
                        .is_err()
                    {
                        return Err(Failure::new(i18n::pick(
                            "Could not save the history.",
                            "无法保存历史。",
                            "履歴を保存できません。",
                        )));
                    }
                    match receiver.recv() {
                        Ok(Ok(())) => Ok(()),
                        Ok(Err(error)) => Err(error),
                        Err(_) => Err(Failure::new(i18n::pick(
                            "Could not save the history.",
                            "无法保存历史。",
                            "履歴を保存できません。",
                        ))),
                    }
                });
                match result {
                    Ok(_) => {
                        moved_ids.push(item.id.clone());
                        moved_bytes += item.bytes;
                    }
                    Err(error) => {
                        failed += 1;
                        let event = Activity::new(
                            "trash",
                            &item.name,
                            &error.message,
                            None,
                            None,
                            true,
                            epoch(),
                        );
                        let (reply, receiver) = std::sync::mpsc::channel();
                        let sent = proxy
                            .send_event(UserEvent::AppendHistory { event, reply })
                            .is_ok();
                        let stored = sent && matches!(receiver.recv(), Ok(Ok(())));
                        if !stored {
                            history_error = true;
                            break;
                        }
                    }
                }
            }
            drop(lease);
            let _ = proxy.send_event(UserEvent::AutoTrashDone {
                rule_title,
                moved_ids,
                moved_bytes,
                failed,
                history_error,
                error: None,
            });
        });
    }

    pub(crate) fn auto_delete(&mut self, rule_title: String, items: Vec<StorageItem>) {
        if items.is_empty() || self.acting || self.scanner.is_some() || self.testing {
            return;
        }
        self.acting = true;
        let total = items.len();
        let store = LocalStore::new(self.store.root.clone());
        let version = self.scan_version;
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let lease = match store.acquire_scan() {
                Ok(lease) => lease,
                Err(error) => {
                    let _ = proxy.send_event(UserEvent::AutoDeleteDone {
                        rule_title,
                        deleted_ids: Vec::new(),
                        deleted_bytes: 0,
                        failed: total,
                        history_error: false,
                        error: Some(error.message),
                    });
                    return;
                }
            };
            if store.scan_version() != version {
                let _ = proxy.send_event(UserEvent::AutoDeleteDone {
                    rule_title,
                    deleted_ids: Vec::new(),
                    deleted_bytes: 0,
                    failed: total,
                    history_error: false,
                    error: Some(
                        i18n::pick(
                            "Skipped automatic deletion because another scan has completed.",
                            "由于另一项扫描已完成，已跳过自动删除。",
                            "別のスキャンが完了したため自動削除を見送りました。",
                        )
                        .to_string(),
                    ),
                });
                return;
            }
            let outcome = DeleteAction::new().delete_items(&items, |event| {
                let (reply, receiver) = std::sync::mpsc::channel();
                if proxy
                    .send_event(UserEvent::AppendHistory {
                        event: event.clone(),
                        reply,
                    })
                    .is_err()
                {
                    return Err(Failure::new(i18n::pick(
                        "Could not save the history.",
                        "无法保存历史。",
                        "履歴を保存できません。",
                    )));
                }
                match receiver.recv() {
                    Ok(Ok(())) => Ok(()),
                    Ok(Err(error)) => Err(error),
                    Err(_) => Err(Failure::new(i18n::pick(
                        "Could not save the history.",
                        "无法保存历史。",
                        "履歴を保存できません。",
                    ))),
                }
            });
            drop(lease);
            let _ = proxy.send_event(UserEvent::AutoDeleteDone {
                rule_title,
                deleted_ids: outcome.deleted_ids,
                deleted_bytes: outcome.deleted_bytes,
                failed: outcome.failed,
                history_error: outcome.history_error,
                error: None,
            });
        });
    }

    pub(crate) fn handle_auto_delete_done(
        &mut self,
        rule_title: String,
        deleted_ids: Vec<String>,
        deleted_bytes: u64,
        failed: usize,
        history_error: bool,
        error: Option<String>,
    ) {
        self.acting = false;
        if !deleted_ids.is_empty() {
            if let Some(scan) = &mut self.scan {
                scan.comparison = None;
                scan.items.retain(|item| !deleted_ids.contains(&item.id));
            }
            if let Some(scan) = self.scan.clone() {
                self.save(&scan, "scan");
                self.scan_version = self.store.scan_version();
                self.emit("scan", scan);
            }
        }
        self.refresh(false, false, false);
        if let Some(message) = error {
            let text = i18n::pick(
                format!("Could not run automatic deletion. {message}"),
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
            if self.visible() {
                self.emit("message", format!("{rule_title} · {text}"));
            }
            self.notify(&rule_title, &text);
            return;
        }
        let deleted = deleted_ids.len();
        let text = if history_error {
            i18n::pick(
                format!(
                    "Permanently deleted {deleted} items, but stopped the remaining operation because the history could not be written."
                ),
                format!(
                    "已彻底删除 {deleted} 项，但无法写入历史，因此已中止剩余处理。"
                ),
                format!(
                    "{deleted} 件を完全に削除しましたが、履歴に書き込めないため残りの処理を中止しました。"
                ),
            )
        } else if failed == 0 {
            i18n::pick(
                format!(
                    "Permanently deleted {deleted} items ({}).",
                    number(deleted_bytes)
                ),
                format!("已彻底删除 {deleted} 项（{}）。", number(deleted_bytes)),
                format!(
                    "{} 件を完全に削除しました（{}）。",
                    deleted,
                    number(deleted_bytes)
                ),
            )
        } else {
            i18n::pick(
                format!("Permanently deleted {deleted} items and skipped {failed}."),
                format!("已彻底删除 {deleted} 项，跳过 {failed} 项。"),
                format!(
                    "{} 件を完全に削除し、{} 件を見送りました。",
                    deleted, failed
                ),
            )
        };
        self.record(if history_error {
            Activity::new("delete", &rule_title, &text, None, None, true, epoch())
        } else {
            Activity::simple("delete", &rule_title, &text)
        });
        if self.visible() {
            self.emit("message", format!("{rule_title} · {text}"));
        }
        self.notify(&rule_title, &text);
        if !deleted_ids.is_empty() {
            self.start_scan();
        }
    }

    pub(crate) fn handle_auto_trash_done(
        &mut self,
        rule_title: String,
        moved_ids: Vec<String>,
        moved_bytes: u64,
        failed: usize,
        history_error: bool,
        error: Option<String>,
    ) {
        self.acting = false;
        if !moved_ids.is_empty() {
            if let Some(scan) = &mut self.scan {
                scan.comparison = None;
                scan.items.retain(|item| !moved_ids.contains(&item.id));
            }
            if let Some(scan) = self.scan.clone() {
                self.save(&scan, "scan");
                self.scan_version = self.store.scan_version();
                self.emit("scan", scan);
            }
        }
        self.refresh(false, false, false);
        if let Some(message) = error {
            let text = i18n::pick(
                format!("Could not run automatic cleanup. {message}"),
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
            if self.visible() {
                self.emit("message", format!("{rule_title} · {text}"));
            }
            self.notify(&rule_title, &text);
            return;
        }
        let moved = moved_ids.len();
        let text = if history_error {
            i18n::pick(
                format!(
                    "Moved {moved} items to Trash, but stopped the remaining operation because the history could not be written."
                ),
                format!(
                    "已将 {moved} 项移到废纸篓，但无法写入历史，因此已中止剩余操作。"
                ),
                format!(
                    "{moved} 件をゴミ箱に移動しましたが、履歴に書き込めないため残りの処理を中止しました。"
                ),
            )
        } else if failed == 0 {
            i18n::pick(
                format!("Moved {moved} items to Trash ({}).", number(moved_bytes)),
                format!("已将 {moved} 项移到废纸篓（{}）。", number(moved_bytes)),
                format!(
                    "{} 件をゴミ箱に移動しました（{}）。",
                    moved,
                    number(moved_bytes)
                ),
            )
        } else {
            i18n::pick(
                format!("Moved {moved} items to Trash and skipped {failed}."),
                format!("已将 {moved} 项移到废纸篓，跳过 {failed} 项。"),
                format!(
                    "{} 件をゴミ箱に移動し、{} 件を見送りました。",
                    moved, failed
                ),
            )
        };
        self.record(if history_error {
            Activity::new("trash", &rule_title, &text, None, None, true, epoch())
        } else {
            Activity::simple("trash", &rule_title, &text)
        });
        if self.visible() {
            self.emit("message", format!("{rule_title} · {text}"));
        }
        self.notify(&rule_title, &text);
        if !moved_ids.is_empty() {
            self.start_scan();
        }
    }

    pub(crate) fn handle_trash_done(
        &mut self,
        moved: Vec<String>,
        failures: Vec<String>,
        history_available: bool,
    ) {
        self.acting = false;
        if !moved.is_empty() {
            if let Some(scan) = &mut self.scan {
                scan.comparison = None;
                scan.items.retain(|item| !moved.contains(&item.id));
            }
            if let Some(scan) = self.scan.clone() {
                self.save(&scan, "scan");
                self.scan_version = self.store.scan_version();
                self.emit("scan", scan);
            }
        }
        self.refresh(false, false, false);
        if !history_available {
            let last = failures.last().cloned().unwrap_or_default();
            self.fail(&i18n::pick(
                format!("{last} Stopped the remaining operation because the history could not be written."),
                format!("{last} 无法写入历史，因此已中止剩余操作。"),
                format!("{last} 履歴に書き込めないため、残りの処理を中止しました。"),
            ));
            return;
        }
        let failed = failures.len();
        let text = if failed == 0 {
            i18n::pick(
                format!(
                    "Moved {} items to Trash. You can restore them from Activity History.",
                    moved.len()
                ),
                format!("已将 {} 项移到废纸篓。可从执行历史中还原。", moved.len()),
                format!(
                    "{} 件をゴミ箱に移動しました。履歴から復元できます。",
                    moved.len()
                ),
            )
        } else {
            i18n::pick(
                format!(
                    "Moved {} items and skipped {} items. The reasons are recorded in Activity History.",
                    moved.len(),
                    failed
                ),
                format!(
                    "已移动 {} 项，跳过 {} 项。原因已记录在执行历史中。",
                    moved.len(),
                    failed
                ),
                format!(
                    "{} 件を移動し、{} 件を見送りました。履歴に理由を記録しました。",
                    moved.len(),
                    failed
                ),
            )
        };
        self.emit("done", ResultMessage::new(text, Some("history")));
        self.start_scan();
    }

    pub(crate) fn confirm_purge(&mut self, id: String) {
        if self.testing || self.acting {
            self.fail(i18n::pick(
                "There is nothing to delete.",
                "没有可删除的目标。",
                "削除できる対象はありません。",
            ));
            return;
        }
        let Some(event) = self
            .events
            .iter()
            .find(|event| {
                event.id == id && event.record.is_some() && !event.purged && !event.restored
            })
            .cloned()
        else {
            self.fail(i18n::pick(
                "There is nothing to delete.",
                "没有可删除的目标。",
                "削除できる対象はありません。",
            ));
            return;
        };
        let Some(receipt) = event.record.clone() else {
            self.fail(i18n::pick(
                "There is nothing to delete.",
                "没有可删除的目标。",
                "削除できる対象はありません。",
            ));
            return;
        };
        let target = &event.target;
        let bytes = number(event.bytes.unwrap_or(0));
        let source = compact(&receipt.source);
        let description = i18n::pick(
            format!("{target} ({bytes})\n{source}\n\nThis action cannot be undone. Other Trash items are kept."),
            format!("{target}（{bytes}）\n{source}\n\n此操作无法撤销。其他废纸篓项目将保留。"),
            format!("{target}（{bytes}）\n{source}\n\nこの操作は取り消せません。ほかのゴミ箱の項目は残します。"),
        );
        let cancel_label = i18n::pick("Cancel", "取消", "キャンセル").to_string();
        let confirm_label = i18n::pick("Delete Permanently", "彻底删除", "完全に削除").to_string();
        #[cfg(target_os = "macos")]
        let buttons =
            rfd::MessageButtons::OkCancelCustom(cancel_label.clone(), confirm_label.clone());
        #[cfg(not(target_os = "macos"))]
        let buttons = rfd::MessageButtons::OkCancel;
        let decision = rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Warning)
            .set_title(i18n::pick(
                "Permanently delete this item?",
                "要彻底删除此项目吗？",
                "この1件を完全に削除しますか？",
            ))
            .set_description(description)
            .set_buttons(buttons)
            .show();
        let confirmed = matches!(decision, rfd::MessageDialogResult::Ok)
            || matches!(&decision, rfd::MessageDialogResult::Custom(label) if label == &confirm_label);
        if !confirmed {
            return;
        }
        self.acting = true;
        self.emit("purging", true);
        let proxy = self.proxy.clone();
        let event_id = id;
        std::thread::spawn(move || {
            let result = CleanupService::new()
                .purge_confirmed(&event)
                .map_err(|error| error.message);
            let _ = proxy.send_event(UserEvent::PurgeDone {
                id: event_id,
                result,
            });
        });
    }

    pub(crate) fn handle_purge_done(&mut self, id: &str, result: Result<Activity, String>) {
        self.acting = false;
        match result {
            Ok(result) => {
                if let Some(index) = self.events.iter().position(|event| event.id == id) {
                    self.events[index].purged = true;
                }
                self.record(result);
                self.refresh(false, false, false);
                self.sample();
                self.emit(
                    "done",
                    ResultMessage::new(
                        i18n::pick(
                            "Permanently deleted only the selected item.",
                            "已仅彻底删除选中的 1 项。",
                            "選択した1件だけを完全に削除しました。",
                        ),
                        Some("history"),
                    ),
                );
            }
            Err(message) => {
                let target = self
                    .events
                    .iter()
                    .find(|event| event.id == id)
                    .map(|event| event.target.clone())
                    .unwrap_or_default();
                self.record(Activity::new(
                    "purge",
                    &target,
                    i18n::pick("Could not delete.", "无法删除。", "削除できませんでした。"),
                    None,
                    None,
                    true,
                    epoch(),
                ));
                self.refresh(false, false, false);
                self.fail(&message);
            }
        }
    }

    pub(crate) fn restore_event(&mut self, id: String) {
        if self.acting || self.testing {
            self.fail(i18n::pick(
                "The item to restore was not found.",
                "找不到要还原的目标。",
                "復元対象が見つかりません。",
            ));
            return;
        }
        let Some(event) = self.events.iter().find(|event| event.id == id).cloned() else {
            self.fail(i18n::pick(
                "The item to restore was not found.",
                "找不到要还原的目标。",
                "復元対象が見つかりません。",
            ));
            return;
        };
        if let Some(scanner) = &self.scanner {
            scanner.cancel();
        }
        self.reviewed.clear();
        self.acting = true;
        let store = LocalStore::new(self.store.root.clone());
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let result: Result<Activity, Failure> = (|| {
                let lease = store.acquire_scan()?;
                let result = CleanupService::new().restore(&event)?;
                drop(lease);
                Ok(result)
            })();
            let _ = proxy.send_event(UserEvent::RestoreDone {
                id,
                result: result.map_err(|error| error.message),
            });
        });
    }

    pub(crate) fn handle_restore_done(&mut self, id: &str, result: Result<Activity, String>) {
        self.acting = false;
        match result {
            Ok(result) => {
                if let Some(index) = self.events.iter().position(|event| event.id == id) {
                    self.events[index].restored = true;
                }
                self.record(result);
                self.refresh(false, false, false);
                self.emit(
                    "done",
                    ResultMessage::new(
                        i18n::pick(
                            "Restored to the original location.",
                            "已还原到原位置。",
                            "元の場所へ戻しました。",
                        ),
                        Some("history"),
                    ),
                );
                if self.scanner.is_some() {
                    self.pending_scan = true;
                } else {
                    self.start_scan();
                }
            }
            Err(message) => {
                self.fail(&message);
            }
        }
    }

    pub(crate) fn inspect(&mut self, item: StorageItem, components: Vec<String>) {
        let token = new_uuid();
        let flag = Arc::new(AtomicBool::new(false));
        if let Some(previous) = self.inspect_cancel.replace(flag.clone()) {
            previous.store(true, Ordering::Relaxed);
        }
        self.contents_id = Some(token.clone());
        let proxy = self.proxy.clone();
        let cancelled = flag.clone();
        let worker_token = token;
        std::thread::spawn(move || {
            let result = Inspector::inspect_with_cancel(&item, &components, move || {
                cancelled.load(Ordering::Relaxed)
            })
            .map_err(|error| error.message);
            let _ = proxy.send_event(UserEvent::InspectDone {
                token: worker_token,
                result,
            });
        });
    }

    pub(crate) fn export(
        &mut self,
        format: String,
        ids: Option<Vec<String>>,
        axes: Option<Vec<String>>,
        tokens: Option<Vec<String>>,
        metric: Option<String>,
        plan: Option<PlanMetric>,
    ) -> Result<(), Failure> {
        let grouping = if tokens.is_none() {
            StorageDimension::pair(axes.as_deref())
        } else {
            None
        };
        let process_axes = if tokens.is_none() {
            None
        } else {
            ProcessDimension::pair(axes.as_deref())
        };
        let Some(live) = self.live.clone() else {
            return Err(Failure::new(i18n::pick(
                "Wait for the first measurement.",
                "请等待首次测量。",
                "最初の計測をお待ちください。",
            )));
        };
        let wanted = ids
            .as_ref()
            .map(|values| values.iter().cloned().collect::<AHashSet<String>>());
        let items: Vec<StorageItem> = self
            .scan
            .as_ref()
            .map(|scan| {
                scan.items
                    .iter()
                    .filter(|item| {
                        wanted
                            .as_ref()
                            .map(|set| set.contains(&item.id))
                            .unwrap_or(true)
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let process_tokens = tokens.map(|values| values.into_iter().collect::<AHashSet<String>>());
        let options = ReportOptions {
            rules: self.rules.clone(),
            events: self.events.clone(),
            limit: if format == "file" { usize::MAX } else { 30 },
            paths: format == "file",
            axes: grouping,
            process_tokens,
            metric,
            process_axes,
            plan,
            displayed_advice: if plan.is_none() {
                None
            } else {
                Some(self.advice.clone())
            },
            capacity: self.capacity.clone(),
            samples: self.points.clone(),
        };
        let report = Report::with_options(
            self.scan.as_ref(),
            &items,
            &live,
            &self.settings,
            &self.usage,
            &self.evidence,
            options,
        );
        if format == "file" {
            let target = rfd::FileDialog::new()
                .set_title(i18n::pick(
                    "Save Analysis Report",
                    "保存分析结果",
                    "分析結果を保存",
                ))
                .add_filter("JSON", &["json"])
                .set_file_name(format!("Strata-{}.json", epoch()))
                .save_file();
            let Some(target) = target else {
                return Ok(());
            };
            let data = serde_json::to_vec_pretty(&report).map_err(|_| {
                Failure::new(i18n::pick(
                    "Could not save the file.",
                    "无法保存文件。",
                    "ファイルを保存できませんでした。",
                ))
            })?;
            if std::fs::write(&target, data).is_err() {
                return Err(Failure::new(i18n::pick(
                    "Could not save the file.",
                    "无法保存文件。",
                    "ファイルを保存できませんでした。",
                )));
            }
            self.emit(
                "done",
                ResultMessage::new(
                    i18n::pick(
                        "Analysis report saved.",
                        "已保存分析结果。",
                        "分析結果を保存しました。",
                    ),
                    None,
                ),
            );
            return Ok(());
        }
        let value = if format == "json" {
            serde_json::to_string(&report).map_err(|_| {
                Failure::new(i18n::pick(
                    "Could not copy to the clipboard.",
                    "无法复制到剪贴板。",
                    "クリップボードにコピーできませんでした。",
                ))
            })?
        } else {
            report.text()
        };
        let mut clipboard = arboard::Clipboard::new().map_err(|_| {
            Failure::new(i18n::pick(
                "Could not copy to the clipboard.",
                "无法复制到剪贴板。",
                "クリップボードにコピーできませんでした。",
            ))
        })?;
        clipboard.set_text(value).map_err(|_| {
            Failure::new(i18n::pick(
                "Could not copy to the clipboard.",
                "无法复制到剪贴板。",
                "クリップボードにコピーできませんでした。",
            ))
        })?;
        self.emit(
            "done",
            ResultMessage::new(
                i18n::pick(
                    "Copied to the clipboard.",
                    "已复制到剪贴板。",
                    "クリップボードにコピーしました。",
                ),
                None,
            ),
        );
        Ok(())
    }
}
