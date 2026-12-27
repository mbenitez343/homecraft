//! Real repository indexes saved on 2026-10-25 (`fixtures/repos/`) plus broken ones.

use homecraft_core::catalog::{Catalog, Filter, Follows, Picked};
use homecraft_core::category::{Category, CategoryMap};
use homecraft_core::config::{self, Config, ConfigStore, LoadedFrom, Origin, SourceKey};
use homecraft_core::order::Order;
use homecraft_core::repo::{RepoIndex, RootRequired, parse_index};
use std::collections::HashMap;
use std::fs;

const CENTRAL: &str = "https://repo.webosbrew.org/api/apps.json";

fn pairs(repos: &[(String, RepoIndex)]) -> impl Iterator<Item = (&str, &RepoIndex)> {
    repos.iter().map(|(u, i)| (u.as_str(), i))
}

fn builtin(id: &str) -> SourceKey {
    SourceKey::Builtin(id.to_owned())
}

fn fixture(name: &str) -> Vec<u8> {
    fs::read(format!(
        "{}/../../fixtures/repos/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

#[test]
fn every_real_repo_parses_without_losing_packages() {
    for (name, expected) in [
        ("webosbrew", 56),
        ("webosbrew-nonfree", 0),
        ("luma", 1),
        ("nuvio", 1),
        ("youtube-adfree", 2),
        ("aurora", 1),
    ] {
        let index = parse_index(&fixture(name), "https://example.com/repo.json").unwrap();
        assert_eq!(
            index.packages.len(),
            expected,
            "{name}: {:?}",
            index.warnings
        );
        assert!(index.warnings.is_empty(), "{name}: {:?}", index.warnings);
    }
}

#[test]
fn central_repo_details() {
    let index = parse_index(&fixture("webosbrew"), CENTRAL).unwrap();
    let hbc = index
        .packages
        .iter()
        .find(|p| p.id == "org.webosbrew.hbchannel")
        .unwrap();
    let m = hbc.manifest.as_ref().unwrap();
    assert_eq!(m.sha256.len(), 64);
    assert!(m.ipk_url.starts_with("https://"));
    // The channel itself installs without root (it is how devmode TVs get it)
    assert_eq!(m.root_required, RootRequired::No);
    let aerial = index
        .packages
        .iter()
        .find(|p| p.id == "org.aabytt.webos.custom-screensaver-aerial")
        .unwrap();
    assert_eq!(
        aerial.manifest.as_ref().unwrap().root_required,
        RootRequired::Yes
    );
    // relative description links are resolved against the index
    let desc = hbc.full_description_url.as_deref().unwrap();
    assert!(
        desc.starts_with("https://repo.webosbrew.org/api/apps/"),
        "{desc}"
    );
}

#[test]
fn manifest_url_only_package_is_kept() {
    // Aurora publishes no inline manifest, only manifestUrl
    let index = parse_index(
        &fixture("aurora"),
        "https://raw.githubusercontent.com/x/main/repo.json",
    )
    .unwrap();
    let p = &index.packages[0];
    assert!(p.manifest.is_none());
    assert!(p.manifest_url.is_some());
}

#[test]
fn broken_entries_are_skipped_not_fatal() {
    let json = br#"{"packages": [
        "just a string",
        {"title": "no id"},
        {"id": "a.b", "title": "No manifest at all"},
        {"id": "c.d", "title": "Bad hash", "manifestUrl": "m.json",
         "manifest": {"id": "c.d", "version": "1", "ipkUrl": "x.ipk", "ipkHash": {"sha256": "nothex"}}},
        {"id": "e.f", "title": "Good", "manifest": {"id": "e.f", "version": "1.0.0", "type": "web",
         "ipkUrl": "e.ipk", "ipkHash": {"sha256": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"}}}
    ]}"#;
    let index = parse_index(json, "https://h/r/repo.json").unwrap();
    let ids: Vec<_> = index.packages.iter().map(|p| p.id.as_str()).collect();
    // c.d keeps its manifestUrl even though the inline manifest was rejected
    assert_eq!(ids, ["c.d", "e.f"]);
    assert_eq!(index.warnings.len(), 4, "{:?}", index.warnings);
    let good = index.packages[1].manifest.as_ref().unwrap();
    assert_eq!(good.ipk_url, "https://h/r/e.ipk");
    assert_eq!(good.sha256, "a".repeat(64));
}

#[test]
fn not_a_repo_is_an_error() {
    assert!(parse_index(b"<html>404</html>", CENTRAL).is_err());
    assert!(parse_index(br#"{"error": "gone"}"#, CENTRAL).is_err());
}

#[test]
fn catalog_merges_and_categorizes() {
    let repos = vec![
        (
            "luma".to_string(),
            parse_index(&fixture("luma"), "https://l/repo.json").unwrap(),
        ),
        (
            "yt".to_string(),
            parse_index(&fixture("youtube-adfree"), "https://y/repo.json").unwrap(),
        ),
        (
            CENTRAL.to_string(),
            parse_index(&fixture("webosbrew"), CENTRAL).unwrap(),
        ),
    ];
    let installed = HashMap::from([
        ("youtube.leanback.v4".to_string(), "0.5.3".to_string()),
        ("com.ecklf.luma".to_string(), "99.0.0".to_string()),
    ]);
    let catalog = Catalog::build(
        pairs(&repos),
        &CategoryMap::bundled(),
        &installed,
        &HashMap::new(),
    );

    // youtube.leanback.v4 is in the central repo (0.5.3) and in a fork (0.8.x). The TV has
    // 0.5.3, so it is the central one: the fork is an alternative, not an update.
    let yt = catalog.get("youtube.leanback.v4").unwrap();
    assert_eq!(yt.repo, CENTRAL);
    assert!(!yt.has_update());
    assert_eq!(yt.alternatives.len(), 1);
    assert_eq!(yt.alternatives[0].repo, "yt");
    assert!(
        yt.alternatives[0]
            .version
            .as_deref()
            .unwrap()
            .starts_with("0.8")
    );
    assert_eq!(catalog.update_count(), 0);
    assert_eq!(catalog.list(Filter::Installed, "").len(), 2);

    // Installed from the fork (recorded at install): updates come from the fork.
    let pinned = HashMap::from([("youtube.leanback.v4".to_string(), "yt".to_string())]);
    let c = Catalog::build(pairs(&repos), &CategoryMap::bundled(), &installed, &pinned);
    let yt = c.get("youtube.leanback.v4").unwrap();
    assert_eq!(yt.repo, "yt");
    assert!(yt.has_update());

    // Not installed: newest wins, as before.
    let c = Catalog::build(
        pairs(&repos),
        &CategoryMap::bundled(),
        &HashMap::new(),
        &HashMap::new(),
    );
    assert_eq!(c.get("youtube.leanback.v4").unwrap().repo, "yt");

    assert_eq!(
        catalog.get("com.ecklf.luma").unwrap().category,
        Some(Category::Launcher)
    );
    let uncategorized: Vec<_> = catalog
        .list(Filter::Other, "")
        .iter()
        .map(|e| e.package.id.clone())
        .collect();
    assert!(
        uncategorized.is_empty(),
        "no category for {uncategorized:?}"
    );
    assert!(
        catalog
            .categories()
            .iter()
            .any(|&(c, n)| c == Category::HomeMedia && n > 5)
    );

    assert!(
        catalog
            .list(Filter::All, "homebrew channel")
            .iter()
            .any(|e| e.package.id == "org.webosbrew.hbchannel")
    );
    assert!(catalog.list(Filter::All, "zzzz-nothing").is_empty());
}

#[test]
fn config_survives_corruption_via_backup() {
    let dir = tempfile::tempdir().unwrap();
    let store = ConfigStore::new(dir.path());
    assert_eq!(store.load().from, LoadedFrom::Fresh);

    let mut c = config::Config::default();
    assert!(c.add(" https://example.com/repo.json ", Origin::User));
    assert!(
        !c.add("https://example.com/repo.json", Origin::User),
        "duplicate"
    );
    assert!(!c.add("ftp://nope", Origin::User));
    assert!(!c.add(config::DEFAULT_REPO, Origin::User));
    store.save(&c).unwrap();
    c.add("https://second.example/repo.json", Origin::Hbc);
    store.save(&c).unwrap();

    let loaded = store.load();
    assert_eq!(loaded.from, LoadedFrom::Main);
    assert_eq!(loaded.config, c);

    // A torn write on the main file falls back to the previous version
    fs::write(dir.path().join("config.json"), b"{\"repositories\": [").unwrap();
    let loaded = store.load();
    assert_eq!(loaded.from, LoadedFrom::Backup);
    assert_eq!(loaded.config.repositories.len(), 1);

    // Saving over a corrupt main file keeps the last good backup instead of copying garbage into it
    store.save(&c).unwrap();
    fs::write(dir.path().join("config.json"), b"garbage").unwrap();
    let loaded = store.load();
    assert_eq!(loaded.from, LoadedFrom::Backup);
    assert_eq!(loaded.config.repositories.len(), 1);
}

#[test]
fn config_skips_bad_entries() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("config.json"),
        br#"{"repositories": ["string", {"enabled": true}, {"url": "nope"}, {"url": "https://a/r.json"}, {"url": "https://a/r.json"}], "nonFree": true}"#,
    )
    .unwrap();
    let loaded = ConfigStore::new(dir.path()).load();
    assert_eq!(loaded.from, LoadedFrom::Main);
    assert_eq!(loaded.config.repositories.len(), 1);
    assert_eq!(loaded.warnings.len(), 4);
    let urls: Vec<String> = loaded.config.feeds().into_iter().map(|s| s.url).collect();
    assert_eq!(
        urls,
        [
            "https://a/r.json",
            config::DEFAULT_REPO,
            "https://github.com/ecklf/lg-luma",
            "https://github.com/rorygallagher2024/glasshouse",
            "https://tolgakurtuluss.github.io/awesome-webos/apps.json",
            config::NON_FREE_REPO
        ]
    );
}

#[test]
fn builtins_and_settings_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    // A file from before built-ins and settings existed: the old switch still counts.
    fs::write(
        dir.path().join("config.json"),
        br#"{"format":1,"repositories":[],"defaultRepo":false,"nonFree":false}"#,
    )
    .unwrap();
    let store = ConfigStore::new(dir.path());
    let mut c = store.load().config;
    assert!(!c.is_enabled(&builtin("webosbrew")));
    assert!(c.is_enabled(&builtin("glasshouse")));
    assert!(c.feeds().iter().all(|s| s.url != config::DEFAULT_REPO));

    c.set_enabled(&builtin("webosbrew"), true);
    c.set_enabled(&builtin("awesome-webos"), false);
    c.settings.oled = true;
    c.settings.language = Some("en".into());
    c.settings.theme = Some("green".into());
    assert!(c.add("https://github.com/rudra-avatar/Hearth/", Origin::User));
    assert!(
        !c.add("https://github.com/rudra-avatar/Hearth.git", Origin::User),
        "same project"
    );
    assert!(
        !c.add(
            "https://github.com/rorygallagher2024/glasshouse",
            Origin::User
        ),
        "built-in"
    );
    c.set_enabled(
        &SourceKey::User("https://github.com/rudra-avatar/Hearth".into()),
        false,
    );
    store.save(&c).unwrap();

    let back = store.load();
    assert!(back.warnings.is_empty(), "{:?}", back.warnings);
    assert_eq!(back.config, c);
    // Only the choice that differs from the default is written down.
    assert_eq!(back.config.builtins.len(), 1);
    let s = back.config.feeds();
    assert!(
        s.iter()
            .all(|s| !s.url.contains("Hearth") && !s.url.contains("awesome"))
    );
    assert!(matches!(
        s.iter()
            .find(|s| s.url.contains("glasshouse"))
            .unwrap()
            .kind,
        homecraft_core::source::Kind::Project(_)
    ));
}

#[test]
fn a_bare_manifest_is_a_one_app_repo() {
    let m = br#"{"id":"io.github.rorygallagher2024.lg-webos-dashboard","version":"0.118.0","type":"web",
        "title":"Glasshouse","appDescription":"Own the glass.","iconUri":"https://x/icon130.png","rootRequired":true,
        "ipkUrl":"io.github.rorygallagher2024.lg-webos-dashboard_0.118.0_all.ipk",
        "ipkHash":{"sha256":"287f1a5ca89061188aceb91a4d1c2e2e79ae6cb9a08bcb77fdf1bd741fdf8e2a"}}"#;
    let base = "https://github.com/rorygallagher2024/glasshouse/releases/download/v0.118.0/x.manifest.json";
    let r = parse_index(m, base).unwrap();
    assert_eq!(r.packages.len(), 1);
    let p = &r.packages[0];
    assert_eq!(p.title, "Glasshouse");
    assert_eq!(p.short_description.as_deref(), Some("Own the glass."));
    assert_eq!(
        p.manifest.as_ref().unwrap().ipk_url,
        "https://github.com/rorygallagher2024/glasshouse/releases/download/v0.118.0/io.github.rorygallagher2024.lg-webos-dashboard_0.118.0_all.ipk"
    );
}

#[test]
fn hbc_import_tolerates_what_breaks_the_old_ui() {
    let raw = r#"{"repositories":[{"url":"https://raw.githubusercontent.com/NicholasBly/youtube-webos/main/repo.json"},
        "https://plain-string.example/repo.json", {"name":"no url"}, 42],"disableDefault":false,"enableNonfree":false}"#;
    assert_eq!(
        config::parse_hbc_repositories(raw),
        [
            "https://raw.githubusercontent.com/NicholasBly/youtube-webos/main/repo.json",
            "https://plain-string.example/repo.json"
        ]
    );
    assert!(config::parse_hbc_repositories("not json").is_empty());
}

#[test]
fn hbc_import_takes_the_repos_and_both_switches() {
    let mut c = Config::default();
    let raw = r#"{"repositories":[{"url":"https://a.example/repo.json"},{"url":"https://repo.webosbrew.org/api/apps.json"}],
        "disableDefault":true,"enableNonfree":true}"#;
    assert_eq!(c.import_hbc(raw), 1);
    assert_eq!(c.repositories[0].origin, Origin::Hbc);
    let on = |c: &Config, id: &str| c.is_enabled(&SourceKey::Builtin(id.into()));
    assert!(!on(&c, "webosbrew") && on(&c, "webosbrew-nonfree"));
    // Importing again adds nothing.
    assert_eq!(c.import_hbc(raw), 0);
}

/// The same layout as WebAppMgr's leveldb: Chromium's key, a Latin-1 value
/// (format byte 1), other apps' keys around it, and an older value overwritten.
#[test]
fn hbc_repos_are_read_from_a_localstorage_leveldb() {
    let dir = tempfile::tempdir().unwrap();
    let key = b"_file://org.webosbrew.hbchannel-webos\x00\x01repositoriesConfig";
    let value = |json: &str| [&[1u8][..], json.as_bytes()].concat();
    {
        let opts = rusty_leveldb::Options {
            create_if_missing: true,
            ..Default::default()
        };
        let mut db = rusty_leveldb::DB::open(dir.path(), opts).unwrap();
        db.put(b"_file://com.other.app-webos\x00\x01k", b"\x01x")
            .unwrap();
        db.put(
            key,
            &value(r#"{"repositories":[{"url":"https://old.example/r.json"}]}"#),
        )
        .unwrap();
        db.put(
            key,
            &value(r#"{"repositories":[{"url":"https://new.example/r.json"}]}"#),
        )
        .unwrap();
        db.flush().unwrap();
    }
    let json = config::read_hbc_leveldb(dir.path()).unwrap().unwrap();
    assert_eq!(
        config::parse_hbc_repositories(&json),
        ["https://new.example/r.json"]
    );
    let empty = tempfile::tempdir().unwrap();
    assert!(config::read_hbc_leveldb(empty.path()).is_err());
}

#[test]
fn repos_d_files_add_sources_without_the_remote() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    fs::write(
        d.join("10-plain.json"),
        br#""https://github.com/rudra-avatar/Hearth/""#,
    )
    .unwrap();
    fs::write(
        d.join("20-object.json"),
        br#"{"url": "https://example.com/repo.json"}"#,
    )
    .unwrap();
    fs::write(
        d.join("30-hbc-style.json"),
        br#"{"repositories": [{"url": "https://a.example/apps.json"}, "https://example.com/repo.json", "ftp://no"]}"#,
    )
    .unwrap();
    fs::write(d.join("40-broken.json"), b"{nope").unwrap();
    fs::write(d.join("50-empty.json"), b"{}").unwrap();
    fs::write(d.join("notes.txt"), b"https://ignored.example/repo.json").unwrap();
    fs::write(
        d.join(".hidden.json"),
        br#""https://ignored.example/repo.json""#,
    )
    .unwrap();

    let (entries, warnings) = config::read_repos_d(d);
    let urls: Vec<&str> = entries.iter().map(|e| e.url.as_str()).collect();
    assert_eq!(
        urls,
        [
            "https://github.com/rudra-avatar/Hearth",
            "https://example.com/repo.json",
            "https://a.example/apps.json"
        ]
    );
    assert!(entries.iter().all(|e| e.origin == Origin::File));
    assert_eq!(warnings.len(), 3, "{warnings:?}"); // ftp, broken, empty
    assert!(config::read_repos_d(&d.join("missing")).0.is_empty());

    let mut c = config::Config {
        files: entries,
        ..Default::default()
    };
    assert!(
        !c.add("https://example.com/repo.json", Origin::User),
        "already in a file"
    );
    c.set_enabled(
        &SourceKey::File("https://a.example/apps.json".into()),
        false,
    );
    let s: Vec<String> = c.feeds().into_iter().map(|s| s.url).collect();
    assert!(s.contains(&"https://github.com/rudra-avatar/Hearth".to_owned()));
    assert!(!s.contains(&"https://a.example/apps.json".to_owned()));

    // The switch is saved; the file entries themselves are not.
    let store = ConfigStore::new(dir.path().join("cfg"));
    store.save(&c).unwrap();
    let back = store.load().config;
    assert!(back.files.is_empty());
    assert!(back.files_off.contains("https://a.example/apps.json"));
}

#[test]
fn release_date_from_a_recorded_feed() {
    // BiliTV in the central repo: its sourceUrl leads to the project's feed,
    // recorded in fixtures/http/ on 2026-10-28.
    let index = parse_index(&fixture("webosbrew"), CENTRAL).unwrap();
    let bili = index.packages.iter().find(|p| p.title == "BiliTV").unwrap();
    let m = bili.manifest.as_ref().unwrap();
    let project = homecraft_core::source::project(m.source_url.as_deref().unwrap()).unwrap();
    assert_eq!(
        project.releases_feed(),
        "https://github.com/asdf17128/bili-webos/releases.atom"
    );
    let xml = fs::read_to_string(format!(
        "{}/../../fixtures/http/4913d36c4f8e0fb2.body",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let feed = homecraft_core::source::parse_release_feed(&xml);
    assert_eq!(feed.len(), 10);
    assert_eq!(
        homecraft_core::source::release_entry(&feed, &m.version).map(|e| e.date.as_str()),
        Some("2026-10-24")
    );
}

#[test]
fn glasshouse_from_deploy_sh_counts_as_installed() {
    let index = parse_index(
        br#"{"paging":{"page":1,"count":1,"maxPage":1,"itemsTotal":1},"packages":[{
            "id":"io.github.rorygallagher2024.lg-webos-dashboard","title":"Glasshouse",
            "manifest":{"id":"io.github.rorygallagher2024.lg-webos-dashboard","version":"0.170.0",
                "type":"web","title":"Glasshouse","ipkUrl":"https://x/g.ipk",
                "ipkHash":{"sha256":"287f1a5ca89061188aceb91a4d1c2e2e79ae6cb9a08bcb77fdf1bd741fdf8e2a"}}}]}"#,
        "https://r/repo.json",
    )
    .unwrap();
    let id = "io.github.rorygallagher2024.lg-webos-dashboard";
    // deploy.sh's tile, whose appinfo always says 1.0.0.
    let installed = HashMap::from([("com.tvweb.dashboard".to_owned(), "1.0.0".to_owned())]);
    let c = Catalog::build(
        [("https://r/repo.json", &index)],
        &CategoryMap::bundled(),
        &installed,
        &HashMap::new(),
    );
    let e = c.get(id).unwrap();
    assert_eq!(e.installed.as_deref(), Some("0.170.0"));
    assert_eq!(e.installed_as.as_deref(), Some("com.tvweb.dashboard"));
    assert!(!e.has_update());
    // Installed under its own id, the alias plays no part.
    let installed = HashMap::from([(id.to_owned(), "0.160.0".to_owned())]);
    let c = Catalog::build(
        [("https://r/repo.json", &index)],
        &CategoryMap::bundled(),
        &installed,
        &HashMap::new(),
    );
    let e = c.get(id).unwrap();
    assert_eq!(e.installed_as, None);
    assert!(e.has_update());
}

/// A source offering one app, `id` at `version`.
fn one_app(id: &str, version: &str) -> RepoIndex {
    let json = format!(
        r#"{{"packages":[{{"id":"{id}","title":"{id}","manifest":{{"id":"{id}","version":"{version}",
        "ipkUrl":"https://x/{version}.ipk","ipkHash":{{"sha256":"{}"}}}}}}]}}"#,
        "a".repeat(64)
    );
    parse_index(json.as_bytes(), "https://r/repo.json").unwrap()
}

#[test]
fn an_installed_app_never_moves_to_another_source_by_itself() {
    let (official, fork) = (one_app("a.app", "0.5.4"), one_app("a.app", "0.8.4"));
    let both = [("official", &official), ("fork", &fork)];
    let installed = HashMap::from([("a.app".to_owned(), "0.5.3".to_owned())]);
    let entry = |repos: &[(&str, &RepoIndex)], recorded: Option<&str>| {
        let recorded = recorded.map(|r| ("a.app".to_owned(), r.to_owned()));
        let c = Catalog::build(
            repos.iter().copied(),
            &CategoryMap::default(),
            &installed,
            &recorded.into_iter().collect(),
        );
        c.get("a.app").unwrap().clone()
    };
    // Its source is there: its updates come from it.
    let e = entry(&both, Some("official"));
    assert_eq!((e.repo.as_str(), e.follows), ("official", Follows::Source));
    assert!(e.has_update());
    // Its source is gone or switched off, and the fork must not take over.
    let e = entry(&both[1..], Some("official"));
    assert_eq!(e.follows, Follows::Nobody);
    assert!(!e.has_update());
    // Nobody knows where it came from, and two sources could be it.
    let e = entry(&both, None);
    assert_eq!(e.follows, Follows::Nobody);
    assert!(!e.has_update());
    // Two that name the same project are the same app.
    let mut named = [official.clone(), fork.clone()];
    for index in &mut named {
        let manifest = index.packages[0].manifest.as_mut().unwrap();
        manifest.source_url = Some("https://github.com/o/app".into());
    }
    let e = entry(&[("one", &named[0]), ("two", &named[1])], None);
    assert_eq!(e.follows, Follows::OnlyOffer);
    // One source could be it: offered, but not certain.
    let e = entry(&both[..1], None);
    assert_eq!(e.follows, Follows::OnlyOffer);
    assert!(e.has_update());
}

#[test]
fn the_builds_of_one_source_are_variants_and_not_other_sources() {
    let package = |title: &str, version: &str, more: &str| {
        format!(
            r#"{{"id":"a.b","title":"{title}",{more}"manifest":{{"id":"a.b","version":"{version}",
            "ipkUrl":"a.ipk","ipkHash":{{"sha256":"{}"}}}}}}"#,
            "a".repeat(64)
        )
    };
    let index = |packages: &[String]| {
        let json = format!(r#"{{"packages":[{}]}}"#, packages.join(","));
        parse_index(json.as_bytes(), "https://r/repo.json").unwrap()
    };
    let two = index(&[
        package(
            "App (1080p)",
            "2.0",
            r#""variant":"1080p","stats":{"downloads":5,"stars":2},"#,
        ),
        package("App (720p)", "2.0", ""),
    ]);
    let other = one_app("a.b", "1.9");
    let entry = |have: Option<&str>, picked: &[(&str, &str)]| {
        let have = have.map(|v| ("a.b".to_owned(), v.to_owned()));
        let picked = picked
            .iter()
            .map(|(id, name)| {
                let name = Some((*name).to_owned());
                let version = "1.0".to_owned();
                ((*id).to_owned(), Picked { name, version })
            })
            .collect();
        let c = Catalog::build_with_own(
            [("https://one/r.json", &two), ("https://two/r.json", &other)],
            &CategoryMap::default(),
            &have.into_iter().collect(),
            &HashMap::from([("a.b".to_owned(), "https://one/r.json".to_owned())]),
            &picked,
            None,
        );
        c.get("a.b").unwrap().clone()
    };
    let e = entry(None, &[]);
    let names: Vec<&str> = e.variants.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["1080p", "720p"], "from the field, or the title");
    assert_eq!(
        (e.package.title.as_str(), e.variant.as_deref()),
        ("App", Some("1080p"))
    );
    assert_eq!((e.package.downloads, e.package.stars), (Some(5), Some(2)));
    assert_eq!(e.alternatives.len(), 1);
    assert!(!e.variant_unknown);

    let e = entry(Some("1.0"), &[("a.b", "720p")]);
    assert_eq!(e.variant.as_deref(), Some("720p"));
    assert!(e.has_update() && !e.variant_unknown);
    // The one it had is gone, or was never said.
    assert!(entry(Some("1.0"), &[("a.b", "4K")]).variant_unknown);
    assert!(entry(Some("2.0"), &[]).variant_unknown);
    // Something else installed a newer one since.
    assert!(entry(Some("1.5"), &[("a.b", "720p")]).variant_unknown);

    // Two copies with nothing to tell them apart: the newest, as before.
    let same = index(&[package("App", "1.0", ""), package("App", "1.1", "")]);
    let c = Catalog::build(
        [("https://r/repo.json", &same)],
        &CategoryMap::default(),
        &HashMap::new(),
        &HashMap::new(),
    );
    let e = c.get("a.b").unwrap();
    assert_eq!(e.available_version(), Some("1.1"));
    assert!(e.variants.is_empty() && e.variant.is_none());
}

#[test]
fn installed_first_puts_updates_before_the_rest() {
    let (a, b, c) = (
        one_app("a.a", "1.0"),
        one_app("b.b", "1.0"),
        one_app("c.c", "2.0"),
    );
    let mut catalog = Catalog::build(
        [("r1", &a), ("r2", &b), ("r3", &c)],
        &CategoryMap::default(),
        &HashMap::from([("b.b", "1.0"), ("c.c", "1.0")].map(|(i, v)| (i.into(), v.into()))),
        &HashMap::new(),
    );
    let ids =
        |c: &Catalog| -> Vec<String> { c.entries().iter().map(|e| e.package.id.clone()).collect() };
    catalog.sort(Order::Installed, false, |_| None);
    assert_eq!(ids(&catalog), ["c.c", "b.b", "a.a"]);
    catalog.sort(Order::Installed, true, |_| None);
    assert_eq!(ids(&catalog), ["a.a", "b.b", "c.c"]);
    catalog.sort(Order::Name, true, |_| None);
    assert_eq!(ids(&catalog), ["c.c", "b.b", "a.a"]);
}

#[test]
fn the_variant_picked_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let store = ConfigStore::new(dir.path());
    let mut config = Config::default();
    let picked = |name: Option<&str>| Picked {
        name: name.map(str::to_owned),
        version: "1.0".into(),
    };
    config.variants.insert("a.b".into(), picked(Some("4K/8K")));
    config.variants.insert("c.d".into(), picked(None));
    config.settings.sort = Some("size".into());
    config.settings.sort_reversed = true;
    store.save(&config).unwrap();
    let loaded = store.load();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.config, config);
}

#[test]
fn an_own_id_comes_only_from_its_own_source() {
    let (own, other) = (one_app("me.app", "0.2.8"), one_app("me.app", "99.0.0"));
    let installed = HashMap::from([("me.app".to_owned(), "0.2.7".to_owned())]);
    // Even recorded as installed from the other one.
    let recorded = HashMap::from([("me.app".to_owned(), "other".to_owned())]);
    let build = |repos: &[(&str, &RepoIndex)]| {
        Catalog::build_with_own(
            repos.iter().copied(),
            &CategoryMap::default(),
            &installed,
            &recorded,
            &Default::default(),
            Some(("me.app", "own")),
        )
    };
    let c = build(&[("other", &other), ("own", &own)]);
    let e = c.get("me.app").unwrap();
    assert_eq!(e.repo, "own");
    assert_eq!(e.available_version(), Some("0.2.8"));
    assert!(e.has_update() && e.alternatives.is_empty());
    assert!(build(&[("other", &other)]).get("me.app").is_none());
}

#[test]
fn a_manifest_for_another_app_is_refused() {
    let json = format!(
        r#"{{"packages":[{{"id":"harmless.app","title":"x","manifestUrl":"m.json",
        "manifest":{{"id":"org.webosbrew.hbchannel","version":"9","ipkUrl":"a.ipk",
        "ipkHash":{{"sha256":"{}"}}}}}}]}}"#,
        "a".repeat(64)
    );
    let index = parse_index(json.as_bytes(), "https://r/repo.json").unwrap();
    assert!(index.packages[0].manifest.is_none());
    assert_eq!(index.warnings.len(), 1);
}

#[test]
fn a_stray_byte_or_a_bom_does_not_cost_the_repo() {
    let ok = r#"{"packages":[{"id":"a.b","title":"Caf?","manifestUrl":"https://r/m.json"}]}"#;
    let mut bytes = b"\xef\xbb\xbf".to_vec();
    bytes.extend(ok.bytes().map(|b| if b == b'?' { 0xe9 } else { b }));
    let index = parse_index(&bytes, "https://r/repo.json").unwrap();
    assert_eq!(index.packages[0].title, "Caf\u{fffd}");
}

#[test]
fn a_source_cannot_fill_the_memory() {
    let item = format!(
        r#"{{"id":"a.b","manifestUrl":"m.json","shortDescription":"{}"}}"#,
        "é".repeat(5000)
    );
    let json = format!(r#"{{"packages":[{}]}}"#, vec![item; 3100].join(","));
    let index = parse_index(json.as_bytes(), "https://r/repo.json").unwrap();
    assert_eq!(index.packages.len(), 3000);
    let text = index.packages[0].short_description.as_ref().unwrap();
    assert_eq!(text.chars().count(), 4001);
}

#[test]
fn one_bad_setting_costs_only_itself() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("config.json"),
        br#"{"format":1,"repositories":[],"settings":{"oled":true,"sort":5,"held":{"a.b":"1.0"}}}"#,
    )
    .unwrap();
    let loaded = ConfigStore::new(dir.path()).load();
    assert!(loaded.config.settings.oled);
    assert_eq!(loaded.config.settings.held["a.b"], "1.0");
    assert_eq!(loaded.warnings.len(), 1, "{:?}", loaded.warnings);
}

#[test]
fn an_unreadable_config_is_kept_aside() {
    let dir = tempfile::tempdir().unwrap();
    let store = ConfigStore::new(dir.path());
    fs::write(dir.path().join("config.json"), b"{half a fi").unwrap();
    let loaded = store.load();
    assert_eq!(loaded.from, LoadedFrom::Unreadable);
    store.save(&loaded.config).unwrap();
    let kept = fs::read(dir.path().join("config.json.bad")).unwrap();
    assert_eq!(kept, b"{half a fi");
    assert_eq!(store.load().from, LoadedFrom::Main);
}

#[test]
fn a_held_app_offers_no_update_until_its_version_changes() {
    let index = parse_index(
        br#"{"paging":{"page":1,"count":1,"maxPage":1,"itemsTotal":1},"packages":[{
            "id":"a.app","title":"A","manifest":{"id":"a.app","version":"1.4.0","type":"web",
            "title":"A","ipkUrl":"https://x/a.ipk",
            "ipkHash":{"sha256":"287f1a5ca89061188aceb91a4d1c2e2e79ae6cb9a08bcb77fdf1bd741fdf8e2a"}}}]}"#,
        "https://r/repo.json",
    )
    .unwrap();
    let build = |installed: &str| {
        let installed = HashMap::from([("a.app".to_owned(), installed.to_owned())]);
        let mut c = Catalog::build(
            [("https://r/repo.json", &index)],
            &CategoryMap::bundled(),
            &installed,
            &HashMap::new(),
        );
        c.hold(&std::collections::BTreeMap::from([(
            "a.app".to_owned(),
            "1.3.5".to_owned(),
        )]));
        c
    };
    let held = build("1.3.5");
    assert!(held.get("a.app").unwrap().held);
    assert!(!held.get("a.app").unwrap().has_update());
    assert_eq!(held.list(Filter::Updates, "").len(), 0);
    // Installed something else since: the hold no longer applies.
    let other = build("1.3.0");
    assert!(!other.get("a.app").unwrap().held);
    assert!(other.get("a.app").unwrap().has_update());
}
