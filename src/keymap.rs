//! Read-only Resolve keyboard maps. Keep IDs without usable shortcuts in the
//! catalog: falling back to a default key could call a different command.
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

pub type Bindings = BTreeMap<String, Vec<Chord>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Chord {
    pub vk: u16,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

// The Win32 OEM keys below correspond to a US/Chinese standard PC layout.
// The first spelling is the canonical one for settings and display.
const KEYS: &[(u16, &str)] = &[
    (0x08, "Backspace"),
    (0x09, "Tab"),
    (0x0d, "Enter"),
    (0x13, "Pause"),
    (0x1b, "Esc"),
    (0x20, "Space"),
    (0x21, "PageUp"),
    (0x22, "PageDown"),
    (0x23, "End"),
    (0x24, "Home"),
    (0x25, "Left"),
    (0x26, "Up"),
    (0x27, "Right"),
    (0x28, "Down"),
    (0x2d, "Insert"),
    (0x2e, "Delete"),
    (0x6a, "Num+*"),
    (0x6b, "Num++"),
    (0x6d, "Num+-"),
    (0x6e, "Num+."),
    (0x6f, "Num+/"),
    (0xba, ";"),
    (0xbb, "="),
    (0xbc, ","),
    (0xbd, "-"),
    (0xbe, "."),
    (0xbf, "/"),
    (0xc0, "`"),
    (0xdb, "["),
    (0xdc, "\\"),
    (0xdd, "]"),
    (0xde, "'"),
    (0x0d, "Return"),
    (0x1b, "Escape"),
    (0x20, "空格"),
    (0x20, "Spacebar"),
    (0x21, "PgUp"),
    (0x22, "PgDown"),
    (0x22, "PgDn"),
    (0x25, "←"),
    (0x26, "↑"),
    (0x27, "→"),
    (0x28, "↓"),
    (0x2d, "Ins"),
    (0x2e, "Del"),
];

impl Chord {
    pub fn label(&self) -> String {
        use std::fmt::Write;
        let mut out = String::with_capacity(24);
        for (used, name) in [
            (self.ctrl, "Ctrl+"),
            (self.shift, "Shift+"),
            (self.alt, "Alt+"),
        ] {
            if used {
                out.push_str(name);
            }
        }
        match self.vk {
            0x30..=0x39 | 0x41..=0x5a => out.push(self.vk as u8 as char),
            0x60..=0x69 => write!(out, "Num+{}", self.vk - 0x60).unwrap(),
            0x70..=0x87 => write!(out, "F{}", self.vk - 0x6f).unwrap(),
            vk => out.push_str(KEYS.iter().find(|p| p.0 == vk).map_or("?", |p| p.1)),
        }
        out
    }
}

fn key_code(name: &str, shift: &mut bool) -> Option<u16> {
    let name = name.trim();
    if name.len() == 1 {
        let byte = name.as_bytes()[0];
        if byte.is_ascii_alphanumeric() {
            return Some(byte.to_ascii_uppercase() as u16);
        }
        let shifted = b")!@#$%^&*(:+<_>?~{|}\"";
        if let Some(index) = shifted.iter().position(|c| *c == byte) {
            *shift = true;
            return Some(if index < 10 {
                0x30 + index as u16
            } else {
                [
                    0xba, 0xbb, 0xbc, 0xbd, 0xbe, 0xbf, 0xc0, 0xdb, 0xdc, 0xdd, 0xde,
                ][index - 10]
            });
        }
    }
    if let Some(n) = name
        .strip_prefix(['F', 'f'])
        .and_then(|v| v.parse::<u16>().ok())
    {
        return (1..=24).contains(&n).then(|| n + 0x6f);
    }
    if let [prefix @ .., byte] = name.as_bytes() {
        if prefix.eq_ignore_ascii_case(b"Num+")
            || prefix.eq_ignore_ascii_case(b"Numpad+")
            || (byte.is_ascii_digit() && prefix.eq_ignore_ascii_case(b"Numpad"))
        {
            return num_key(*byte);
        }
    }
    KEYS.iter()
        .find(|p| p.1.eq_ignore_ascii_case(name))
        .map(|p| p.0)
}

fn num_key(byte: u8) -> Option<u16> {
    match byte {
        b'0'..=b'9' => Some(0x60 + (byte - b'0') as u16),
        b'*' => Some(0x6a),
        b'+' => Some(0x6b),
        b'-' => Some(0x6d),
        b'.' => Some(0x6e),
        b'/' => Some(0x6f),
        _ => None, // Num+Enter is not the main Enter key.
    }
}

/// Parses one chord, including punctuation such as Ctrl++, Num++ and Ctrl+,.
/// Unknown modifiers and multi-stroke sequences must never lose part of a key.
pub fn parse_chord(s: &str) -> Option<Chord> {
    if s.len() > 100 {
        return None;
    }
    let mut rest = s.trim();
    let (mut ctrl, mut shift, mut alt) = (false, false, false);
    while let Some((prefix, tail)) = rest.split_once('+') {
        match prefix.trim() {
            p if !ctrl && (p.eq_ignore_ascii_case("Ctrl") || p.eq_ignore_ascii_case("Control")) => {
                ctrl = true
            }
            p if !shift && p.eq_ignore_ascii_case("Shift") => shift = true,
            p if !alt && p.eq_ignore_ascii_case("Alt") => alt = true,
            _ => break,
        }
        rest = tail.trim_start();
    }
    let vk = key_code(rest, &mut shift)?;
    Some(Chord {
        vk,
        ctrl,
        shift,
        alt,
    })
}

// Qt::KeyboardModifiers occupy the upper bits of the serialized key.
fn qt_chord(value: u32) -> Option<Chord> {
    if value & 0xd000_0000 != 0 {
        return None;
    } // Meta / GroupSwitch / unknown
    let mut shift = value & 0x0200_0000 != 0;
    let code = value & 0x01ff_ffff;
    let vk = if value & 0x2000_0000 != 0 {
        num_key(code.try_into().ok()?)?
    } else {
        match code {
            0x20 => 0x20,
            0x21..=0x7e => key_code(std::str::from_utf8(&[code as u8]).ok()?, &mut shift)?,
            0x0100_0000 => 0x1b,
            0x0100_0001 => 0x09,
            0x0100_0002 => {
                shift = true;
                0x09
            }
            0x0100_0003 => 0x08,
            0x0100_0004 => 0x0d,
            0x0100_0006 => 0x2d,
            0x0100_0007 => 0x2e,
            0x0100_0008 => 0x13,
            0x0100_0010 => 0x24,
            0x0100_0011 => 0x23,
            0x0100_0012 => 0x25,
            0x0100_0013 => 0x26,
            0x0100_0014 => 0x27,
            0x0100_0015 => 0x28,
            0x0100_0016 => 0x21,
            0x0100_0017 => 0x22,
            0x0100_0030..=0x0100_0047 => 0x70 + (code as u16 - 0x30),
            _ => return None, // Includes zero placeholders and global media controls.
        }
    };
    Some(Chord {
        vk,
        ctrl: value & 0x0400_0000 != 0,
        shift,
        alt: value & 0x0800_0000 != 0,
    })
}

fn read_text(path: &Path) -> Result<String, String> {
    const MAX: u64 = 32 * 1024 * 1024;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("无法读取键位文件 {e}"))?;
    if bytes.len() as u64 > MAX {
        return Err("键位文件超过 32 MiB".into());
    }
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        utf16(&bytes[2..], bytes[0] == 0xff).ok_or_else(|| "无效 UTF-16 键位文件".into())
    } else {
        String::from_utf8(bytes).map_err(|_| "无法识别键位文件编码".into())
    }
}

fn utf16(bytes: &[u8], little: bool) -> Option<String> {
    let (pairs, rest) = bytes.as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    let words = pairs.iter().map(|&pair| {
        if little {
            u16::from_le_bytes(pair)
        } else {
            u16::from_be_bytes(pair)
        }
    });
    let mut out = String::with_capacity(pairs.len());
    for c in char::decode_utf16(words) {
        out.push(c.ok()?);
    }
    Some(out)
}

fn add(map: &mut Bindings, key: impl AsRef<str> + Into<String>, values: Vec<Chord>) -> Option<()> {
    let id = key.as_ref();
    if id.is_empty() || id.len() > 8192 || id.chars().any(char::is_control) || map.len() >= 65536 {
        return None;
    }
    // In the binary map the first separator after a panel name is doubled.
    let mut id = key.into();
    if let Some(i) = id.find("..") {
        id.remove(i);
    }
    map.insert(id, values).is_none().then_some(())
}

fn parse_lines(text: &str) -> Option<Bindings> {
    parse_with_local(text, || load_local().ok())
}

fn parse_with_local(text: &str, local: impl FnOnce() -> Option<Bindings>) -> Option<Bindings> {
    let mut base = Bindings::new();
    let mut map = Bindings::new();
    let mut depth = 0u8;
    let mut imported = false;
    for line in text.lines() {
        let line = line.trim_start_matches('\u{feff}').trim();
        // The bridge expands parent presets in place. Each section may replace
        // inherited assignments, including an explicit empty assignment.
        if line == "# ResolveWheel base begin" {
            if imported || !map.is_empty() || !base.is_empty() {
                return None;
            }
            depth = depth.checked_add(1)?;
            continue;
        }
        if line == "# ResolveWheel overrides" {
            depth = depth.checked_sub(1)?;
            base.append(&mut map);
            if base.is_empty() || base.len() > 65536 {
                return None;
            }
            continue;
        }
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        if let Some(rest) = line
            .strip_prefix("import")
            .and_then(|s| s.strip_prefix(char::is_whitespace))
        {
            let name = rest.trim().strip_prefix('"')?.strip_suffix('"')?;
            if imported
                || depth != 0
                || !map.is_empty()
                || !base.is_empty()
                || name.trim().is_empty()
                || name.contains(['"', '/', '\\', ':'])
                || name.chars().any(char::is_control)
            {
                return None;
            }
            // A manual export may contain only a delta. Never interpret the
            // preset name as a path or command. Use the active local XML only.
            imported = true;
            continue;
        }
        let (id, rhs) = line.split_once(":=")?;
        let mut values = Vec::new();
        for value in rhs.split('|') {
            // Resolve exports these Qt standard key names even on Windows.
            let value = match value.trim() {
                "Cut" => "Ctrl+X",
                "Copy" => "Ctrl+C",
                "Paste" => "Ctrl+V",
                value => value,
            };
            if let Some(chord) = parse_chord(value).filter(|c| !values.contains(c)) {
                values.push(chord);
            }
            if values.len() > 32 {
                return None;
            }
        }
        add(&mut map, id.trim(), values)?;
    }
    if depth != 0 {
        return None;
    }
    if imported {
        base = local().unwrap_or_default();
    }
    base.append(&mut map);
    (!base.is_empty() && base.len() <= 65536).then_some(base)
}

/// Read a Resolve text export (commandID := binding | alternative).
pub fn parse_export(path: &Path) -> Result<Bindings, String> {
    parse_lines(&read_text(path)?).ok_or_else(|| "无法识别 Resolve 键盘预设导出文件".into())
}

// Strictly read the three leaf elements we need. Never write Resolve preferences.
fn leaf<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let tag = format!("<{name}>");
    let (_, tail) = xml.split_once(&tag)?;
    if tail.contains(&tag) {
        return None;
    }
    let (value, _) = tail.split_once(&format!("</{name}>"))?;
    (!value.contains('<')).then_some(value)
}

fn unescape(value: &str) -> Option<String> {
    let mut rest = value;
    let mut out = String::new();
    while let Some((before, tail)) = rest.split_once('&') {
        out.push_str(before);
        let (entity, next) = tail.split_once(';')?;
        out.push(match entity {
            "lt" => '<',
            "gt" => '>',
            "amp" => '&',
            "quot" => '"',
            "apos" => '\'',
            n if n.starts_with("#x") => char::from_u32(u32::from_str_radix(&n[2..], 16).ok()?)?,
            n if n.starts_with('#') => char::from_u32(n[1..].parse().ok()?)?,
            _ => return None,
        });
        rest = next;
    }
    out.push_str(rest);
    Some(out)
}

fn decode_hex(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(text.len() / 2);
    let mut digits = text.bytes().filter(|c| !c.is_ascii_whitespace());
    while let Some(high) = digits.next() {
        let a = (high as char).to_digit(16)?;
        let b = (digits.next()? as char).to_digit(16)?;
        bytes.push(((a << 4) | b) as u8);
    }
    Some(bytes)
}

// Version 1 Qt stream: big-endian u32 lengths in bytes, UTF-16BE strings.
struct Stream<'a>(&'a [u8]);
impl<'a> Stream<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (value, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(value)
    }
    fn word(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }
    fn chunk(&mut self) -> Option<&'a [u8]> {
        let len = self.word()?;
        self.take(len as usize)
    }
    fn string(&mut self) -> Option<String> {
        let data = self.chunk()?;
        if data.len() > 16384 {
            return None;
        }
        utf16(data, false)
    }
    fn count(&mut self, max: u32) -> Option<u32> {
        self.word().filter(|n| *n <= max)
    }
}

fn read_preset(mut data: Stream<'_>) -> Option<Bindings> {
    if data.word()? != 1 {
        return None;
    }
    let mut map = Bindings::new();
    for _ in 0..data.count(65536)? {
        let id = data.string()?;
        let mut values = Vec::new();
        for _ in 0..data.count(32)? {
            let strokes = data.count(4)?;
            if strokes == 1 {
                if let Some(chord) = qt_chord(data.word()?).filter(|c| !values.contains(c)) {
                    values.push(chord);
                }
            } else {
                // A sequence cannot be represented as a single chord.
                data.take(strokes as usize * 4)?;
            }
        }
        add(&mut map, id, values)?;
    }
    (data.0.is_empty() && !map.is_empty()).then_some(map)
}

fn select_preset(list: &[u8], name: &str) -> Option<Bindings> {
    let mut data = Stream(list);
    if data.word()? != 1 || name.is_empty() {
        return None;
    }
    let mut found = None;
    for _ in 0..data.count(1024)? {
        let candidate = data.string()?;
        let block = data.chunk()?;
        if candidate == name {
            if found.is_some() {
                return None;
            }
            found = Some(read_preset(Stream(block))?);
        }
    }
    if !data.0.is_empty() {
        return None;
    }
    found
}

fn preference_file(filename: &str) -> Result<String, String> {
    let app = std::env::var_os("APPDATA").ok_or("找不到当前用户配置目录")?;
    let dir = Path::new(&app)
        .join("Blackmagic Design")
        .join("DaVinci Resolve")
        .join("Preferences");
    read_text(&dir.join(filename))
}

pub fn load_local() -> Result<Bindings, String> {
    let config = preference_file("config.user.xml")?;
    if leaf(&config, "KeyboardMappings").map(str::trim) != Some("-1") {
        return Err("未检测到已启用的自定义键盘预设，请使用 Resolve 导出".into());
    }
    let preset = leaf(&config, "CustomKeyboardPreset")
        .and_then(unescape)
        .ok_or("无法读取当前自定义键盘预设名称")?;
    load_named(&preset)
}

/// Read the exact named entry from Resolve's single local preset list.
/// The name is a lookup key, never part of a filesystem path.
pub fn load_named(name: &str) -> Result<Bindings, String> {
    let xml = preference_file("keyboard.preset.xml")?;
    leaf(&xml, "PresetListBA")
        .and_then(decode_hex)
        .and_then(|bytes| select_preset(&bytes, name))
        .ok_or_else(|| "未匹配已保存的键盘预设或格式不兼容，请使用 Resolve 导出".into())
}

/// Human-readable name for the wheel. Keep using the ID as the lookup key.
pub fn label(id: &str) -> String {
    match id {
        "controlPlayToggle" => "播放暂停",
        "controlStop" => "停止",
        "controlPlayAgain" => "再次播放",
        "controlPlayForward" => "正向播放",
        "controlPlayReverse" => "反向播放",
        "controlFastForward" => "快进",
        "controlFastReverse" => "快退",
        "controlPlaySlow" => "慢放",
        "controlTimelineStart" => "时间线开头",
        "controlTimelineEnd" => "时间线结尾",
        "controlClipNext" => "下一剪辑点",
        "controlClipPrev" => "上一剪辑点",
        "controlGapNext" => "下一空隙",
        "controlGapPrev" => "上一空隙",
        "controlStepForward" => "前进一帧",
        "controlStepReverse" => "后退一帧",
        "controlLargeStepForward" => "多帧前进",
        "controlLargeStepReverse" => "多帧后退",
        "controlKeyframeNext" => "下一关键帧",
        "controlKeyframePrev" => "上一关键帧",
        "controlMarkersNext" => "下一标记",
        "controlMarkersPrev" => "上一标记",
        "controlFirstFrame" => "首帧",
        "controlLastFrame" => "末帧",
        "controlGoToMousePointer" => "到鼠标位置",
        "controlGotoIn" => "跳到入点",
        "controlGotoOut" => "跳到出点",
        "controlLoop" => "循环播放",
        "controlPlayAroundToPlayAroundCurrentClip" => "播放当前片段",
        "controlPlayAroundToPlayAroundCurrentSelection" => "播放所选",
        "controlPlayAroundToPlayAroundIn" => "播放入点周围",
        "controlPlayAroundToPlayAroundOut" => "播放出点周围",
        "controlPlayAroundToPlayInToOut" => "播放入出点",
        "controlPlayAroundToPlayToIn" => "播放至入点",
        "controlPlayAroundToPlayToOut" => "播放至出点",
        "controlRenderCacheCycle" => "切换渲染缓存",
        "controlTimecode" => "时间码",
        "controlTimecodeDecrement" => "时间码减",
        "controlTimecodeIncrement" => "时间码加",
        "clipFindClipInMediaPool" => "定位到媒体池",
        "clipChangeClipDuration" => "片段时长",
        "clipChangeClipSpeed" => "片段速度",
        "clipFreezeFrame" => "定格",
        "clipRetimeControls" => "变速控制",
        "clipResetRetime" => "重置变速",
        "clipAudioDecreaseAudioLevel1dB" => "音量减1dB",
        "clipAudioIncreaseAudioLevel1dB" => "音量加1dB",
        "clipAudioDecreaseAudioLevel3dB" => "音量减3dB",
        "clipAudioIncreaseAudioLevel3dB" => "音量加3dB",
        "markMarkerAdd" => "添加标记",
        "markMarkerAddAndModify" => "添加并编辑标记",
        "markMarkerModify" => "修改标记",
        "markMarkerClear" => "删除标记",
        "markMarkerSecondaryAdd" => "添加辅助标记",
        "markFlagAdd" => "添加旗标",
        "markFlagClearAll" => "清除全部旗标",
        "markDeleteFlagCurrentSelected" => "删除所选旗标",
        "markClip" => "标记片段",
        "markSelected" => "标记所选",
        "markCreateSubClip" => "创建子片段",
        "markIn" => "标记入点",
        "markOut" => "标记出点",
        "markResetIn" => "清除入点",
        "markResetOut" => "清除出点",
        "markResetInOut" => "清除入出点",
        "markAudioIn" => "音频入点",
        "markAudioOut" => "音频出点",
        "markAudioResetInOut" => "清除音频入出点",
        "markVideoIn" => "视频入点",
        "markVideoOut" => "视频出点",
        "markVideoResetInOut" => "清除视频入出点",
        "markKeyframeDelete" => "删除关键帧",
        "markKeyframeDeleteAll" => "删除全部关键帧",
        "markKeyframeMakeDynamic" => "动态关键帧",
        "markKeyframeMakeStatic" => "静态关键帧",
        "markConvertDurationMarkerToInOut" => "标记转入出点",
        "markConvertInOutToDurationMarker" => "入出点转标记",
        "editAddTransition" => "添加转场",
        "editAddAudioTransition" => "音频转场",
        "editAddVideoTransition" => "视频转场",
        "editUndo" => "撤销",
        "editRedo" => "重做",
        "editBackspace" => "删除所选",
        "editDelete" => "波纹删除",
        "editDeleteGaps" => "删除空隙",
        "editCut" => "剪切",
        "editCopy" => "复制",
        "editPaste" => "粘贴",
        "editPasteAttributes" => "粘贴属性",
        "editPasteInsert" => "插入粘贴",
        "editPasteValue" => "粘贴数值",
        "editRippleCut" => "波纹剪切",
        "editSelectAll" => "全选",
        "editDeselectAll" => "取消全选",
        "editBlade" => "刀片工具",
        "editBladeRazor" => "切开片段",
        "editPointer" => "选择工具",
        "editTrim" => "修剪工具",
        "editRangeSelection" => "范围选择",
        "editM2SplitClip" => "分割片段",
        "editM2JoinClip" => "合并片段",
        "editMatchFrame" => "匹配帧",
        "editSnapping" => "吸附",
        "editLink" => "链接片段",
        "editLinkedSelection" => "链接选择",
        "editClipEnabled" => "启用片段",
        "editSelectItemAtPlayhead" => "选择播放头下片段",
        "editSelectEditPoint" => "选择剪辑点",
        "editSelectClipsSelectAllAfter" => "选择后方所有片段",
        "editSelectClipsSelectAllBefore" => "选择前方所有片段",
        "editSelectClipsSelectTrackAfter" => "选择轨道后方片段",
        "editSelectClipsSelectTrackBefore" => "选择轨道前方片段",
        "editSearchInEffects" => "搜索效果",
        "editScrubAudio" => "音频擦洗",
        "editToggleDynamicTrimMode" => "动态修剪",
        "editDynamicTrimStop" => "停止动态修剪",
        "editToggleEditPointType" => "切换剪辑点类型",
        "editToggleVideoAudioSelection" => "切换音视频选择",
        "editSwitchToTimelineAfterEdit" => "编辑后切回时间线",
        "editInsertOverwriteActionInsert" => "插入",
        "editInsertOverwriteActionOverwrite" => "覆盖",
        "editInsertOverwriteActionReplace" => "替换",
        "editInsertOverwriteActionPlaceOnTop" => "置于顶层",
        "editInsertOverwriteActionFitToFill" => "适配填充",
        "editInsertOverwriteActionAppendAtEnd" => "追加到末尾",
        "editInsertOverwriteActionRippleOverwrite" => "波纹覆盖",
        "editMoveClipsUp" => "片段上移",
        "editMoveClipsDown" => "片段下移",
        "editNudgeTrimStepNudgeForward" => "向右微移",
        "editNudgeTrimStepNudgeReverse" => "向左微移",
        "editNudgeTrimStepTrimStart" => "修剪开头",
        "editNudgeTrimStepTrimEnd" => "修剪结尾",
        "editNudgeTrimStepExtendEdit" => "延伸剪辑点",
        "editNudgeSwapEditForward" => "向后交换片段",
        "editNudgeSwapEditReverse" => "向前交换片段",
        "trimEditSelectionMode" => "修剪选择模式",
        "trimFadeInToPlayhead" => "淡入至播放头",
        "trimFadeOutToPlayhead" => "淡出至播放头",
        "trimRippleStartToPlayhead" => "波纹修剪开头",
        "trimRippleEndToPlayhead" => "波纹修剪结尾",
        "trimSelectAllItemsAtPlayhead" => "选择播放头下全部",
        "trimSelectAudioEditPoint" => "选择音频剪辑点",
        "trimSelectVideoEditPoint" => "选择视频剪辑点",
        "trimToggleSlideMode" => "切换滑动模式",
        "nodesAddSerial" => "串行节点",
        "nodesAddParallel" => "并行节点",
        "nodesAddLayer" => "图层节点",
        "nodesAddOutside" => "外部节点",
        "nodesAddSplitterCombiner" => "分离合并节点",
        "nodesAddBefore" => "前置节点",
        "nodesToggleCurrent" => "节点开关",
        "nodesToggleAll" => "全部节点开关",
        "nodesLabelCurrent" => "节点命名",
        "nodesNext" => "下一节点",
        "nodesPrevious" => "上一节点",
        "nodesAppend" => "追加节点",
        "nodesExtractCurrent" => "提取当前节点",
        "nodesAddCPW" => "圆形窗口",
        "nodesAddLPW" => "线性窗口",
        "nodesAddPPW" => "多边形窗口",
        "nodesAddPCW" => "曲线窗口",
        "sessionAutoColor" => "自动调色",
        "sessionBaseMemory" => "重置当前调色",
        "sessionBaseMemoryAll" => "重置全部调色",
        "sessionGradeFromOneClipPrior" => "应用上一段调色",
        "sessionGradeFromTwoClipsPrior" => "应用前两段调色",
        "sessionLiveGrade" => "实时调色",
        "sessionLiveGradePause" => "暂停实时调色",
        "sessionTrackForward" => "向前跟踪",
        "sessionTrackReverse" => "向后跟踪",
        "sessionTrackStop" => "停止跟踪",
        "sessionTrackOneFrameForward" => "向前跟踪一帧",
        "sessionTrackOneFrameReverse" => "向后跟踪一帧",
        "sessionVersionAdd" => "新建版本",
        "sessionVersionDefault" => "默认版本",
        "sessionVersionNext" => "下一版本",
        "sessionVersionPrev" => "上一版本",
        "viewActiveWindowSelectionMediaPoolClips" => "媒体池片段",
        "viewActiveWindowSelectionMediaPoolFolders" => "媒体池文件夹",
        "viewActiveWindowSelectionSourceViewer" => "源监视器",
        "viewActiveWindowSelectionTimeline" => "时间线",
        "viewActiveWindowSelectionTimelineViewer" => "时间线监视器",
        "viewActiveWindowSelectionInspector" => "检查器",
        "viewActiveWindowSelectionEffects" => "效果库",
        "viewActiveWindowSelectionEditIndex" => "剪辑索引",
        "viewBypassColorGrades" => "旁路调色",
        "viewHighlightHighlight" => "高亮",
        "viewHighlightHighlightBW" => "黑白高亮",
        "viewHighlightHighlightDiff" => "差值高亮",
        "viewSplitScreenModeOnOffToggle" => "分屏",
        "viewSafeAreaToggle" => "安全区域",
        "viewReferenceWipeToggle" => "划像",
        "viewReferenceWipeInvert" => "反转划像",
        "viewReferenceReposition" => "调整参考位置",
        "viewStillsStillGrab" => "抓取静帧",
        "viewStillsStillPlay" => "播放静帧",
        "viewStillsStillNext" => "下一静帧",
        "viewStillsStillPrev" => "上一静帧",
        "viewZoomActualSize" => "实际大小",
        "viewZoomSubZoomIn" => "放大",
        "viewZoomSubZoomOut" => "缩小",
        "viewZoomSubZoomToFit" => "适应时间线",
        "viewZoomViewerToFit" => "适应监视器",
        "viewToggleSourceTimeline" => "切换源和时间线",
        "viewViewerToggle" => "切换监视器",
        "viewTogglePrimariesLogMode" => "切换一级和Log",
        "workspacePrimaryWorkspaceMedia" => "媒体页",
        "workspacePrimaryWorkspaceFirstCut" => "快编页",
        "workspacePrimaryWorkspaceEdit" => "剪辑页",
        "workspacePrimaryWorkspaceFusion" => "Fusion页",
        "workspacePrimaryWorkspaceColor" => "调色页",
        "workspacePrimaryWorkspaceAudio" => "Fairlight页",
        "workspacePrimaryWorkspaceDeliver" => "交付页",
        "workspaceVideoScopesToggle" => "示波器",
        "workspaceLightboxView" => "灯箱",
        "workspaceViewerModeCinemaViewer" => "影院模式",
        "workspaceViewerModeEnhancedViewer" => "增强监视器",
        "workspaceViewerModeFullViewer" => "全屏监视器",
        "fairlightCreateGroup" => "新建音频编组",
        "fairlightToggleSuspendGroups" => "暂停音频编组",
        "fairlightStatusMonitor" => "音频状态监视器",
        "fileNewProject" => "新建项目",
        "fileNewFolder" => "新建文件夹",
        "fileNewTimeline" => "新建时间线",
        "fileImportMedia" => "导入媒体",
        "fileImportProject" => "导入项目",
        "fileExportProject" => "导出项目",
        "fileImportXml" => "导入时间线",
        "fileExportXml" => "导出时间线",
        "fileProjectManager" => "项目管理器",
        "fileProjectSettings" => "项目设置",
        "fileSaveProject" => "保存项目",
        "fileSaveProjectAs" => "项目另存为",
        "helpMenuSearch" => "搜索菜单",
        "helpManual" => "参考手册",
        "resolveCustomizedActions" => "键盘自定义",
        "resolvePreferences" => "偏好设置",
        "resolveQuit" => "退出达芬奇",
        "resolveAbout" => "关于达芬奇",
        "MediaPool.Context_setPosterFrame" => "设置封面帧",
        "MediaPool.Context_clearPosterFrame" => "清除封面帧",
        "FairlightTimeline.trimCrossfadeSelection" => "音频交叉淡化",
        "FairlightTimeline.editDuplicateSelection" => "复制音频选区",
        "FairlightTimeline.editAddTransition" => "添加音频转场",
        "FusionWidget.fuHotkey_FuFrame_Comp_Choose_Tool" => "添加工具",
        "FusionWidget.fuHotkey_FuFrame_Comp_Choose_Action" => "选择操作",
        "FusionWidget.fuHotkey_FuFrame_Comp_Undo" => "Fusion撤销",
        "FusionWidget.fuHotkey_FuFrame_Comp_Redo" => "Fusion重做",
        "FusionWidget.fuHotkey_FuFrame_ACTION_SHOW_CONSOLE" => "控制台",
        "FusionWidget.fuHotkey_FuFrame_Time_Step_NextKey" => "下一关键帧",
        "FusionWidget.fuHotkey_FuFrame_Time_Step_PrevKey" => "上一关键帧",
        "FusionWidget.fuHotkey_FuFrame_Time_Step_Forward" => "Fusion前进一帧",
        "FusionWidget.fuHotkey_FuFrame_Time_Step_Back" => "Fusion后退一帧",
        "FusionWidget.fuHotkey_FuFrame_Time_Goto_GlobalStart" => "合成开头",
        "FusionWidget.fuHotkey_FuFrame_Time_Goto_GlobalEnd" => "合成结尾",
        "FusionWidget.fuHotkey_FuFrame_Tool_ViewClear" => "清空监视器",
        "FusionWidget.fuHotkey_GLView_Viewer_Reset" => "重置视图",
        "FusionWidget.fuHotkey_GLView_Viewer_Lock" => "锁定视图",
        "FusionWidget.fuHotkey_GLView_Viewer_QuadView" => "四分视图",
        "FusionWidget.fuHotkey_FlowView_Flow_Add_Bookmark" => "添加书签",
        "FusionWidget.fuHotkey_FlowView_Flow_Go_To_Bookmark" => "跳转书签",
        "FusionWidget.fuHotkey_SplineEditorView_View_Zoom_Fit" => "适应曲线",
        "FusionWidget.fuHotkey_TimelineView_View_Zoom_Fit" => "适应关键帧",
        _ => return numbered_label(id).unwrap_or_else(|| id.to_string()),
    }
    .to_string()
}

fn numbered_label(id: &str) -> Option<String> {
    for (prefix, name) in [
        ("editTrackLockToggleA", "锁定音轨"),
        ("editTrackLockToggleV", "锁定视频轨"),
        ("timelineTrackSyncLockToggleA", "同步锁定音轨"),
        ("timelineTrackSyncLockToggleV", "同步锁定视频轨"),
        ("editEnableDisableToggleVideoTrack", "启用视频轨"),
        ("editMulticamCutToAngle", "剪切至角度"),
        ("editMulticamSwitchToAngle", "切换至角度"),
        ("editAutoSelectToggleAudio", "自动选择音轨"),
        ("editAutoSelectToggleVideo", "自动选择视频轨"),
        ("markFavoriteKeywords", "常用关键词"),
        ("sessionMemoriesLoad", "加载调色记忆"),
        ("sessionMemoriesSave", "保存调色记忆"),
        ("editTrackDestinationSelectionTargetA", "目标音轨"),
        ("editTrackDestinationSelectionTargetV", "目标视频轨"),
    ] {
        if let Some(suffix) = id.strip_prefix(prefix) {
            if suffix == "All" {
                return Some(format!("{name} · 全部"));
            }
            if suffix.len() == 1 && suffix.as_bytes()[0].is_ascii_alphanumeric() {
                return Some(format!("{name} {suffix}"));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_keys_round_trip() {
        for raw in [
            "Alt+Ctrl+Shift+K",
            " Shift + F2 ",
            "Num++",
            "Ctrl+Num+5",
            "Ctrl+Numpad+5",
            "cOnTrOl+NumPad5",
            "cTrL+alt+f12",
            "Numpad++",
            "Ctrl++",
            "Right",
            "Ctrl+,",
            "Ctrl+Shift+Space",
            "↑",
            "Return",
            "Tab",
            "Ctrl+Alt+PageDown",
            "F24",
            "Ctrl+?",
            "Ctrl+\\",
            "Ctrl+Shift+;",
            "Ctrl+'",
        ] {
            let chord = parse_chord(raw).unwrap();
            assert_eq!(parse_chord(&chord.label()), Some(chord), "{raw}");
        }
        for raw in [
            "",
            "Shift",
            "Ctrl+Ctrl+B",
            "Ctrl+",
            "Meta+2",
            "F25",
            "A+B",
            "Ctrl+M, Ctrl+L",
            "Numpad*",
            "Num+Enter",
        ] {
            assert_eq!(parse_chord(raw), None, "{raw}");
        }
    }

    #[test]
    fn qt_mapping_never_drops_unknown_modifiers() {
        for (word, label) in [
            (0x004d, "M"),
            (0x0400_0042, "Ctrl+B"),
            (0x0200_0020, "Shift+Space"),
            (0x0900_0014, "Alt+Right"),
            (0x0100_0031, "F2"),
            (0x2400_0031, "Ctrl+Num+1"),
        ] {
            assert_eq!(qt_chord(word).unwrap().label(), label);
        }
        for word in [
            0,
            0x1000_0041,
            0x4100_0000,
            0x0100_0082,
            0x2100_0005,
            0x2000_0051,
        ] {
            assert_eq!(qt_chord(word), None);
        }
    }

    #[test]
    fn export_parse_handles_alternatives_and_empty_commands() {
        let map=parse_lines("\u{feff}markMarkerAdd := M\r\neditUndo := Ctrl+Z | Alt+Z\nother := \nunknown := Meta+1\n").unwrap();
        assert_eq!(map["markMarkerAdd"], [parse_chord("M").unwrap()]);
        assert_eq!(map["editUndo"].len(), 2);
        assert!(map["other"].is_empty());
        assert!(map["unknown"].is_empty());
        assert!(parse_lines("not a preset").is_none());
        assert!(parse_lines("a := M\na := N").is_none());
    }

    #[test]
    fn windows_export_supports_standard_keys_and_panel_ids() {
        let map = parse_lines(
            "# ignore := F1\ncut := Cut\ncopy := Copy\npaste := Paste\n\
             panel.action{}:= Ctrl+= | Ctrl++\nblank:=\n\
             num := Numpad++ | Numpad+- | Numpad+*\n\
             unsupported := Numpad+Enter | Numpad+=",
        )
        .unwrap();
        assert_eq!(map.len(), 7);
        for (id, combo) in [("cut", "Ctrl+X"), ("copy", "Ctrl+C"), ("paste", "Ctrl+V")] {
            assert_eq!(map[id], [parse_chord(combo).unwrap()]);
        }
        assert_eq!(map["panel.action{}"].len(), 2);
        assert_eq!(map["num"].len(), 3);
        assert!(map["blank"].is_empty() && map["unsupported"].is_empty());
    }

    #[test]
    fn expanded_presets_override_only_inherited_commands() {
        let source = "\u{feff}# ResolveWheel base begin\r\n\
                      # ResolveWheel base begin\n\
                      \u{feff}keep := A\nchange := B | X\nclear := C\n\
                      # ResolveWheel overrides\nchange := F6\nadd := F7\n\
                      # ResolveWheel overrides\nchange := F8\nclear :=\n";
        let map = parse_with_local(source, || panic!("should not read local XML")).unwrap();
        assert_eq!(map.len(), 4);
        assert_eq!(map["keep"], [parse_chord("A").unwrap()]);
        assert_eq!(map["change"], [parse_chord("F8").unwrap()]);
        assert_eq!(map["add"], [parse_chord("F7").unwrap()]);
        assert!(map["clear"].is_empty());
        assert!(parse_lines(&format!("{source}clear := F9")).is_none());
        assert!(parse_lines("# ResolveWheel base begin\na := A").is_none());
        assert!(parse_lines("# ResolveWheel overrides\na := A").is_none());
    }

    #[test]
    fn manual_import_uses_only_local_bindings_when_available() {
        let source = "import \"示例模板\"\n\nchange := F5\nclear :=\n";
        let local = parse_lines("keep := A\nchange := B\nclear := C");
        let map = parse_with_local(source, || local).unwrap();
        assert_eq!(map["keep"], [parse_chord("A").unwrap()]);
        assert_eq!(map["change"], [parse_chord("F5").unwrap()]);
        assert!(map["clear"].is_empty());
        assert_eq!(parse_with_local(source, || None).unwrap().len(), 2);
        for invalid in [
            "import \"../file\"\na := A",
            "import \"C:\\file\"\na := A",
            "import \"one\"\nimport \"two\"\na := A",
            "import \"name\" extra\na := A",
            "import \"\"\na := A",
            "a := A\nimport \"late\"",
        ] {
            assert!(parse_with_local(invalid, || panic!("no XML expected")).is_none());
        }
    }

    fn append(buf: &mut Vec<u8>, bytes: &[u8]) {
        buf.extend((bytes.len() as u32).to_be_bytes());
        buf.extend(bytes);
    }

    fn string(buf: &mut Vec<u8>, s: &str) {
        append(
            buf,
            &s.encode_utf16()
                .flat_map(u16::to_be_bytes)
                .collect::<Vec<_>>(),
        );
    }

    #[test]
    fn preset_stream_is_checked_and_selected_by_exact_name() {
        let mut body = Vec::new();
        body.extend(1u32.to_be_bytes());
        body.extend(3u32.to_be_bytes());
        string(&mut body, "markMarkerAdd");
        for word in [1u32, 1, 0x4d] {
            body.extend(word.to_be_bytes());
        }
        string(&mut body, "FusionWidget..test");
        for word in [4u32, 1, 0x0400_0020, 1, 0x0200_0020, 1, 0, 2, 0x41, 0x42] {
            body.extend(word.to_be_bytes());
        }
        string(&mut body, "empty");
        body.extend(0u32.to_be_bytes());
        let mut list = Vec::new();
        list.extend(1u32.to_be_bytes());
        list.extend(2u32.to_be_bytes());
        string(&mut list, "Other");
        append(&mut list, &[]);
        string(&mut list, "方案 A & B");
        append(&mut list, &body);
        let name = unescape("方案 A &amp; B").unwrap();
        let map = select_preset(&list, &name).unwrap();
        assert_eq!(map["markMarkerAdd"], [parse_chord("M").unwrap()]);
        assert_eq!(map["FusionWidget.test"].len(), 2);
        assert!(map["empty"].is_empty());
        assert!(select_preset(&list, "No match").is_none());
        for len in 0..list.len() {
            assert!(select_preset(&list[..len], &name).is_none());
        }
        list.push(1);
        assert!(select_preset(&list, &name).is_none());
        assert!(decode_hex("0g").is_none());
        assert!(decode_hex("0F4").is_none());
        assert_eq!(decode_hex("ab 01\nDE").unwrap(), [0xab, 0x01, 0xde]);
    }

    #[test]
    #[ignore = "requires a saved custom keyboard preset on the local machine"]
    fn read_current_user_preset() {
        let map = load_local().unwrap();
        assert!(!map.is_empty());
        for chord in map.values().flatten() {
            assert_eq!(parse_chord(&chord.label()), Some(*chord));
        }
        println!(
            "{} commands, {} with usable shortcuts, {} bindings, {} translated",
            map.len(),
            map.values().filter(|keys| !keys.is_empty()).count(),
            map.values().map(Vec::len).sum::<usize>(),
            map.keys().filter(|id| label(id) != id.as_str()).count()
        );
    }
}
