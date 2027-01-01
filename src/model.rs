use crate::keymap::{self, Bindings, Chord};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    env, fs,
    path::{Path, PathBuf},
};

pub const PAGES: [&str; 9] = [
    "common",
    "media",
    "photo",
    "cut",
    "edit",
    "fusion",
    "color",
    "fairlight",
    "deliver",
];
pub const TITLES: [&str; 9] = [
    "通用", "媒体", "照片", "快编", "剪辑", "Fusion", "调色", "音频", "交付",
];
pub fn page_name(page: &str) -> &'static str {
    TITLES[PAGES.iter().position(|p| *p == page).unwrap_or(0)]
}
pub fn data_dir() -> PathBuf {
    PathBuf::from(env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA")).join("ResolveWheel")
}
pub fn home() -> PathBuf {
    env::current_exe().unwrap().parent().unwrap().to_owned()
}
pub fn resolve_dir() -> PathBuf {
    PathBuf::from(env::var_os("ProgramFiles").unwrap_or_else(|| r"C:\Program Files".into()))
        .join(r"Blackmagic Design\DaVinci Resolve")
}
pub fn config_path() -> PathBuf {
    data_dir().join("settings.json")
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Snippet {
    pub name: String,
    pub value: String,
}

fn single_line(s: &str) -> bool {
    !s.trim().is_empty()
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
}
pub fn valid_content(s: &str) -> bool {
    single_line(s) && (s.len() <= 1024 || s.encode_utf16().count() <= 1024)
}

fn valid_name(s: &str) -> bool {
    single_line(s) && s.chars().count() <= 32
}

fn valid_id(id: &str, limit: usize) -> bool {
    (1..=limit).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub version: u8,
    pub mouse: bool,
    pub keyboard: bool,
    pub trigger: String,
    pub hold: bool,
    pub threshold: u32,
    pub radius: u32,
    pub theme: String,
    pub preview: bool,
    pub disabled_mouse_pages: Vec<String>,
    pub layouts: BTreeMap<String, Vec<String>>,
    pub aliases: BTreeMap<String, Vec<String>>,
    pub snippets: BTreeMap<String, Snippet>,
    pub trusted_scripts: Vec<String>,
}

const INNER: [&str; 8] = [
    "controlPlayToggle",
    "markMarkerAdd",
    "controlClipNext",
    "markOut",
    "fileSaveProject",
    "markIn",
    "controlClipPrev",
    "editUndo",
];
const EDIT: [&str; 16] = [
    "controlLoop",
    "controlPlayAroundToPlayAroundCurrentSelection",
    "markMarkerModify",
    "controlMarkersNext",
    "controlStepForward",
    "editMatchFrame",
    "controlGotoOut",
    "markClip",
    "editBladeRazor",
    "editPasteAttributes",
    "controlGotoIn",
    "markResetInOut",
    "controlStepReverse",
    "controlMarkersPrev",
    "editSnapping",
    "editRedo",
];
const COLOR: [&str; 16] = [
    "viewStillsStillGrab",
    "viewStillsStillPlay",
    "viewHighlightHighlight",
    "viewSplitScreenModeOnOffToggle",
    "nodesNext",
    "nodesAddSerial",
    "nodesAddParallel",
    "nodesAddLayer",
    "nodesToggleCurrent",
    "nodesToggleAll",
    "nodesAddOutside",
    "nodesLabelCurrent",
    "nodesPrevious",
    "nodesAddBefore",
    "workspaceVideoScopesToggle",
    "editRedo",
];
const COMMON: [&str; 16] = [
    "controlLoop",
    "controlPlayForward",
    "markMarkerModify",
    "controlMarkersNext",
    "controlStepForward",
    "viewZoomViewerToFit",
    "controlGotoOut",
    "controlTimelineEnd",
    "workspaceViewerModeCinemaViewer",
    "viewZoomSubZoomToFit",
    "controlGotoIn",
    "controlTimelineStart",
    "controlStepReverse",
    "controlMarkersPrev",
    "controlPlayReverse",
    "editRedo",
];
impl Default for Config {
    fn default() -> Self {
        let mut layouts = BTreeMap::new();
        for (page, outer) in [("common", COMMON), ("edit", EDIT), ("color", COLOR)] {
            layouts.insert(
                page.to_owned(),
                INNER
                    .iter()
                    .chain(outer.iter())
                    .map(|id| format!("key:{id}"))
                    .collect(),
            );
        }
        Self {
            version: 1,
            mouse: true,
            keyboard: true,
            trigger: "F2".into(),
            hold: false,
            threshold: 12,
            radius: 200,
            theme: "amber".into(),
            preview: false,
            disabled_mouse_pages: vec![],
            layouts,
            aliases: BTreeMap::new(),
            snippets: BTreeMap::new(),
            trusted_scripts: vec![],
        }
    }
}
impl Config {
    fn layout_entry(&self, page: &str) -> (&str, &[String]) {
        match self.layouts.get_key_value(page) {
            Some((owner, slots)) => (owner, slots),
            None => ("common", &self.layouts["common"]),
        }
    }
    pub fn layout(&self, page: &str) -> &[String] {
        self.layout_entry(page).1
    }
    pub fn slot(&self, page: &str, index: usize) -> (&str, &str) {
        let (owner, slots) = self.layout_entry(page);
        let name = self.aliases.get(owner).and_then(|names| names.get(index));
        (
            slots.get(index).map_or("", String::as_str),
            name.map_or("", String::as_str),
        )
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1
            || !self.layouts.contains_key("common")
            || !(160..=300).contains(&self.radius)
            || !(5..=50).contains(&self.threshold)
        {
            return Err("配置版本、通用布局或尺寸无效".into());
        }
        if !matches!(self.theme.as_str(), "amber" | "mint" | "blue" | "violet") {
            return Err("轮盘配色无效".into());
        }
        if self.keyboard {
            let t = keymap::parse_chord(&self.trigger).ok_or("激活键无法识别，请重新录入")?;
            if matches!(t.vk,0x1b|0x09|0x0d|0x10..=0x12|0x5b|0x5c|0xa0..=0xa5)
                || (t.alt && t.vk == 0x73)
                || (t.ctrl && t.alt && t.vk == 0x2e)
            {
                return Err("请避开系统保留键与取消键".into());
            }
        }
        if self.snippets.len() > 128 {
            return Err("常用内容最多 128 条".into());
        }
        for (id, entry) in &self.snippets {
            if !id.strip_prefix("text:").is_some_and(|s| valid_id(s, 64))
                || !valid_name(&entry.name)
            {
                return Err("常用内容标识无效，或名称不是 1 至 32 个单行字符".into());
            }
            if !valid_content(&entry.value) {
                return Err("常用内容必须为非空单行文本，最长 1024 个 UTF-16 单位".into());
            }
        }
        for (page, names) in &self.aliases {
            let slots = self
                .layouts
                .get(page)
                .ok_or("跟随通用布局的页面不能单独设置名称")?;
            if names.len() != 24
                || names
                    .iter()
                    .zip(slots)
                    .any(|(name, id)| !name.is_empty() && (id.is_empty() || !valid_name(name)))
            {
                return Err("自定义名称须对应已分配的格子，最多 32 个单行字符".into());
            }
        }
        for (page, slots) in &self.layouts {
            if !PAGES.contains(&page.as_str()) || slots.len() != 24 {
                return Err("每页必须恰好有 24 个格子".into());
            }
            for id in slots {
                match id.split_once(':') {
                    Some(("template", _)) if template_parts(id).is_none() => {
                        return Err("模板标识或转场参数无效，请重新分配".into());
                    }
                    Some(("effect", _)) if effect_parts(id).is_none() => {
                        return Err("效果标识无效，请重新分配效果".into());
                    }
                    Some(("text", _)) if !self.snippets.contains_key(id) => {
                        return Err("已分配的常用内容不存在，请重新分配或清空相应格子".into());
                    }
                    Some(("template" | "effect" | "text", _)) => {}
                    _ if id.len() > 2048 => return Err("未知动作".into()),
                    Some(("chord", c)) if keymap::parse_chord(c).is_none() => {
                        return Err(format!("无法识别按键 {c}"));
                    }
                    Some(("key" | "script" | "api" | "chord", _)) => {}
                    None if id.is_empty() => {}
                    _ => return Err("未知动作".into()),
                }
            }
        }
        if self
            .trusted_scripts
            .iter()
            .any(|s| !s.starts_with("script:") || s.len() > 2048)
        {
            return Err("无效的脚本信任列表".into());
        }
        Ok(())
    }
    pub fn read() -> Result<Self, String> {
        let path = config_path();
        if !path.exists() {
            return Ok(Self::default());
        }
        let c: Self = serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        c.validate()?;
        Ok(c)
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Medium {
    Video,
    Audio,
    Photo,
}
impl Medium {
    fn supports(self, page: &str) -> bool {
        match self {
            Self::Video => matches!(page, "edit" | "cut"),
            Self::Audio => matches!(page, "edit" | "cut" | "fairlight"),
            Self::Photo => page == "photo",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Effect {
    pub category: String,
    pub id: String,
    pub name: String,
    pub media: Vec<Medium>,
}

fn valid_effect_id(category: &str, id: &str) -> bool {
    matches!(category, "ofx" | "fusion" | "audio")
        && "effect::".len() + category.len() + id.len() <= 2048
        && single_line(id)
}
// Keep Resolve's opaque ID intact, even if it contains more colons.
pub fn effect_parts(slot: &str) -> Option<(&str, &str)> {
    let (category, id) = slot.strip_prefix("effect:")?.split_once(':')?;
    valid_effect_id(category, id).then_some((category, id))
}
impl Effect {
    fn slot(&self) -> String {
        format!("effect:{}:{}", self.category, self.id)
    }
    pub fn valid(&self) -> bool {
        valid_effect_id(&self.category, &self.id)
            && single_line(&self.name)
            && !self.media.is_empty()
            && self
                .media
                .iter()
                .all(|m| (*m == Medium::Audio) == (self.category == "audio"))
    }
}

pub fn add_effects(map: &mut Catalog, effects: &[Effect]) {
    for e in effects.iter().filter(|e| e.valid()) {
        let key = match e.category.as_str() {
            "ofx" => "OFX",
            "fusion" => "Fusion",
            "audio" => "音频",
            _ => continue,
        };
        let mut action = Action::new(e.slot(), &e.name, key, "效果", Target::Effect);
        action.detail = e.id.clone();
        action.media = e.media.clone();
        action.register(map);
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TemplateInfo {
    pub category: String,
    pub group: String,
    pub origin: String,
    pub method: String,
    pub third_party: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Template {
    pub id: String,
    pub name: String,
    pub value: String,
    pub detail: String,
    #[serde(default)]
    pub ambiguous: bool,
    #[serde(flatten)]
    pub info: TemplateInfo,
}

pub struct TemplateParts<'a> {
    pub base: &'a str,
    pub id: &'a str,
    pub position: &'a str,
    pub alignment: &'a str,
    pub duration: u16,
}

pub fn template_parts(slot: &str) -> Option<TemplateParts<'_>> {
    let mut fields = slot.strip_prefix("template:")?.split(':');
    let id = fields.next().filter(|id| valid_id(id, 128))?;
    let base = &slot[.."template:".len() + id.len()];
    let (position, alignment, duration) = match fields.next() {
        None => ("end", "center", 0),
        Some(edge @ ("start" | "end")) => {
            let align = fields
                .next()
                .filter(|x| matches!(*x, "left" | "center" | "right"))?;
            let text = fields.next()?;
            let n = text.parse::<u16>().ok()?;
            if n > 1000 || n.to_string() != text || fields.next().is_some() {
                return None;
            }
            (edge, align, n)
        }
        _ => return None,
    };
    Some(TemplateParts {
        base,
        id,
        position,
        alignment,
        duration,
    })
}

impl Template {
    pub fn valid(&self) -> bool {
        valid_id(&self.id, 128)
            && valid_content(&self.name)
            && valid_content(&self.value)
            && single_line(&self.detail)
            && single_line(&self.info.group)
            && single_line(&self.info.origin)
            && matches!(
                (self.info.category.as_str(), self.info.method.as_str()),
                ("title", "title" | "fusion_title")
                    | (
                        "generator",
                        "generator" | "fusion_generator" | "ofx_generator"
                    )
                    | (
                        "transition",
                        "simple_transition"
                            | "fusion_transition"
                            | "audio_transition"
                            | "ofx_transition"
                    )
                    | ("title" | "generator" | "transition" | "template", "search")
                    | ("preset", "fairlight")
            )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchQuery {
    pub term: String,
    // None keeps assisted searches strictly manual. Never use a slot alias
    // as a search term or as an acceptable name for automatic confirmation.
    pub auto_name: Option<String>,
}

pub fn add_templates(map: &mut Catalog, entries: &[Template]) {
    let search = map
        .get("key:editSearchInEffects")
        .and_then(|a| match a.target {
            Target::Keys(c) => Some(c),
            _ => None,
        });
    // Resolve's native search combines categories. Even an unambiguous
    // generator API name can also be the name of a transition or effect.
    let mut counts = HashMap::<String, usize>::with_capacity(entries.len());
    for action in map.values().filter(|a| a.target == Target::Effect) {
        *counts.entry(action.label.to_lowercase()).or_default() += 1;
    }
    let templates: Vec<_> = entries.iter().filter(|t| t.valid()).collect();
    for t in &templates {
        let name = t.name.to_lowercase();
        if t.value != t.name {
            let value = t.value.to_lowercase();
            if value != name {
                *counts.entry(value).or_default() += 1;
            }
        }
        *counts.entry(name).or_default() += 1;
    }
    for t in templates {
        let id = format!("template:{}", t.id);
        let mut info = t.info.clone();
        let insert = matches!(info.category.as_str(), "title" | "generator");
        let by_search = info.method == "search";
        let (key, target) = if info.method == "fairlight" {
            ("仅查看", Target::Disabled)
        } else if by_search || insert {
            // An assisted slot stays manual even if its current result is unique.
            // Use the original template name, independent of the user's slot alias.
            let manual = by_search
                || t.ambiguous
                || counts[&t.name.to_lowercase()] > 1
                || (t.value != t.name && counts[&t.value.to_lowercase()] > 1);
            if manual {
                info.method = "search".into();
            }
            let key = if manual {
                "搜索"
            } else if info.category == "title" {
                "标题"
            } else {
                "生成器"
            };
            (
                key,
                search.map_or(Target::Disabled, |c| {
                    Target::Search(
                        c,
                        SearchQuery {
                            term: t.value.clone(),
                            auto_name: (!manual).then(|| t.name.clone()),
                        },
                    )
                }),
            )
        } else {
            ("转场", Target::Template)
        };
        let mut action = Action::new(id, &t.name, key, "模板", target);
        action.scope = "edit";
        action.detail = t.detail.clone();
        action.template = Some(Box::new(info));
        action.register(map);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Keys(Chord),
    Api(String),
    Effect,
    Template,
    Search(Chord, SearchQuery),
    Script(PathBuf),
    Text(String),
    Disabled,
}
#[derive(Serialize, Clone, Debug)]
pub struct Action {
    pub id: String,
    pub label: String,
    pub key: String,
    pub source: &'static str,
    pub scope: &'static str,
    pub detail: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub media: Vec<Medium>,
    #[serde(flatten)]
    pub template: Option<Box<TemplateInfo>>,
    #[serde(skip)]
    pub target: Target,
}
impl Action {
    fn new(
        id: impl Into<String>,
        label: impl Into<String>,
        key: impl Into<String>,
        source: &'static str,
        target: Target,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            key: key.into(),
            source,
            scope: "all",
            detail: String::new(),
            media: Vec::new(),
            template: None,
            target,
        }
    }
    fn register(self, map: &mut Catalog) {
        map.insert(self.id.clone(), self);
    }
    pub fn supports_page(&self, page: &str) -> bool {
        (self.scope == "all" || self.scope == page)
            && (self.target != Target::Effect || self.media.iter().any(|m| m.supports(page)))
    }
    pub fn enabled(&self) -> bool {
        !matches!(self.target, Target::Disabled)
    }
}
pub type Catalog = BTreeMap<String, Action>;
pub fn catalog(bindings: &Bindings, script_scan: bool) -> Catalog {
    let mut m = BTreeMap::new();
    let mut used = HashMap::<Chord, usize>::new();
    for c in bindings.values().flatten() {
        *used.entry(*c).or_default() += 1
    }
    for (name, keys) in bindings {
        let scope = if name == "editSearchInEffects" {
            "edit"
        } else if name.starts_with("FusionWidget.") {
            "fusion"
        } else if name
            .get(.."fairlight".len())
            .is_some_and(|s| s.eq_ignore_ascii_case("fairlight"))
        {
            "fairlight"
        } else if name.starts_with("nodes") {
            "color"
        } else {
            "all"
        };
        for i in 0..keys.len().max(1) {
            let id = if i == 0 {
                format!("key:{name}")
            } else {
                format!("key:{name}#{i}")
            };
            let chord = keys.get(i);
            let detail = match chord.map(|c| used[c]) {
                Some(count) if count > 1 => format!("{name} · {count} 个命令共用，请确认面板焦点"),
                _ => name.clone(),
            };
            let mut action = Action::new(
                id,
                keymap::label(name),
                chord.map(Chord::label).unwrap_or_default(),
                "快捷键",
                chord.copied().map_or(Target::Disabled, Target::Keys),
            );
            action.scope = scope;
            action.detail = detail;
            action.register(&mut m);
        }
    }
    for id in INNER
        .iter()
        .chain(EDIT.iter())
        .chain(COLOR.iter())
        .chain(COMMON.iter())
    {
        m.entry(format!("key:{id}")).or_insert_with_key(|key| {
            let mut action = Action::new(key, keymap::label(id), "", "快捷键", Target::Disabled);
            action.detail = "当前预设未找到该键位".into();
            action
        });
    }
    let mut add = |id: String, name: String| {
        let detail = format!("本地 Resolve 接口 · {id}");
        let mut action = Action::new(format!("api:{id}"), name, "API", "API", Target::Api(id));
        action.detail = detail;
        action.register(&mut m);
    };
    for (p, name) in PAGES.iter().zip(TITLES).skip(1) {
        add(format!("page:{p}"), format!("切换到{name}"))
    }
    add("save".into(), "保存项目".into());
    for (en, cn) in [
        ("Blue", "蓝色"),
        ("Red", "红色"),
        ("Yellow", "黄色"),
        ("Green", "绿色"),
        ("Pink", "粉色"),
        ("Purple", "紫色"),
    ] {
        add(format!("marker:{en}"), format!("{cn}标记"));
    }
    if script_scan {
        for (var, suffix, origin) in [
            (
                "APPDATA",
                r"Blackmagic Design\DaVinci Resolve\Support\Fusion\Scripts",
                "用户",
            ),
            (
                "PROGRAMDATA",
                r"Blackmagic Design\DaVinci Resolve\Fusion\Scripts",
                "公共",
            ),
        ] {
            if let Some(dir) = env::var_os(var) {
                let root = PathBuf::from(dir).join(suffix);
                scan(&root, &root, origin, 0, &mut m);
            }
        }
    }
    m
}
fn scan(root: &Path, dir: &Path, origin: &str, depth: u8, m: &mut Catalog) {
    use std::os::windows::fs::MetadataExt;
    if depth > 12 {
        return;
    }
    let Ok(read) = fs::read_dir(dir) else { return };
    for entry in read.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if meta.file_attributes() & 0x400 != 0 {
            continue;
        }
        if meta.is_dir() {
            scan(root, &path, origin, depth + 1, m);
            continue;
        }
        let ext = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        if !matches!(ext.as_str(), "py" | "lua") {
            continue;
        }
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        if matches!(
            name.as_ref(),
            "ResolveWheel Start" | "ResolveWheel Settings"
        ) {
            continue;
        }
        let rel = path.strip_prefix(root).unwrap();
        let folder = rel
            .iter()
            .next()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase();
        let scope = match folder.as_str() {
            "comp" | "tool" => "fusion",
            _ => PAGES[1..]
                .iter()
                .copied()
                .find(|p| *p == folder)
                .unwrap_or("all"),
        };
        let Ok(id) = script_id(&path) else { continue };
        let detail = format!("{origin} · {} · 需兼容外部调用", rel.display());
        let mut action = Action::new(
            id,
            name.into_owned(),
            ext.to_uppercase(),
            "脚本",
            Target::Script(path),
        );
        action.scope = scope;
        action.detail = detail;
        action.register(m);
    }
}
pub fn script_id(path: &Path) -> Result<String, String> {
    use std::io::{self, Read};
    const MAX_BYTES: u64 = 32 * 1024 * 1024;
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    hash.update(path.to_string_lossy().as_bytes());
    hash.update([0]);
    // Keep the existing path + NUL + contents identity. Bound reads even if the file grows.
    if file.metadata().map_err(|e| e.to_string())?.len() > MAX_BYTES
        || io::copy(&mut file.take(MAX_BYTES + 1), &mut hash).map_err(|e| e.to_string())?
            > MAX_BYTES
    {
        return Err("脚本太大".into());
    }
    Ok(format!(
        "script:{}:{:x}",
        path.file_name().unwrap_or_default().to_string_lossy(),
        hash.finalize()
    ))
}
// The scanner prefixes search_ when a second preset with the same name
// appears. Resolve only the same file ID across that change, never the name.
// A legacy assisted slot must stay manual even after the conflict disappears.
fn search_fallback(map: &Catalog, base: &str, slot: &str) -> Option<Action> {
    let raw = base.strip_prefix("template:")?;
    let original = raw.strip_prefix("search_").unwrap_or(raw);
    if original != "title_text_plus"
        && !original.strip_prefix("t_").is_some_and(|hash| {
            hash.len() == 64
                && hash
                    .bytes()
                    .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
        })
    {
        return None;
    }
    let alternate = if original == raw {
        format!("template:search_{original}")
    } else {
        format!("template:{original}")
    };
    let mut action = map.get(&alternate)?.clone();
    let template = action.template.as_mut()?;
    if (slot != base && template.category != "transition") || template.method == "fairlight" {
        return None;
    }
    // File-backed presets and Text+ have the same display and lookup names.
    // Slot aliases are applied only after resolving this action.
    action.target = match map.get("key:editSearchInEffects").map(|a| &a.target) {
        Some(Target::Keys(chord)) => Target::Search(
            *chord,
            SearchQuery {
                term: action.label.clone(),
                auto_name: None,
            },
        ),
        _ => Target::Disabled,
    };
    action.id = slot.into();
    action.key = "搜索".into();
    template.method = "search".into();
    Some(action)
}

pub fn resolve(id: &str, cfg: &Config, map: &Catalog, page: &str, api: bool) -> Action {
    if let Some(entry) = cfg.snippets.get(id) {
        return Action::new(
            id,
            &entry.name,
            "填入",
            "常用内容",
            Target::Text(entry.value.clone()),
        );
    }
    let base = template_parts(id).map_or(id, |p| p.base);
    let mut a = match map.get(base) {
        Some(a)
            if id == base
                || a.template
                    .as_ref()
                    .is_some_and(|t| t.method.ends_with("_transition")) =>
        {
            Some(a.clone())
        }
        Some(_) => None,
        None => search_fallback(map, base, id),
    }
    .unwrap_or_else(|| {
        let chord = id.strip_prefix("chord:").and_then(keymap::parse_chord);
        let label = match chord {
            Some(c) => c.label(),
            None if id.is_empty() => "空".into(),
            None => "已失效".into(),
        };
        Action::new(
            id,
            label.clone(),
            label,
            "快捷键",
            chord.map_or(Target::Disabled, Target::Keys),
        )
    });
    if base != id {
        a.id = id.into();
    }
    let reason = if !a.supports_page(page) {
        Some("页面不符")
    } else if matches!(a.target, Target::Script(_)) && !cfg.trusted_scripts.contains(&a.id) {
        Some("未授权")
    } else if matches!(
        a.target,
        Target::Api(_) | Target::Effect | Target::Template | Target::Search(..)
    ) && !api
    {
        Some("未连接")
    } else if !a.enabled() {
        Some("未绑定")
    } else {
        None
    };
    if let Some(reason) = reason {
        a.target = Target::Disabled;
        a.key = reason.into();
    }
    a
}

pub fn resolve_slot(index: usize, cfg: &Config, map: &Catalog, page: &str, api: bool) -> Action {
    let (id, name) = cfg.slot(page, index);
    let mut action = resolve(id, cfg, map, page, api);
    if !name.is_empty() {
        name.clone_into(&mut action.label);
    }
    action
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn script_identity_preserves_existing_trust() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        let root = env::temp_dir().join(format!(
            "wheel-trust-{}-{}",
            std::process::id(),
            now.as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let path = root.join("示例.py");
        let body = b"# fixture\n".repeat(2000);
        fs::write(&path, &body).unwrap();
        let mut previous = Sha256::new();
        previous.update(path.to_string_lossy().as_bytes());
        previous.update([0]);
        previous.update(&body);
        let id = format!("script:示例.py:{:x}", previous.finalize());
        assert_eq!(script_id(&path).unwrap(), id);

        let mut map = Catalog::new();
        let mut cfg = Config::default();
        scan(&root, &root, "用户", 0, &mut map);
        assert!(!resolve(&id, &cfg, &map, "edit", true).enabled());
        cfg.trusted_scripts.push(id.clone());
        assert!(resolve(&id, &cfg, &map, "edit", true).enabled());

        fs::write(&path, b"# edited\n").unwrap();
        let edited = script_id(&path).unwrap();
        assert_ne!(edited, id);
        map.clear();
        scan(&root, &root, "用户", 0, &mut map);
        assert!(!resolve(&edited, &cfg, &map, "edit", true).enabled());
        assert!(!resolve(&id, &cfg, &map, "edit", true).enabled());

        fs::File::create(&path)
            .unwrap()
            .set_len(32 * 1024 * 1024 + 1)
            .unwrap();
        assert!(script_id(&path).is_err());
        fs::remove_file(path).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn validate_template_ids_and_transition_options() {
        let mut cfg = Config::default();
        for id in [
            "x",
            "title_text_plus",
            "A-03:start:right:1000",
            "b:end:left:0",
            "fx:end:center:24",
        ] {
            cfg.layouts.get_mut("edit").unwrap()[1] = format!("template:{id}");
            cfg.validate().unwrap();
        }
        let parts = template_parts("template:dissolve").unwrap();
        assert_eq!(
            (parts.position, parts.alignment, parts.duration),
            ("end", "center", 0)
        );
        for bad in [
            "",
            ":",
            "fx:bad:center:0",
            "fx:start:none:0",
            "fx:end:left:-1",
            "fx:start:right:00",
            "fx:end:left:+1",
            "fx:end:center:1001",
            "fx:end:left:1:",
            "fx:start",
            "fx:",
            "中文",
            "fx\n",
            "dir/file",
            &"x".repeat(129),
        ] {
            cfg.layouts.get_mut("edit").unwrap()[1] = format!("template:{bad}");
            assert!(
                cfg.validate().is_err(),
                "unexpected template accepted {bad}"
            );
        }
    }
    #[test]
    fn template_slots_keep_scope_binding_and_search_separate() {
        let mut cfg = Config::default();
        cfg.layouts.remove("edit");
        cfg.layouts.get_mut("common").unwrap()[0] = "template:fx:start:right:24".into();
        let mut aliases = vec![String::new(); 24];
        aliases[0] = "转入".into();
        cfg.aliases.insert("common".into(), aliases);
        cfg.validate().unwrap();
        let mut template:Template = serde_json::from_value(serde_json::json!({
            "id":"fx","name":"Flip 3D","method":"fusion_transition","category":"transition",
            "value":"Flip 3D","origin":"内置","group":"Fusion 转场","third_party":false,"detail":"Flip 3D"
        })).unwrap();
        let mut map = Catalog::new();
        add_templates(&mut map, std::slice::from_ref(&template));
        let a = resolve_slot(0, &cfg, &map, "edit", true);
        assert_eq!(a.id, "template:fx:start:right:24");
        assert_eq!(a.label, "转入");
        assert!(matches!(a.target, Target::Template));
        assert!(!resolve_slot(0, &cfg, &map, "edit", false).enabled());
        assert!(!resolve_slot(0, &cfg, &map, "cut", true).enabled());
        let data = serde_json::to_value(&a).unwrap();
        assert_eq!(data["method"], "fusion_transition");
        assert!(data.get("value").is_none());
        template.info.method = "search".into();
        template.id = "search_fx".into();
        for key in ["Shift+Space", "Ctrl+K", ""] {
            let chord = keymap::parse_chord(key);
            let bindings =
                Bindings::from([("editSearchInEffects".into(), chord.into_iter().collect())]);
            let mut map = catalog(&bindings, false);
            add_templates(&mut map, std::slice::from_ref(&template));
            let search = resolve("template:search_fx", &cfg, &map, "edit", true);
            assert_eq!(
                search.target,
                chord.map_or(Target::Disabled, |c| Target::Search(
                    c,
                    SearchQuery {
                        term: "Flip 3D".into(),
                        auto_name: None,
                    }
                ))
            );
            assert!(!resolve("template:search_fx:end:left:20", &cfg, &map, "edit", true).enabled());
            assert!(!resolve_slot(0, &cfg, &map, "edit", true).enabled());
        }
    }
    #[test]
    fn search_slots_never_auto_confirm_even_with_a_unique_result() {
        let mut cfg = Config::default();
        let slot = "template:search_title_scroll";
        cfg.layouts.get_mut("edit").unwrap()[0] = slot.into();
        let mut aliases = vec![String::new(); 24];
        aliases[0] = "片尾名单".into();
        cfg.aliases.insert("edit".into(), aliases);
        let chord = keymap::parse_chord("Ctrl+K").unwrap();
        let keys = Bindings::from([("editSearchInEffects".into(), vec![chord])]);
        let template: Template = serde_json::from_value(serde_json::json!({
            "id":"search_title_scroll", "name":"滚动字卡","value":"Scroll",
            "category":"title","method":"search","origin":"达芬奇内置",
            "group":"内置标题","third_party":false,"detail":"Scroll"
        }))
        .unwrap();
        for category in ["title", "generator", "transition", "template"] {
            let mut entry = template.clone();
            entry.info.category = category.into();
            let mut map = catalog(&keys, false);
            add_templates(&mut map, &[entry]);
            let action = resolve_slot(0, &cfg, &map, "edit", true);
            assert_eq!(action.id, slot);
            assert_eq!(action.label, "片尾名单");
            assert_eq!(action.key, "搜索");
            assert_eq!(action.template.unwrap().method, "search");
            assert_eq!(
                action.target,
                Target::Search(
                    chord,
                    SearchQuery {
                        term: "Scroll".into(),
                        auto_name: None,
                    }
                )
            );
            assert!(!resolve_slot(0, &cfg, &map, "fusion", true).enabled());
            assert!(!resolve_slot(0, &cfg, &map, "edit", false).enabled());
        }
        let mut third_party = template.clone();
        third_party.info.third_party = true;
        let mut ambiguous = template.clone();
        ambiguous.ambiguous = true;
        let mut collision = template.clone();
        collision.id = "other".into();
        collision.name = "Other".into();
        collision.value = "SCROLL".into();
        collision.info.category = "transition".into();
        for rows in [
            vec![third_party],
            vec![ambiguous],
            vec![template, collision],
        ] {
            let mut map = catalog(&keys, false);
            add_templates(&mut map, &rows);
            let action = resolve_slot(0, &cfg, &map, "edit", true);
            assert_eq!(action.key, "搜索");
            assert_eq!(action.template.unwrap().method, "search");
            assert_eq!(
                action.target,
                Target::Search(
                    chord,
                    SearchQuery {
                        term: "Scroll".into(),
                        auto_name: None,
                    }
                )
            );
        }
    }

    #[test]
    fn added_or_removed_duplicate_keeps_old_file_slots_manual() {
        let chord = keymap::parse_chord("Shift+Space").unwrap();
        let keys = Bindings::from([("editSearchInEffects".into(), vec![chord])]);
        let file = format!("t_{}", "a".repeat(64));
        let assisted = format!("search_{file}");
        for (category, old, current, method, params) in [
            ("title", &*file, &*assisted, "search", ""),
            ("title", &*assisted, &*file, "fusion_title", ""),
            (
                "transition",
                &*file,
                &*assisted,
                "search",
                ":start:right:24",
            ),
            ("transition", &*assisted, &*file, "fusion_transition", ""),
            (
                "title",
                "title_text_plus",
                "search_title_text_plus",
                "search",
                "",
            ),
        ] {
            let mut cfg = Config::default();
            let slot = format!("template:{old}{params}");
            cfg.layouts.get_mut("edit").unwrap()[0] = slot.clone();
            let mut names = vec![String::new(); 24];
            names[0] = "自定义".into();
            cfg.aliases.insert("edit".into(), names);
            let entry: Template = serde_json::from_value(serde_json::json!({
                "id":current,"method":method,"category":category,"name":"Sample","value":"Sample",
                "origin":"用户模板","detail":"same path","group":"Fusion","third_party":true
            }))
            .unwrap();
            let mut map = catalog(&keys, false);
            add_templates(&mut map, &[entry]);
            let action = resolve_slot(0, &cfg, &map, "edit", true);
            assert_eq!(action.id, slot);
            assert_eq!(action.label, "自定义");
            assert_eq!(action.key, "搜索");
            assert_eq!(
                action.target,
                Target::Search(
                    chord,
                    SearchQuery {
                        term: "Sample".into(),
                        auto_name: None
                    }
                )
            );
            assert!(!resolve_slot(0, &cfg, &map, "cut", true).enabled());
            if category != "transition" {
                assert!(
                    !resolve(&format!("{slot}:end:left:10"), &cfg, &map, "edit", true).enabled()
                );
            }
            let other = format!("template:t_{}", "b".repeat(64));
            assert!(!resolve(&other, &cfg, &map, "edit", true).enabled());
            map.remove("key:editSearchInEffects");
            assert!(!resolve_slot(0, &cfg, &map, "edit", true).enabled());
        }
    }

    #[test]
    fn effect_scope_matches_media_and_keeps_ids_across_renames() {
        let mut cfg = Config::default();
        let mut map = Catalog::new();
        let entries = [
            Effect {
                category: "ofx".into(),
                id: "FX:1/模糊".into(),
                name: "高斯模糊".into(),
                media: vec![Medium::Video, Medium::Photo],
            },
            Effect {
                category: "fusion".into(),
                id: "FX:1/模糊".into(),
                name: "高斯模糊".into(),
                media: vec![Medium::Photo],
            },
            Effect {
                category: "audio".into(),
                id: "Audio FX/Reverb".into(),
                name: "Reverb".into(),
                media: vec![Medium::Audio],
            },
        ];
        add_effects(&mut map, &entries);
        assert_eq!(map.len(), 3);
        for (e, pages) in entries.iter().zip([
            &["edit", "cut", "photo"][..],
            &["photo"],
            &["edit", "cut", "fairlight"],
        ]) {
            for page in PAGES {
                assert_eq!(
                    resolve(&e.slot(), &cfg, &map, page, true).enabled(),
                    pages.contains(&page)
                );
                assert!(!resolve(&e.slot(), &cfg, &map, page, false).enabled());
            }
        }
        let slot = "effect:ofx:FX:1/模糊";
        cfg.layouts.get_mut("edit").unwrap()[0] = slot.into();
        assert_eq!(resolve_slot(0, &cfg, &map, "edit", true).label, "高斯模糊");
        let mut names = vec![String::new(); 24];
        names[0] = "柔焦".into();
        cfg.aliases.insert("edit".into(), names);
        cfg.validate().unwrap();
        let cfg: Config = serde_json::from_value(serde_json::json!(cfg)).unwrap();
        let action = resolve_slot(0, &cfg, &map, "edit", true);
        assert_eq!(action.label, "柔焦");
        assert_eq!(action.id, slot);
        assert!(matches!(action.target, Target::Effect));
        map.remove(slot);
        assert!(!resolve_slot(0, &cfg, &map, "edit", true).enabled());
    }
    #[test]
    fn reject_malformed_effects_and_limit_native_search_to_edit() {
        let mut cfg = Config::default();
        for bad in [
            "effect:ofx:",
            "effect:ofx",
            "effect:fake:Blur",
            "effect:audio:  ",
            "effect:fusion:x\n",
            &format!("effect:ofx:{}", "x".repeat(2048)),
        ] {
            cfg.layouts.get_mut("edit").unwrap()[0] = bad.into();
            assert!(cfg.validate().is_err());
        }
        let keys = Bindings::from([(
            "editSearchInEffects".into(),
            vec![keymap::parse_chord("Shift+Space").unwrap()],
        )]);
        let map = catalog(&keys, false);
        for page in PAGES {
            let a = resolve("key:editSearchInEffects", &cfg, &map, page, true);
            assert_eq!(a.enabled(), page == "edit");
        }
    }
    #[test]
    fn defaults() {
        let c = Config::default();
        c.validate().unwrap();
        assert_eq!(c.layout("fusion"), c.layout("common"));
        assert_ne!(c.layout("color"), c.layout("edit"));
        assert_eq!(&c.layout("edit")[..8], &c.layout("color")[..8]);
        assert_eq!(keymap::label("editBladeRazor"), "切开片段");
        assert!(serde_json::from_str::<Config>(&serde_json::to_string(&c).unwrap()).is_ok());
    }
    #[test]
    fn old_layouts_keep_original_commands_and_gain_empty_content() {
        let mut old = serde_json::json!(Config::default());
        old["layouts"]["edit"][1] = serde_json::json!("chord:Ctrl+M");
        old["radius"] = serde_json::json!(245);
        let obj = old.as_object_mut().unwrap();
        obj.remove("aliases");
        obj.remove("snippets");
        obj.remove("theme");
        let c: Config = serde_json::from_value(old).unwrap();
        c.validate().unwrap();
        assert_eq!(c.radius, 245);
        assert_eq!(c.theme, "amber");
        assert_eq!(c.layout("edit")[1], "chord:Ctrl+M");
        assert!(c.aliases.is_empty() && c.snippets.is_empty());
    }
    #[test]
    fn names_follow_the_layout_and_only_change_their_slot() {
        let mut cfg = Config::default();
        let keys = Bindings::from([(
            "controlPlayToggle".into(),
            vec![keymap::parse_chord("Space").unwrap()],
        )]);
        let m = catalog(&keys, false);
        let mut names = vec![String::new(); 24];
        names[0] = "开始播放".into();
        cfg.aliases.insert("common".into(), names);
        cfg.layouts.get_mut("common").unwrap()[1] = "key:controlPlayToggle".into();
        cfg.validate().unwrap();
        let a = resolve_slot(0, &cfg, &m, "fusion", false);
        assert_eq!(a.label, "开始播放");
        assert_eq!(a.id, "key:controlPlayToggle");
        assert_eq!(a.key, "Space");
        assert!(matches!(a.target, Target::Keys(_)));
        assert_eq!(resolve_slot(1, &cfg, &m, "fusion", false).label, "播放暂停");
        assert_eq!(resolve_slot(0, &cfg, &m, "edit", false).label, "播放暂停");
        cfg.aliases.get_mut("common").unwrap()[0].clear();
        assert_eq!(resolve_slot(0, &cfg, &m, "fusion", false).label, "播放暂停");
    }
    #[test]
    fn invalid_aliases_are_rejected() {
        let mut cfg = Config::default();
        cfg.aliases.insert("media".into(), vec![String::new(); 24]);
        assert!(cfg.validate().is_err());
        cfg.aliases.clear();
        cfg.aliases.insert("edit".into(), vec![String::new(); 23]);
        assert!(cfg.validate().is_err());
        cfg.aliases.get_mut("edit").unwrap().push(String::new());
        for value in ["  ".into(), "演示\r".into(), "字".repeat(33)] {
            cfg.aliases.get_mut("edit").unwrap()[0] = value;
            assert!(cfg.validate().is_err());
        }
        cfg.aliases.get_mut("edit").unwrap()[0] = "🎬".repeat(32);
        cfg.validate().unwrap();
        cfg.layouts.get_mut("edit").unwrap()[0].clear();
        assert!(cfg.validate().is_err());
    }
    #[test]
    fn snippet_preserves_literal_text_and_never_uses_it_as_a_label() {
        let mut cfg = Config::default();
        let id = "text:Counter_42-test";
        let value = r"  F:\项目\🎬\sample file\%TEMP%\  ";
        cfg.snippets.insert(
            id.into(),
            Snippet {
                name: "切换到素材目录".into(),
                value: value.into(),
            },
        );
        cfg.layouts.get_mut("common").unwrap()[1] = id.into();
        let cfg: Config = serde_json::from_slice(&serde_json::to_vec(&cfg).unwrap()).unwrap();
        cfg.validate().unwrap();
        let m = catalog(&Bindings::new(), false);
        assert!(!m.contains_key(id));
        let a = resolve_slot(1, &cfg, &m, "media", false);
        assert_eq!(a.label, "切换到素材目录");
        assert_eq!(a.key, "填入");
        assert!(!serde_json::to_string(&a).unwrap().contains("sample file"));
        assert!(matches!(a.target,Target::Text(ref s) if s == value));
        let mut cfg = cfg;
        let mut names = vec![String::new(); 24];
        names[1] = "12345678".into();
        cfg.aliases.insert("common".into(), names);
        assert_eq!(resolve_slot(1, &cfg, &m, "media", false).label, "12345678");
        cfg.aliases.get_mut("common").unwrap()[1] = "123456789".into();
        assert_eq!(resolve_slot(1, &cfg, &m, "media", false).label, "123456789");
        cfg.snippets.clear();
        assert!(cfg.validate().is_err());
        assert!(!resolve_slot(1, &cfg, &m, "media", false).enabled());
    }
    #[test]
    fn snippets_require_bounded_single_line_literals() {
        let mut cfg = Config::default();
        let entry = Snippet {
            name: "常用路径".into(),
            value: "🎬".repeat(512),
        };
        for id in [
            "text:",
            "text:x y",
            "text:a/path",
            "chord:Enter",
            "text:素材",
            &format!("text:{}", "a".repeat(65)),
        ] {
            cfg.snippets.insert(id.into(), entry.clone());
            assert!(cfg.validate().is_err());
            cfg.snippets.clear();
        }
        cfg.snippets.insert("text:demo".into(), entry.clone());
        cfg.validate().unwrap();
        for value in [
            "",
            "   ",
            "x\0",
            "x\t",
            "x\n",
            "x\r",
            "x\u{0085}",
            "x\u{2028}",
            "x\u{2029}",
            &format!("{}x", entry.value),
        ] {
            cfg.snippets.get_mut("text:demo").unwrap().value = value.into();
            assert!(cfg.validate().is_err());
        }
        cfg.snippets.clear();
        for i in 0..128 {
            cfg.snippets.insert(format!("text:{i}"), entry.clone());
        }
        cfg.validate().unwrap();
        cfg.snippets.insert("text:more".into(), entry);
        assert!(cfg.validate().is_err());
    }
    #[test]
    fn reject_invalid() {
        let mut c = Config::default();
        c.layouts.get_mut("common").unwrap().pop();
        assert!(c.validate().is_err());
        let c = Config {
            trigger: "Esc".into(),
            ..Default::default()
        };
        assert!(c.validate().is_err());
    }
    #[test]
    fn disabled_unavailable() {
        let c = Config::default();
        let m = catalog(&Bindings::new(), false);
        assert!(!resolve("key:missing", &c, &m, "edit", true).enabled());
        assert!(!resolve("api:save", &c, &m, "edit", false).enabled());
        assert!(resolve("api:page:edit", &c, &m, "color", true).enabled());
        assert!(resolve("chord:Ctrl+K", &c, &m, "edit", false).enabled());
    }
}
