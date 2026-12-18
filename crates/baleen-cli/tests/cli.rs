use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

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
    "--open は Baleen で確認画面を開きます。\n"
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
    "--open opens the review screen in Baleen.\n"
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
    "--open 在 Baleen 中打开确认画面。\n"
);

struct Sandbox {
    home: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let count = COUNTER.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "baleen-cli-tests-{}-{nanos}-{count}",
            std::process::id()
        ));
        fs::create_dir_all(&base).unwrap();
        let home = fs::canonicalize(&base).unwrap();
        fs::remove_dir_all(&base).unwrap();
        fs::create_dir_all(&home).unwrap();
        Self { home }
    }

    fn state(&self) -> PathBuf {
        self.home
            .join("Library")
            .join("Application Support")
            .join("Baleen")
            .join("state")
    }

    fn write_scan(&self) {
        let state = self.state();
        fs::create_dir_all(&state).unwrap();
        let scan = json!({
            "at": 1_700_000_000,
            "elapsed": 12,
            "items": [],
            "volumes": [],
            "files": 0,
            "skipped": 0,
            "links": 0,
            "roots": [],
            "unavailable": [],
            "customFolders": [],
            "automaticFolders": [],
            "discoveredFolders": [],
            "linkedFolders": [],
            "indexVersion": 3
        });
        fs::write(
            state.join("scan.json"),
            serde_json::to_vec(&scan).unwrap(),
        )
        .unwrap();
    }

    fn run(&self, args: &[&str]) -> Output {
        self.run_with_lang("ja", args)
    }

    fn run_with_lang(&self, lang: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_baleen-cli"))
            .args(args)
            .env("HOME", &self.home)
            .env("BALEEN_LANG", lang)
            .output()
            .unwrap()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.home);
    }
}

fn stdout_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn parse_json(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "command failed: {}",
        stderr_text(output)
    );
    assert!(output.stdout.ends_with(b"\n"));
    serde_json::from_slice(&output.stdout).expect("stdout is JSON")
}

fn assert_failure(output: &Output, message: &str) {
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert_eq!(stderr_text(output), format!("{message}\n"));
}

#[test]
fn help_flags_match_swift_help() {
    let sandbox = Sandbox::new();
    for args in [vec!["--help"], vec!["-h"], vec!["help"]] {
        let output = sandbox.run(&args);
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
        assert_eq!(stdout_text(&output), HELP);
    }
    let version = sandbox.run(&["--version"]);
    assert!(version.status.success());
    assert_eq!(
        stdout_text(&version),
        format!("baleen-cli {}\n", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn help_and_errors_follow_language_setting() {
    let sandbox = Sandbox::new();
    for lang in ["en", "zh"] {
        for args in [vec!["--help"], vec!["-h"], vec!["help"]] {
            let output = sandbox.run_with_lang(lang, &args);
            assert!(output.status.success());
            assert!(output.stderr.is_empty());
            assert_eq!(
                stdout_text(&output),
                if lang == "en" { HELP_EN } else { HELP_ZH }
            );
        }
    }
    let en_error = sandbox.run_with_lang("en", &["report", "--limit", "0"]);
    assert_failure(&en_error, "Specify a positive count.");
    let zh_error = sandbox.run_with_lang("zh", &["report", "--limit", "0"]);
    assert_failure(&zh_error, "请指定正数数量。");
    let en_bogus = sandbox.run_with_lang("en", &["bogus"]);
    assert_failure(&en_bogus, HELP_EN.trim_end_matches('\n'));
    let zh_bogus = sandbox.run_with_lang("zh", &["bogus"]);
    assert_failure(&zh_bogus, HELP_ZH.trim_end_matches('\n'));
}

#[test]
fn settings_language_overrides_environment() {
    let sandbox = Sandbox::new();
    let state = sandbox.state();
    fs::create_dir_all(&state).unwrap();
    fs::write(state.join("settings.json"), br#"{"language":"en"}"#).unwrap();
    let output = sandbox.run_with_lang("ja", &["--help"]);
    assert!(output.status.success());
    assert_eq!(stdout_text(&output), HELP_EN);
}

#[test]
fn report_outputs_json_and_text() {
    let sandbox = Sandbox::new();
    sandbox.write_scan();
    let json_output = sandbox.run(&["report", "--limit", "2"]);
    let report = parse_json(&json_output);
    assert_eq!(report["format"], "baleen/2");
    assert_eq!(report["selectedItems"], 0);
    assert!(report["items"].is_array());
    assert!(report["instructions"].is_array());
    assert_eq!(report["plan"], Value::Null);

    let text_output = sandbox.run(&["report", "--text"]);
    assert!(
        text_output.status.success(),
        "{}",
        stderr_text(&text_output)
    );
    let text = stdout_text(&text_output);
    assert!(text.starts_with("Baleen　"));
    assert!(text.contains("対象 0 件・0 KiB"));
    assert!(text.contains("データの種類別"));
    assert!(text.contains("提案"));
}

#[test]
fn live_outputs_process_sample_json() {
    let sandbox = Sandbox::new();
    let output = sandbox.run(&["live", "--limit", "2"]);
    let sample = parse_json(&output);
    assert!(sample["at"].is_number());
    assert!(sample["physical"].is_number());
    assert!(sample["pressure"].is_string());
    assert!(sample["cores"].is_array());
    assert!(sample["rows"].is_array());
}

#[test]
fn invalid_arguments_exit_with_failure_message() {
    let sandbox = Sandbox::new();
    assert_failure(
        &sandbox.run(&["bogus"]),
        HELP.trim_end_matches('\n'),
    );
    assert_failure(
        &sandbox.run(&["report", "--plan", "invalid"]),
        "--plan に storage、memory、cpu のいずれかを指定してください。",
    );
    assert_failure(
        &sandbox.run(&["report", "--limit", "0"]),
        "正の件数を指定してください。",
    );
    assert_failure(
        &sandbox.run(&["report", "--kind"]),
        "絞り込みの値を指定してください。",
    );
    assert_failure(
        &sandbox.run(&["report", "--group-by", "owner,owner"]),
        "この計測に使える異なる2つの属性をコンマで区切ってください。baleen --help で確認できます。",
    );
    assert_failure(
        &sandbox.run(&["report", "--unknown"]),
        "引数を確認してください。baleen --help で使い方を表示します。",
    );
    assert_failure(
        &sandbox.run(&["inspect", "not-an-id"]),
        "引数を確認してください。baleen --help で使い方を表示します。",
    );
}

#[test]
fn install_data_migrates_legacy_state_into_build_fixture() {
    let sandbox = Sandbox::new();
    let home_text = sandbox.home.to_string_lossy().into_owned();
    let checkout = sandbox.home.join("checkout");
    let state = checkout.join("state");
    fs::create_dir_all(&state).unwrap();
    fs::write(checkout.join("Cargo.toml"), "[workspace]\n").unwrap();
    let roots = vec![
        format!("{home_text}/Dev"),
        format!("{home_text}/Applications"),
        format!("{home_text}/.hidden"),
        "/Volumes/External".to_string(),
    ];
    let scan = json!({
        "at": 1,
        "elapsed": 0,
        "items": [],
        "volumes": [],
        "files": 0,
        "skipped": 0,
        "links": 0,
        "roots": roots,
        "unavailable": [],
    });
    fs::write(state.join("scan.json"), serde_json::to_vec(&scan).unwrap()).unwrap();
    let settings = json!({
        "externalDev": true,
        "folders": [],
        "ignore": ["~/Library"],
    });
    fs::write(state.join("settings.json"), serde_json::to_vec(&settings).unwrap()).unwrap();
    let usage = br#"{"since":1}"#;
    fs::write(state.join("usage.json"), usage).unwrap();
    let root = checkout.join(".build").join("fixture");
    let output = Command::new(env!("CARGO_BIN_EXE_baleen-cli"))
        .args(["install-data", "--fixture"])
        .arg(&root)
        .current_dir(&checkout)
        .env("HOME", &sandbox.home)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr_text(&output));

    let migrated: Value =
        serde_json::from_slice(&fs::read(root.join("state/settings.json")).unwrap()).unwrap();
    assert!(migrated.get("externalDev").is_none());
    assert_eq!(migrated["folders"], json!(["/Volumes/External"]));
    assert_eq!(migrated["automaticSelection"], json!([format!("{home_text}/Dev")]));
    assert_eq!(migrated["ignore"], json!(["~/Library"]));
    assert_eq!(migrated["guardHistory"], true);
    assert_eq!(migrated["interval"], 60);
    assert_eq!(migrated["age"], 30);
    assert_eq!(migrated["notify"], false);
    assert_eq!(migrated["menu"], false);
    assert_eq!(fs::read(root.join("state/usage.json")).unwrap(), usage);
    assert_eq!(
        fs::read_to_string(root.join("checkout.txt")).unwrap(),
        fs::canonicalize(&checkout).unwrap().to_string_lossy()
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(root.join("state/settings.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(root.join("state"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }
}

#[test]
fn install_data_rejects_fixtures_outside_build_and_live_checkouts() {
    let sandbox = Sandbox::new();
    let checkout = sandbox.home.join("checkout");
    fs::create_dir_all(&checkout).unwrap();
    fs::write(checkout.join("Cargo.toml"), "[workspace]\n").unwrap();
    let run = |root: &std::path::Path| {
        Command::new(env!("CARGO_BIN_EXE_baleen-cli"))
            .args(["install-data", "--fixture"])
            .arg(root)
            .current_dir(&checkout)
            .env("HOME", &sandbox.home)
            .output()
            .unwrap()
    };
    let outside = run(&checkout.join("fixture"));
    assert_eq!(outside.status.code(), Some(1));
    assert_eq!(
        stderr_text(&outside),
        "Baleen could not initialize the local installation. Existing data was preserved (invalidSource).\n"
    );

    let live = sandbox.home.join("other");
    fs::create_dir_all(&live).unwrap();
    let root = checkout.join(".build").join("fixture");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("checkout.txt"), live.to_string_lossy().as_bytes()).unwrap();
    let conflicted = run(&root);
    assert_eq!(conflicted.status.code(), Some(1));
    assert_eq!(
        stderr_text(&conflicted),
        "Baleen could not initialize the local installation. Existing data was preserved (conflict).\n"
    );
}
