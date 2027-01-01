// Every IPC command is listed here so Tauri generates an `allow-<command>` permission
// for it; only the ones granted in `capabilities/default.json` are callable (ADR-0009).
const COMMANDS: &[&str] = &[
    "app_info",
    "block_check",
    // Settings › General › Stored on this computer: is the disk encrypted (read only).
    "disk_encryption",
    "delete_all_local_data",
    "local_data_summary",
    "performance_machine",
    "performance_sample",
    "performance_disk",
    "performance_stop",
    "performance_loaded_models",
    "performance_gpus",
    "performance_unload",
    "report_problem",
    "open_link",
    "open_trusted_link",
    "list_mcp_servers",
    // Settings › Tools › Sandbox on this computer (ADR-0021 Amendment B, with consent).
    "sandbox_permission_status",
    "sandbox_permission_allow",
    "sandbox_permission_remove",
    "sandbox_permission_cancel",
    "mcp_sandbox_activity",
    "pick_mcp_folder",
    "save_mcp_server",
    "remove_mcp_server",
    // Connect (ADR-0018): the reviewed services, and adding one as a tool server.
    "connect_catalogue",
    "connect_service",
    "connect_own_app",
    "restore_mcp_server",
    "reconnect_mcp_server",
    "sign_in_mcp_server",
    "list_mcp_tools",
    "set_mcp_tool_choice",
    "set_cloud_consent",
    "set_mcp_tool_always_ask",
    "mark_mcp_tools_reviewed",
    "sign_out_mcp_server",
    "hub_search",
    "hub_repo",
    "hub_pull",
    "hub_cancel",
    "hub_pull_status",
    "watch_add_links",
    "watch_start",
    "restart_app",
    "recover_with_key",
    "start_empty",
    "data_protection",
    "recovery_key_status",
    "recovery_key_make",
    "recovery_key_confirm",
    "recovery_key_discard",
    "recovery_key_save",
    "recovery_key_print",
    "add_link_done",
    "hub_resolve_link",
    "hf_token_status",
    "set_hf_token",
    "delete_hf_token",
    "list_conversations",
    "create_conversation",
    "rename_conversation",
    "delete_conversation",
    // Skills (#132, #137, #146): the library, Settings › Skills and the per-chat choice.
    "list_skills",
    "list_answer_skills",
    "skills_overview",
    "reload_skills",
    "open_skills_folder",
    "open_log_folder",
    "pick_skill_folder",
    "pick_skill_zip",
    "import_picked_skill",
    "cancel_skill_import",
    "get_chat_skill",
    "set_chat_skill",
    "get_chat_thinking",
    "set_chat_thinking",
    "set_chat_model",
    "restore_conversation",
    "discard_incognito_chat",
    "list_projects",
    "create_project",
    "update_project",
    "delete_project",
    "restore_project",
    "move_conversation",
    "list_project_files",
    // Pinned projects and chats (#1141).
    "list_pins",
    "set_pinned",
    // A project's data definitions (the Definitions card).
    "list_definitions",
    "save_definition",
    "set_definition_status",
    "delete_definition",
    "restore_definition",
    // Settings › Memory.
    "get_memory",
    "set_memory_settings",
    "list_memories",
    "list_pending_memories",
    "memory_why",
    "add_memory",
    "edit_memory",
    "keep_memory",
    "keep_memory_source",
    "dismiss_memory",
    "dismiss_all_memories",
    "undo_dismiss_memories",
    "delete_memory",
    "restore_memory",
    "delete_all_memories",
    "restore_all_memories",
    "export_memories",
    "list_memory_entities",
    "memory_entity",
    "list_waiting_map",
    "add_memory_entity",
    "add_memory_alias",
    "remove_memory_alias",
    "remove_memory_link",
    "keep_memory_link",
    "dismiss_memory_link",
    "keep_entities_separate",
    "dismiss_memory_merge",
    "merge_memory_entities",
    "undo_memory_merge",
    "delete_memory_entity",
    "restore_memory_entity",
    "add_project_files",
    "remove_project_file",
    "restore_project_file",
    "list_block_sends",
    "list_messages",
    "get_chat_summary",
    "send_message",
    "send_block_action",
    "regenerate",
    "edit_message",
    "choose_version",
    "chat_versions",
    "stop_generation",
    "stop_everything",
    "stop_everything_running",
    "stop_everything_watch",
    "close_window_watch",
    "close_window",
    "get_settings",
    "update_settings",
    "model_context",
    "set_model_context_size",
    "set_native_web_search",
    "set_models_on",
    "model_uses",
    "search_removed",
    "search_removed_in",
    "put_back_removed",
    "list_models",
    "check_keys",
    "node_overview",
    "node_join_begin",
    "node_join_wait",
    "node_join_cancel",
    "node_remove_device",
    "node_unpair",
    "node_forget",
    "node_sync_now",
    "node_pair_start",
    "node_pair_progress",
    "node_pair_answer",
    "node_pair_cancel",
    "build_features",
    "get_tour",
    "set_tour",
    "node_role",
    "node_role_activate",
    "node_role_retry",
    "node_role_discard",
    "plan_view",
    "plan_send_code",
    "plan_start_trial",
    "plan_buy",
    "plan_check_payment",
    "plan_cancel_payment",
    "plan_enter_licence",
    "plan_restore",
    "plan_refresh",
    "plan_open_subscription_page",
    "plan_reminder_shown",
    "set_provider_key",
    "add_remote_server",
    // Free-plan presets (#854).
    "free_plan_presets",
    "add_free_plan_server",
    "set_gemini_region",
    "check_provider_key",
    "refresh_provider_models",
    "refresh_remote_server",
    "remove_remote_server",
    "restore_remote_server",
    "check_remote_server",
    "set_remote_model_tools",
    "server_address",
    "set_remote_server_forwards",
    "update_remote_server",
    "delete_provider_key",
    "restore_provider_key",
    "watch_tools",
    "respond_approval",
    "list_unknown_outcomes",
    "list_activity",
    "export_activity",
    "delete_activity",
    "node_activity_status",
    "retry_node_activity",
    "set_activity_full_text",
    "resolve_unknown_outcome",
    "reopen_unknown_outcome",
    "list_artifacts",
    "get_artifact",
    "rollback_artifact",
    "save_artifact_repair",
    "send_repair_message",
    // The Artifacts library page: main webview only.
    "list_all_artifacts",
    "rename_artifact",
    "delete_artifact",
    "restore_artifact",
    "export_artifact",
    "download_file",
    // Export chat…: main webview only.
    "export_chat",
    // The artifact pane's permissions (ADR-0024 §4).
    "artifact_permissions",
    "artifact_set_grant",
    "artifact_resolve_paused",
    "artifact_sites",
    "artifact_add_site",
    "artifact_remove_site",
    "artifact_clear_storage",
    // The artifact bridge (ADR-0024 §4): main webview only.
    "artifact_render_open",
    "artifact_blocked_sites",
    "artifact_render_close",
    "artifact_bridge_call",
    "watch_local_models",
    "denylist_status",
    "model_check_result",
    "model_check_start",
    "model_check_stop",
    "model_check_delete",
    "download_model",
    "pause_download",
    "remove_local_model",
    "undo_remove_local_model",
    "local_model_use",
    "stop_using_local_model",
    "list_hidden_local_models",
    "use_local_model_again",
    "preview_cache_removal",
    "delete_cache_local_model",
    "cancel_download",
    "check_model_tools",
    // Settings › Add-ons and the consent dialog (addons/commands.rs, ADR-0013).
    "addons_list",
    "addons_watch",
    // Add-on views (ADR-0013 §9.3, #534).
    "addon_views",
    "addon_view_render",
    "addon_view_press",
    "addon_views_watch",
    "addon_detail",
    "addons_pending_consent",
    "addon_consent",
    "addon_set_permission",
    "addon_set_tool_always_ask",
    "addon_set_origin_grant",
    "addon_set_enabled",
    "addon_set_models_local_only",
    "addon_cloud_consent_begin",
    "addons_start_jobs",
    "addons_paused",
    "addons_set_paused",
    "addon_set_job_enabled",
    // A paired Node's add-ons, allowed from this computer (ADR-0014 §6a).
    "node_addons",
    "node_addon_consent",
    "node_connect_servers",
    "node_connect_add",
    "node_connect_remove",
    "node_connect_signin",
    "node_connect_cancel_signin",
    "node_addons_set_paused",
    "addons_budget",
    "addons_set_budget",
    "addon_set_missed_rule",
    "addon_answer_question",
    "addon_answer_held",
    "check_for_update",
    "install_update",
    "launch_update_check",
    // Knowledge search (knowledge.rs, #116): what an answer was given.
    "message_sources",
    // Files attached to a chat (chat_files.rs, #370).
    "list_chat_files",
    "add_chat_files",
    "remove_chat_file",
    "restore_chat_file",
    // Files dragged onto the window (file_drop.rs, #2053).
    "watch_file_drags",
    "add_dropped_files",
    "add_pasted_files",
    "chat_picture",
    "release_dropped_files",
    // Dictation (voice.rs, ADR-0026 stage 1).
    "voice_status",
    "voice_set_settings",
    "voice_download",
    "voice_cancel",
    "voice_transcribe",
    // The search model: Getting ready, and a project's Files card (#171, #1667).
    "knowledge_status",
    "list_unsearchable_files",
    "knowledge_download",
    "knowledge_skip_setup",
    // Search over message text and project files (#1718).
    "search_messages",
    // Windows artifact webview (artifact_child.rs, ADR-0012); main webview only.
    "artifact_child_open",
    "artifact_child_render",
    "artifact_child_bounds",
    "artifact_child_focus",
    "artifact_child_close",
    // Dev fake-model builds only (they refuse otherwise): the e2e isolation checks.
    "artifact_child_probe",
    "artifact_child_probe_report",
    "artifact_child_state",
    // The macOS overlay title bar's double-click (titlebar.rs, #1046).
    "titlebar_double_click",
];

/// Copies the artifact frame shell (`ui/artifact-sandbox/dist/frame/`) into OUT_DIR for
/// `include_str!` in `src/artifacts.rs`. Without a sandbox build, a placeholder page is used so
/// `cargo test` works on its own; a bundled build (`custom-protocol`) must have the real one.
fn artifact_frame() {
    use std::path::PathBuf;
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let frame = manifest.join("../../ui/artifact-sandbox/dist/frame");
    let html = frame.join("index.html");
    let csp = frame.join("csp.json");
    println!("cargo::rerun-if-changed={}", html.display());
    println!("cargo::rerun-if-changed={}", csp.display());
    let (h, c) = match (
        std::fs::read_to_string(&html),
        std::fs::read_to_string(&csp),
    ) {
        (Ok(h), Ok(c)) => (h, c),
        _ => {
            if std::env::var_os("CARGO_FEATURE_CUSTOM_PROTOCOL").is_some() {
                panic!(
                    "the artifact sandbox is not built ({} missing): run `npm run sandbox` in apps/desktop",
                    html.display()
                );
            }
            println!(
                "cargo::warning=artifact sandbox not built; artifacts show a placeholder (npm run sandbox in apps/desktop)"
            );
            (
                "<!-- placeholder --><!doctype html><meta charset=\"utf-8\"><p>The artifact renderer is not built.</p>\n".to_string(),
                r#"{"strict":"default-src 'none'; style-src 'unsafe-inline'","network":"default-src 'none'; style-src 'unsafe-inline'"}"#.to_string(),
            )
        }
    };
    std::fs::write(out.join("artifact-frame.html"), h).expect("write frame shell");
    std::fs::write(out.join("artifact-frame-csp.json"), c).expect("write frame csp");

    // Host page of the Windows artifact webview (`dist/host/`, artifact_child.rs).
    let host = manifest.join("../../ui/artifact-sandbox/dist/host");
    let (host_html, host_js) = (host.join("index.html"), host.join("host.js"));
    println!("cargo::rerun-if-changed={}", host_html.display());
    println!("cargo::rerun-if-changed={}", host_js.display());
    let (hh, hj) = match (
        std::fs::read_to_string(&host_html),
        std::fs::read_to_string(&host_js),
    ) {
        (Ok(h), Ok(j)) => (h, j),
        _ => {
            if std::env::var_os("CARGO_FEATURE_CUSTOM_PROTOCOL").is_some() {
                panic!(
                    "the artifact sandbox is not built ({} missing): run `npm run sandbox` in apps/desktop",
                    host_html.display()
                );
            }
            (
                "<!-- placeholder --><!doctype html><meta charset=\"utf-8\"><p>The artifact renderer is not built.</p>\n".to_string(),
                String::new(),
            )
        }
    };
    std::fs::write(out.join("artifact-host.html"), hh).expect("write host page");
    std::fs::write(out.join("artifact-host.js"), hj).expect("write host script");

    // The artifact library set (ADR-0024 §3, `dist/lib/`): its files in one blob, and an index
    // of where each one is, with its SHA-256 from the sandbox build. Without a sandbox build
    // the set is empty (every /lib/ request is a 404).
    let lib = manifest.join("../../ui/artifact-sandbox/dist");
    let lib_manifest = lib.join("lib/manifest.txt");
    println!("cargo::rerun-if-changed={}", lib_manifest.display());
    // The pinned hashes, from the repository (not from the build output).
    let lock = manifest.join("../../ui/artifact-sandbox/lib.lock.json");
    println!("cargo::rerun-if-changed={}", lock.display());
    let (blob, index) = match std::fs::read_to_string(&lib_manifest) {
        Ok(m) => {
            let lock = std::fs::read_to_string(&lock)
                .unwrap_or_else(|e| panic!("{}: {e}", lock.display()));
            check_against_lock(&m, &lock);
            artifact_lib(&lib, &m)
        }
        Err(_) => {
            if std::env::var_os("CARGO_FEATURE_CUSTOM_PROTOCOL").is_some() {
                panic!(
                    "the artifact sandbox is not built ({} missing): run `npm run sandbox` in apps/desktop",
                    lib_manifest.display()
                );
            }
            // A frame shell without the library set is a sandbox built before the set existed.
            if html.exists() {
                println!(
                    "cargo::warning=the artifact sandbox build is out of date (no dist/lib, the library set): run `npm run sandbox` in apps/desktop"
                );
            }
            (Vec::new(), "[]".to_string())
        }
    };
    std::fs::write(out.join("artifact-lib.bin"), blob).expect("write library set");
    std::fs::write(out.join("artifact-lib.json"), index).expect("write library index");
}

/// The sandbox build's manifest must list exactly the files and hashes `lib.lock.json` pins
/// (`{ "<path>": "<sha256>", … }`, one entry per line, as scripts/libs.mjs writes it): a stale
/// or hand-edited `dist/lib/` fails the build instead of being embedded.
fn check_against_lock(manifest: &str, lock: &str) {
    let mut pinned: Vec<(String, String)> = lock
        .lines()
        .filter_map(|l| {
            let l = l.trim().trim_end_matches(',');
            let (path, hash) = l.split_once(": ")?;
            Some((
                path.trim_matches('"').to_string(),
                hash.trim_matches('"').to_string(),
            ))
        })
        .collect();
    let mut built: Vec<(String, String)> = manifest
        .lines()
        .filter(|l| !l.is_empty())
        .filter_map(|l| l.split_once(' '))
        .map(|(p, h)| (p.to_string(), h.to_string()))
        .collect();
    pinned.sort();
    built.sort();
    assert!(
        !pinned.is_empty() && pinned == built,
        "ui/artifact-sandbox/dist/lib doesn't match lib.lock.json: rebuild it (npm run sandbox in apps/desktop)\n  pinned: {pinned:?}\n  built: {built:?}"
    );
}

/// The library files `manifest.txt` lists (`<path> <sha256>` per line), concatenated, and the
/// index `[{"path", "offset", "len", "sha256"}]` for `src/artifacts.rs`.
fn artifact_lib(dist: &std::path::Path, manifest: &str) -> (Vec<u8>, String) {
    let mut blob = Vec::new();
    let mut index = Vec::new();
    for line in manifest.lines().filter(|l| !l.is_empty()) {
        let (path, sha256) = line
            .split_once(' ')
            .unwrap_or_else(|| panic!("library manifest line without a hash: {line}"));
        // Written by scripts/libs.mjs; checked here so the JSON below needs no escaping.
        assert!(
            path.starts_with("/lib/")
                && path.ends_with(".js")
                && !path.contains("..")
                && path
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/@.-_".contains(&b))
                && sha256.len() == 64
                && sha256.bytes().all(|b| b.is_ascii_hexdigit()),
            "unexpected library manifest line: {line}"
        );
        let file = dist.join(path.trim_start_matches('/'));
        println!("cargo::rerun-if-changed={}", file.display());
        let bytes = std::fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        index.push(format!(
            r#"{{"path":"{path}","offset":{},"len":{},"sha256":"{sha256}"}}"#,
            blob.len(),
            bytes.len()
        ));
        blob.extend_from_slice(&bytes);
    }
    (blob, format!("[{}]", index.join(",")))
}

// The distribution guard (T-STORE-08), shared with the app as `crate::distribution`.
include!("src/distribution.rs");

fn main() {
    artifact_frame();
    // Store (MSIX) and Flathub builds must not contain the self-updater.
    println!("cargo::rerun-if-env-changed=ALMEND_DISTRIBUTION");
    println!("cargo::rerun-if-env-changed=ALMEND_UPDATER_PUBKEY");
    let distribution = std::env::var("ALMEND_DISTRIBUTION").ok();
    if let Err(why) = check_build(
        std::env::var_os("CARGO_FEATURE_UPDATER").is_some(),
        distribution.as_deref(),
    ) {
        panic!("{why}");
    }
    // Shown on the About screen (`app_info`); set by the preview workflow.
    println!("cargo::rerun-if-env-changed=ALMEND_BUILD_COMMIT");
    println!("cargo::rerun-if-env-changed=ALMEND_BUILD_CHANNEL");
    // The dev fake model (T-SHELL-03) exists only with the feature *and* in debug builds.
    // Connect (ADR-0018): the owner's catalogue key, compiled in. Empty (no key yet) or 64 hex
    // digits; anything else would make every catalogue fail, so refuse to build.
    println!("cargo::rerun-if-changed=connect/catalogue.pub");
    let pub_key = std::fs::read_to_string("connect/catalogue.pub").expect("connect/catalogue.pub");
    let pub_key = pub_key.trim();
    if !(pub_key.is_empty()
        || (pub_key.len() == 64 && pub_key.bytes().all(|b| b.is_ascii_hexdigit())))
    {
        panic!(
            "connect/catalogue.pub must be empty or 64 hex digits (scripts/connect/new-key.mjs)"
        );
    }
    // The list of blocked models (#1248): the owner's key, the same rule.
    println!("cargo::rerun-if-changed=models/denylist.pub");
    let deny_key = std::fs::read_to_string("models/denylist.pub").expect("models/denylist.pub");
    let deny_key = deny_key.trim();
    if !(deny_key.is_empty()
        || (deny_key.len() == 64 && deny_key.bytes().all(|b| b.is_ascii_hexdigit())))
    {
        panic!(
            "models/denylist.pub must be empty or 64 hex digits (scripts/models/denylist.mjs new-key)"
        );
    }
    println!("cargo::rustc-check-cfg=cfg(connect_test_key)");
    if std::env::var_os("CARGO_FEATURE_CONNECT_TEST_KEY").is_some()
        && std::env::var_os("CARGO_CFG_DEBUG_ASSERTIONS").is_some()
    {
        println!("cargo::rustc-cfg=connect_test_key");
    }
    println!("cargo::rustc-check-cfg=cfg(fake_model)");
    if std::env::var_os("CARGO_FEATURE_DEV_FAKE_MODEL").is_some()
        && std::env::var_os("CARGO_CFG_DEBUG_ASSERTIONS").is_some()
    {
        println!("cargo::rustc-cfg=fake_model");
    }
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("tauri build script failed");
}
