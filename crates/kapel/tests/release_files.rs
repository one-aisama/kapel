//! A release keeps the files of its release checks with their hashes, and keeps nothing when release_files is off (R-152).
#![cfg(target_os = "linux")]

use kapel::wire_versions::answer_version;
use kapel_core::core::Core;
use kapel_env::change::Actor;
use kapel_env::class::{Class, Element, ElementKind, Topic};
use kapel_env::declared::Value;
use kapel_env::package::{Package, Version};
use kapel_journal::Who;
use kapel_model::Role;
use kapel_project::card::{ProjectKind, register};
use kapel_project::localproject::parse_project;
use kapel_project::registry::registration_event;
use kapel_system::record::Author;
use kapel_system::system::System;
use kapel_wire::declaredlog::override_setting;
use kapel_wire::declaredvalue::effective_settings;
use kapel_wire::projectlife::switch_project_system;
use kapel_wire::systemword::{Asked, create_system};
use kapel_wire::versions::publish_version;
use kapel_wire::word::record_word;
use kapel_word::{OwnerWord, Subject, Verdict, WordKind};
use sha2::{Digest, Sha256};
use std::process::Command;

type R = Result<(), Box<dyn std::error::Error>>;

const PROJECT: &str = "name = \"sample\"\nplan = \"plan.toml\"\nrequirements = \"reqs.md\"\nmain_branch = \"main\"\n\
    units_folder = \"../units\"\nrequired_systems = [\"linux\"]\nenv_version = \"1\"\n\
    gate = [{ name = \"a\", run = \"true\", timeout = 60 }]\n\
    roles.executor = { model = \"m1\", effort = \"low\" }\nroles.reviewer = { model = \"m1\", effort = \"low\" }\n";

const SETTING: &str = "name = 'release_files'\ngroup = 'release'\ndomain = { values = ['off', 'stable', 'all'] }\n\
    default = 'stable'\nreason = 'norm'";

const PACK: &str = "#kapel step: release\nmkdir -p dist && echo app > dist/app.tar && echo 'file: dist/app.tar'";

fn who(role: Role) -> Who {
    Who {
        role,
        session: Some("s1".into()),
        env: None,
        model: None,
    }
}

fn element(id: &str, kind: ElementKind, text: &str) -> Element {
    Element {
        id: id.into(),
        kind,
        class: Class::Quality,
        topic: Topic::Other,
        enabled: true,
        text: text.into(),
    }
}

#[test]
fn a_release_keeps_the_files_of_its_checks_unless_the_setting_is_off() -> R {
    for off in [false, true] {
        let dir = std::env::temp_dir().join(format!("kapel-release-files-{}-{off}", std::process::id()));
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo)?;
        std::fs::write(repo.join("a.txt"), "a")?;
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["add", "-A"],
            &["commit", "-qm", "work"],
        ] {
            let mut git = Command::new("git");
            git.arg("-C").arg(&repo);
            let ident = [
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@localhost",
                "-c",
                "commit.gpgsign=false",
            ];
            let done = git.args(ident).args(args).output()?;
            assert!(done.status.success(), "git {args:?}: {done:?}");
        }
        let head = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["rev-parse", "HEAD"])
            .output()?;
        let commit = String::from_utf8(head.stdout)?.trim().to_owned();

        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let package = Package {
            version: Version(1),
            elements: vec![
                element("a", ElementKind::Guard, "x"),
                element("release_files", ElementKind::Setting, SETTING),
                element("pack", ElementKind::Check, PACK),
            ],
            docs: vec![],
        };
        let web = System {
            name: "web".into(),
            logic: "build in steps".into(),
            steps: vec![],
            rules: vec![],
            utilities: vec![],
            hooks: vec![],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: package.clone(),
        };
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "sample",
            actor: &Actor::Center,
            author: &author,
        };
        create_system(&mut core, asked, web).map_err(|e| format!("{e:?}"))?;
        let card = register(1, "sample", ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&card, who(Role::Owner))?)?;
        switch_project_system(&mut core, "sample", who(Role::Owner), "web")?;
        if off {
            let all = effective_settings(core.events_after(0), "sample")?;
            let settings: Vec<_> = all.into_iter().map(|e| e.setting).collect();
            let value = Value::Text("off".into());
            override_setting(
                &mut core,
                "sample",
                &settings,
                "release_files",
                value,
                &Actor::Center,
                "test",
            )?;
        }
        let version = publish_version(&mut core, "sample", &commit, &[])?;
        let subject = Subject {
            project: "sample".into(),
            target: version.to_string(),
        };
        let yes = OwnerWord::new(
            WordKind::Version,
            "yes".into(),
            subject,
            1,
            Some(Verdict::Yes),
            None,
            None,
        )
        .map_err(|e| format!("{e:?}"))?;
        record_word(&mut core, &yes)?;

        let plan = kapel_plan::parse_plan("wave = 1\n").map_err(|e| format!("{e:?}"))?;
        let served = parse_project(PROJECT)?;
        let said = answer_version(&mut core, &served, &repo, &plan, &version.to_string())?;
        assert!(said.contains("released"), "{said}");

        let kept: Vec<_> = core
            .events_after(0)
            .iter()
            .map(|r| r.event())
            .filter(|e| e.kind == "release_files_kept")
            .collect();
        if off {
            assert!(kept.is_empty(), "{kept:?}");
        } else {
            assert_eq!(kept.len(), 1, "{kept:?}");
            let data = kept[0].data.clone().unwrap_or_default();
            let hash = format!("{:x}", Sha256::digest(b"app\n"));
            assert_eq!(data["version"], version.to_string());
            assert_eq!(data["kept"]["files"], serde_json::json!([["dist/app.tar", hash]]));
            assert_eq!(data["kept"]["build"]["commit"], commit);
        }
        std::fs::remove_dir_all(&dir)?;
    }
    Ok(())
}
