use crate::{
    keymap::{self, Bindings},
    model::*,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

fn stamp(p: &Path) -> Option<SystemTime> {
    fs::metadata(p).ok()?.modified().ok()
}
fn pref_stamps() -> [Option<SystemTime>; 3] {
    let d = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
        .join(r"Blackmagic Design\DaVinci Resolve\Preferences");
    [
        stamp(&d.join("keyboard.preset.xml")),
        stamp(&d.join("config.user.xml")),
        stamp(&data_dir().join("keyboard.txt")),
    ]
}
const CACHE_HEADER: &str = "# ResolveWheel preset ";
fn merge_export(mut local: Bindings, exported: Bindings) -> Bindings {
    // The current export includes unbindings. Never resurrect those from XML.
    local.extend(exported);
    local
}
fn effective_export(path: &Path, name: &str) -> Result<Bindings, String> {
    let exported = keymap::parse_export(path)?;
    Ok(merge_export(
        keymap::load_named(name).unwrap_or_default(),
        exported,
    ))
}
fn read_cached(path: &Path) -> Option<Bindings> {
    let reader = BufReader::new(fs::File::open(path).ok()?);
    let first = reader.lines().next()?.ok()?;
    let name: String = serde_json::from_str(first.strip_prefix(CACHE_HEADER)?).ok()?;
    effective_export(path, &name).ok()
}
fn cache_export(tmp: &Path, name: &str) -> std::io::Result<()> {
    let body = fs::read(tmp)?;
    let mut f = fs::File::create(tmp)?;
    writeln!(f, "{CACHE_HEADER}{}", json!(name))?;
    f.write_all(&body)?;
    drop(f);
    fs::rename(tmp, data_dir().join("active-preset.txt"))
}
pub fn read_bindings() -> (Bindings, String) {
    read_keys(true)
}
fn read_keys(use_cache: bool) -> (Bindings, String) {
    let manual = data_dir().join("keyboard.txt");
    if manual.is_file() {
        return match keymap::parse_export(&manual) {
            Ok(b) => (b, "手动导入 · keyboard.txt".into()),
            Err(_) => (Bindings::new(), "手动键位文件无效".into()),
        };
    }
    let cached = data_dir().join("active-preset.txt");
    if let Some(edited) = stamp(&cached) {
        if use_cache && pref_stamps().iter().flatten().all(|t| *t <= edited) {
            if let Some(b) = read_cached(&cached) {
                return (b, "Resolve 当前预设 · 自动同步".into());
            }
        }
    }
    match keymap::load_local() {
        Ok(b) => (b, "已保存的自定义预设".into()),
        Err(_) => (
            Bindings::new(),
            "无可用键位 · 等待 Resolve 或导入 keyboard.txt".into(),
        ),
    }
}
pub fn saved_page() -> String {
    let path = data_dir().join("page.txt");
    if stamp(&path)
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|t| t < Duration::from_secs(1800))
    {
        if let Ok(p) = fs::read_to_string(path) {
            if PAGES.contains(&p.as_str()) {
                return p;
            }
        }
    }
    "common".into()
}
pub fn log(s: &str) {
    let path = data_dir().join("wheel.log");
    let large = fs::metadata(&path).is_ok_and(|m| m.len() > 250_000);
    if let Ok(mut f) = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(!large)
        .truncate(large)
        .open(path)
    {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let _ = writeln!(f, "{now} {s}");
    }
}

fn bridge_path(exe_dir: &Path) -> Option<PathBuf> {
    // Installed copies keep the bridge beside the program. The extracted ZIP
    // and a Cargo checkout keep it at the root, above target/{release,debug}.
    let local = exe_dir.join("bridge/resolve.py");
    if local.is_file() {
        return Some(local);
    }
    if exe_dir.ends_with("target/release") || exe_dir.ends_with("target/debug") {
        let bundled = exe_dir.parent()?.parent()?.join("bridge/resolve.py");
        return bundled.is_file().then_some(bundled);
    }
    None
}

struct Python {
    child: Child,
    input: ChildStdin,
    lines: Receiver<Value>,
}
impl Python {
    fn start() -> Option<Self> {
        let mut cmd = Command::new(resolve_dir().join(r"ResolvePython\ResolvePython.exe"));
        let bridge = bridge_path(&home())?;
        let mut child = cmd
            .arg("-B")
            .arg("-u")
            .arg(bridge)
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let input = child.stdin.take()?;
        let out = child.stdout.take()?;
        let (tx, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if let Ok(v) = serde_json::from_str(&line) {
                    if tx.send(v).is_err() {
                        break;
                    }
                }
            }
        });
        Some(Self {
            child,
            input,
            lines,
        })
    }
    fn call(&mut self, r: Value) -> Option<Value> {
        writeln!(self.input, "{r}").ok()?;
        self.input.flush().ok()?;
        self.lines.recv_timeout(Duration::from_secs(7)).ok()
    }
}
impl Drop for Python {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn request(py: &mut Option<Python>, r: Value) -> Value {
    if py.is_none() {
        *py = Python::start()
    }
    if let Some(v) = py.as_mut().and_then(|p| p.call(r)) {
        return v;
    }
    *py = None;
    json!({"ok":false})
}

// The editor may run while Resolve is in the background. Its cache is for
// browsing only. The running wheel only dispatches from a live catalog.
fn read_effects(mut reply: Value) -> Option<Vec<Effect>> {
    if reply["ok"] != true {
        return None;
    }
    let mut entries: Vec<Effect> = serde_json::from_value(reply["effects"].take()).ok()?;
    entries.retain(Effect::valid);
    (!entries.is_empty()).then_some(entries)
}
fn cache_library(name: &str, entries: &impl serde::Serialize) -> std::io::Result<()> {
    let dir = data_dir();
    let path = dir.join(format!("{name}.json"));
    let body = serde_json::to_vec(entries)?;
    if fs::read(&path).is_ok_and(|old| old == body) {
        return Ok(());
    }
    fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!(
        "{name}-{}-{:?}.tmp",
        std::process::id(),
        thread::current().id()
    ));
    if let Err(e) = fs::write(&tmp, body).and_then(|_| fs::rename(&tmp, path)) {
        let _ = fs::remove_file(tmp);
        return Err(e);
    }
    Ok(())
}
fn sync_effects(reply: Value) -> Option<Vec<Effect>> {
    let entries = read_effects(reply)?;
    if cache_library("effects", &entries).is_err() {
        log("无法写入效果库缓存");
    }
    Some(entries)
}
#[derive(Default, PartialEq, Eq)]
struct TemplateLibrary {
    entries: Vec<Template>,
    linked: BTreeMap<String, String>,
}
impl TemplateLibrary {
    fn populate(&self, map: &mut Catalog) {
        add_templates(map, &self.entries);
        for (id, origin) in &self.linked {
            if let Some(action) = map.get_mut(&format!("effect:fusion:{id}")) {
                action.template = Some(Box::new(TemplateInfo {
                    category: "fusion".into(),
                    group: "Fusion 特效".into(),
                    method: "effect".into(),
                    origin: origin.clone(),
                    third_party: true,
                }));
            }
        }
    }
}
fn sync_templates(mut reply: Value) -> Option<TemplateLibrary> {
    if reply["ok"] != true {
        return None;
    }
    let mut entries: Vec<Template> = serde_json::from_value(reply["templates"].take()).ok()?;
    entries.retain(Template::valid);
    if entries.is_empty() {
        return None;
    }
    let linked = serde_json::from_value(reply["linked"].take()).unwrap_or_default();
    if cache_library("templates", &entries).is_err()
        || cache_library("template-origins", &linked).is_err()
    {
        log("无法写入模板缓存");
    }
    Some(TemplateLibrary { entries, linked })
}
// Catalog caches are optional and may be linked. Limit the offline MCP
// reader without imposing a new size limit on the settings library.
pub(crate) fn read_cache<T: serde::de::DeserializeOwned + Default>(file: &str, limit: usize) -> T {
    let mut bytes = Vec::new();
    fs::File::open(data_dir().join(file))
        .and_then(|f| {
            f.take(limit.saturating_add(1) as u64)
                .read_to_end(&mut bytes)
        })
        .ok()
        .filter(|&n| n <= limit)
        .and_then(|_| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}
pub fn settings_library(catalog: &mut Catalog) -> (bool, bool, String) {
    let mut py = None;
    let status = request(&mut py, json!({"op":"status"}));
    let page = status["page"]
        .as_str()
        .filter(|p| PAGES.contains(p))
        .map(str::to_owned)
        .unwrap_or_else(saved_page);
    let (effects, templates) = if status["ok"] == true {
        (
            sync_effects(request(&mut py, json!({"op":"effects"}))),
            sync_templates(request(&mut py, json!({"op":"templates"}))),
        )
    } else {
        (None, None)
    };
    let live = (effects.is_some(), templates.is_some(), page);
    add_effects(
        catalog,
        &effects.unwrap_or_else(|| read_cache("effects.json", usize::MAX)),
    );
    templates
        .unwrap_or_else(|| TemplateLibrary {
            entries: read_cache("templates.json", usize::MAX),
            linked: read_cache("template-origins.json", usize::MAX),
        })
        .populate(catalog);
    live
}

fn apply_template(pid: u32, job: &Job, ask: &mut impl FnMut(Value) -> Value) -> String {
    let Some(t) = template_parts(&job.action.id) else {
        return "模板标识无效，请重新分配".into();
    };
    let Some(info) = job.action.template.as_ref() else {
        return "未找到模板，请刷新效果库".into();
    };
    if info.category != "transition" || !info.method.ends_with("_transition") {
        return "此项目需要达芬奇原生搜索".into();
    }
    let reply = ask(
        json!({"op":"template","page":job.page,"pid":pid,"window":job.window,
        "id":t.id,"expected_method":info.method,"position":t.position,"alignment":t.alignment,"duration":t.duration}),
    );
    if reply["ok"] == true {
        return "已添加转场".into();
    }
    match reply["error"].as_str().unwrap_or("") {
        "no_selection" | "wrong_media" | "multiple_selection"
            if info.method == "audio_transition" =>
        {
            "请只选中一个音频片段"
        }
        "no_selection" | "wrong_media" | "multiple_selection" => "请只选中一个视频片段",
        "no_project" | "no_timeline" => "请先打开项目和时间线",
        "track_locked" => "请检查目标轨道是否锁定",
        "target_changed" | "focus_changed" | "page_changed" => "目标已切换，已取消",
        "unsupported_page" => "请在剪辑页使用",
        "invalid_template" | "template_unavailable" => "模板不可用，请刷新效果库",
        "transition_exists" => "此处已有转场，已取消",
        "transition_rejected" => "转场未添加，请检查余量与对齐方式",
        _ => "未确认执行结果，请检查时间线",
    }
    .into()
}

fn check_search(status: &Value, insert: bool) -> Result<(), &'static str> {
    if status["ok"] != true || status["project"] != true || status["page"] != "edit" {
        return Err(match status["error"].as_str() {
            Some("video_marks") => "请先清除时间线视频入出点",
            Some("no_project" | "no_timeline") => "请先打开项目和时间线",
            _ => "未确认剪辑页和时间线，已取消",
        });
    }
    if insert
        && ["project_id", "timeline_id", "timecode"]
            .iter()
            .any(|&k| status[k].as_str().is_none_or(str::is_empty))
    {
        return Err("未确认时间线或播放头，已取消");
    }
    Ok(())
}

fn apply_effect(pid: u32, job: &Job, ask: &mut impl FnMut(Value) -> Value) -> &'static str {
    let Some((category, id)) = effect_parts(&job.action.id) else {
        return "效果标识无效，请重新分配";
    };
    let reply = ask(json!({"op":"effect","page":job.page,"pid":pid,
                           "window":job.window,"category":category,"id":id}));
    if reply["ok"] == true {
        return "已添加效果";
    }
    match reply["error"].as_str().unwrap_or("") {
        "no_selection" | "wrong_media" | "multiple_selection" if category == "audio" => {
            "请只选中一个音频片段"
        }
        "no_selection" | "wrong_media" | "multiple_selection" => "请只选中一个视频片段",
        "no_photo" => "请先在相册中打开一张照片",
        "no_project" | "no_timeline" => "请先打开项目和时间线",
        "track_locked" => "目标轨道已锁定，未添加效果",
        "target_changed" | "focus_changed" | "page_changed" => "目标已切换，已取消",
        "unsupported_page" => "此页面无法使用该效果",
        "invalid_effect" | "effect_unavailable" => "效果不可用，请刷新效果库",
        "effects_unavailable" | "unavailable" => "达芬奇效果接口不可用",
        "effect_rejected" => "达芬奇未接受此效果",
        _ => "未确认添加结果，请先检查效果列表",
    }
}
pub enum Update {
    Catalog(Catalog, Config),
    Page(String, bool, bool),
    Notice(String),
}
pub struct Job {
    pub action: Action,
    pub page: String,
    pub issued: Instant,
    pub window: usize,
}
pub struct Worker {
    pub foreground: Arc<AtomicBool>,
    pub rx: Receiver<Update>,
    pub jobs: Sender<Job>,
}
pub fn run(pid: u32) -> Worker {
    let mut python = None;
    run_with(pid, move |r| request(&mut python, r))
}

fn run_with(pid: u32, mut ask: impl FnMut(Value) -> Value + Send + 'static) -> Worker {
    let fg = Arc::new(AtomicBool::new(false));
    let foreground = fg.clone();
    let (tx, rx) = mpsc::channel();
    let (jobs, inbox) = mpsc::channel::<Job>();
    thread::spawn(move || {
        let mut keys = read_bindings().0;
        let mut effects = Vec::new();
        let mut templates = TemplateLibrary::default();
        let mut stamp_cfg = stamp(&config_path());
        let mut stamps = pref_stamps();
        let mut next_scan = Instant::now();
        let mut next_poll = next_scan;
        let mut next_update = next_scan;
        let mut next_effects = next_scan;
        let mut preset = String::new();
        let mut last = String::new();
        let mut was = false;
        let mut connected = None;
        let mut export_due = true;
        let mut cache_stale = true;
        let mut retry_export = next_scan;
        let mut page_written = None::<Instant>;
        let mut dirty = true;
        loop {
            let now = Instant::now();
            let active = fg.load(Ordering::Relaxed);
            if active && !was {
                next_poll = now;
                next_update = now;
                next_effects = now;
                // Returning from Resolve's keyboard dialog can leave the
                // preset name unchanged. Recheck the active preset even when
                // its preferences have not yet been flushed to disk.
                export_due = true;
            }
            was = active;
            if now >= next_update {
                let new_cfg = stamp(&config_path());
                let new_stamps = pref_stamps();
                if new_stamps != stamps {
                    stamps = new_stamps;
                    export_due = true;
                    cache_stale = true;
                    retry_export = now;
                    keys = read_keys(false).0;
                    dirty = true;
                }
                if new_cfg != stamp_cfg {
                    stamp_cfg = new_cfg;
                    dirty = true
                }
                next_update = now + Duration::from_millis(800);
            }
            let mut page_update = None;
            if active && now >= next_poll {
                let s = ask(json!({"op":"status"}));
                let ok = s["ok"] == true;
                let project = ok && s["project"] == true;
                let page = if project {
                    s["page"].as_str().unwrap_or("")
                } else {
                    ""
                };
                let name = s["preset"].as_str().unwrap_or("");
                if connected != Some(ok) {
                    connected = Some(ok);
                    next_effects = now;
                    log(if ok {
                        "Resolve API 已连接"
                    } else {
                        "Resolve API 不可用，启用通用模式"
                    })
                }
                page_update = Some(Update::Page(page.into(), ok, project));
                if project && now >= next_effects {
                    let fresh = sync_effects(ask(json!({"op":"effects"}))).unwrap_or_default();
                    let rows = sync_templates(ask(json!({"op":"templates"}))).unwrap_or_default();
                    next_effects = now
                        + Duration::from_secs(if fresh.is_empty() || rows.entries.is_empty() {
                            15
                        } else {
                            60
                        });
                    if templates != rows {
                        log(&format!("模板目录已同步 · {} 项", rows.entries.len()));
                        templates = rows;
                        dirty = true;
                    }
                    if effects != fresh {
                        log(&format!("效果库已同步 · {} 项", fresh.len()));
                        effects = fresh;
                        dirty = true;
                    }
                }
                if page != last
                    || page_written.is_none_or(|t| t.elapsed() > Duration::from_secs(600))
                {
                    last = page.into();
                    let _ = fs::write(data_dir().join("page.txt"), page);
                    page_written = Some(now);
                }
                if ok
                    && !name.is_empty()
                    && (preset != name || (export_due && now >= retry_export))
                    && !data_dir().join("keyboard.txt").exists()
                {
                    export_due = false;
                    let tmp = data_dir().join(format!(
                        "export-{}-{}.txt",
                        std::process::id(),
                        SystemTime::now()
                            .duration_since(SystemTime::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_nanos()
                    ));
                    let reply = ask(json!({"op":"export","path":tmp}));
                    let mut fresh = false;
                    if reply["ok"] == true && reply["preset"] == name {
                        if let Ok(b) = effective_export(&tmp, name) {
                            fresh = true;
                            if preset != name
                                || keys != b
                                || cache_stale
                                || !data_dir().join("active-preset.txt").is_file()
                            {
                                log(&format!(
                                    "当前键位已同步 · {} 个命令 · {} 组快捷键",
                                    b.len(),
                                    b.values().map(Vec::len).sum::<usize>()
                                ));
                                keys = b;
                                dirty = true;
                                cache_stale = cache_export(&tmp, name).is_err();
                                if cache_stale {
                                    let _ = fs::remove_file(&tmp);
                                    let _ = fs::remove_file(data_dir().join("active-preset.txt"));
                                    log("写入键位缓存失败");
                                }
                            } else {
                                let _ = fs::remove_file(&tmp);
                            }
                        }
                    }
                    if !fresh {
                        let _ = fs::remove_file(tmp);
                        let _ = fs::remove_file(data_dir().join("active-preset.txt"));
                        keys = keymap::load_named(name).unwrap_or_default();
                        dirty = true;
                        export_due = true;
                        retry_export = Instant::now() + Duration::from_secs(30);
                        log("预设导出不可用，使用本地自定义预设");
                    }
                    preset = name.into();
                }
                next_poll = Instant::now() + Duration::from_millis(if ok { 185 } else { 3500 });
            }
            // Publish changed bindings before letting a resumed workspace
            // accept gestures again. Never dispatch using the old preset.
            if dirty || now >= next_scan {
                match Config::read() {
                    Ok(cfg) => {
                        let mut map = catalog(&keys, true);
                        add_effects(&mut map, &effects);
                        templates.populate(&mut map);
                        if tx.send(Update::Catalog(map, cfg)).is_err() {
                            break;
                        }
                    }
                    Err(_) => log("配置无效，跳过刷新"),
                }
                dirty = false;
                next_scan = now + Duration::from_secs(15);
            }
            if page_update.is_some_and(|u| tx.send(u).is_err()) {
                break;
            }
            match inbox.recv_timeout(Duration::from_millis(if active { 36 } else { 130 })) {
                Ok(job) => {
                    if !fg.load(Ordering::Relaxed)
                        || job.issued.elapsed() > Duration::from_millis(550)
                        || !crate::platform::same_window(pid, job.window)
                    {
                        continue;
                    }
                    let ok = match &job.action.target {
                        Target::Template => {
                            let message = apply_template(pid, &job, &mut ask);
                            let _ = tx.send(Update::Notice(message));
                            true
                        }
                        Target::Search(chord, query) => {
                            let insert = query.auto_name.is_some();
                            let op = if insert { "search_context" } else { "status" };
                            let status = ask(json!({"op":op}));
                            if let Err(msg) = check_search(&status, insert) {
                                let _ = tx.send(Update::Notice(msg.into()));
                                continue;
                            }
                            let binding = keys
                                .get("editSearchInEffects")
                                .and_then(|keys| keys.first());
                            let changed = binding != Some(chord)
                                || pref_stamps() != stamps
                                || (!data_dir().join("keyboard.txt").is_file()
                                    && status["preset"] != preset);
                            if changed {
                                next_update = Instant::now();
                                export_due = true;
                                let _ = tx.send(Update::Notice("键位发生变化，请重新选择".into()));
                                true
                            } else if job.page != "edit"
                                || job.issued.elapsed() > Duration::from_millis(550)
                                || !crate::platform::open_search(pid, job.window, *chord)
                            {
                                false
                            } else {
                                use crate::search::Outcome;
                                let outcome = crate::search::fill(pid, job.window, query, || {
                                    ask(json!({"op":"search_context"})) == status
                                        && pref_stamps() == stamps
                                });
                                match outcome {
                                    Outcome::Submitted => log("原生搜索已发送一次确认"),
                                    Outcome::Filled if insert => {
                                        log("搜索结果不唯一或无法核实，保留手动确认")
                                    }
                                    Outcome::Filled => (),
                                    Outcome::Interrupted => log("原生搜索或目标已变化，未发送确认"),
                                }
                                true
                            }
                        }
                        Target::Effect => {
                            let message = apply_effect(pid, &job, &mut ask);
                            let _ = tx.send(Update::Notice(message.into()));
                            true // Already handled, never replay an uncertain result.
                        }
                        Target::Api(id) => {
                            ask(
                                json!({"op":"action","page":job.page,"pid":pid,"window":job.window,"id":id}),
                            )["ok"]
                                == true
                        }
                        Target::Script(path) => {
                            let trusted = Config::read()
                                .is_ok_and(|c| c.trusted_scripts.contains(&job.action.id));
                            if !trusted
                                || script_id(path).as_ref() != Ok(&job.action.id)
                                || !crate::platform::same_window(pid, job.window)
                            {
                                false
                            } else {
                                let lua = path
                                    .extension()
                                    .is_some_and(|s| s.eq_ignore_ascii_case("lua"));
                                let exe = resolve_dir().join(if lua {
                                    "fuscript.exe"
                                } else {
                                    r"ResolvePython\ResolvePython.exe"
                                });
                                let mut cmd = Command::new(exe);
                                if lua {
                                    cmd.args(["-l", "lua"]);
                                }
                                cmd.arg(path)
                                    .current_dir(path.parent().unwrap())
                                    .creation_flags(0x08000000)
                                    .spawn()
                                    .map(|mut child| {
                                        thread::spawn(move || {
                                            if !child.wait().is_ok_and(|e| e.success()) {
                                                log("脚本执行失败")
                                            }
                                        });
                                    })
                                    .is_ok()
                            }
                        }
                        _ => false,
                    };
                    if !ok {
                        log("命令执行失败或结果未知，未重试");
                        let _ = tx.send(Update::Notice("命令未确认，检查连接或脚本环境".into()));
                    }
                    next_poll = Instant::now();
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    });
    Worker {
        foreground,
        rx,
        jobs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_follows_the_installed_or_extracted_program() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        for dir in ["", "target/release", "target/debug"] {
            assert_eq!(
                bridge_path(&root.join(dir)),
                Some(root.join("bridge/resolve.py"))
            );
        }
        assert_eq!(bridge_path(&root.join("unrelated/release")), None);
    }

    #[test]
    #[ignore = "writes one native result on a disposable test timeline with explicit ID and timecode"]
    fn live_disposable_native_insert() {
        use std::env::var;
        let pid = var("RESOLVE_PID").unwrap().parse::<u32>().unwrap();
        let window = crate::platform::foreground(pid).unwrap() as usize;
        assert!(crate::platform::same_window(pid, window));
        let timeline = var("RW_DISPOSABLE_TIMELINE_ID").unwrap();
        let project = var("RW_TEST_PROJECT_ID").unwrap();
        let head = var("RW_TEST_TIMECODE").unwrap();
        let name = var("RW_TEST_TEMPLATE").unwrap();
        assert!(matches!(
            name.as_str(),
            "Text+" | "纯色" | "文本" | "Text Ripple" | "Polka Dots" | "Speed"
        ));
        assert!(!timeline.is_empty() && !project.is_empty() && !head.is_empty());
        let mut py = None;
        let mut checked = 0;
        let (done, received) = mpsc::channel();
        let worker = run_with(pid, move |q| {
            let reply = request(&mut py, q.clone());
            if q["op"] == "search_context" {
                assert_eq!(reply["timeline_id"], timeline);
                assert_eq!(reply["project_id"], project);
                assert_eq!(reply["timecode"], head);
                checked += 1;
            }
            if q["op"] == "status" && checked > 0 {
                let _ = done.send(checked);
            }
            reply
        });
        worker.foreground.store(true, Ordering::Relaxed);
        let deadline = Instant::now() + Duration::from_secs(8);
        let map = loop {
            if let Update::Catalog(map, _) = worker
                .rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap()
            {
                if map.contains_key("template:title_text_plus") {
                    break map;
                }
            }
        };
        let mut choices = map.values().filter(|a| {
            a.label == name
                && matches!(
                    &a.target,
                    Target::Search(
                        _,
                        SearchQuery {
                            auto_name: Some(_),
                            ..
                        }
                    )
                )
        });
        let action = choices.next().unwrap().clone();
        assert!(choices.next().is_none());
        let Target::Search(chord, _) = action.target else {
            unreachable!()
        };
        assert_eq!(Some(chord), keymap::parse_chord("Shift+Space"));
        worker
            .jobs
            .send(Job {
                action,
                page: "edit".into(),
                issued: Instant::now(),
                window,
            })
            .unwrap();
        assert_eq!(received.recv_timeout(Duration::from_secs(5)).unwrap(), 2);
        thread::sleep(Duration::from_millis(420));
        assert_eq!(crate::platform::foreground(pid), Some(window as _));
    }

    #[test]
    fn native_insert_requires_a_bound_search_and_never_sends_a_template_command() {
        let mut cfg = Config::default();
        cfg.layouts.get_mut("edit").unwrap()[0] = "template:title_text_plus".into();
        let mut aliases = vec![String::new(); 24];
        aliases[0] = "常用标题".into();
        cfg.aliases.insert("edit".into(), aliases);
        let entry: Template = serde_json::from_value(json!({
            "id":"title_text_plus","method":"fusion_title","category":"title","group":"内置标题",
            "name":"Text+","value":"Text+","detail":"Text+","origin":"内置","third_party":false
        }))
        .unwrap();
        for key in ["Shift+Space", "Ctrl+K", ""] {
            let chord = keymap::parse_chord(key);
            let bindings =
                Bindings::from([("editSearchInEffects".into(), chord.into_iter().collect())]);
            let mut map = catalog(&bindings, false);
            add_templates(&mut map, std::slice::from_ref(&entry));
            let action = resolve_slot(0, &cfg, &map, "edit", true);
            assert_eq!(action.label, "常用标题");
            assert_eq!(
                action.target,
                chord.map_or(Target::Disabled, |c| Target::Search(
                    c,
                    SearchQuery {
                        term: "Text+".into(),
                        auto_name: Some("Text+".into()),
                    }
                ))
            );
            assert!(!resolve_slot(0, &cfg, &map, "cut", true).enabled());
            assert!(!resolve_slot(0, &cfg, &map, "edit", false).enabled());
            let job = Job {
                action,
                page: "edit".into(),
                window: 902,
                issued: Instant::now(),
            };
            assert_eq!(
                apply_template(43, &job, &mut |_| panic!("unexpected timeline write")),
                "此项目需要达芬奇原生搜索"
            );
            let mut other = entry.clone();
            other.id = "second".into();
            other.info.category = "generator".into();
            other.info.method = "fusion_generator".into();
            add_templates(&mut map, &[entry.clone(), other]);
            let action = resolve_slot(0, &cfg, &map, "edit", true);
            assert_eq!(
                action.target,
                chord.map_or(Target::Disabled, |c| Target::Search(
                    c,
                    SearchQuery {
                        term: "Text+".into(),
                        auto_name: None,
                    }
                ))
            );
        }
    }

    #[test]
    fn search_only_inserts_with_complete_timeline_context() {
        let mut status = json!({"ok":true,"project":true,"page":"edit","project_id":"p","timeline_id":"t","timecode":"01:00:00:00"});
        assert!(check_search(&status, true).is_ok());
        for key in ["project_id", "timeline_id", "timecode"] {
            let mut partial = status.clone();
            partial[key] = Value::Null;
            assert!(check_search(&partial, true).is_err());
            assert!(check_search(&partial, false).is_ok());
        }
        status["page"] = "fusion".into();
        assert!(check_search(&status, true).is_err());
        assert!(check_search(&status, false).is_err());
        assert_eq!(
            check_search(&json!({"ok":false,"error":"video_marks"}), true),
            Err("请先清除时间线视频入出点")
        );
    }

    #[test]
    fn template_submission_uses_slot_options_once_and_preserves_linked_sources() {
        let library = TemplateLibrary {
            entries:vec![serde_json::from_value(json!({
                "id":"fade","method":"audio_transition","category":"transition","group":"音频转场",
                "name":"淡入","value":"Cross Fade 0 dB","detail":"0 dB","origin":"内置","third_party":false
            })).unwrap()],
            linked:BTreeMap::from([("Fusion/Custom".into(),"用户模板".into())]),
        };
        let mut map = Catalog::new();
        add_effects(
            &mut map,
            &[Effect {
                category: "fusion".into(),
                id: "Fusion/Custom".into(),
                name: "Custom".into(),
                media: vec![Medium::Video],
            }],
        );
        library.populate(&mut map);
        assert_eq!(map.len(), 2);
        let e = &map["effect:fusion:Fusion/Custom"];
        assert_eq!(json!(e)["third_party"], true);
        assert_eq!(e.target, Target::Effect);
        let job = Job {
            action: resolve(
                "template:fade:start:right:10",
                &Config::default(),
                &map,
                "edit",
                true,
            ),
            page: "edit".into(),
            window: 902,
            issued: Instant::now(),
        };
        for (reply, msg) in [
            (json!({"ok":true}), "已添加转场"),
            (
                json!({"ok":false,"error":"no_selection"}),
                "请只选中一个音频片段",
            ),
            (json!({"ok":false}), "未确认执行结果，请检查时间线"),
        ] {
            let mut calls = 0;
            assert_eq!(
                apply_template(43, &job, &mut |q| {
                    calls += 1;
                    assert_eq!(
                        q,
                        json!({"op":"template","page":"edit","pid":43,"window":902,
                    "id":"fade","expected_method":"audio_transition","position":"start","alignment":"right","duration":10})
                    );
                    reply.clone()
                }),
                msg
            );
            assert_eq!(calls, 1);
        }
    }
    #[test]
    fn effect_request_uses_exact_identifier_once_even_after_timeout() {
        let mut map = Catalog::new();
        let entries = read_effects(json!({"ok":true,"effects":[
            {"category":"ofx","id":"FX:1/高斯模糊","name":"高斯模糊","media":["video","photo"]},
            {"category":"audio","id":"FX:2/无效","name":"无效","media":["video"]}
        ]}))
        .unwrap();
        assert_eq!(entries.len(), 1);
        add_effects(&mut map, &entries);
        let mut action = map.into_values().next().unwrap();
        action.label = "柔焦".into();
        let job = Job {
            action,
            page: "edit".into(),
            issued: Instant::now(),
            window: 9001,
        };
        for (reply, message) in [
            (json!({"ok":true}), "已添加效果"),
            (
                json!({"ok":false,"error":"no_selection"}),
                "请只选中一个视频片段",
            ),
            (json!({"ok":false}), "未确认添加结果，请先检查效果列表"),
        ] {
            let mut calls = 0;
            assert_eq!(
                apply_effect(43, &job, &mut |q| {
                    calls += 1;
                    assert_eq!(
                        q,
                        json!({"op":"effect","page":"edit","category":"ofx","id":"FX:1/高斯模糊","pid":43,"window":9001})
                    );
                    reply.clone()
                }),
                message
            );
            assert_eq!(calls, 1);
        }
    }
    #[test]
    fn sync_saved_and_switched_presets() {
        // Exercise the worker and real cache in an isolated child process.
        // Never replace environment variables in the parallel test runner.
        if std::env::args().any(|a| a == "--exact")
            && std::env::var_os("RW_TEST_SYNC_ROOT").is_some()
        {
            let root = PathBuf::from(std::env::var_os("RW_TEST_SYNC_ROOT").unwrap());
            assert_eq!(data_dir(), root.join("ResolveWheel"));
            exercise_preset_sync();
            return;
        }
        let root = std::env::temp_dir().join(format!(
            "wheel-sync-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let result = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "sync::tests::sync_saved_and_switched_presets",
                "--nocapture",
            ])
            .env("RW_TEST_SYNC_ROOT", &root)
            .env("LOCALAPPDATA", &root)
            .env("APPDATA", &root)
            .env("PROGRAMDATA", &root)
            .output()
            .unwrap();
        fs::remove_dir_all(&root).unwrap();
        assert!(
            result.status.success() && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }

    fn exercise_preset_sync() {
        use std::sync::atomic::AtomicUsize;
        fs::create_dir_all(data_dir()).unwrap();
        let pref = PathBuf::from(std::env::var_os("APPDATA").unwrap())
            .join(r"Blackmagic Design\DaVinci Resolve\Preferences");
        fs::create_dir_all(&pref).unwrap();
        let state = Arc::new(AtomicUsize::new(0));
        let current = state.clone();
        let worker = run_with(0, move |q| {
            let (name, key) = [
                ("A", "M"),
                ("A", "Ctrl+M"),
                ("B", "F6"),
                ("B", ""),
                ("B", "F7"),
            ][current.load(Ordering::SeqCst)];
            match q["op"].as_str() {
                Some("status") => json!({"ok":true,"project":true,"page":"edit","preset":name}),
                Some("effects") => {
                    json!({"ok":true,"effects":[{"category":"ofx","id":"FX/Blur","name":"高斯模糊","media":["video","photo"]}]})
                }
                Some("templates") => json!({"ok":true,"templates":[
                    {"id":"title_text_plus","name":"Text+","value":"Text+","category":"title",
                     "group":"Fusion 标题","origin":"内置","method":"fusion_title","detail":"Text+","third_party":false}
                ]}),
                Some("export") => {
                    let search = match key {
                        "" => "",
                        "M" => "Shift+Space",
                        _ => "Ctrl+K",
                    };
                    fs::write(
                        q["path"].as_str().unwrap(),
                        format!("markMarkerAdd := {key}\neditSearchInEffects := {search}\n"),
                    )
                    .unwrap();
                    json!({"ok":true,"preset":name})
                }
                _ => panic!("Unexpected dispatch"),
            }
        });
        let mut cfg = Config::default();
        cfg.layouts.get_mut("edit").unwrap()[0] = "chord:M".into();
        let mut names = vec![String::new(); 24];
        names[1] = "打点".into();
        cfg.aliases.insert("edit".into(), names);
        let wait_for = |expected: &str| {
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(5) {
                let Ok(Update::Catalog(map, _)) =
                    worker.rx.recv_timeout(Duration::from_millis(250))
                else {
                    continue;
                };
                let action = resolve_slot(1, &cfg, &map, "edit", true);
                assert!(resolve("effect:ofx:FX/Blur", &cfg, &map, "edit", true).enabled());
                let title = resolve("template:title_text_plus", &cfg, &map, "edit", true);
                let binding = map.get("key:editSearchInEffects");
                assert_eq!(title.enabled(), binding.is_some_and(Action::enabled));
                if action.key != expected || binding.is_none() {
                    continue;
                }
                let expected_search = match expected {
                    "未绑定" => None,
                    "M" => keymap::parse_chord("Shift+Space"),
                    _ => keymap::parse_chord("Ctrl+K"),
                };
                assert_eq!(
                    title.target,
                    expected_search.map_or(Target::Disabled, |chord| Target::Search(
                        chord,
                        SearchQuery {
                            term: "Text+".into(),
                            auto_name: Some("Text+".into()),
                        }
                    ))
                );
                assert_eq!(action.label, "打点");
                assert_eq!(action.enabled(), expected != "未绑定");
                assert_eq!(resolve_slot(0, &cfg, &map, "edit", true).key, "M");
                let cached = catalog(&read_bindings().0, false);
                assert_eq!(resolve_slot(1, &cfg, &cached, "edit", true).key, expected);
                return;
            }
            panic!("No catalog for {expected}");
        };
        worker.foreground.store(true, Ordering::Relaxed);
        wait_for("M");
        let cached: Vec<Effect> =
            serde_json::from_slice(&fs::read(data_dir().join("effects.json")).unwrap()).unwrap();
        assert_eq!(cached[0].id, "FX/Blur");
        let length = fs::read(data_dir().join("templates.json")).unwrap().len();
        assert!(super::read_cache::<Vec<Template>>("templates.json", length - 1).is_empty());
        assert_eq!(
            super::read_cache::<Vec<Template>>("templates.json", length)[0].id,
            "title_text_plus"
        );
        state.store(1, Ordering::SeqCst);
        fs::write(pref.join("keyboard.preset.xml"), "<test/>").unwrap();
        wait_for("Ctrl+M");
        state.store(2, Ordering::SeqCst);
        wait_for("F6");
        state.store(3, Ordering::SeqCst);
        fs::write(pref.join("keyboard.preset.xml"), "<test changed='1'/>").unwrap();
        wait_for("未绑定");
        worker.foreground.store(false, Ordering::Relaxed);
        thread::sleep(Duration::from_millis(300));
        state.store(4, Ordering::SeqCst);
        worker.foreground.store(true, Ordering::Relaxed);
        wait_for("F7");
    }
    #[test]
    fn export_wins_even_when_user_clears_a_shortcut() {
        let key = vec![keymap::parse_chord("Ctrl+Z").unwrap()];
        let a = Bindings::from([
            ("editUndo".to_owned(), key.clone()),
            ("fusion".to_owned(), key.clone()),
        ]);
        let b = Bindings::from([
            ("editUndo".to_owned(), vec![]),
            ("new".to_owned(), key.clone()),
        ]);
        let merged = merge_export(a, b);
        assert!(merged["editUndo"].is_empty());
        assert_eq!(merged["fusion"], key);
        assert_eq!(merged["new"], key);
    }
}
