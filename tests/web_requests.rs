use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
};
fn validate(request: Value, authenticated: bool, method: &str, token: &str) -> Value {
    let script = format!(
        "require '{}'; $i=json_decode(stream_get_contents(STDIN),true,32,JSON_THROW_ON_ERROR);try {{ echo json_encode(ai_manager_request($i['request'],$i['authenticated'],$i['method'],$i['token'])); }}catch(Throwable $e){{echo json_encode(['rejected'=>true]);}}",
        concat!(env!("CARGO_MANIFEST_DIR"), "/unraid/include/request.php")
    );
    let mut child =
        Command::new(std::env::var("AI_CLI_MANAGER_PHP").unwrap_or_else(|_| "php".into()))
            .args(["-n", "-r", &script])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("PHP CLI is required for web validation tests");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(
            json!({"request":request,"authenticated":authenticated,"method":method,"token":token})
                .to_string()
                .as_bytes(),
        )
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}
#[test]
fn web_boundary_rejects_unauthenticated_csrf_and_command_injection() {
    let valid = json!({"action":"update","tool":"claude","csrf_token":"expected"});
    assert_eq!(
        validate(valid.clone(), true, "POST", "expected")["arguments"],
        json!(["update", "--tool", "claude", "--json"])
    );
    for (request, authenticated, method, token) in [
        (valid.clone(), false, "POST", "expected"),
        (valid.clone(), true, "GET", "expected"),
        (valid.clone(), true, "POST", "wrong"),
        (
            json!({"action":"update","tool":"claude;touch /tmp/injected","csrf_token":"expected"}),
            true,
            "POST",
            "expected",
        ),
        (
            json!({"action":"job","identifier":"../../secret","csrf_token":"expected"}),
            true,
            "POST",
            "expected",
        ),
        (
            json!({"action":"settings","tool":"claude","enabled":"true","csrf_token":"expected"}),
            true,
            "POST",
            "expected",
        ),
        (
            json!({"action":"initialize","tool":"codex","host_execution_opt_in":"yes","csrf_token":"expected"}),
            true,
            "POST",
            "expected",
        ),
        (
            json!({"action":"settings","tool":"codex","initialized":true,"csrf_token":"expected"}),
            true,
            "POST",
            "expected",
        ),
    ] {
        assert_eq!(
            validate(request, authenticated, method, token)["rejected"],
            true
        );
    }
}
#[test]
fn web_settings_and_explicit_consent_use_fixed_arguments_and_stdin() {
    let result = validate(
        json!({"action":"settings","tool":"claude","enabled":false,"automatic_updates":true,"backup_interval_minutes":30,"csrf_token":"expected"}),
        true,
        "POST",
        "expected",
    );
    assert_eq!(result["arguments"], json!(["__internal", "settings"]));
    let settings: Value = serde_json::from_str(result["stdin"].as_str().unwrap()).unwrap();
    assert_eq!(settings["enabled"], false);
    assert!(settings.get("csrf_token").is_none());
    let result = validate(
        json!({"action":"initialize","tool":"codex","host_execution_opt_in":true,"csrf_token":"expected"}),
        true,
        "POST",
        "expected",
    );
    assert_eq!(
        result["arguments"],
        json!([
            "__internal",
            "initialize",
            "--tool",
            "codex",
            "--host-execution-opt-in"
        ])
    );
}

#[test]
fn storage_changes_require_a_specific_tool_destination_and_choice() {
    let mut request = json!({"action":"storage","tool":"claude","destination":"/mnt/user/appdata/Claude Home","choice":"move","csrf_token":"expected"});
    assert_eq!(
        validate(request.clone(), true, "POST", "expected")["arguments"],
        json!([
            "__internal",
            "storage",
            "--tool",
            "claude",
            "--destination",
            "/mnt/user/appdata/Claude Home",
            "--choice",
            "move"
        ])
    );
    for (name, value) in [
        ("tool", "all"),
        ("choice", "overwrite"),
        ("destination", "/boot/appdata/claude"),
        ("destination", "/mnt/user/appdata/../../boot"),
        ("destination", "/mnt/user/appdata/Claude;id"),
    ] {
        let mut invalid = request.clone();
        invalid[name] = value.into();
        assert_eq!(
            validate(invalid, true, "POST", "expected")["rejected"],
            true
        );
    }
    request.as_object_mut().unwrap().remove("choice");
    assert_eq!(
        validate(request, true, "POST", "expected")["rejected"],
        true
    );
}

#[test]
fn cleanup_requires_an_explicit_confirmation_and_one_known_item() {
    let request = json!({"action":"cleanup","tool":"codex","kind":"previous","identifier":"generation-abc","confirm":true,"csrf_token":"expected"});
    assert_eq!(
        validate(request.clone(), true, "POST", "expected")["arguments"],
        json!([
            "__internal",
            "cleanup",
            "--tool",
            "codex",
            "--kind",
            "previous",
            "--identifier",
            "generation-abc",
            "--confirm"
        ])
    );
    for (key, value) in [
        ("confirm", json!(false)),
        ("confirm", json!("true")),
        ("identifier", json!("generation-../current")),
        ("kind", json!("current")),
        ("tool", json!("all")),
    ] {
        let mut invalid = request.clone();
        invalid[key] = value;
        assert_eq!(
            validate(invalid, true, "POST", "expected")["rejected"],
            true
        );
    }
}

#[test]
fn profiles_validate_global_defaults_and_agent_inheritance() {
    for request in [
        json!({"action":"settings","save_profile":"balanced","csrf_token":"expected"}),
        json!({"action":"settings","tool":"claude","inherit_profile":true,"csrf_token":"expected"}),
    ] {
        assert_eq!(
            validate(request, true, "POST", "expected")["arguments"],
            json!(["__internal", "settings"])
        );
    }
    for request in [
        json!({"action":"settings","save_profile":"invalid","csrf_token":"expected"}),
        json!({"action":"settings","inherit_profile":true,"csrf_token":"expected"}),
        json!({"action":"settings","tool":"codex","inherit_profile":true,"save_profile":"fast","csrf_token":"expected"}),
    ] {
        assert_eq!(
            validate(request, true, "POST", "expected")["rejected"],
            true
        );
    }
}

#[test]
fn release_selection_rejects_unconfirmed_or_malformed_versions() {
    let request = json!({"action":"restore-version","tool":"claude","version":"1.2.3","confirm":true,"csrf_token":"expected"});
    assert_eq!(
        validate(request.clone(), true, "POST", "expected")["arguments"],
        json!([
            "__internal",
            "restore-version",
            "--tool",
            "claude",
            "--version",
            "1.2.3",
            "--confirm"
        ])
    );
    for (key, value) in [
        ("version", json!("1.2.3;id")),
        ("confirm", json!(false)),
        ("tool", json!("all")),
    ] {
        let mut invalid = request.clone();
        invalid[key] = value;
        assert_eq!(
            validate(invalid, true, "POST", "expected")["rejected"],
            true
        );
    }
    let mut settings = json!({"action":"settings","tool":"codex","release_policy":{"pinned":"1.2.3"},"csrf_token":"expected"});
    assert_eq!(
        validate(settings.clone(), true, "POST", "expected")["arguments"],
        json!(["__internal", "settings"])
    );
    settings["release_policy"]["pinned"] = json!("latest");
    assert_eq!(
        validate(settings, true, "POST", "expected")["rejected"],
        true
    );
}

#[test]
fn diagnostics_require_bounded_global_options_and_fixed_test_command() {
    let check = |body| validate(body, true, "POST", "expected");
    let request = json!({"action":"settings","csrf_token":"expected","diagnostics":{"saves":true,"updates":false,"initialization":true,"recovery":false,"persistent":true,"size_kib":256,"files":3}});
    assert_eq!(
        check(request.clone())["arguments"],
        json!(["__internal", "settings"])
    );
    for (key, value) in [
        ("saves", json!("true")),
        ("files", json!(0)),
        ("size_kib", json!(4097)),
        ("extra", json!(true)),
    ] {
        let mut bad = request.clone();
        bad["diagnostics"][key] = value;
        assert_eq!(check(bad)["rejected"], true);
    }
    assert_eq!(
        check(json!({"action":"test-notification","csrf_token":"expected"}))["arguments"],
        json!(["__internal", "test-notification"])
    );
    assert_eq!(
        check(json!({"action":"test-notification","csrf_token":"expected","description":"custom"}))
            ["rejected"],
        true
    );
}

#[test]
fn session_metadata_requires_csrf_one_tool_and_bounded_input() {
    let check = |body| validate(body, true, "POST", "expected");
    let request = json!({"action":"sessions","tool":"codex","offset":20,"csrf_token":"expected"});
    assert_eq!(
        check(request.clone())["arguments"],
        json!(["sessions", "--tool", "codex", "--offset", "20", "--json"])
    );
    for (key, value) in [
        ("tool", json!("all")),
        ("offset", json!(-1)),
        ("offset", json!("0")),
        ("csrf_token", json!("wrong")),
        ("command", json!("other")),
    ] {
        let mut bad = request.clone();
        bad[key] = value;
        assert_eq!(check(bad)["rejected"], true);
    }
    assert_eq!(
        check(json!({"action":"settings","closed_session_days":366,"csrf_token":"expected"}))["rejected"],
        true
    );
}

#[test]
fn update_actions_require_explicit_confirmation_and_bounded_settings() {
    for action in ["rollback", "accept-version"] {
        let mut req =
            json!({"action":action,"tool":"codex","version":"1.2.3","csrf_token":"expected"});
        assert_eq!(
            validate(req.clone(), true, "POST", "expected")["rejected"],
            true
        );
        req["confirm"] = true.into();
        assert_eq!(
            validate(req, true, "POST", "expected")["arguments"],
            json!([
                "__internal",
                action,
                "--tool",
                "codex",
                "--version",
                "1.2.3",
                "--confirm"
            ])
        );
    }
    for (key, value) in [
        ("ram_reserve_percent", json!(101)),
        ("storage_reserve_mib", json!(-1)),
        ("upstream_enabled", json!(1)),
        ("release_policy", json!("latest")),
    ] {
        assert_eq!(
            validate(
                json!({"action":"settings","tool":"codex",(key):value,"csrf_token":"expected"}),
                true,
                "POST",
                "expected"
            )["rejected"],
            true
        );
    }
}

#[test]
fn core_only_accepts_confirmed_enable_and_disable() {
    for choice in ["enable", "disable", "start", "restart", "enable;true"] {
        for confirm in [json!(true), json!("true"), json!(false)] {
            let request =
                json!({"csrf_token":"token","action":"herdr","choice":choice,"confirm":confirm});
            let result = validate(request, true, "POST", "token");
            if matches!(choice, "enable" | "disable") && confirm == true {
                assert_eq!(
                    result["arguments"],
                    json!(["__internal", "herdr", choice, "--confirm"])
                );
            } else {
                assert_eq!(result["rejected"], true);
            }
        }
    }
}

#[test]
fn recovery_consent_is_explicit_and_scoped() {
    for tool in ["opencode", "pi", "codex", "claude"] {
        let update = validate(
            json!({"action":"update","tool":tool,"csrf_token":"expected"}),
            true,
            "POST",
            "expected",
        );
        assert_eq!(
            update["arguments"],
            json!(["update", "--tool", tool, "--json"])
        );
        let result = validate(
            json!({"action":"settings","tool":tool,"allow_root_recovery":true,"csrf_token":"expected"}),
            true,
            "POST",
            "expected",
        );
        let settings: Value = serde_json::from_str(result["stdin"].as_str().unwrap()).unwrap();
        assert_eq!(settings["allow_root_recovery"], true);
    }
    for (tool, value) in [
        ("pi", json!("yes")),
        ("codex", json!(1)),
        ("claude", json!("true")),
        ("all", json!(true)),
        ("unknown", json!(true)),
    ] {
        assert_eq!(
            validate(
                json!({"action":"settings","tool":tool,"allow_root_recovery":value,"csrf_token":"expected"}),
                true,
                "POST",
                "expected"
            )["rejected"],
            true
        );
    }
}

#[test]
fn provider_keys_require_csrf_and_travel_only_on_stdin() {
    let body = json!({"action":"providers","payload":{"operation":"assign","key":"synthetic"},"csrf_token":"expected"});
    assert_eq!(
        validate(body.clone(), true, "POST", "wrong")["rejected"],
        true
    );
    let result = validate(body, true, "POST", "expected");
    assert_eq!(result["arguments"], json!(["providers"]));
    assert!(result["stdin"].as_str().unwrap().contains("synthetic"));
}

#[test]
fn skillshare_requires_authenticated_confirmed_requests_and_fixed_arguments() {
    let mut body = json!({"action":"skillshare","payload":{"action":"sync","tool":"claude","confirm":true},"csrf_token":"expected"});
    assert_eq!(
        validate(body.clone(), true, "POST", "wrong")["rejected"],
        true
    );
    assert_eq!(
        validate(body.clone(), true, "POST", "expected")["arguments"],
        json!(["skillshare"])
    );
    body["payload"]["confirm"] = false.into();
    assert_eq!(
        validate(body.clone(), true, "POST", "expected")["rejected"],
        true
    );
    body["payload"]["confirm"] = true.into();
    body["payload"]["action"] = "automatic".into();
    assert_eq!(validate(body, true, "POST", "expected")["rejected"], true);
}

#[test]
fn session_actions_require_authenticated_post_and_keep_input_off_argv() {
    let payload = json!({"action":"create","tool":"claude","confirm":true,"cwd":"/project space/$(touch private)"});
    let request = json!({"action":"session","payload":payload,"csrf_token":"token"});
    let command = validate(request.clone(), true, "POST", "token");
    assert_eq!(command["arguments"], json!(["session"]));
    assert_eq!(
        serde_json::from_str::<Value>(command["stdin"].as_str().unwrap()).unwrap(),
        payload
    );
    for (auth, method, token) in [
        (false, "POST", "token"),
        (true, "GET", "token"),
        (true, "POST", "wrong"),
    ] {
        assert_eq!(
            validate(request.clone(), auth, method, token)["rejected"],
            true
        );
    }
    for (key, value) in [
        ("action", json!("exec")),
        ("confirm", json!(false)),
        ("tool", json!("all")),
    ] {
        let mut bad = request.clone();
        bad["payload"][key] = value;
        assert_eq!(validate(bad, true, "POST", "token")["rejected"], true);
    }
}

#[test]
fn restricted_mode_only_reaches_supported_launches_as_a_boolean() {
    let submit = |tool: &str, action: &str, restricted: Value| {
        let payload = json!({"action":action,"tool":tool,"confirm":true,"restricted":restricted});
        validate(
            json!({"action":"session","payload":payload,"csrf_token":"token"}),
            true,
            "POST",
            "token",
        )
    };
    for tool in ["claude", "codex"] {
        for action in ["create", "resume", "retry"] {
            for restricted in [true, false] {
                let result = submit(tool, action, json!(restricted));
                let body: Value = serde_json::from_str(result["stdin"].as_str().unwrap()).unwrap();
                assert_eq!(body["restricted"], restricted);
            }
        }
    }
    for invalid in [json!(null), json!("true"), json!(1), json!([])] {
        assert_eq!(submit("claude", "create", invalid)["rejected"], true);
    }
    for (tool, action) in [
        ("pi", "create"),
        ("opencode", "retry"),
        ("codex", "stop"),
        ("claude", "organize"),
    ] {
        assert_eq!(submit(tool, action, json!(true))["rejected"], true);
    }
}

#[test]
fn dashboard_exposes_session_history_and_one_shared_skillshare_installer() {
    let page = Command::new(std::env::var("AI_CLI_MANAGER_PHP").unwrap_or_else(|_| "php".into()))
        .args(["-n", "unraid/CommandLineTools.page"])
        .output()
        .unwrap();
    assert!(page.status.success());
    let html = String::from_utf8(page.stdout).unwrap();
    assert_eq!(html.matches("data-view=\"Skillshare\"").count(), 1);
    assert_eq!(html.matches("data-install-skills").count(), 1);
    assert!(!html.contains("data-sync=\"install\""));
    for tool in ["claude", "codex", "opencode", "pi"] {
        let card = |attribute: &str| {
            html.split_once(&format!("fieldset data-{attribute}=\"{tool}\""))
                .unwrap()
                .1
                .split_once("</fieldset>")
                .unwrap()
                .0
        };
        let agent = card("tool");
        let (_, sessions) = agent.split_once("<div data-sessions").unwrap();
        let (launch, history) = sessions.split_once("</details>").unwrap();
        assert!(launch.contains("data-new") && launch.contains("data-create"));
        assert!(history.contains("data-rows"));
        let skills = card("skillshare");
        assert_eq!(
            skills.contains("data-machine"),
            matches!(tool, "claude" | "codex")
        );
        for control in ["data-reuse", "data-review", "data-sync=\"trust\""] {
            assert!(skills.contains(control));
        }
    }
}
