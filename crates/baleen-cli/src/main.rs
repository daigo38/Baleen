mod install_data;

use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io::{BufWriter, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
use baleen_core::{
    evidence_for, epoch, home, i18n, physical_directory, subpath, AppRequest, CapacityHistory,
    CleanupService, Failure, Inspector, Limit, LiveSample, LocalStore, PlanMetric, ProcessDimension,
    ProcessSelection, Report, ReportAxis, ReportOptions, Rule, RuntimeIndex, SamplePoint, ScanResult,
    Settings, StorageDimension, StorageItem, StorageScanner, SystemProbe, Usage,
};

const HELP: &str = concat!(
    "Baleen  •  Mac のリソースをローカルで分析します\n",
    "\n",
    "baleen report [--plan storage|memory|cpu] [--kind pnpm] [--owner 名前] [--folder パス] [--limit 30 | --all] [--paths] [--text]\n",
    "baleen report [--workspace 名前] [--manager pnpm] [--purpose 依存パッケージ] [--group-by workspace,manager]\n",
    "baleen scan [同じオプション]\n",
    "baleen live [--pid 数値 [--open]]\n",
    "baleen live --group-by workspace,role [--limit 30 | --all]\n",
    "baleen inspect ID [--open]\n",
    "baleen review ID [ID …] [--open]\n",
    "\n",
    "report は保存済みのスキャンと現在の負荷を読みます。scan は設定した範囲を再計測します。\n",
    "--folder はスキャン済みデータを絞り込みます。--paths を指定すると各パスを含めます。\n",
    "--plan はレポートに含める提案をストレージ、メモリ、CPU のいずれかに絞ります。\n",
    "--owner-id はグループの識別子で絞り込みます。--group-by は2つの属性を指定します。\n",
    "属性は owner, project, workspace, kind, manager, purpose, volume, confidence, regeneration, entity です。\n",
    "age, frequency, safety, folder でも集計できます。--属性 値 で絞り込めます。\n",
    "live はプロセスごとの1秒間の変化を出力します。標準出力は JSON です。\n",
    "live の集計には owner, project, workspace, entity, role, manager, confidence を使えます。\n",
    "inspect は選んだフォルダの内訳を調べます。review は移動前の再確認だけを行います。\n",
    "--open は Baleen で確認画面を開きます。"
);

const HELP_EN: &str = concat!(
    "Baleen  •  Analyze your Mac's resources locally\n",
    "\n",
    "baleen report [--plan storage|memory|cpu] [--kind pnpm] [--owner NAME] [--folder PATH] [--limit 30 | --all] [--paths] [--text]\n",
    "baleen report [--workspace NAME] [--manager pnpm] [--purpose DEPENDENCY] [--group-by workspace,manager]\n",
    "baleen scan [same options]\n",
    "baleen live [--pid NUMBER [--open]]\n",
    "baleen live --group-by workspace,role [--limit 30 | --all]\n",
    "baleen inspect ID [--open]\n",
    "baleen review ID [ID …] [--open]\n",
    "\n",
    "report reads the saved scan and current load. scan measures the configured scope again.\n",
    "--folder filters scanned data. --paths includes each path.\n",
    "--plan limits suggestions in the report to storage, memory, or CPU.\n",
    "--owner-id filters by group identifier. --group-by takes two attributes.\n",
    "Attributes are owner, project, workspace, kind, manager, purpose, volume, confidence, regeneration, entity.\n",
    "You can also group by age, frequency, safety, folder. Filter with --ATTRIBUTE VALUE.\n",
    "live outputs one second of change per process. Standard output is JSON.\n",
    "live grouping supports owner, project, workspace, entity, role, manager, confidence.\n",
    "inspect examines the breakdown of a selected folder. review only rechecks before moving.\n",
    "--open opens the review screen in Baleen."
);

const HELP_ZH: &str = concat!(
    "Baleen  •  在本地分析 Mac 的资源\n",
    "\n",
    "baleen report [--plan storage|memory|cpu] [--kind pnpm] [--owner 名称] [--folder 路径] [--limit 30 | --all] [--paths] [--text]\n",
    "baleen report [--workspace 名称] [--manager pnpm] [--purpose 依赖包] [--group-by workspace,manager]\n",
    "baleen scan [相同选项]\n",
    "baleen live [--pid 数值 [--open]]\n",
    "baleen live --group-by workspace,role [--limit 30 | --all]\n",
    "baleen inspect ID [--open]\n",
    "baleen review ID [ID …] [--open]\n",
    "\n",
    "report 读取已保存的扫描和当前负载。scan 重新测量设置的范围。\n",
    "--folder 筛选已扫描的数据。--paths 会包含每个路径。\n",
    "--plan 将报告中的建议限定为存储、内存或 CPU。\n",
    "--owner-id 按分组标识符筛选。--group-by 指定两个属性。\n",
    "属性包括 owner, project, workspace, kind, manager, purpose, volume, confidence, regeneration, entity。\n",
    "也可以按 age, frequency, safety, folder 汇总。使用 --属性 值 进行筛选。\n",
    "live 输出每个进程 1 秒内的变化。标准输出为 JSON。\n",
    "live 的分组支持 owner, project, workspace, entity, role, manager, confidence。\n",
    "inspect 查看所选文件夹的明细。review 只在移动前重新确认。\n",
    "--open 在 Baleen 中打开确认画面。"
);

fn help_text() -> &'static str {
    i18n::pick(HELP_EN, HELP_ZH, HELP)
}

fn open_message() -> &'static str {
    i18n::pick(
        "Cannot open the Baleen review screen. Launch the app once first.",
        "无法打开 Baleen 的确认画面。请先启动一次应用。",
        "Baleen の確認画面を開けません。アプリを一度起動してください。",
    )
}

fn initialize_locale() {
    let store = LocalStore::default();
    let language = store
        .read::<Settings>("settings")
        .ok()
        .flatten()
        .map(|settings| settings.language)
        .unwrap_or_else(|| "auto".to_string());
    baleen_core::i18n::set_locale(baleen_core::i18n::resolve_locale(&language));
}

struct Options {
    command: String,
    ids: Vec<String>,
    filters: HashMap<StorageDimension, String>,
    owner_id: Option<String>,
    plan: Option<PlanMetric>,
    axes: Option<(StorageDimension, StorageDimension)>,
    process_axes: Option<(ProcessDimension, ProcessDimension)>,
    folder: Option<String>,
    pid: Option<i32>,
    limit: usize,
    open: bool,
    paths: bool,
    text: bool,
}

fn expand_tilde(value: &str) -> String {
    if value == "~" {
        return home();
    }
    if let Some(rest) = value.strip_prefix("~/") {
        return format!("{}/{}", home(), rest);
    }
    value.to_string()
}

fn standardize_path(input: &str) -> String {
    let expanded = expand_tilde(input);
    let path = Path::new(&expanded);
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(path)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(Component::RootDir.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() {
                    normalized.push(Component::ParentDir.as_os_str());
                }
            }
            Component::Normal(part) => normalized.push(part),
        }
    }
    if normalized.as_os_str().is_empty() {
        return "/".to_string();
    }
    let text = normalized.to_string_lossy().into_owned();
    #[cfg(target_os = "windows")]
    {
        text.replace('\\', "/")
    }
    #[cfg(not(target_os = "windows"))]
    {
        text
    }
}

fn normalize_folder(value: &str) -> String {
    let path = standardize_path(value);
    physical_directory(&path).unwrap_or(path)
}

impl Options {
    fn parse() -> Result<Self, Failure> {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let command = args.first().cloned().unwrap_or_else(|| "report".to_string());
        let mut options = Options {
            command,
            ids: Vec::new(),
            filters: HashMap::new(),
            owner_id: None,
            plan: None,
            axes: None,
            process_axes: None,
            folder: None,
            pid: None,
            limit: 30,
            open: false,
            paths: false,
            text: false,
        };
        let mut iter = args.iter().skip(1);
        while let Some(arg) = iter.next() {
            let command = options.command.as_str();
            match arg.as_str() {
                "--json" => {}
                "--paths" => options.paths = true,
                "--plan" if command == "report" || command == "scan" => {
                    let Some(raw) = iter.next() else {
                        return Err(Failure::new(i18n::pick(
                            "Specify storage, memory, or cpu for --plan.",
                            "请为 --plan 指定 storage、memory 或 cpu。",
                            "--plan に storage、memory、cpu のいずれかを指定してください。",
                        )));
                    };
                    let Some(metric) = PlanMetric::from_raw(raw) else {
                        return Err(Failure::new(i18n::pick(
                            "Specify storage, memory, or cpu for --plan.",
                            "请为 --plan 指定 storage、memory 或 cpu。",
                            "--plan に storage、memory、cpu のいずれかを指定してください。",
                        )));
                    };
                    options.plan = Some(metric);
                }
                "--owner-id" if command == "report" || command == "scan" => {
                    let Some(id) = iter.next() else {
                        return Err(Failure::new(i18n::pick(
                            "Specify a group identifier.",
                            "请指定分组标识符。",
                            "グループの識別子を指定してください。",
                        )));
                    };
                    if !AppRequest::valid_id(id) {
                        return Err(Failure::new(i18n::pick(
                            "Specify a group identifier.",
                            "请指定分组标识符。",
                            "グループの識別子を指定してください。",
                        )));
                    }
                    options.owner_id = Some(id.clone());
                }
                "--group-by" if matches!(command, "report" | "scan" | "live") => {
                    let next = iter.next();
                    let names: Option<Vec<String>> =
                        next.map(|raw| raw.split(',').map(|part| part.to_string()).collect());
                    if command == "live" {
                        let Some(pair) = ProcessDimension::pair(names.as_deref()) else {
                            return Err(Failure::new(i18n::pick(
                                "Specify two different attributes available for this measurement, separated by a comma. See baleen --help.",
                                "请用逗号分隔指定此测量可用的两个不同属性。可通过 baleen --help 查看。",
                                "この計測に使える異なる2つの属性をコンマで区切ってください。baleen --help で確認できます。",
                            )));
                        };
                        options.process_axes = Some(pair);
                    } else {
                        let Some(pair) = StorageDimension::pair(names.as_deref()) else {
                            return Err(Failure::new(i18n::pick(
                                "Specify two different attributes available for this measurement, separated by a comma. See baleen --help.",
                                "请用逗号分隔指定此测量可用的两个不同属性。可通过 baleen --help 查看。",
                                "この計測に使える異なる2つの属性をコンマで区切ってください。baleen --help で確認できます。",
                            )));
                        };
                        options.axes = Some(pair);
                    }
                }
                "--folder" => {
                    let Some(value) = iter.next() else {
                        return Err(Failure::new(i18n::pick(
                            "Specify a path.",
                            "请指定路径。",
                            "パスを指定してください。",
                        )));
                    };
                    options.folder = Some(normalize_folder(value));
                }
                "--limit" => {
                    let Some(value) = iter.next() else {
                        return Err(Failure::new(i18n::pick(
                            "Specify a positive count.",
                            "请指定正数数量。",
                            "正の件数を指定してください。",
                        )));
                    };
                    let Some(number) = value.parse::<isize>().ok().filter(|n| *n > 0) else {
                        return Err(Failure::new(i18n::pick(
                            "Specify a positive count.",
                            "请指定正数数量。",
                            "正の件数を指定してください。",
                        )));
                    };
                    options.limit = number as usize;
                }
                "--all" => options.limit = usize::MAX,
                "--text" => options.text = true,
                "--pid" if command == "live" => {
                    let Some(raw) = iter.next() else {
                        return Err(Failure::new(i18n::pick(
                            "Specify a PID.",
                            "请指定 PID。",
                            "PID を指定してください。",
                        )));
                    };
                    let Some(value) = raw.parse::<i32>().ok().filter(|value| *value > 1) else {
                        return Err(Failure::new(i18n::pick(
                            "Specify a PID.",
                            "请指定 PID。",
                            "PID を指定してください。",
                        )));
                    };
                    options.pid = Some(value);
                }
                "--open" if matches!(command, "report" | "live" | "inspect" | "review") => {
                    options.open = true;
                }
                _ => {
                    if (command == "report" || command == "scan") && arg.starts_with("--") {
                        let raw = &arg[2..];
                        if let Some(dimension) = StorageDimension::from_raw(raw) {
                            let Some(value) = iter.next() else {
                                return Err(Failure::new(i18n::pick(
                                    "Specify a filter value.",
                                    "请指定筛选值。",
                                    "絞り込みの値を指定してください。",
                                )));
                            };
                            if value.is_empty() {
                                return Err(Failure::new(i18n::pick(
                                    "Specify a filter value.",
                                    "请指定筛选值。",
                                    "絞り込みの値を指定してください。",
                                )));
                            }
                            options.filters.insert(dimension, value.clone());
                            continue;
                        }
                    }
                    if (command == "inspect" || command == "review") && AppRequest::valid_id(arg) {
                        options.ids.push(arg.clone());
                    } else {
                        return Err(Failure::new(i18n::pick(
                            "Check the arguments. Run baleen --help to see usage.",
                            "请检查参数。运行 baleen --help 可查看用法。",
                            "引数を確認してください。baleen --help で使い方を表示します。",
                        )));
                    }
                }
            }
        }
        Ok(options)
    }
}

fn normalize_numbers(value: &mut Value) {
    match value {
        Value::Number(number) => {
            if number.is_f64() {
                if let Some(float) = number.as_f64() {
                    if float.is_finite()
                        && float.fract() == 0.0
                        && float.abs() < 9_007_199_254_740_992.0
                    {
                        *number = serde_json::Number::from(float as i64);
                    }
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                normalize_numbers(item);
            }
        }
        Value::Object(object) => {
            for item in object.values_mut() {
                normalize_numbers(item);
            }
        }
        _ => {}
    }
}

fn output<T: Serialize>(item: &T) -> Result<(), Failure> {
    let mut value = serde_json::to_value(item).map_err(|error| Failure::new(error.to_string()))?;
    normalize_numbers(&mut value);
    let stdout = std::io::stdout();
    let mut writer = BufWriter::new(stdout.lock());
    serde_json::to_writer(&mut writer, &value).map_err(|error| Failure::new(error.to_string()))?;
    writer
        .write_all(b"\n")
        .map_err(|error| Failure::new(error.to_string()))?;
    writer
        .flush()
        .map_err(|error| Failure::new(error.to_string()))
}

fn show(request: AppRequest) -> Result<(), Failure> {
    let url = request
        .url()
        .ok_or_else(|| Failure::new(open_message()))?;
    baleen_platform::open_url(&url).map_err(|_| Failure::new(open_message()))
}

fn same_label(left: &str, right: &str) -> bool {
    if left.eq_ignore_ascii_case(right) {
        return true;
    }
    left.to_lowercase() == right.to_lowercase()
}

fn run() -> Result<(), Failure> {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    if raw_args.first().map(String::as_str) == Some("install-data") {
        return install_data::run(&raw_args[1..]);
    }
    let options = Options::parse()?;
    if matches!(options.command.as_str(), "--help" | "-h" | "help") {
        println!("{}", help_text());
        return Ok(());
    }
    if matches!(options.command.as_str(), "--version" | "-V") {
        println!("baleen-cli {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if !matches!(
        options.command.as_str(),
        "report" | "scan" | "live" | "review" | "inspect"
    ) {
        return Err(Failure::new(help_text()));
    }
    let store = LocalStore::default();
    let mut probe = SystemProbe::new();
    if options.command == "live" {
        if options.process_axes.is_some() && (options.pid.is_some() || options.open) {
            return Err(Failure::new(i18n::pick(
                "Specify --group-by for live separately from --pid or --open.",
                "live 的 --group-by 请与 --pid 或 --open 分开指定。",
                "live の --group-by と --pid または --open は別々に指定してください。",
            )));
        }
        let scan_data: Option<ScanResult> = store.read("scan")?;
        let index = RuntimeIndex::new(scan_data.as_ref());
        let _ = probe.read(&index);
        std::thread::sleep(Duration::from_secs(1));
        let mut data = probe.read(&index);
        let limits: Vec<Limit> = store.read("limits")?.unwrap_or_default();
        data.identify_apps(&limits);
        if let Some(axes) = options.process_axes {
            let selection = ProcessSelection::new(None, &data, options.limit, None, axes);
            output(&selection)?;
        } else if let Some(pid) = options.pid {
            let Some(row) = data.rows.iter().find(|row| row.pid == pid) else {
                return Err(Failure::new(i18n::pick(
                    "Process not found.",
                    "未找到进程。",
                    "プロセスが見つかりません。",
                )));
            };
            output(row)?;
            if options.open {
                show(AppRequest::Process(pid, row.start))?;
            }
        } else {
            if options.open {
                return Err(Failure::new(i18n::pick(
                    "--open requires --pid.",
                    "--open 需要指定 --pid。",
                    "--open には --pid が必要です。",
                )));
            }
            output(&data)?;
        }
        return Ok(());
    }
    store.prepare()?;
    let settings: Settings = store.read("settings")?.unwrap_or_default();
    let scan: Option<ScanResult>;
    if options.command == "scan" {
        let lease = store.acquire_scan()?;
        let prior: Option<ScanResult> = store.read("scan")?;
        store.log("CLI scan started", "info", serde_json::Map::new());
        let mut scanner = StorageScanner::new();
        let mut result = scanner.run(&settings, true, &mut |_| {})?;
        result.compare_with(prior.as_ref());
        store.write(&result, "scan")?;
        store.record_capacity(&result)?;
        let mut values = serde_json::Map::new();
        values.insert("durationMs".to_string(), serde_json::json!(result.elapsed));
        values.insert("files".to_string(), serde_json::json!(result.files));
        values.insert("skipped".to_string(), serde_json::json!(result.skipped));
        store.log("CLI scan finished", "info", values);
        drop(lease);
        scan = Some(result);
    } else {
        scan = store.read("scan")?;
    }
    let Some(scan) = scan else {
        return Err(Failure::new(i18n::pick(
            "No scan exists yet. Run baleen scan.",
            "尚无扫描结果。请运行 baleen scan。",
            "スキャンがまだありません。baleen scan を実行してください。",
        )));
    };
    if options.command == "inspect" {
        if options.ids.len() != 1 {
            return Err(Failure::new(i18n::pick(
                "Specify one ID from the scan results.",
                "请从扫描结果中指定 1 个 ID。",
                "スキャン結果から ID を1件指定してください。",
            )));
        }
        let Some(item) = scan.items.iter().find(|item| item.id == options.ids[0]) else {
            return Err(Failure::new(i18n::pick(
                "Specify one ID from the scan results.",
                "请从扫描结果中指定 1 个 ID。",
                "スキャン結果から ID を1件指定してください。",
            )));
        };
        if item.identity.map(|identity| identity.is_dir).unwrap_or(false) {
            let contents = Inspector::inspect(item, &[])?;
            output(&contents)?;
        } else {
            output(item)?;
        }
        if options.open {
            show(AppRequest::Item(item.id.clone()))?;
        }
        return Ok(());
    }
    if options.command == "review" {
        let ids: HashSet<String> = options.ids.iter().cloned().collect();
        let matches: Vec<StorageItem> = scan
            .items
            .iter()
            .filter(|item| ids.contains(&item.id))
            .cloned()
            .collect();
        if ids.is_empty() || matches.len() != ids.len() {
            return Err(Failure::new(i18n::pick(
                "Select IDs from the latest scan results.",
                "请从最新扫描结果中选择 ID。",
                "最新のスキャン結果から ID を選んでください。",
            )));
        }
        let result = CleanupService::new().review(&matches);
        output(&result)?;
        if options.open {
            let mut sorted: Vec<String> = ids.into_iter().collect();
            sorted.sort();
            show(AppRequest::Review(sorted))?;
        }
        return Ok(());
    }
    let index = RuntimeIndex::new(Some(&scan));
    let _ = probe.read(&index);
    let filter_active =
        !options.filters.is_empty() || options.owner_id.is_some() || options.folder.is_some();
    let filtered: Vec<StorageItem>;
    let selected: &[StorageItem] = if filter_active {
        filtered = scan
            .items
            .iter()
            .filter(|item| {
                let matches_filters = options.filters.iter().all(|(dimension, value)| {
                    same_label(&dimension.label(item), value)
                });
                if !matches_filters {
                    return false;
                }
                if let Some(owner_id) = &options.owner_id {
                    if item
                        .classification
                        .as_ref()
                        .map(|classification| classification.id.as_str())
                        != Some(owner_id.as_str())
                    {
                        return false;
                    }
                }
                if let Some(folder) = &options.folder {
                    if !subpath(&item.path, folder) {
                        return false;
                    }
                }
                true
            })
            .cloned()
            .collect();
        &filtered
    } else {
        &scan.items
    };
    let history: Vec<SamplePoint> = store.read("samples")?.unwrap_or_default();
    let guard_points = if settings.guard_history {
        SamplePoint::guard_history(None, epoch())
    } else {
        Vec::new()
    };
    let rules: Vec<Rule> = store.read("rules")?.unwrap_or_default();
    let events: Vec<baleen_core::Activity> = store.read("history")?.unwrap_or_default();
    let capacity: CapacityHistory = store.read("capacity")?.unwrap_or_default();
    let mut usage: Usage = store.read("usage")?.unwrap_or_default();
    usage.trim(epoch());
    std::thread::sleep(Duration::from_millis(450));
    let live: LiveSample = probe.read(&index);
    let evidence = evidence_for(&history, &guard_points, epoch());
    let report = Report::with_options(
        Some(&scan),
        selected,
        &live,
        &settings,
        &usage,
        &evidence,
        ReportOptions {
            rules,
            events,
            limit: options.limit,
            paths: options.paths,
            axes: options.axes,
            plan: options.plan,
            capacity,
            samples: history,
            ..ReportOptions::default()
        },
    );
    if options.text {
        println!("{}", report.text());
    } else {
        output(&report)?;
    }
    if options.open {
        let Some(plan) = options.plan else {
            return Err(Failure::new(i18n::pick(
                "--open requires --plan.",
                "--open 需要指定 --plan。",
                "--open には --plan が必要です。",
            )));
        };
        show(AppRequest::Plan(plan))?;
    }
    Ok(())
}

fn main() {
    initialize_locale();
    if let Err(error) = run() {
        let _ = writeln!(std::io::stderr(), "{error}");
        std::process::exit(1);
    }
}
