//! One outstanding proposal per stdio connection. No files are created until
//! the user accepts a concrete diff on this desktop.
use super::{
    backups,
    catalog::{self, Edit, Snapshot},
};
use crate::{
    config_store::{self, State},
    model::{page_name, Config, PAGES},
    render::wide,
    settings,
};
use serde_json::{json, Value};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_SETFOREGROUND, MB_YESNO,
};

#[cfg(test)]
mod tests;

type Reply = Result<Value, &'static str>;
const EXPIRED: &str = "预览已失效，请在本次连接中重新预览";
const CHANGED: &str = "配置、动作目录或备份已经变化，请重新预览";
const INVALID: &str = "配置或备份无效，未保存";
const TTL: Duration = Duration::from_secs(300);

// The stdio reader can be idle or waiting in a dialog when installation
// starts. Only the short disk transaction must finish before we can exit.
pub(super) static STOPPING: Mutex<bool> = Mutex::new(false);

pub(super) enum Proposal {
    Assign { edits: Vec<Edit>, single: bool },
    Restore(String),
}

struct Pending {
    id: String,
    created: Instant,
    operation: Proposal,
    expected: String,
    signature: String,
}

pub(super) struct Session {
    pending: Option<Pending>,
    confirm: fn(&str) -> bool,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            pending: None,
            confirm: confirm_locally,
        }
    }
}

fn confirm_locally(message: &str) -> bool {
    // Keep a large batch readable even when action names wrap. Only the
    // final dialog can authorize a write. Cancelling any page discards it.
    let lines: Vec<_> = message.lines().collect();
    let pages = lines.chunks(10);
    let count = pages.len();
    for (i, page) in pages.enumerate() {
        let mut text = page.join("\n");
        if i + 1 < count {
            text.push_str("\n\n是否继续查看？此时还不会保存。");
        } else if count > 1 {
            text.push_str("\n\n是否确认以上全部更改？");
        }
        let body = wide(&text);
        let title = wide(&format!("达芬奇轮盘 · MCP 配置确认 ({}/{count})", i + 1));
        let choice = unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                body.as_ptr(),
                title.as_ptr(),
                MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION | MB_SETFOREGROUND,
            )
        };
        if choice != IDYES {
            return false;
        }
    }
    true
}

struct Plan {
    next: Option<Vec<u8>>,
    view: Value,
    prompt: String,
    bindings: Vec<String>,
}

impl Plan {
    fn signature(&self) -> String {
        let contents = json!([
            config_store::revision(self.next.as_deref()),
            self.view,
            self.prompt,
            self.bindings
        ]);
        config_store::revision(Some(contents.to_string().as_bytes()))
    }
}

fn changed_slot(old: &Config, new: &Config, page: &str, i: usize) -> bool {
    old.slot(page, i) != new.slot(page, i)
}

fn affected(old: &Config, new: &Config) -> Vec<&'static str> {
    PAGES
        .into_iter()
        .filter(|p| {
            old.layouts.contains_key(*p) != new.layouts.contains_key(*p)
                || (0..24).any(|i| changed_slot(old, new, p, i))
        })
        .collect()
}

// Display only single-line names in the Windows confirmation. Names are never
// included in MCP responses. Do not let direction overrides obscure the prompt.
fn display_name(text: &str) -> String {
    let mut out:String=text.chars().filter(|c| !c.is_control() &&
        !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{2028}'|'\u{2029}'))
        .take(32).collect();
    if text.chars().count() > 32 {
        out.push('…');
    }
    out
}

fn describe(slot: &Value) -> String {
    if slot["redacted"] == true {
        return "已隐藏的动作".into();
    }
    let mut label = display_name(slot["label"].as_str().unwrap_or("空格"));
    if let Some(parts) = slot["actionId"]
        .as_str()
        .and_then(crate::model::template_parts)
    {
        if slot["actionId"] != parts.base {
            label.push_str(&format!(
                " ({}/{}/{})",
                parts.position, parts.alignment, parts.duration
            ));
        }
    }
    if slot["bound"] == false {
        label.push_str("（未绑定）");
    }
    label
}

fn restore_plan(state: &State, operation: &Proposal, id: &str) -> Result<Plan, &'static str> {
    let bytes = backups::restore(id, &state.revision)?;
    let cfg: Config = match &bytes {
        Some(b) => serde_json::from_slice(b).map_err(|_| INVALID)?,
        None => Config::default(),
    };
    cfg.validate().map_err(|_| INVALID)?;
    let old = &state.config;
    // A wheel rollback may change layouts and aliases only. Never import a
    // different trust list, saved text, trigger, or other preferences.
    let mut projected = old.clone();
    projected.layouts.clone_from(&cfg.layouts);
    projected.aliases.clone_from(&cfg.aliases);
    if projected != cfg {
        return Err(INVALID);
    }
    let mut rows = Vec::new();
    for page in PAGES {
        if !old.layouts.contains_key(page) && !cfg.layouts.contains_key(page) {
            continue;
        }
        for i in 0..24 {
            if changed_slot(old, &cfg, page, i) {
                rows.push((page, i + 1));
            }
        }
    }
    build(old, Snapshot::from_config(cfg), operation, rows, bytes)
}

fn build(
    old: &Config,
    next: Snapshot,
    operation: &Proposal,
    rows: Vec<(&str, usize)>,
    bytes: Option<Vec<u8>>,
) -> Result<Plan, &'static str> {
    let pages = affected(old, &next.cfg);
    let mut changes = Vec::new();
    let mut bindings = Vec::new();
    let page_list = pages
        .iter()
        .map(|p| page_name(p))
        .collect::<Vec<_>>()
        .join("、");
    let mut prompt = format!(
        "{}轮盘布局？\n影响页面：{page_list}\n",
        if matches!(operation, Proposal::Restore(_)) {
            "是否恢复所选备份中的"
        } else {
            "是否保存以下更改到"
        }
    );
    for page in &pages {
        let own = next.cfg.layouts.contains_key(*page);
        if old.layouts.contains_key(*page) != own {
            prompt.push_str(&format!(
                "{}：{}\n",
                page_name(page),
                if own {
                    "以变更后的通用布局为基础创建独立布局"
                } else {
                    "恢复跟随通用"
                }
            ));
        }
    }
    for (page, slot) in rows {
        bindings.push(next.binding_revision(page, slot));
        let diff = next.difference(old, page, slot);
        if changed_slot(old, &next.cfg, page, slot - 1) {
            let name = if diff["aliasChanged"] == true {
                match next.cfg.slot(page, slot - 1).1 {
                    "" => "，清除别名".to_string(),
                    s => format!("，别名「{}」", display_name(s)),
                }
            } else {
                String::new()
            };
            let mut before = describe(&diff["before"]);
            let mut after = describe(&diff["after"]);
            if before == after && diff["before"]["actionId"] != diff["after"]["actionId"] {
                for (label, side) in [(&mut before, "before"), (&mut after, "after")] {
                    if let Some(id) = diff[side]["actionId"].as_str() {
                        label.push_str(&format!(" [{}]", display_name(id)));
                    }
                }
            }
            prompt.push_str(&format!(
                "{} 第 {slot} 格：{before} → {after}{name}\n",
                page_name(page)
            ));
        }
        changes.push(diff);
    }
    if bytes.is_none() {
        prompt.push_str("恢复首次保存前的状态，将移除设置文件并使用默认配置。\n");
    }
    prompt.push_str("将先备份当前设置。不会执行轮盘动作。选择“否”取消。");
    let mut view = match operation {
        Proposal::Assign { single: true, .. } => changes.pop().ok_or(INVALID)?,
        Proposal::Assign { .. } => json!({"previewOnly":true,"changes":changes}),
        Proposal::Restore(id) => json!({"previewOnly":true,"backupId":id,"changes":changes,
            "restoresDefaults":bytes.is_none()}),
    };
    view["affectedPages"] = json!(pages);
    view["createdLayouts"] = json!(pages
        .iter()
        .filter(|p| !old.layouts.contains_key(**p) && next.cfg.layouts.contains_key(**p))
        .collect::<Vec<_>>());
    view["inheritedLayouts"] = json!(pages
        .iter()
        .filter(|p| old.layouts.contains_key(**p) && !next.cfg.layouts.contains_key(**p))
        .collect::<Vec<_>>());
    Ok(Plan {
        next: bytes,
        view,
        prompt,
        bindings,
    })
}

fn load() -> Result<State, &'static str> {
    if !catalog::has_local_root() {
        return Ok(State {
            config: Config::default(),
            bytes: None,
            revision: config_store::MISSING.into(),
        });
    }
    config_store::load().map_err(|_| INVALID)
}

// Keep optional settings omitted by older releases absent. Only the layout
// and the names explicitly affected by the edit belong in this patch.
fn encode(state: &State, cfg: &Config) -> Result<Vec<u8>, &'static str> {
    let Some(bytes) = state.bytes.as_deref() else {
        return serde_json::to_vec_pretty(cfg).map_err(|_| INVALID);
    };
    let mut original: Value = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if cfg.layouts != state.config.layouts {
        original["layouts"] = json!(cfg.layouts);
    }
    if cfg.aliases != state.config.aliases {
        original["aliases"] = json!(cfg.aliases);
    }
    serde_json::to_vec_pretty(&original).map_err(|_| INVALID)
}

fn prepare(state: &State, op: &Proposal) -> Result<Plan, &'static str> {
    match op {
        Proposal::Assign { edits, .. } => {
            let mut next = Snapshot::from_config(state.config.clone());
            next.apply(edits)?;
            let rows = edits
                .iter()
                .map(|edit| (edit.page.as_str(), edit.slot))
                .collect();
            let bytes = encode(state, &next.cfg)?;
            build(&state.config, next, op, rows, Some(bytes))
        }
        Proposal::Restore(id) if catalog::has_local_root() => restore_plan(state, op, id),
        _ => Err(INVALID),
    }
}

impl Pending {
    fn verify(&self) -> Result<Plan, &'static str> {
        if self.created.elapsed() >= TTL {
            return Err(EXPIRED);
        }
        let current = load()?;
        if current.revision != self.expected {
            return Err(CHANGED);
        }
        let result = prepare(&current, &self.operation)?;
        if result.signature() != self.signature {
            return Err(CHANGED);
        }
        Ok(result)
    }
}

impl Session {
    pub fn preview(&mut self, operation: Proposal) -> Reply {
        self.pending = None;
        let state = load()?;
        let plan = prepare(&state, &operation)?;
        let changed = plan.view["affectedPages"]
            .as_array()
            .is_some_and(|pages| !pages.is_empty());
        if changed && catalog::has_local_root() {
            self.pending = Some(Pending {
                id: settings::token().map_err(|_| "无法生成预览编号")?,
                created: Instant::now(),
                expected: state.revision,
                signature: plan.signature(),
                operation,
            });
        }
        let mut view = plan.view;
        view["previewId"] = json!(self.pending.as_ref().map(|p| &p.id));
        if self.pending.is_some() {
            view["expiresInSeconds"] = json!(TTL.as_secs());
        }
        Ok(view)
    }

    pub fn commit(&mut self, id: &str, restore: bool) -> Reply {
        let pending = self.pending.as_ref().ok_or(EXPIRED)?;
        if pending.id != id || matches!(pending.operation, Proposal::Restore(_)) != restore {
            return Err(EXPIRED);
        }
        let pending = self.pending.take().ok_or(EXPIRED)?;
        let initial = pending.verify()?;
        if !(self.confirm)(&initial.prompt) {
            return Err("本机未确认，本次更改已取消");
        }
        // No lock is held during user interaction. Recheck everything once
        // more, including template bindings and the contents of a backup.
        let plan = pending.verify()?;
        let stopping = STOPPING.lock().map_err(|_| "轮盘正在退出")?;
        if *stopping || crate::install::InstallSignal::new().requested() {
            return Err("轮盘正在更新，未保存");
        }
        let mut saved = None;
        let target = config_store::revision(plan.next.as_deref());
        let result = config_store::commit(&pending.expected, plan.next.as_deref(), |state| {
            saved = Some(backups::save(state, &target).map_err(|_| "备份失败")?);
            Ok(())
        });
        match result {
            Err(e) if e == config_store::CONFLICT => Err(CHANGED),
            Err(e) if e == "备份失败" => Err("备份失败，未修改配置"),
            Err(_) => Err("保存失败，请检查配置目录并重新预览"),
            Ok(_) => Ok(json!({"saved":true,"restored":restore,"backupId":saved,
                "affectedPages":plan.view["affectedPages"]})),
        }
    }
}
