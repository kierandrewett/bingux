//! The input source list in Gnoblin's Lua configuration.

use bingux_system::keyboard::*;

fn source(id: &str) -> Source {
    Source {
        kind: "xkb".into(),
        id: id.into(),
    }
}

const CONFIG: &str = r#"-- My Gnoblin setup
gnoblin.configure {
    -- keep this comment
    theme = "dark",
    input_sources = {
        sources = {
            {type = "xkb", id = "us"},
            {type = "xkb", id = "gb"},
        },
        per_window = true,
    },
    animations = { speed = 2 },
}
"#;

#[test]
fn the_table_is_read_from_the_configuration() {
    let config = parse(CONFIG).unwrap();
    assert_eq!(config.sources, [source("us"), source("gb")]);
    assert!(config.per_window);
}

#[test]
fn a_file_without_the_table_has_no_sources() {
    let config = parse("gnoblin.configure { theme = \"dark\" }\n").unwrap();
    assert!(config.sources.is_empty() && !config.per_window);
    assert!(parse("").unwrap().sources.is_empty());
}

#[test]
fn only_the_table_is_rewritten() {
    let config = parse(CONFIG).unwrap();
    let next = config.apply(&Edit::Add(source("fr"))).unwrap();
    let text = rewrite(CONFIG, &next).unwrap();
    assert!(text.starts_with("-- My Gnoblin setup\ngnoblin.configure {\n    -- keep this comment\n    theme = \"dark\",\n"));
    assert!(text.contains("{type = \"xkb\", id = \"fr\"},"));
    assert!(text.ends_with("    animations = { speed = 2 },\n}\n"));
    assert_eq!(parse(&text).unwrap(), next);
}

#[test]
fn a_missing_table_is_added_to_the_first_configure_block() {
    let text = "gnoblin.configure {\n    theme = \"dark\",\n}\n";
    let config = SourcesConfig {
        sources: vec![source("us")],
        per_window: false,
    };
    let rewritten = rewrite(text, &config).unwrap();
    assert_eq!(parse(&rewritten).unwrap(), config);
    assert!(rewritten.contains("theme = \"dark\""));
    // No block at all: one is appended.
    let appended = rewrite("-- empty\n", &config).unwrap();
    assert_eq!(parse(&appended).unwrap(), config);
}

#[test]
fn edits_refuse_what_the_file_cannot_hold() {
    let config = SourcesConfig {
        sources: vec![source("us"), source("gb")],
        per_window: false,
    };
    assert_eq!(
        config.apply(&Edit::Add(source("us"))),
        Err(Problem::Duplicate)
    );
    assert_eq!(
        config.apply(&Edit::Add(Source {
            kind: "xkb".into(),
            id: "a\"b".into()
        })),
        Err(Problem::Add)
    );
    assert_eq!(
        config.apply(&Edit::Add(Source {
            kind: "other".into(),
            id: "x".into()
        })),
        Err(Problem::Add)
    );
    assert_eq!(config.apply(&Edit::Remove(5)), Err(Problem::Missing));
    assert_eq!(config.apply(&Edit::MoveUp(0)), Err(Problem::First));
    assert_eq!(config.apply(&Edit::MoveDown(1)), Err(Problem::LastMove));
    let one = config.apply(&Edit::Remove(0)).unwrap();
    assert_eq!(one.sources, [source("gb")]);
    assert_eq!(one.apply(&Edit::Remove(0)), Err(Problem::Last));
    let moved = config.apply(&Edit::MoveDown(0)).unwrap();
    assert_eq!(moved.sources, [source("gb"), source("us")]);
    assert!(config.apply(&Edit::SetPerWindow(true)).unwrap().per_window);
}

#[test]
fn forms_the_editor_does_not_handle_are_refused() {
    for text in [
        "gnoblin.configure { input_sources = make_sources() }\n",
        "gnoblin.configure { input_sources = { sources = build() } }\n",
        "gnoblin.configure { input_sources = { sources = { {type = \"xkb\", id = \"us\", extra = 1} } } }\n",
        "gnoblin.configure { input_sources = { colour = 3 } }\n",
        "gnoblin.configure { input_sources = {\n",
    ] {
        assert_eq!(parse(text), Err(Problem::Unsupported), "{text}");
    }
}

#[test]
fn files_are_edited_in_place_and_the_original_is_returned() {
    let dir = std::env::temp_dir().join(format!("bingux-kb-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let real = dir.join("real.lua");
    std::fs::write(&real, CONFIG).unwrap();
    // Edited through a symlink: the real file changes, the link stays.
    let link = dir.join("link.lua");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let path = link.to_string_lossy().into_owned();

    let original = edit_file(&path, &Edit::Add(source("fr"))).unwrap();
    assert_eq!(original.as_deref(), Some(CONFIG));
    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(read_file(&path).unwrap().sources.len(), 3);
    // An edit that changes nothing writes nothing.
    assert_eq!(edit_file(&path, &Edit::SetPerWindow(true)).unwrap(), None);
    // The caller restores the original when the compositor refuses the file.
    write_file(&real.to_string_lossy(), original.as_deref().unwrap()).unwrap();
    assert_eq!(read_file(&path).unwrap().sources.len(), 2);
    assert!(!dir.join("real.lua.bingux-settings-tmp").exists());

    assert_eq!(
        read_file(&dir.join("missing.lua").to_string_lossy()),
        Err(Problem::Unreadable)
    );
}

#[test]
fn selecting_a_source_runs_gnoblinctl() {
    let dir = std::env::temp_dir().join(format!("bingux-ctl-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join("log");
    let script = dir.join("gnoblinctl");
    std::fs::write(
        &script,
        format!("#!/bin/sh\necho \"$@\" > {}\n", log.display()),
    )
    .unwrap();
    let mut permissions = std::fs::metadata(&script).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o755);
    std::fs::set_permissions(&script, permissions).unwrap();
    select(&script.to_string_lossy(), &source("gb")).unwrap();
    assert_eq!(
        std::fs::read_to_string(&log).unwrap().trim(),
        "input select xkb gb"
    );
    let failing = dir.join("failing");
    std::fs::write(&failing, "#!/bin/sh\necho nope >&2\nexit 3\n").unwrap();
    let mut permissions = std::fs::metadata(&failing).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o755);
    std::fs::set_permissions(&failing, permissions).unwrap();
    assert_eq!(
        select(&failing.to_string_lossy(), &source("gb"))
            .unwrap_err()
            .message,
        "nope"
    );
}
