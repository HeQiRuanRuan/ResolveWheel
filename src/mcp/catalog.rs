//! Filtered projections of local wheel data. Never serialize a Config or Action
//! to the client: both contain fields that must stay on the user's machine.
use crate::{
    keymap,
    model::{self, Action, Catalog, Config, Effect, Target, Template, PAGES},
    sync,
};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use std::{env, path::Path};

type Reply = Result<Value, &'static str>;

pub(super) fn has_local_root() -> bool {
    env::var_os("LOCALAPPDATA").is_some_and(|dir| Path::new(&dir).is_absolute())
}

fn read_local<T: DeserializeOwned + Default>(name: &str) -> T {
    if has_local_root() {
        sync::read_cache(name, crate::config_store::MAX_BYTES)
    } else {
        T::default()
    }
}

fn config() -> Result<Config, &'static str> {
    if !has_local_root() {
        return Ok(Config::default());
    }
    crate::config_store::load()
        .map(|state| state.config)
        .map_err(|_| "本地轮盘配置无效或无法读取")
}

pub(super) fn get_summary() -> Reply {
    Ok(summary(&config()?))
}

fn summary(cfg: &Config) -> Value {
    let pages = PAGES.map(|page| {
        json!({
            "page": page, "title": model::page_name(page),
            "inherited": !cfg.layouts.contains_key(page),
            "assigned": cfg.layout(page).iter().filter(|id| !id.is_empty()).count(),
        })
    });
    json!({"pages": pages, "slotsPerPage": 24, "offline": true})
}

pub(super) fn list_actions(page: Option<&str>, query: &str, offset: usize, limit: usize) -> Reply {
    Ok(Snapshot::load()?.list(page, query, offset, limit))
}

pub(super) fn get_layout(page: &str) -> Reply {
    Ok(Snapshot::load()?.layout(page))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Edit {
    pub page: String,
    pub slot: usize,
    pub action_id: Option<String>,
    pub alias: Option<String>,
}

// Resolve uses slash-separated effect identifiers such as "Resolve FX/模糊/高斯模糊".
// Exclude filesystem paths and URLs while preserving these catalog identifiers.
fn public_name(value: &str) -> bool {
    !value.trim_start().starts_with('/')
        && !value.contains('\\')
        && !value.contains(":/")
        && !value.contains("//")
        && !value.contains("../")
        && !value.chars().any(char::is_control)
}

fn public_action(action: &Action) -> bool {
    if !model::valid_content(&action.label) || !public_name(&action.label) || action.id.len() > 2048
    {
        return false;
    }
    let id = &action.id;
    if let Some(name) = id.strip_prefix("key:") {
        return !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-#".contains(&b));
    }
    if let Some((_, name)) = model::effect_parts(id) {
        return public_name(name);
    }
    matches!(action.target, Target::Api(_))
        || action
            .template
            .as_ref()
            .is_some_and(|t| t.method != "fairlight")
}

// For titles, generators and assisted templates the binding belongs to the
// native effect search. Other actions do not depend on a keyboard shortcut.
fn bound(action: &Action) -> Option<bool> {
    (action.id.starts_with("key:")
        || (action.template.is_some() && action.target != Target::Template))
        .then(|| action.enabled())
}

pub(super) struct Snapshot {
    pub cfg: Config,
    actions: Catalog,
}

impl Snapshot {
    fn load() -> Result<Self, &'static str> {
        Ok(Self::from_config(config()?))
    }

    pub fn from_config(cfg: Config) -> Self {
        let bindings = if has_local_root() {
            sync::read_bindings().0
        } else {
            keymap::Bindings::new()
        };
        let mut actions = model::catalog(&bindings, false);
        // Optional caches only. settings_library would contact Resolve and write files.
        model::add_effects(&mut actions, &read_local::<Vec<Effect>>("effects.json"));
        model::add_templates(&mut actions, &read_local::<Vec<Template>>("templates.json"));
        Self::new(cfg, actions)
    }

    fn new(cfg: Config, mut actions: Catalog) -> Self {
        actions.retain(|_, action| public_action(action));
        Self { cfg, actions }
    }

    // Internal only. A changed key binding or template search method can
    // change the meaning of a slot without changing its public label.
    pub fn binding_revision(&self, page: &str, slot: usize) -> String {
        let id = &self.cfg.layout(page)[slot - 1];
        let base = model::template_parts(id).map_or(id.as_str(), |p| p.base);
        let action = self.actions.get(base);
        crate::config_store::revision(Some(format!("{action:?}").as_bytes()))
    }

    fn fits(&self, action: &Action, page: &str) -> bool {
        if action.id.split('#').next() == Some("key:editSearchInEffects") {
            return page == "edit" && action.enabled();
        }
        page == "common" || action.supports_page(page)
    }

    fn list(&self, page: Option<&str>, query: &str, offset: usize, limit: usize) -> Value {
        let query = query.trim().to_lowercase();
        let mut actions = Vec::new();
        let mut total = 0;
        for a in self.actions.values() {
            if page.is_some_and(|p| !self.fits(a, p))
                || (!query.is_empty()
                    && ![a.id.as_str(), &a.label, a.source]
                        .iter()
                        .any(|s| s.to_lowercase().contains(&query)))
            {
                continue;
            }
            if total >= offset && actions.len() < limit {
                actions.push(json!({
                    "id": a.id, "label": a.label, "source": a.source,
                    "scope": a.scope, "media": a.media,
                    "bound": bound(a),
                }));
            }
            total += 1;
        }
        json!({
            "actions": actions, "total": total, "offset": offset, "limit": limit,
            "hasMore": offset.saturating_add(actions.len()) < total, "offline": true,
        })
    }

    fn assignment(&self, page: &str, index: usize, id: &str) -> Option<String> {
        if id.is_empty() {
            return Some(String::new());
        }
        let base = model::template_parts(id).map_or(id, |parts| parts.base);
        let action = self.actions.get(base)?;
        if !self.fits(action, page) || (id != base && action.target != Target::Template) {
            return None;
        }
        // Match setSlot in settings.html when picking a transition from the
        // library. Reselecting it preserves both the saved options and alias.
        if action.target == Target::Template && id == base {
            let previous = &self.cfg.layout(page)[index];
            if model::template_parts(previous).is_some_and(|p| p.base == base) {
                return Some(previous.clone());
            }
            return Some(format!("{base}:end:center:0"));
        }
        Some(id.to_owned())
    }

    fn slot_in(&self, cfg: &Config, page: &str, index: usize) -> Value {
        let (id, name) = cfg.slot(page, index);
        let has_alias = !name.is_empty();
        // Resolve only template slots through the model for legacy search_
        // aliases. Use the edit page to check the binding even on common.
        let template = id
            .starts_with("template:")
            .then(|| model::resolve(id, cfg, &self.actions, "edit", true));
        let action = template
            .as_ref()
            .filter(|a| a.template.is_some())
            .or_else(|| self.actions.get(id));
        let chord = id.strip_prefix("chord:").and_then(keymap::parse_chord);
        let visible = id.is_empty() || action.is_some() || chord.is_some();
        json!({
            "slot": index + 1, "actionId": visible.then_some(id),
            "redacted": !visible, "hasAlias": has_alias,
            "bound": action.and_then(bound),
            "label": action.map(|a| a.label.clone()).or_else(|| chord.map(|c| c.label())),
        })
    }

    fn layout(&self, page: &str) -> Value {
        let slots: Vec<_> = (0..24).map(|i| self.slot_in(&self.cfg, page, i)).collect();
        json!({"page": page, "inherited": !self.cfg.layouts.contains_key(page), "slots": slots})
    }

    fn change(&mut self, edit: &Edit) -> Result<(), &'static str> {
        let page = edit.page.as_str();
        let slot = edit.slot;
        if !PAGES.contains(&page) || !(1..=24).contains(&slot) {
            return Err("页面或格子编号无效");
        }
        let index = slot - 1;
        let id = match &edit.action_id {
            Some(id) => self
                .assignment(page, index, id)
                .ok_or("此动作不在当前页面可分配的离线目录中")?,
            None => self.cfg.layout(page)[index].clone(),
        };
        if edit.alias.is_some() && id.is_empty() {
            return Err("空格不能设置名称");
        }
        let inherited = !self.cfg.layouts.contains_key(page);
        if inherited {
            self.cfg
                .layouts
                .insert(page.into(), self.cfg.layouts["common"].clone());
            if let Some(names) = self.cfg.aliases.get("common") {
                self.cfg.aliases.insert(page.into(), names.clone());
            }
        }
        let slots = self.cfg.layouts.get_mut(page).ok_or("未找到页面布局")?;
        let same_template = model::template_parts(&slots[index])
            .zip(model::template_parts(&id))
            .is_some_and(|(before, after)| before.base == after.base);
        let replaced = slots[index] != id && !same_template;
        slots[index] = id;
        if replaced || edit.alias.is_some() {
            let name = edit.alias.as_deref().unwrap_or_default();
            if !name.is_empty() {
                self.cfg
                    .aliases
                    .entry(page.into())
                    .or_insert_with(|| vec![String::new(); 24])[index] = name.to_owned();
            } else if let Some(names) = self.cfg.aliases.get_mut(page) {
                names[index].clear();
                if names.iter().all(String::is_empty) {
                    self.cfg.aliases.remove(page);
                }
            }
        }
        Ok(())
    }

    // Edit common first, so an inherited page customized in the same batch
    // starts from the final common layout, independent of the argument order.
    pub fn apply(&mut self, edits: &[Edit]) -> Result<(), &'static str> {
        for common in [true, false] {
            for edit in edits.iter().filter(|e| (e.page == "common") == common) {
                self.change(edit)?;
            }
        }
        self.cfg.validate().map_err(|_| "预览后的布局或名称无效")
    }

    pub fn difference(&self, old: &Config, page: &str, slot: usize) -> Value {
        let index = slot - 1;
        let created = !old.layouts.contains_key(page) && self.cfg.layouts.contains_key(page);
        let inherited = old.layouts.contains_key(page) && !self.cfg.layouts.contains_key(page);
        let before = old.slot(page, index);
        let after = self.cfg.slot(page, index);
        let alias_changed = before.1 != after.1;
        let changed = before != after;
        let affected: Vec<_> = PAGES
            .into_iter()
            .filter(|&p| {
                ((changed || created || inherited) && p == page)
                    || (page == "common"
                        && changed
                        && (!self.cfg.layouts.contains_key(p)
                            || (!old.layouts.contains_key(p) && self.cfg.slot(p, index) == after)))
            })
            .collect();
        json!({
            "previewOnly": true, "page": page, "slot": slot, "wouldCreateLayout": created,
            "wouldInherit": inherited, "aliasChanged": alias_changed,
            "before": self.slot_in(old, page, index), "after": self.slot_in(&self.cfg, page, index),
            "affectedPages": affected,
        })
    }

    #[cfg(test)]
    fn preview(mut self, page: &str, slot: usize, id: &str) -> Reply {
        let old = self.cfg.clone();
        self.apply(&[Edit {
            page: page.to_owned(),
            slot,
            action_id: Some(id.to_owned()),
            alias: None,
        }])?;
        Ok(self.difference(&old, page, slot))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{Medium, Snippet};

    fn fixture() -> Snapshot {
        let mut cfg = Config::default();
        cfg.snippets.insert(
            "text:private_id".into(),
            Snippet {
                name: "private_name".into(),
                value: "private_value".into(),
            },
        );
        cfg.trusted_scripts.push("script:private_trust".into());
        let slots = cfg.layouts.get_mut("common").unwrap();
        slots[0] = "text:private_id".into();
        slots[1] = "script:private_script".into();
        slots[2] = r"key:C:\private_path".into();
        slots[3] = "api:private_unknown".into();
        slots[4] = "chord:Ctrl+S".into();
        let mut names = vec![String::new(); 24];
        names[0] = "private_alias".into();
        names[23] = "private_alias".into();
        cfg.aliases.insert("common".into(), names);
        cfg.validate().unwrap();

        let mut bindings = keymap::Bindings::new();
        bindings.insert(r"C:\private_path".into(), vec![]);
        bindings.insert(
            "editSearchInEffects".into(),
            vec![keymap::parse_chord("Alt+S").unwrap()],
        );
        let mut actions = model::catalog(&bindings, false);
        let effect = |id: &str, name: &str| Effect {
            category: "ofx".into(),
            id: id.into(),
            name: name.into(),
            media: vec![Medium::Video],
        };
        model::add_effects(
            &mut actions,
            &[
                effect("Resolve FX/模糊/高斯模糊", "高斯模糊"),
                effect("C:/private_effect", "Path"),
                effect("BadName", r"C:\private_path"),
            ],
        );
        let template: Template = serde_json::from_value(json!({
            "id":"dissolve", "name":"叠化", "value":"private_value", "detail":"private_detail",
            "origin":"private_origin", "group":"private_group", "category":"transition",
            "method":"simple_transition", "third_party":true
        }))
        .unwrap();
        model::add_templates(&mut actions, &[template]);
        Snapshot::new(cfg, actions)
    }

    #[test]
    fn public_views_hide_scripts_content_aliases_and_paths() {
        let snapshot = fixture();
        let layout = snapshot.layout("fusion");
        assert_eq!(layout["inherited"], true);
        let slots = layout["slots"].as_array().unwrap();
        assert_eq!(slots.len(), 24);
        for slot in &slots[..4] {
            assert_eq!(slot["redacted"], true);
            assert_eq!(slot.get("actionId"), Some(&Value::Null));
        }
        assert_eq!(slots[0]["hasAlias"], true);
        assert_eq!(slots[4]["actionId"], "chord:Ctrl+S");
        let pages = summary(&snapshot.cfg);
        assert_eq!(pages["pages"].as_array().unwrap().len(), 9);
        assert_eq!(pages["pages"][0]["inherited"], false);
        assert_eq!(pages["pages"][1]["inherited"], true);
        let list = snapshot.list(None, "", 0, 200);
        assert_eq!(snapshot.list(None, "private", 0, 200)["total"], 0);
        for view in [
            layout,
            pages,
            list,
            snapshot.preview("media", 1, "api:save").unwrap(),
        ] {
            assert!(!view.to_string().contains("private"));
        }
    }

    #[test]
    fn filters_by_page_and_searches_before_pagination() {
        let snapshot = fixture();
        let first = snapshot.list(Some("edit"), "  API:PAGE: ", 0, 3);
        assert_eq!(first["total"], 8);
        assert_eq!(first["actions"].as_array().unwrap().len(), 3);
        assert_eq!(first["hasMore"], true);
        let last = snapshot.list(Some("edit"), "api:page:", 6, 3);
        assert_eq!(last["actions"].as_array().unwrap().len(), 2);
        assert_eq!(last["hasMore"], false);
        assert_eq!(snapshot.list(Some("cut"), "高斯", 0, 3)["total"], 1);
        assert_eq!(snapshot.list(Some("common"), "高斯", 0, 3)["total"], 1);
        assert_eq!(snapshot.list(Some("color"), "高斯", 0, 3)["total"], 0);
        assert_eq!(snapshot.list(Some("edit"), "叠化", 0, 3)["total"], 1);
        assert_eq!(snapshot.list(Some("cut"), "叠化", 0, 3)["total"], 0);
    }

    #[test]
    fn preview_accounts_for_inheritance_aliases_and_clearing() {
        let change = fixture().preview("media", 24, "api:save").unwrap();
        assert_eq!(change["previewOnly"], true);
        assert_eq!(change["wouldCreateLayout"], true);
        assert_eq!(change["affectedPages"], json!(["media"]));
        assert_eq!(change["before"]["slot"], 24);
        assert_eq!(change["before"]["actionId"], "key:editRedo");
        assert_eq!(change["before"]["hasAlias"], true);
        assert_eq!(change["after"]["actionId"], "api:save");
        assert_eq!(change["after"]["hasAlias"], false);
        let same = fixture().preview("common", 24, "key:editRedo").unwrap();
        assert_eq!(same["before"], same["after"]);
        assert_eq!(same["affectedPages"], json!([]));
        let clear = fixture().preview("common", 1, "").unwrap();
        assert_eq!(clear["wouldCreateLayout"], false);
        assert_eq!(clear["before"]["redacted"], true);
        assert_eq!(clear["after"]["actionId"], "");
        assert_eq!(clear["after"]["redacted"], false);
        assert_eq!(
            clear["affectedPages"],
            json!([
                "common",
                "media",
                "photo",
                "cut",
                "fusion",
                "fairlight",
                "deliver"
            ])
        );
    }

    #[test]
    fn adjusting_a_transition_preserves_its_alias() {
        let mut snapshot = fixture();
        snapshot.cfg.layouts.get_mut("common").unwrap()[23] =
            "template:dissolve:start:right:24".into();
        let diff = snapshot
            .preview("common", 24, "template:dissolve:start:right:12")
            .unwrap();
        assert_eq!(diff["aliasChanged"], false);
        assert_eq!(diff["after"]["hasAlias"], true);
    }

    #[test]
    fn preview_validates_slot_action_and_page() {
        for (page, slot, id) in [
            ("invalid", 1, ""),
            ("edit", 0, ""),
            ("edit", 25, ""),
            ("edit", 1, "script:private_script"),
            ("edit", 1, "text:private_id"),
            ("edit", 1, "api:private_unknown"),
            ("color", 1, "effect:ofx:Resolve FX/模糊/高斯模糊"),
            ("cut", 1, "template:dissolve"),
            ("edit", 1, "template:dissolve:start:right:1001"),
            ("common", 1, "key:editSearchInEffects"),
        ] {
            assert!(!fixture()
                .preview(page, slot, id)
                .unwrap_err()
                .contains("private"));
        }
        let id = "template:dissolve:start:right:24";
        assert_eq!(
            fixture().preview("edit", 1, id).unwrap()["after"]["actionId"],
            id
        );
    }
}
