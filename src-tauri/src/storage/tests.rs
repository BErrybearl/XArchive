use super::*;

#[cfg(windows)]
#[test]
fn friendly_windows_paths_preserve_drive_unc_and_ordinary_paths() {
    for (input, expected) in [
        (r"\\?\C:\archive\媒体", r"C:\archive\媒体"),
        (r"\\?\UNC\server\share\archive", r"\\server\share\archive"),
        (r"C:\archive", r"C:\archive"),
        (r"\\server\share", r"\\server\share"),
        (r"\\?\Volume{abc}\archive", r"\\?\Volume{abc}\archive"),
    ] {
        assert_eq!(friendly_path(Path::new(input)), Path::new(expected));
    }
}

#[cfg(windows)]
#[test]
fn cloud_and_dedup_tags_are_allowed_while_redirecting_tags_are_rejected() {
    for tag in [0x9000_001a, 0x9000_101a, 0x9000_f01a, 0x8000_0013] {
        assert!(!redirecting_tag(tag));
    }
    for tag in [0xa000_000c, 0xa000_0003, 0x8000_001b] {
        assert!(redirecting_tag(tag));
    }
}

#[cfg(windows)]
#[test]
fn junction_and_its_children_are_rejected_without_touching_target() {
    let dir = isolated_directory();
    let target = dir.path().join("target");
    let junction = dir.path().join("junction");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("kept"), b"keep").unwrap();
    crate::test_support::junction(&junction, &target).unwrap();
    assert_eq!(reparse_tag(&junction).unwrap(), 0xa000_0003);
    let refused = check_path(&junction).is_err() && check_path(&junction.join("kept")).is_err();
    fs::remove_dir(&junction).unwrap();
    assert!(refused);
    assert_eq!(fs::read(target.join("kept")).unwrap(), b"keep");
    assert!(check_path(&target).is_ok());
}

pub(super) fn sample<'a>(tweet_id: &'a str, author_id: &'a str) -> MediaSource<'a> {
    MediaSource {
        sequence: None,
        target: User {
            id: "19000000000000000001",
            screen_name: "target",
            display_name: None,
        },
        author: User {
            id: author_id,
            screen_name: "author",
            display_name: Some("示例作者"),
        },
        tweet_id,
        text: Some("合成测试，非真实推文"),
        published_at: Some("2026-10-11T00:00:00Z"),
        media_key: "photo-1",
        original_filename: "same-name.jpg",
        original_url: "https://example.invalid/same-name.jpg",
        media_type: "image",
        mime_type: "image/jpeg",
    }
}

pub(super) fn isolated_directory() -> tempfile::TempDir {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let tests = project.join(".runtime").join("storage-tests");
    fs::create_dir_all(&tests).unwrap();
    tempfile::tempdir_in(tests).unwrap()
}

pub(super) fn migration_fixture(root: &Path, version: i64) -> Connection {
    let c = Connection::open(root.join(DATABASE)).unwrap();
    c.execute_batch(include_str!("schema.sql")).unwrap();
    for (from, schema) in [
        (1, include_str!("archive-schema.sql")),
        (2, include_str!("runs-schema.sql")),
        (3, include_str!("workspace-schema.sql")),
        (4, include_str!("../export/schema.sql")),
    ] {
        if version > from {
            c.execute_batch(schema).unwrap();
        }
    }
    c.execute_batch(
        "PRAGMA journal_mode=WAL;
         INSERT INTO users VALUES('keep','kept','保留账号');
         INSERT INTO archives(target_user_id) VALUES('keep');
         INSERT INTO tweets VALUES('tweet','keep','保留文本','2026-10-14');
         INSERT INTO archive_tweets VALUES('keep','tweet');
         INSERT INTO media_entities(entity_id,target_user_id,sha256,byte_length,relative_path,mime_type)
         VALUES(7,'keep','aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',4,'media/kept.bin','image/jpeg');
         INSERT INTO media_sources VALUES(9,'keep','tweet','photo',7,'kept.jpg','https://example.invalid/kept','image');",
    ).unwrap();
    if version >= 4 {
        c.execute_batch(
            "INSERT INTO account_profiles VALUES('kept','keep','{}');
            INSERT INTO workspace_state VALUES(1,'kept','{}');",
        )
        .unwrap();
    }
    if version >= 6 {
        c.execute_batch(include_str!("layout-schema.sql")).unwrap();
        c.execute("UPDATE media_sources SET sequence=42 WHERE source_id=9", [])
            .unwrap();
    }
    if version >= 7 {
        c.execute_batch(include_str!("v7-schema.sql")).unwrap();
    }
    c
}

#[test]
fn migration_chain_v1_through_v6_to_v7_preserves_data_and_backs_up_once() {
    for version in 1..=6 {
        let d = isolated_directory();
        let c = migration_fixture(d.path(), version);
        // Read-only paths leave the old index untouched.
        let read = Store::open_readonly(d.path()).unwrap();
        assert_eq!(
            read.connection
                .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            version
        );
        drop(read);
        let s = Store::open(d.path()).unwrap();
        assert_eq!(
            s.connection
                .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            7
        );
        let indexes = [
            (
                "sources_by_target_type",
                "target_user_id,media_type,entity_id",
            ),
            ("sources_by_target_entity", "target_user_id,entity_id"),
            ("retries_by_target_status", "target_user_id,status,tweet_id"),
            ("run_history_by_time", "finished_at"),
            ("run_history_by_target", "target_user_id,finished_at"),
        ];
        for (index, columns) in indexes {
            let actual: String = s.connection.query_row(
                "SELECT group_concat(name, ',') FROM (SELECT name FROM pragma_index_info(?1) ORDER BY seqno)",
                [index],
                |r| r.get(0),
            ).unwrap();
            assert_eq!(actual, columns, "{index}");
        }
        if version == 6 {
            let previous_sequence: i64 = s
                .connection
                .query_row(
                    "SELECT sequence FROM media_sources WHERE source_id=9",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(previous_sequence, 42);
        }
        // The migration script itself tolerates a second execution.
        s.connection
            .execute_batch(include_str!("v7-schema.sql"))
            .unwrap();
        assert_eq!(s.connection.query_row("SELECT t.text FROM tweets t JOIN media_sources m USING(tweet_id) WHERE m.source_id=9 AND m.entity_id=7", [], |r| r.get::<_, String>(0)).unwrap(), "保留文本");
        assert_eq!(
            s.connection
                .query_row(
                    "SELECT relative_path FROM media_entities WHERE entity_id=7",
                    [],
                    |r| r.get::<_, String>(0)
                )
                .unwrap(),
            "media/kept.bin"
        );
        s.connection
            .prepare("SELECT full_settings_json FROM archive_runs")
            .unwrap();
        s.connection
            .prepare(
                "SELECT * FROM account_profiles,workspace_state,export_directories,export_files",
            )
            .unwrap();
        assert_eq!(
            count(
                &s.connection,
                "SELECT count(*) FROM pragma_foreign_key_check"
            )
            .unwrap(),
            0
        );
        if version >= 4 {
            assert_eq!(
                s.connection
                    .query_row("SELECT selected_account FROM workspace_state", [], |r| {
                        r.get::<_, String>(0)
                    })
                    .unwrap(),
                "kept"
            );
        }
        let backups: Vec<_> = fs::read_dir(d.path().join("temporary"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(backups.len(), 1);
        let b = Connection::open_with_flags(&backups[0], OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        assert_eq!(
            b.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            version
        );
        assert_eq!(
            count(&b, "SELECT count(*) FROM media_sources WHERE source_id=9").unwrap(),
            1
        );
        drop(b);
        drop(s);
        drop(Store::open(d.path()).unwrap());
        assert_eq!(
            fs::read_dir(d.path().join("temporary"))
                .unwrap()
                .filter(|e| e
                    .as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|ext| ext == "sqlite3"))
                .count(),
            1
        );
        drop(c);
    }
}

#[test]
fn migration_chain_failure_rolls_back_every_step_and_keeps_original_wal_backup() {
    for version in 1..=6 {
        // Fail at intermediate steps and at v7 after two indexes were created.
        for collision in [
            "account_profiles",
            "export_files",
            "storage_layout",
            "retries_by_target_status",
        ] {
            if version >= 4 && collision == "account_profiles"
                || version >= 5 && collision == "export_files"
                || version >= 6 && collision == "storage_layout"
            {
                continue;
            }
            let d = isolated_directory();
            let c = migration_fixture(d.path(), version);
            c.execute_batch(&format!("CREATE TABLE {collision}(existing TEXT);"))
                .unwrap();
            let before: Vec<(String, String)> = c
                .prepare("SELECT name,sql FROM sqlite_schema WHERE sql IS NOT NULL ORDER BY name")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<std::result::Result<_, _>>()
                .unwrap();
            assert!(Store::open(d.path()).is_err());
            assert_eq!(
                c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                    .unwrap(),
                version
            );
            let after: Vec<(String, String)> = c
                .prepare("SELECT name,sql FROM sqlite_schema WHERE sql IS NOT NULL ORDER BY name")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<std::result::Result<_, _>>()
                .unwrap();
            assert_eq!(after, before);
            assert_eq!(
                count(&c, "SELECT count(*) FROM media_sources WHERE source_id=9").unwrap(),
                1
            );
            let backups: Vec<_> = fs::read_dir(d.path().join("temporary"))
                .unwrap()
                .map(|e| e.unwrap().path())
                .collect();
            assert_eq!(backups.len(), 1);
            let b =
                Connection::open_with_flags(&backups[0], OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
            assert_eq!(
                b.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                    .unwrap(),
                version
            );
            assert_eq!(
                b.query_row("SELECT text FROM tweets WHERE tweet_id='tweet'", [], |r| {
                    r.get::<_, String>(0)
                })
                .unwrap(),
                "保留文本"
            );
        }
    }
}

#[test]
fn new_and_existing_empty_databases_get_complete_v7_without_backup() {
    for existing in [false, true] {
        let d = isolated_directory();
        if existing {
            drop(Connection::open(d.path().join(DATABASE)).unwrap());
        }
        let s = Store::open(d.path()).unwrap();
        assert_eq!(
            s.connection
                .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            7
        );
        s.connection
            .prepare(
                "SELECT * FROM account_profiles,workspace_state,export_directories,export_files,run_history,ui_preferences",
            )
            .unwrap();
        assert_eq!(fs::read_dir(d.path().join("temporary")).unwrap().count(), 0);
    }
}

#[test]
fn unknown_or_future_database_versions_are_rejected_before_any_write() {
    for (application_id, version) in [
        (APPLICATION_ID, 0),
        (APPLICATION_ID, 8),
        (APPLICATION_ID, 99),
        (42, 3),
    ] {
        let d = isolated_directory();
        let c = Connection::open(d.path().join(DATABASE)).unwrap();
        c.execute_batch(include_str!("schema.sql")).unwrap();
        c.pragma_update(None, "application_id", application_id)
            .unwrap();
        c.pragma_update(None, "user_version", version).unwrap();
        drop(c);
        let before = fs::read(d.path().join(DATABASE)).unwrap();
        assert!(Store::open(d.path()).is_err());
        assert!(Store::open_readonly(d.path()).is_err());
        assert_eq!(before, fs::read(d.path().join(DATABASE)).unwrap());
        assert!(!d.path().join("temporary").exists());
        assert!(!d.path().join("media").exists());
    }
}

#[test]
fn exact_bytes_keep_every_source_and_restart_idempotently() {
    let directory = isolated_directory();
    let root = directory.path().join("data");
    assert!(!status(&root).unwrap().initialized);
    assert!(
        !root.exists(),
        "read-only status must not create a directory"
    );
    let mut store = Store::open(&root).unwrap();
    let bytes = vec![0x51; BUFFER_SIZE * 2 + 7];
    let first = store
        .save_media(&sample("20000000000000000001", "author-a"), &bytes[..])
        .unwrap();
    let second = store
        .save_media(&sample("20000000000000000002", "author-b"), &bytes[..])
        .unwrap();
    assert!(!first.reused);
    assert!(second.reused);
    assert_eq!(first.entity_id, second.entity_id);
    drop(store);
    let mut store = Store::open(&root).unwrap();
    let again = store
        .save_media(&sample("20000000000000000002", "author-b"), &bytes[..])
        .unwrap();
    assert!(again.source_already_present);
    let info = status(&root).unwrap();
    assert_eq!((info.tweets, info.media, info.sources), (2, 1, 2));
    let authors = count(
        &store.connection,
        "SELECT count(DISTINCT author_user_id) FROM tweets",
    )
    .unwrap();
    assert_eq!(authors, 2);
    assert_eq!(
        store.inspect().unwrap(),
        IntegrityReport {
            missing_files: vec![],
            changed_files: vec![],
            untracked_files: vec![],
            temporary_files: 0,
        }
    );
    assert_eq!(fs::read_dir(root.join("media")).unwrap().count(), 1);
}

#[test]
fn same_name_and_hash_candidate_do_not_merge_different_bytes_or_accounts() {
    let directory = isolated_directory();
    let mut store = Store::open(directory.path()).unwrap();
    let first = store
        .save_media(&sample("tweet-a", "author-a"), &b"first"[..])
        .unwrap();
    // Simulate a hash collision in the candidate index. A hash alone must not deduplicate.
    let digest = hex_digest(&Sha256::digest(b"other"));
    store
        .connection
        .execute("UPDATE media_entities SET sha256=?1", [digest])
        .unwrap();
    let second = store
        .save_media(&sample("tweet-b", "author-b"), &b"other"[..])
        .unwrap();
    assert!(!second.reused);
    assert_ne!(first.entity_id, second.entity_id);
    let mut another_account = sample("tweet-c", "author-c");
    another_account.target.id = "another-account";
    let third = store.save_media(&another_account, &b"other"[..]).unwrap();
    assert!(!third.reused);
    assert_ne!(second.entity_id, third.entity_id);
    let info = status(directory.path()).unwrap();
    assert_eq!((info.media, info.sources), (3, 3));
    assert_eq!(store.inspect().unwrap().untracked_files.len(), 0);
}

#[test]
fn interrupted_input_and_failed_commit_never_leave_missing_indexed_files() {
    struct BrokenInput(bool);
    impl Read for BrokenInput {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            if self.0 {
                return Err(io::Error::other("synthetic interruption"));
            }
            self.0 = true;
            buffer[..4].copy_from_slice(b"part");
            Ok(4)
        }
    }
    let directory = isolated_directory();
    let mut store = Store::open(directory.path()).unwrap();
    assert!(
        store
            .save_media(&sample("broken", "author"), BrokenInput(false))
            .is_err()
    );
    assert_eq!(store.inspect().unwrap().temporary_files, 0);
    assert_eq!(status(directory.path()).unwrap().sources, 0);
    store
        .connection
        .execute_batch(
            "CREATE TRIGGER synthetic_failure BEFORE INSERT ON media_sources
         BEGIN SELECT RAISE(ABORT, 'synthetic commit failure'); END;",
        )
        .unwrap();
    assert!(
        store
            .save_media(&sample("failed", "author"), &b"kept for inspection"[..])
            .is_err()
    );
    let report = store.inspect().unwrap();
    assert!(report.missing_files.is_empty());
    assert_eq!(report.untracked_files.len(), 1);
    assert_eq!(status(directory.path()).unwrap().media, 0);
    assert_eq!(status(directory.path()).unwrap().tweets, 0);
    // A later successful write does not silently remove the earlier untracked file.
    store
        .connection
        .execute_batch("DROP TRIGGER synthetic_failure")
        .unwrap();
    store
        .save_media(&sample("next", "author"), &b"successful"[..])
        .unwrap();
    assert_eq!(store.inspect().unwrap().untracked_files.len(), 1);
}

#[test]
fn unknown_database_and_escaped_paths_are_rejected_without_mutation() {
    let directory = isolated_directory();
    let database = directory.path().join(DATABASE);
    let old = Connection::open(&database).unwrap();
    old.execute_batch(
        "CREATE TABLE legacy_data(value TEXT); INSERT INTO legacy_data VALUES ('keep');",
    )
    .unwrap();
    drop(old);
    let original = fs::read(&database).unwrap();
    assert!(Store::open(directory.path()).is_err());
    assert!(status(directory.path()).is_err());
    assert_eq!(original, fs::read(&database).unwrap());
    assert!(!directory.path().join("media").exists());
    for relative in [
        "../outside",
        "media/../../outside",
        "C:\\outside",
        "media\\outside",
        "media/a:stream",
    ] {
        assert!(media_path(directory.path(), relative).is_err());
    }
    assert!(validate_location(Path::new("relative-directory")).is_err());
    if cfg!(debug_assertions) {
        assert!(validate_location(Path::new(env!("CARGO_MANIFEST_DIR"))).is_err());
        assert!(validate_location(directory.path()).is_ok());
    }
}

#[test]
fn intact_changed_source_is_preserved_and_missing_candidate_is_repaired() {
    let directory = isolated_directory();
    let mut store = Store::open(directory.path()).unwrap();
    let source = sample("tweet", "author");
    store.save_media(&source, &b"original"[..]).unwrap();
    assert!(store.save_media(&source, &b"changed!"[..]).is_err());
    assert_eq!(status(directory.path()).unwrap().sources, 1);
    let path: String = store
        .connection
        .query_row("SELECT relative_path FROM media_entities", [], |row| {
            row.get(0)
        })
        .unwrap();
    let media = media_path(directory.path(), &path).unwrap();
    assert_eq!(fs::read(&media).unwrap(), b"original");
    fs::write(&media, b"changed!").unwrap();
    assert_eq!(store.inspect().unwrap().changed_files, vec![path.clone()]);
    fs::remove_file(media).unwrap();
    assert_eq!(store.inspect().unwrap().missing_files, vec![path]);
    let repaired = store
        .save_media(&sample("another-tweet", "author"), &b"original"[..])
        .unwrap();
    assert!(!repaired.reused);
    assert_eq!(status(directory.path()).unwrap().sources, 2);
    assert_eq!(status(directory.path()).unwrap().media, 1);
    assert!(store.inspect().unwrap().missing_files.is_empty());
    assert!(store.inspect().unwrap().changed_files.is_empty());
    assert_eq!(
        store
            .connection()
            .query_row(
                "SELECT count(*) FROM media_sources WHERE entity_id=?1",
                [repaired.entity_id],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        2
    );
}

#[test]
fn shared_missing_entity_is_repaired_by_non_owner_without_losing_any_source() {
    for changed_length in [false, true] {
        let dir = isolated_directory();
        let mut store = Store::open(dir.path()).unwrap();
        let first = sample("tweet", "author");
        let original = store.save_media(&first, &b"original"[..]).unwrap();
        store.connection().execute_batch("INSERT INTO users VALUES('other','other',NULL);
            INSERT INTO archives(target_user_id) VALUES('other');
            INSERT INTO archive_tweets SELECT 'other',tweet_id FROM archive_tweets;
            INSERT INTO media_sources(target_user_id,tweet_id,media_key,entity_id,original_filename,original_url,media_type)
            SELECT 'other',tweet_id,media_key,entity_id,original_filename,original_url,media_type FROM media_sources;").unwrap();
        let relative: String = store
            .connection()
            .query_row("SELECT relative_path FROM media_entities", [], |r| r.get(0))
            .unwrap();
        let path = media_path(store.root(), &relative).unwrap();
        if changed_length {
            fs::write(&path, b"bad").unwrap();
        } else {
            fs::remove_file(&path).unwrap();
        }
        let mut other = sample("tweet", "author");
        other.target = User {
            id: "other",
            screen_name: "other",
            display_name: None,
        };
        let repaired = store.save_media(&other, &b"original"[..]).unwrap();
        assert_eq!(repaired.entity_id, original.entity_id);
        assert_eq!(
            store
                .connection()
                .query_row(
                    "SELECT count(*) FROM media_sources WHERE entity_id=?1",
                    [original.entity_id],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
            2
        );
        let report = store.inspect().unwrap();
        assert!(report.missing_files.is_empty());
        assert!(report.changed_files.is_empty());
        assert_eq!(status(dir.path()).unwrap().media, 1);
    }
}

#[test]
fn saved_location_keeps_media_after_the_portable_directory_moves() {
    let directory = isolated_directory();
    let original = directory.path().join("original");
    let data = original.join("data");
    let mut store = Store::open(&data).unwrap();
    store
        .save_media(&sample("portable-tweet", "author"), &b"portable sample"[..])
        .unwrap();
    drop(store);
    let locator = original.join("location.json");
    persist_location(&locator, &data).unwrap();
    let setting: DataLocation = serde_json::from_reader(File::open(&locator).unwrap()).unwrap();
    assert_eq!(setting.path, Path::new("data"));
    assert_eq!(read_location(&locator, PathBuf::new()).unwrap(), data);

    let moved = directory.path().join("moved");
    assert!(original.starts_with(directory.path()) && moved.starts_with(directory.path()));
    fs::rename(&original, &moved).unwrap();
    let restored = read_location(&moved.join("location.json"), PathBuf::new()).unwrap();
    assert_eq!(restored, moved.join("data"));
    let info = status(&restored).unwrap();
    assert_eq!((info.tweets, info.media, info.sources), (1, 1, 1));
    let store = Store::open(&restored).unwrap();
    let report = store.inspect().unwrap();
    assert!(report.missing_files.is_empty() && report.changed_files.is_empty());
    drop(store);

    fs::write(moved.join("location.json"), br#"{"path":"../outside"}"#).unwrap();
    assert!(read_location(&moved.join("location.json"), PathBuf::new()).is_err());
}

#[test]
fn archived_accounts_batch_counts_match_across_schema_versions() {
    for version in 1..=7 {
        let dir = isolated_directory();
        let c = migration_fixture(dir.path(), version);
        c.execute_batch(
            "INSERT INTO users VALUES('a','Alpha',NULL),('b','beta',NULL),('author','metadata',NULL);
             INSERT INTO archives(target_user_id) VALUES('a');
             INSERT INTO tweets VALUES('second','author','正文',NULL);
             INSERT INTO archive_tweets VALUES('keep','second'),('a','tweet');
             INSERT INTO media_entities(entity_id,target_user_id,sha256,byte_length,relative_path,mime_type)
             SELECT 8,'keep',sha256,4,'media/eight.bin',mime_type FROM media_entities WHERE entity_id=7;
             INSERT INTO media_entities(entity_id,target_user_id,sha256,byte_length,relative_path,mime_type)
             SELECT 10,'keep',sha256,12,'media/unreferenced.bin',mime_type FROM media_entities WHERE entity_id=7;
             INSERT INTO media_sources(target_user_id,tweet_id,media_key,entity_id,original_filename,original_url,media_type)
             VALUES('keep','second','reuse',7,'reuse.jpg','','image'),
                   ('keep','second','new',8,'new.jpg','','image');",
        ).unwrap();
        if version >= 2 {
            c.execute_batch(
                "INSERT INTO archive_retries VALUES
                    ('keep','tweet','pending','image','{}',1,'等待','pending'),
                    ('keep','second','failed','video','{}',3,'失败','failed'),
                    ('a','tweet','other','gif','{}',0,'等待','pending');
                 INSERT INTO archive_checkpoints(target_user_id,mode,completed_at) VALUES
                    ('keep','full:UserMedia:old',10),('keep','full:UserMedia:all',20),
                    ('keep','full:UserTweets:all',20),('b','full:UserMedia:all',30),
                    ('b','full:UserTweets:all',31);",
            )
            .unwrap();
        }
        if version >= 3 {
            c.execute(
                "INSERT INTO archive_runs(target_user_id,last_full_at,last_incremental_at,full_scope,summary)
                 VALUES('keep',15,50,NULL,'保留摘要'),('a',12,40,'custom','显式范围')",
                [],
            ).unwrap();
        }
        if version >= 4 {
            c.execute_batch(
                "INSERT INTO media_sources(target_user_id,tweet_id,media_key,entity_id,original_filename,original_url,media_type)
                 VALUES('a','tweet','shared',7,'shared.jpg','','image');
                 UPDATE account_profiles SET screen_name='previous' WHERE target_user_id='keep';
                 INSERT INTO account_profiles VALUES('alpha',NULL,'{}'),('gamma',NULL,'{}');",
            ).unwrap();
            // Valid saved options are loaded as well as the aggregate stats.
            c.execute(
                "UPDATE archive_runs SET full_settings_json=?1 WHERE target_user_id='keep'",
                [serde_json::to_string(&crate::archive::Settings {
                    target: "kept".into(),
                    ..Default::default()
                })
                .unwrap()],
            )
            .unwrap();
        }

        let accounts = list_archived_accounts(dir.path()).unwrap();
        let names: Vec<_> = accounts.iter().map(|a| a.screen_name.as_str()).collect();
        assert_eq!(
            names,
            match version {
                1 => vec!["Alpha", "kept"],
                2 | 3 => vec!["Alpha", "beta", "kept"],
                _ => vec!["Alpha", "beta", "gamma", "kept"],
            }
        );
        let alpha = &accounts[0];
        assert_eq!(alpha.display_name, "Alpha");
        assert_eq!(
            (alpha.media, alpha.tweets, alpha.bytes),
            if version >= 4 { (1, 1, 4) } else { (0, 1, 0) }
        );
        assert_eq!((alpha.pending, alpha.failed), (i64::from(version >= 2), 0));
        assert_eq!(
            alpha.full_scope.as_deref(),
            (version >= 3).then_some("custom")
        );
        let kept = accounts.last().unwrap();
        assert_eq!((kept.media, kept.tweets, kept.bytes), (2, 2, 8));
        assert_eq!(
            (kept.pending, kept.failed),
            (i64::from(version >= 2), i64::from(version >= 2))
        );
        assert_eq!(
            kept.full_scope.as_deref(),
            (version >= 2).then_some("all:timeline1")
        );
        assert_eq!(
            kept.last_full_at,
            match version {
                1 => None,
                2 => Some(20),
                _ => Some(15),
            }
        );
        assert_eq!(kept.last_incremental_at, (version >= 3).then_some(50));
        assert_eq!(
            kept.summary,
            match version {
                1 => "",
                2 => "上次全量已完成",
                _ => "保留摘要",
            }
        );
        assert_eq!(
            kept.full_settings.as_ref().map(|s| s.target.as_str()),
            (version >= 4).then_some("kept")
        );
        if version >= 2 {
            let beta = &accounts[1];
            assert_eq!(beta.full_scope.as_deref(), Some("all:timeline0"));
            assert_eq!(beta.last_full_at, Some(30));
            assert_eq!((beta.media, beta.tweets, beta.bytes), (0, 0, 0));
        }
        if version >= 4 {
            let gamma = &accounts[2];
            assert!(gamma.user_id.is_empty() && gamma.display_name.is_empty());
            assert_eq!((gamma.media, gamma.tweets, gamma.bytes), (0, 0, 0));
        }
        assert_eq!(
            c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            version
        );
    }
}

#[test]
fn text_tweet_counts_only_consider_sources_and_retries_in_the_selected_account() {
    let dir = isolated_directory();
    let c = migration_fixture(dir.path(), 6);
    c.execute_batch(
        "INSERT INTO users VALUES('other','other',NULL);
         INSERT INTO archives(target_user_id) VALUES('other');
         INSERT INTO tweets VALUES('retry_shared','keep','正文',NULL),('retry_own','keep','正文',NULL),
                                  ('media_own','keep','正文',NULL),('text','keep','正文',NULL);
         INSERT INTO archive_tweets VALUES('keep','retry_shared'),('other','tweet'),
             ('other','retry_shared'),('other','retry_own'),('other','media_own'),('other','text');
         INSERT INTO archive_retries VALUES
             ('keep','retry_shared','one','image','{}',3,'失败','failed'),
             ('other','retry_own','two','image','{}',0,'等待','pending');
         INSERT INTO media_sources(target_user_id,tweet_id,media_key,entity_id,original_filename,original_url,media_type)
             VALUES('other','media_own','own',7,'own.jpg','','image');",
    ).unwrap();
    drop(c);
    let store = Store::open(dir.path()).unwrap();
    for (account, text_count) in [("kept", 0), ("other", 3)] {
        let rows = store.account_data(account).unwrap();
        let text = rows
            .iter()
            .find(|row| row.scope == DeleteScope::TextTweets)
            .unwrap();
        assert_eq!((text.sources, text.files, text.bytes), (text_count, 0, 0));
    }
}

#[test]
fn query_failures_pages_and_filters_only_the_requested_account() {
    let dir = isolated_directory();
    let c = migration_fixture(dir.path(), 2);
    c.execute_batch(
        "INSERT INTO users VALUES('other','other',NULL);
         INSERT INTO archives(target_user_id) VALUES('other');
         INSERT INTO tweets VALUES('zz','keep','正文',NULL);
         INSERT INTO archive_tweets VALUES('keep','zz'),('other','tweet');
         INSERT INTO archive_retries VALUES
             ('keep','tweet','a','image','{}',0,'等待','pending'),
             ('keep','tweet','b','video','{}',3,'失败','failed'),
             ('keep','zz','a','gif','{}',1,'重试','pending'),
             ('other','tweet','a','gif','{}',0,'其他账号','pending');",
    )
    .unwrap();
    drop(c);
    drop(Store::open(dir.path()).unwrap());
    let store = Store::open_readonly(dir.path()).unwrap();
    let first = store.query_failures("@KEPT", Some("all"), 0, 0).unwrap();
    assert_eq!(
        (first.total, first.page, first.page_size, first.items.len()),
        (3, 1, 1, 1)
    );
    assert_eq!(first.items[0].kind, "image");
    assert!(!first.items[0].terminal);
    let second = store.query_failures("keep", None, 2, 1).unwrap();
    assert_eq!(second.items[0].kind, "video");
    assert_eq!(second.items[0].attempts, 3);
    assert!(second.items[0].terminal);
    let pending = store
        .query_failures("kept", Some("pending"), 1, 250)
        .unwrap();
    assert_eq!(
        (pending.total, pending.page_size, pending.items.len()),
        (2, 200, 2)
    );
    assert_eq!(pending.items[1].tweet_id, "zz");
    let failed = store.query_failures("kept", Some("failed"), 1, 1).unwrap();
    assert_eq!(failed.total, 1);
    assert_eq!(failed.items[0].reason, "失败");
    let beyond = store.query_failures("kept", None, u32::MAX, 200).unwrap();
    assert_eq!(beyond.total, 3);
    assert!(beyond.items.is_empty());
    assert_eq!(store.query_failures("other", None, 1, 10).unwrap().total, 1);
    assert_eq!(
        store.query_failures("unknown", None, 1, 10).unwrap().total,
        0
    );
    assert!(
        store
            .query_failures("kept", Some("unknown"), 1, 10)
            .is_err()
    );
}

#[test]
fn run_history_records_every_field_and_paginates_by_account_and_kind() {
    let dir = isolated_directory();
    let store = Store::open(dir.path()).unwrap();
    store
        .connection
        .execute_batch("INSERT INTO users VALUES('a','Alpha',NULL),('b','beta',NULL);")
        .unwrap();
    let mut run = NewRunHistory {
        target_user_id: Some("a".into()),
        screen_name: "Alpha".into(),
        kind: "archive".into(),
        mode: "full".into(),
        started_at: 10,
        finished_at: 20,
        outcome: "complete".into(),
        pages: 1,
        added: 2,
        reused: 3,
        skipped: 4,
        pending: 5,
        failed: 6,
        bytes: 7,
        summary: "任务完成".into(),
    };
    let first = store.record_run_history(&run).unwrap();
    let row = &store
        .query_run_history(Some("@alpha"), Some("archive"), 1, 1)
        .unwrap()
        .items[0];
    assert_eq!(
        serde_json::to_value(row).unwrap(),
        serde_json::json!({
            "run_id": first, "target_user_id": "a", "screen_name": "Alpha", "kind": "archive",
            "mode":"full", "started_at":10, "finished_at":20, "outcome":"complete", "pages":1,
            "added":2, "reused":3, "skipped":4, "pending":5, "failed":6, "bytes":7, "summary":"任务完成"
        })
    );
    run.target_user_id = Some("b".into());
    run.screen_name = "beta".into();
    let second = store.record_run_history(&run).unwrap();
    run.kind = "export".into();
    run.finished_at = 30;
    let third = store.record_run_history(&run).unwrap();
    assert!(first < second && second < third);
    let latest = store.query_run_history(None, None, 0, 2).unwrap();
    assert_eq!((latest.total, latest.page, latest.page_size), (3, 1, 2));
    assert_eq!(
        latest.items.iter().map(|r| r.run_id).collect::<Vec<_>>(),
        [third, second]
    );
    let older = store.query_run_history(None, None, 2, 2).unwrap();
    assert_eq!(older.items[0].run_id, first);
    let filtered = store
        .query_run_history(Some("BETA"), Some("archive"), 1, 20)
        .unwrap();
    assert_eq!(filtered.total, 1);
    assert_eq!(filtered.items[0].run_id, second);
    assert_eq!(
        store
            .query_run_history(None, Some("archive"), 1, 20)
            .unwrap()
            .total,
        2
    );

    store
        .connection
        .execute_batch("UPDATE users SET screen_name='renamed' WHERE user_id='a';")
        .unwrap();
    let renamed = store
        .query_run_history(Some("renamed"), None, 1, 20)
        .unwrap();
    assert_eq!(renamed.items[0].screen_name, "Alpha");
    store
        .connection
        .execute_batch("DELETE FROM users WHERE user_id='a';")
        .unwrap();
    let deleted = store.query_run_history(Some("alpha"), None, 1, 20).unwrap();
    assert_eq!(deleted.items[0].target_user_id, None);
    assert_eq!(deleted.items[0].run_id, first);
}

#[test]
fn query_media_combines_filters_and_orders_each_source_stably() {
    let dir = isolated_directory();
    let mut store = Store::open(dir.path()).unwrap();
    let mut source = sample("101", "author");
    source.published_at = Some("Wed Nov 05 12:30:00 +0000 2025");
    source.text = Some("包含关键词");
    source.original_filename = "100%_photo.jpg";
    let first = store.save_media(&source, &b"photo"[..]).unwrap();
    source.media_key = "photo-2";
    source.original_filename = "second.jpg";
    assert_eq!(
        store.save_media(&source, &b"photo"[..]).unwrap().entity_id,
        first.entity_id
    );
    let mut old = sample("100", "author");
    old.published_at = Some("Fri Oct 31 10:00:00 +0000 2025");
    store.save_media(&old, &b"old"[..]).unwrap();
    let mut video = sample("102", "other-author");
    video.target = User {
        id: "other",
        screen_name: "Other",
        display_name: None,
    };
    video.author.display_name = None;
    video.text = None;
    video.published_at = Some("2025-11-05T12:30:00Z");
    video.media_type = "video";
    video.mime_type = "video/mp4";
    video.original_filename = "clip.mp4";
    store.save_media(&video, &b"video"[..]).unwrap();
    let mut gif = sample("103", "author");
    gif.published_at = None;
    gif.media_type = "gif";
    store.save_media(&gif, &b"gif"[..]).unwrap();

    let mut filter = MediaQuery {
        page_size: 2,
        ..Default::default()
    };
    let newest = store.query_media_items(&filter).unwrap();
    assert_eq!((newest.total, newest.page, newest.page_size), (5, 1, 2));
    let video = &newest.items[0];
    assert_eq!(
        (video.tweet_id.as_str(), video.target_screen_name.as_str()),
        ("102", "Other")
    );
    assert_eq!(
        (
            video.author_screen_name.as_str(),
            video.author_display_name.as_str()
        ),
        ("author", "author")
    );
    assert_eq!(
        (
            video.media_type.as_str(),
            video.mime_type.as_str(),
            video.byte_length
        ),
        ("video", "video/mp4", 5)
    );
    assert!(video.tweet_text.is_empty());
    assert_eq!(newest.items[1].original_filename, "second.jpg");
    filter.page = 2;
    let next = store.query_media_items(&filter).unwrap();
    assert_eq!(next.items[0].original_filename, "100%_photo.jpg");
    assert_eq!(next.items[1].tweet_id, "100");
    filter.page = 1;
    filter.sort = Some("oldest".into());
    let oldest = store.query_media_items(&filter).unwrap();
    assert_eq!(oldest.items[0].tweet_id, "103");
    assert_eq!(oldest.items[1].tweet_id, "100");

    filter.account = Some("@TARGET".into());
    filter.media_type = Some("image".into());
    filter.date_start = Some("2025-11-05".into());
    filter.date_end = Some("2025-11-05".into());
    filter.page_size = 300;
    for query in ["关键词", "101", "photo.jpg"] {
        filter.query = Some(query.into());
        let found = store.query_media_items(&filter).unwrap();
        assert_eq!(
            (found.total, found.page_size),
            (if query == "photo.jpg" { 1 } else { 2 }, 200)
        );
        let media = &found.items[0];
        assert_eq!(media.entity_id, first.entity_id);
        assert_eq!(media.author_display_name, "示例作者");
        assert_eq!(
            media.published_at.as_deref(),
            Some("Wed Nov 05 12:30:00 +0000 2025")
        );
        assert!(media.relative_path.starts_with("media/"));
    }
    filter.query = Some("%_".into());
    assert_eq!(store.query_media_items(&filter).unwrap().total, 1);
    filter.date_end = Some("2025-11-05T12:29:59Z".into());
    assert_eq!(store.query_media_items(&filter).unwrap().total, 0);
}

#[test]
fn media_file_lookup_returns_only_indexed_files_inside_media() {
    let dir = isolated_directory();
    let mut store = Store::open(dir.path()).unwrap();
    let entity = store
        .save_media(&sample("101", "author"), &b"test bytes"[..])
        .unwrap()
        .entity_id;
    let (path, mime, length) = store.media_file_for_entity(entity).unwrap().unwrap();
    assert!(path.is_absolute() && path.starts_with(store.root().join("media")));
    assert_eq!(mime, "image/jpeg");
    assert_eq!(length, 10);
    assert_eq!(fs::read(&path).unwrap(), b"test bytes");
    fs::write(&path, b"short").unwrap();
    let (_, _, actual_length) = store.media_file_for_entity(entity).unwrap().unwrap();
    assert_eq!(actual_length, 5);
    assert!(store.media_file_for_entity(i64::MAX).unwrap().is_none());
    fs::remove_file(path).unwrap();
    assert!(store.media_file_for_entity(entity).unwrap().is_none());
    store
        .connection
        .execute(
            "UPDATE media_entities SET relative_path='media/invalid:stream' WHERE entity_id=?1",
            [entity],
        )
        .unwrap();
    assert!(matches!(
        store.media_file_for_entity(entity),
        Err(StorageError::Invalid(_))
    ));
}

#[test]
fn ui_preferences_persist_and_v6_reads_return_empty_results() {
    let dir = isolated_directory();
    drop(migration_fixture(dir.path(), 6));
    let old = Store::open_readonly(dir.path()).unwrap();
    let history = old
        .query_run_history(Some("kept"), Some("archive"), 0, 300)
        .unwrap();
    assert_eq!(
        (history.total, history.page, history.page_size),
        (0, 1, 200)
    );
    assert!(history.items.is_empty());
    assert!(old.get_ui_preferences().unwrap().is_empty());
    drop(old);
    let store = Store::open(dir.path()).unwrap();
    assert!(store.get_ui_preferences().unwrap().is_empty());
    store.set_ui_preference("theme", "light").unwrap();
    store.set_ui_preference("size", "大").unwrap();
    store.set_ui_preference("theme", "dark").unwrap();
    assert!(store.set_ui_preference("", "invalid").is_err());
    drop(store);
    let values = Store::open_readonly(dir.path())
        .unwrap()
        .get_ui_preferences()
        .unwrap();
    assert_eq!(
        values.into_iter().collect::<Vec<_>>(),
        [
            ("size".into(), "大".into()),
            ("theme".into(), "dark".into())
        ]
    );
}

#[test]
fn write_connection_uses_wal_normal_and_hot_path_indexes_exist() {
    let dir = isolated_directory();
    let store = Store::open(dir.path()).unwrap();
    let journal: String = store
        .connection()
        .pragma_query_value(None, "journal_mode", |r| r.get(0))
        .unwrap();
    assert_eq!(journal.to_ascii_lowercase(), "wal");
    let synchronous: i64 = store
        .connection()
        .pragma_query_value(None, "synchronous", |r| r.get(0))
        .unwrap();
    assert_eq!(synchronous, 1);
    for index in [
        "idx_media_sources_tweet_id",
        "idx_export_files_entity_id",
        "idx_archive_retries_tweet_id",
    ] {
        let found: bool = store
            .connection()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='index' AND name=?1)",
                [index],
                |r| r.get(0),
            )
            .unwrap();
        assert!(found, "{index} 缺失");
    }
    let read = Store::open_readonly(dir.path()).unwrap();
    let query_only: i64 = read
        .connection()
        .pragma_query_value(None, "query_only", |r| r.get(0))
        .unwrap();
    assert_eq!(query_only, 1);
}
