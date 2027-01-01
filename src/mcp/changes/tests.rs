use super::*;
use crate::{
    mcp::tools,
    model::{config_path, data_dir},
};
use std::{env, fs, process::Command};

// Isolate all application paths in a child so the parallel Rust test runner
// and the actual wheel never share settings or an environment override.
fn isolated(exercise: fn()) {
    let name = std::thread::current().name().unwrap().to_owned();
    if env::var("RW_MCP_TEST").as_deref() == Ok(&name) && env::args().any(|s| s == "--exact") {
        let base = env::current_dir().unwrap();
        assert_eq!(base.parent(), Some(env::temp_dir().as_path()));
        assert!(base
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("wheel-mcp-"));
        assert_eq!(data_dir(), base.join("ResolveWheel"));
        assert!(!data_dir().exists());
        exercise();
        return;
    }
    let root = env::temp_dir().join(format!("wheel-mcp-{}", settings::token().unwrap()));
    fs::create_dir(&root).unwrap();
    let mut child = Command::new(env::current_exe().unwrap());
    for key in [
        "LOCALAPPDATA",
        "APPDATA",
        "PROGRAMDATA",
        "PROGRAMFILES",
        "USERPROFILE",
    ] {
        child.env(key, &root);
    }
    let output = child
        .args(["--exact", &name, "--nocapture"])
        .env("RW_MCP_TEST", &name)
        .current_dir(&root)
        .output()
        .unwrap();
    fs::remove_dir_all(root).unwrap();
    let log = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && log.contains("1 passed"),
        "{log}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn test_session() -> Session {
    Session {
        pending: None,
        confirm: |message| {
            assert!(message.contains("先备份当前设置"));
            // Restored aliases are visible only to the local user. Neither
            // the contents of snippets nor script paths belong in the dialog.
            assert!(!message.contains("private text"));
            assert!(!message.contains("private.py"));
            true
        },
    }
}

fn call(session: &mut Session, name: &str, args: Value) -> Value {
    let result = tools::call(&json!({"name":name,"arguments":args}), session).unwrap();
    assert_eq!(result["isError"], false, "{result}");
    assert!(!result.to_string().contains("private"));
    result["structuredContent"].clone()
}

fn preview(session: &mut Session) -> String {
    let result = call(
        session,
        "wheel_preview_assignment",
        json!({"page":"common","slot":1,"actionId":"api:save"}),
    );
    result["previewId"].as_str().unwrap().to_owned()
}

fn undo(session: &mut Session, saved: &Value) -> Value {
    call(
        session,
        "wheel_preview_restore",
        json!({"backupId":saved["backupId"]}),
    )
}

#[test]
fn batch_and_restore_preserve_original_bytes_and_private_settings() {
    isolated(|| {
        fs::create_dir(data_dir()).unwrap();
        let mut config = Config {
            radius: 245,
            theme: "violet".into(),
            ..Config::default()
        };
        config.layouts.get_mut("common").unwrap()[2] = "script:private.py".into();
        config.trusted_scripts.push("script:private.py".into());
        config.snippets.insert(
            "text:private".into(),
            crate::model::Snippet {
                name: "private".into(),
                value: "private text".into(),
            },
        );
        config
            .aliases
            .insert("common".into(), vec!["private".into(); 24]);
        let original = serde_json::to_vec(&config).unwrap();
        fs::write(config_path(), &original).unwrap();
        let mut session = test_session();
        let batch = call(
            &mut session,
            "wheel_preview_changes",
            json!({"changes":[
                {"page":"media","slot":1,"alias":"项目保存"},
                {"page":"common","slot":1,"actionId":"api:save"},
                {"page":"common","slot":2,"actionId":""},
                {"page":"edit","slot":3,"alias":"自定义名称"}
            ]}),
        );
        assert_eq!(batch["createdLayouts"], json!(["media"]));
        assert!(batch["changes"][2]["affectedPages"]
            .as_array()
            .unwrap()
            .contains(&json!("media")));
        assert_eq!(fs::read(config_path()).unwrap(), original);
        assert!(!data_dir().join("backups").exists());
        let id = batch["previewId"].as_str().unwrap();
        let saved = call(
            &mut session,
            "wheel_apply_changes",
            json!({"previewId":id,"confirm":true}),
        );
        assert_eq!(saved["restored"], false);
        assert_eq!(session.commit(id, false), Err(EXPIRED));
        let after = load().unwrap();
        assert_eq!(after.config.theme, config.theme);
        assert_eq!(after.config.radius, config.radius);
        assert_eq!(after.config.layout("common")[0], "api:save");
        assert_eq!(after.config.layout("media")[0], "api:save");
        assert_eq!(after.config.layout("media")[1], "");
        assert_eq!(after.config.slot("media", 0).1, "项目保存");
        assert_eq!(after.config.slot("common", 0).1, "");
        assert_eq!(after.config.slot("edit", 2).1, "自定义名称");
        assert_eq!(after.config.slot("media", 2).1, "private");
        assert_eq!(after.config.snippets, config.snippets);
        assert_eq!(after.config.trusted_scripts, config.trusted_scripts);
        assert_eq!(after.config.layout("media")[2], "script:private.py");
        let list = call(&mut session, "wheel_list_backups", json!({}));
        assert_eq!(list["backups"][0]["canRestore"], true);
        let first = saved["backupId"].as_str().unwrap();
        assert_eq!(
            backups::restore(first, &after.revision).unwrap().unwrap(),
            original
        );
        let restore = undo(&mut session, &saved);
        assert_eq!(restore["inheritedLayouts"], json!(["media"]));
        let undone = call(
            &mut session,
            "wheel_restore_backup",
            json!({"previewId":restore["previewId"],"confirm":true}),
        );
        assert_eq!(undone["restored"], true);
        assert_eq!(fs::read(config_path()).unwrap(), original);
        assert_eq!(
            backups::restore(
                undone["backupId"].as_str().unwrap(),
                &load().unwrap().revision
            )
            .unwrap(),
            after.bytes
        );
        assert!(session.preview(Proposal::Restore(first.into())).is_err());
        assert_eq!(
            backups::list().unwrap()["backups"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    });
}

#[test]
fn first_save_can_be_undone_and_redone() {
    isolated(|| {
        let mut session = test_session();
        let id = preview(&mut session);
        assert!(!data_dir().exists());
        let saved = session.commit(&id, false).unwrap();
        let first = fs::read(config_path()).unwrap();
        let restore = undo(&mut session, &saved);
        assert_eq!(restore["restoresDefaults"], true);
        let undone = session
            .commit(restore["previewId"].as_str().unwrap(), true)
            .unwrap();
        assert!(!config_path().exists());
        let redo = undo(&mut session, &undone);
        session
            .commit(redo["previewId"].as_str().unwrap(), true)
            .unwrap();
        assert_eq!(fs::read(config_path()).unwrap(), first);
    });
}

#[test]
fn cancel_expiry_and_edits_during_confirmation_prevent_writes() {
    isolated(|| {
        let mut session = test_session();
        session.confirm = |_| false;
        let id = preview(&mut session);
        assert_eq!(session.commit(&id, true), Err(EXPIRED));
        assert!(session.commit(&id, false).unwrap_err().contains("取消"));
        assert_eq!(session.commit(&id, false), Err(EXPIRED));
        let id = preview(&mut session);
        session.pending.as_mut().unwrap().created -= TTL;
        assert_eq!(session.commit(&id, false), Err(EXPIRED));
        assert!(!data_dir().exists());
        fs::create_dir(data_dir()).unwrap();
        fs::write(config_path(), b"{}").unwrap();
        session.confirm = |_| {
            fs::write(config_path(), b"{}\n").unwrap();
            true
        };
        let id = preview(&mut session);
        assert_eq!(session.commit(&id, false), Err(CHANGED));
        assert_eq!(fs::read(config_path()).unwrap(), b"{}\n");
        assert!(!data_dir().join("backups").exists());
    });
}

#[test]
fn failed_backup_and_changed_restore_source_do_not_replace_settings() {
    isolated(|| {
        let mut session = test_session();
        fs::create_dir(data_dir()).unwrap();
        let backups = data_dir().join("backups");
        fs::write(&backups, b"occupied").unwrap();
        fs::write(config_path(), b"{}").unwrap();
        let id = preview(&mut session);
        assert!(session.commit(&id, false).unwrap_err().contains("备份失败"));
        assert_eq!(fs::read(config_path()).unwrap(), b"{}");
        fs::remove_file(&backups).unwrap();
        let id = preview(&mut session);
        let saved = session.commit(&id, false).unwrap();
        let after = fs::read(config_path()).unwrap();
        let on_disk: Value = serde_json::from_slice(&after).unwrap();
        assert!(on_disk.get("snippets").is_none() && on_disk.get("aliases").is_none());
        assert!(on_disk.get("theme").is_none());
        let backup = saved["backupId"].as_str().unwrap();
        let dir = backups.join(format!("mcp-{backup}"));
        let restore = undo(&mut session, &saved);
        fs::write(dir.join("settings.json"), br#"{"radius":210}"#).unwrap();
        assert!(session
            .commit(restore["previewId"].as_str().unwrap(), true)
            .is_err());
        assert_eq!(backups::list().unwrap()["backups"][0]["canRestore"], false);
        assert!(session.preview(Proposal::Restore(backup.into())).is_err());
        fs::write(dir.join("record.json"), b"{}").unwrap();
        assert_eq!(backups::list().unwrap()["backups"], json!([]));
        assert_eq!(fs::read(config_path()).unwrap(), after);
    });
}
