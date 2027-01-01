//! The same closed set of tools supplies discovery and dispatch.
use super::{
    backups,
    catalog::{self, Edit},
    changes::{Proposal, Session},
};
use crate::model::PAGES;
use serde_json::{json, Map, Value};

const SUMMARY: &str = "wheel_get_summary";
const ACTIONS: &str = "wheel_list_actions";
const LAYOUT: &str = "wheel_get_layout";
const PREVIEW: &str = "wheel_preview_assignment";
const BATCH: &str = "wheel_preview_changes";
const APPLY: &str = "wheel_apply_changes";
const BACKUPS: &str = "wheel_list_backups";
const UNDO: &str = "wheel_preview_restore";
const RESTORE: &str = "wheel_restore_backup";
const INVALID: &str = "参数无效，请按工具的 inputSchema 提供参数";

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    let write = matches!(name, APPLY | RESTORE);
    json!({
        "name":name, "description":description,
        "inputSchema":{
            "type":"object","properties":properties,
            "required":required,"additionalProperties":false
        },
        "annotations":{
            "readOnlyHint":!write,"destructiveHint":write,
            "idempotentHint":!write,"openWorldHint":false
        }
    })
}

pub(super) fn list() -> Value {
    let page = json!({"type":"string","enum":PAGES,"description":"页面标识，common 为通用布局"});
    let slot = json!({"type":"integer","minimum":1,"maximum":24});
    let action = json!({"type":"string","maxLength":2048,"description":"使用动作目录中的 ID，空字符串表示清空"});
    let approval = json!({
        "previewId":{"type":"string","pattern":"^[a-f0-9]{48}$","description":"同一连接最新预览编号，5 分钟有效，限用一次"},
        "confirm":{"type":"boolean","const":true,"description":"仅在用户确认预览后设为 true，还需本机确认"}
    });
    let tools = [
        tool(SUMMARY, "查看九个页面的布局继承关系及已分配格子数。", json!({}), &[]),
        tool(ACTIONS, "按页面和关键词查询本地轮盘动作。按 offset 分页。bound 为 false 表示命令或所需的效果搜索键未绑定。缓存不代表实时连接状态。", json!({
            "page":page,
            "query":{"type":"string","maxLength":128,"description":"动作名称、ID 或来源的关键词"},
            "offset":{"type":"integer","minimum":0,"maximum":1000000,"default":0},
            "limit":{"type":"integer","minimum":1,"maximum":100,"default":25}
        }), &[]),
        tool(LAYOUT, "读取指定页面的有效布局。1–8 为内圈，9–24 为外圈。隐藏脚本、常用内容及自定义名称。redacted 为 true 的格子已有内容。", json!({
            "page":page
        }), &["page"]),
        tool(PREVIEW, "预览替换或清空一个格子，返回差异、影响页面及 previewId。不会保存。新预览替代旧预览。", json!({
            "page":page, "slot":slot, "actionId":action
        }), &["page","slot","actionId"]),
        tool(BATCH, "预览一批调整，每格只能出现一次，先处理通用布局。可只改名称。新预览替代旧预览，未改变时 previewId 为空。", json!({
            "changes":{"type":"array","minItems":1,"maxItems":24,"items":{
                "type":"object","required":["page","slot"],"additionalProperties":false,
                "anyOf":[{"required":["actionId"]},{"required":["alias"]}],
                "properties":{"page":page,"slot":slot,"actionId":action,
                    "alias":{"type":"string","maxLength":32,"description":"单行别名，空字符串恢复默认名。不会回传名称。"}}
            }}
        }), &["changes"]),
        tool(APPLY,"用户认可单格或批量预览后，提交预览编号并在本机弹窗中确认。自动备份后保存，配置已变时拒绝。",approval.clone(),&["previewId","confirm"]),
        tool(BACKUPS,"列出最近 50 个 MCP 操作前的备份。只可预览 canRestore 为真的备份。",json!({}),&[]),
        tool(UNDO,"预览从已校验的 MCP 备份撤销一项操作，返回差异及 previewId，不会写入。",json!({
            "backupId":{"type":"string","pattern":"^[a-f0-9]{64}$"}
        }),&["backupId"]),
        tool(RESTORE,"用户认可恢复预览后，在本机弹窗确认并还原配置。恢复前先备份，拒绝覆盖后续修改。",approval,&["previewId","confirm"])
    ];
    json!({"tools":tools})
}

fn number(args: &Map<String, Value>, key: &str, default: usize) -> Result<usize, &'static str> {
    match args.get(key) {
        None => Ok(default),
        Some(value) => value
            .as_u64()
            .and_then(|n| n.try_into().ok())
            .ok_or(INVALID),
    }
}

fn edits(values: &[Value]) -> Result<Vec<Edit>, &'static str> {
    if !(1..=24).contains(&values.len()) {
        return Err(INVALID);
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut edits = Vec::new();
    for value in values {
        let fields = value.as_object().ok_or(INVALID)?;
        if fields.values().any(Value::is_null) {
            return Err(INVALID);
        }
        let edit: Edit = serde_json::from_value(value.clone()).map_err(|_| INVALID)?;
        if !PAGES.contains(&edit.page.as_str())
            || !(1..=24).contains(&edit.slot)
            || (edit.action_id.is_none() && edit.alias.is_none())
            || edit
                .action_id
                .as_ref()
                .is_some_and(|s| s.chars().count() > 2048)
            || !seen.insert((edit.page.clone(), edit.slot))
        {
            return Err(INVALID);
        }
        edits.push(edit);
    }
    Ok(edits)
}

pub(super) fn call(params: &Value, session: &mut Session) -> Result<Value, &'static str> {
    let object = params.as_object().ok_or(INVALID)?;
    if object
        .keys()
        .any(|k| !matches!(k.as_str(), "name" | "arguments" | "_meta"))
    {
        return Err(INVALID);
    }
    let empty = Map::new();
    let args = match object.get("arguments") {
        Some(value) => value.as_object().ok_or(INVALID)?,
        None => &empty,
    };
    let name = params["name"].as_str().ok_or(INVALID)?;
    let fields: &[&str] = match name {
        SUMMARY | BACKUPS => &[],
        ACTIONS => &["page", "query", "offset", "limit"],
        LAYOUT => &["page"],
        PREVIEW => &["page", "slot", "actionId"],
        BATCH => &["changes"],
        APPLY | RESTORE => &["previewId", "confirm"],
        UNDO => &["backupId"],
        _ => return Err("未知轮盘工具"),
    };
    if args.keys().any(|k| !fields.contains(&k.as_str())) {
        return Err(INVALID);
    }
    let page = match args.get("page") {
        Some(value) => Some(
            value
                .as_str()
                .filter(|p| PAGES.contains(p))
                .ok_or(INVALID)?,
        ),
        None => None,
    };
    let reply = match name {
        SUMMARY => catalog::get_summary(),
        ACTIONS => {
            let query = args
                .get("query")
                .map_or(Some(""), Value::as_str)
                .ok_or(INVALID)?;
            let offset = number(args, "offset", 0)?;
            let limit = number(args, "limit", 25)?;
            if query.chars().count() > 128 || offset > 1_000_000 || !(1..=100).contains(&limit) {
                return Err(INVALID);
            }
            catalog::list_actions(page, query, offset, limit)
        }
        LAYOUT => catalog::get_layout(page.ok_or(INVALID)?),
        PREVIEW => session.preview(Proposal::Assign {
            edits: edits(std::slice::from_ref(&params["arguments"]))?,
            single: true,
        }),
        BATCH => session.preview(Proposal::Assign {
            edits: edits(
                args.get("changes")
                    .and_then(Value::as_array)
                    .ok_or(INVALID)?,
            )?,
            single: false,
        }),
        BACKUPS => backups::list(),
        UNDO => {
            let id = args
                .get("backupId")
                .and_then(Value::as_str)
                .filter(|s| backups::valid_id(s, 64))
                .ok_or(INVALID)?;
            session.preview(Proposal::Restore(id.to_owned()))
        }
        APPLY | RESTORE => {
            let id = args
                .get("previewId")
                .and_then(Value::as_str)
                .filter(|s| backups::valid_id(s, 48))
                .ok_or(INVALID)?;
            if args.get("confirm").and_then(Value::as_bool) != Some(true) {
                return Err(INVALID);
            }
            session.commit(id, name == RESTORE)
        }
        _ => unreachable!(),
    };
    Ok(match reply {
        Ok(data) => json!({
            "content":[{"type":"text","text":data.to_string()}],
            "structuredContent":data, "isError":false
        }),
        Err(message) => json!({"content":[{"type":"text","text":message}],"isError":true}),
    })
}
