//! `RemoteFs` against a real SFTP server over a temporary directory.

use std::io;
use std::path::Path;
use std::sync::atomic::Ordering;

use futures::executor::block_on;
use vireo_fs::{FileKind, Fs};

use crate::RemoteFs;
use crate::testing::{HOME, KeyLogin, ServerOptions};

fn setup() -> (KeyLogin, RemoteFs) {
    setup_with(ServerOptions::default())
}

fn setup_with(options: ServerOptions) -> (KeyLogin, RemoteFs) {
    let login = KeyLogin::with(options);
    let fs = RemoteFs::new(login.connect());
    (login, fs)
}

fn home(fs: &RemoteFs, relative: &str) -> std::path::PathBuf {
    fs.to_local(&format!("{HOME}/{relative}"))
}

fn names(entries: &[vireo_fs::DirEntry]) -> Vec<String> {
    let mut names: Vec<_> = entries.iter().map(|entry| entry.name.clone()).collect();
    names.sort();
    names
}

#[test]
fn files_round_trip_with_awkward_names_and_bytes() {
    let (login, fs) = setup();
    let directory = home(&fs, "ünï cödé/sub dir");
    block_on(fs.create_dir(&directory)).unwrap();
    let file = directory.join("my file (1).bin");
    let bytes = vec![0, 159, 255, 10, 13, 0];

    block_on(fs.write(&file, bytes.clone())).unwrap();

    assert_eq!(block_on(fs.read(&file)).unwrap(), bytes);
    let on_disk = login
        .server
        .on_disk(&format!("{HOME}/ünï cödé/sub dir/my file (1).bin"));
    assert_eq!(std::fs::read(on_disk).unwrap(), bytes);
}

#[test]
fn a_file_over_the_limit_is_not_read() {
    let (_login, fs) = setup();
    let file = home(&fs, "ten.txt");
    block_on(fs.write(&file, b"0123456789".to_vec())).unwrap();

    assert_eq!(block_on(fs.read_within(&file, 10)).unwrap(), b"0123456789");
    let error = block_on(fs.read_within(&file, 9)).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
}

#[test]
fn large_files_round_trip() {
    let (_login, fs) = setup();
    let file = home(&fs, "big.bin");
    let bytes: Vec<u8> = (0..1_500_000u32).map(|n| (n % 251) as u8).collect();

    block_on(fs.write(&file, bytes.clone())).unwrap();

    assert_eq!(block_on(fs.read(&file)).unwrap(), bytes);
}

#[test]
fn write_replaces_and_leaves_no_temporary_files() {
    let (login, fs) = setup();
    let file = home(&fs, "notes.txt");

    block_on(fs.write(&file, b"first".to_vec())).unwrap();
    block_on(fs.write(&file, b"second, longer".to_vec())).unwrap();
    block_on(fs.write(&file, b"3".to_vec())).unwrap();

    assert_eq!(block_on(fs.read(&file)).unwrap(), b"3");
    let leftovers: Vec<_> = std::fs::read_dir(login.server.on_disk(HOME))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(leftovers, ["notes.txt"]);
}

#[test]
fn write_falls_back_when_the_server_cannot_posix_rename() {
    let (login, fs) = setup_with(ServerOptions {
        no_posix_rename: true,
        ..ServerOptions::default()
    });
    let file = home(&fs, "notes.txt");

    block_on(fs.write(&file, b"old".to_vec())).unwrap();
    block_on(fs.write(&file, b"new".to_vec())).unwrap();

    assert_eq!(block_on(fs.read(&file)).unwrap(), b"new");
    // The plain rename was refused once, then the target was removed first.
    assert_eq!(login.server.state.rename_refusals.load(Ordering::SeqCst), 1);
    let count = std::fs::read_dir(login.server.on_disk(HOME))
        .unwrap()
        .count();
    assert_eq!(count, 1);
}

#[cfg(unix)]
#[test]
fn write_keeps_the_permissions_of_the_file_it_replaces() {
    use std::os::unix::fs::PermissionsExt;

    let (login, fs) = setup();
    let on_disk = login.server.on_disk(&format!("{HOME}/secret.sh"));
    std::fs::write(&on_disk, "old").unwrap();
    std::fs::set_permissions(&on_disk, std::fs::Permissions::from_mode(0o750)).unwrap();

    block_on(fs.write(&home(&fs, "secret.sh"), b"new".to_vec())).unwrap();

    assert_eq!(std::fs::read(&on_disk).unwrap(), b"new");
    let mode = std::fs::metadata(&on_disk).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o750);
}

#[cfg(unix)]
#[test]
fn write_replaces_the_target_of_a_symlink_not_the_link() {
    let (login, fs) = setup();
    let target = login.server.on_disk(&format!("{HOME}/real.txt"));
    std::fs::write(&target, "old").unwrap();
    let link = login.server.on_disk(&format!("{HOME}/link.txt"));
    std::os::unix::fs::symlink(&target, &link).unwrap();

    block_on(fs.write(&home(&fs, "link.txt"), b"new".to_vec())).unwrap();

    assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(std::fs::read(&target).unwrap(), b"new");
}

#[test]
fn missing_paths_report_not_found() {
    let (_login, fs) = setup();
    let missing = home(&fs, "nope/file.txt");

    let kind = |result: io::Result<()>| result.unwrap_err().kind();
    assert_eq!(
        block_on(fs.read(&missing)).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    assert_eq!(
        kind(block_on(fs.write(&missing, vec![1]))),
        io::ErrorKind::NotFound
    );
    assert_eq!(
        block_on(fs.metadata(&missing)).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    assert_eq!(
        block_on(fs.read_dir(&missing)).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    assert_eq!(kind(block_on(fs.remove(&missing))), io::ErrorKind::NotFound);
}

#[test]
fn read_dir_lists_every_child_without_dot_entries() {
    let (login, fs) = setup();
    for index in 0..8 {
        std::fs::write(
            login.server.on_disk(&format!("{HOME}/file {index}.txt")),
            "x",
        )
        .unwrap();
    }
    std::fs::create_dir(login.server.on_disk(&format!("{HOME}/folder"))).unwrap();
    let directory = home(&fs, "");

    let entries = block_on(fs.read_dir(&directory)).unwrap();

    assert_eq!(entries.len(), 9);
    assert!(!entries.iter().any(|e| e.name == "." || e.name == ".."));
    let folder = entries.iter().find(|e| e.name == "folder").unwrap();
    assert_eq!(folder.kind, FileKind::Dir);
    assert_eq!(folder.path, directory.join("folder"));
    let file = entries.iter().find(|e| e.name == "file 3.txt").unwrap();
    assert_eq!(file.kind, FileKind::File);
    assert_eq!(
        fs.to_remote(&file.path).unwrap(),
        format!("{HOME}/file 3.txt")
    );
}

#[cfg(unix)]
#[test]
fn symlinks_are_listed_as_links_and_followed_by_metadata() {
    let (login, fs) = setup();
    std::fs::write(login.server.on_disk(&format!("{HOME}/target.txt")), "12345").unwrap();
    std::fs::create_dir(login.server.on_disk(&format!("{HOME}/target_dir"))).unwrap();
    std::os::unix::fs::symlink(
        login.server.on_disk(&format!("{HOME}/target.txt")),
        login.server.on_disk(&format!("{HOME}/to_file")),
    )
    .unwrap();
    std::os::unix::fs::symlink(
        login.server.on_disk(&format!("{HOME}/target_dir")),
        login.server.on_disk(&format!("{HOME}/to_dir")),
    )
    .unwrap();

    let entries = block_on(fs.read_dir(&home(&fs, ""))).unwrap();
    let kind_of = |name: &str| entries.iter().find(|e| e.name == name).unwrap().kind;
    assert_eq!(kind_of("to_file"), FileKind::Symlink);
    assert_eq!(kind_of("to_dir"), FileKind::Symlink);
    assert_eq!(kind_of("target.txt"), FileKind::File);

    let through_file = block_on(fs.metadata(&home(&fs, "to_file"))).unwrap();
    assert_eq!((through_file.kind, through_file.len), (FileKind::File, 5));
    let through_dir = block_on(fs.metadata(&home(&fs, "to_dir"))).unwrap();
    assert_eq!(through_dir.kind, FileKind::Dir);
}

#[test]
fn metadata_reports_kind_size_time_and_readonly() {
    let (login, fs) = setup();
    let on_disk = login.server.on_disk(&format!("{HOME}/data.txt"));
    std::fs::write(&on_disk, "hello").unwrap();

    let file = block_on(fs.metadata(&home(&fs, "data.txt"))).unwrap();
    assert_eq!(file.kind, FileKind::File);
    assert_eq!(file.len, 5);
    assert!(file.modified.is_some());
    assert!(!file.readonly);

    let directory = block_on(fs.metadata(&home(&fs, ""))).unwrap();
    assert_eq!(directory.kind, FileKind::Dir);

    let mut permissions = std::fs::metadata(&on_disk).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&on_disk, permissions).unwrap();
    assert!(
        block_on(fs.metadata(&home(&fs, "data.txt")))
            .unwrap()
            .readonly
    );

    let mut permissions = std::fs::metadata(&on_disk).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    std::fs::set_permissions(&on_disk, permissions).unwrap();
}

#[test]
fn create_dir_makes_parents_and_tolerates_existing_directories() {
    let (login, fs) = setup();
    let deep = home(&fs, "a/b/c");

    block_on(fs.create_dir(&deep)).unwrap();
    block_on(fs.create_dir(&deep)).unwrap();
    block_on(fs.create_dir(&home(&fs, "a/b"))).unwrap();

    assert!(login.server.on_disk(&format!("{HOME}/a/b/c")).is_dir());

    std::fs::write(login.server.on_disk(&format!("{HOME}/a/file")), "x").unwrap();
    let error = block_on(fs.create_dir(&home(&fs, "a/file"))).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    let error = block_on(fs.create_dir(&home(&fs, "a/file/inner"))).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
}

#[test]
fn remove_deletes_files_and_whole_trees() {
    let (login, fs) = setup();
    let tree = login.server.on_disk(&format!("{HOME}/tree"));
    std::fs::create_dir_all(tree.join("one/two")).unwrap();
    std::fs::write(tree.join("top.txt"), "x").unwrap();
    std::fs::write(tree.join("one/mid.txt"), "x").unwrap();
    std::fs::write(tree.join("one/two/deep.txt"), "x").unwrap();
    std::fs::create_dir(tree.join("empty")).unwrap();
    let single = login.server.on_disk(&format!("{HOME}/single.txt"));
    std::fs::write(&single, "x").unwrap();

    block_on(fs.remove(&home(&fs, "tree"))).unwrap();
    block_on(fs.remove(&home(&fs, "single.txt"))).unwrap();

    assert!(!tree.exists());
    assert!(!single.exists());
    assert!(login.server.on_disk(HOME).is_dir());
}

#[cfg(unix)]
#[test]
fn removing_a_symlink_keeps_what_it_points_at() {
    let (login, fs) = setup();
    let target = login.server.on_disk(&format!("{HOME}/keep"));
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("file"), "x").unwrap();
    let link = login.server.on_disk(&format!("{HOME}/link"));
    std::os::unix::fs::symlink(&target, &link).unwrap();

    block_on(fs.remove(&home(&fs, "link"))).unwrap();

    assert!(std::fs::symlink_metadata(&link).is_err());
    assert!(target.join("file").exists());
}

#[cfg(unix)]
#[test]
fn removing_a_tree_leaves_alone_what_a_link_inside_it_points_at() {
    let (login, fs) = setup();
    let keep = login.server.on_disk(&format!("{HOME}/keep"));
    std::fs::create_dir(&keep).unwrap();
    std::fs::write(keep.join("file"), "x").unwrap();
    let tree = login.server.on_disk(&format!("{HOME}/tree"));
    std::fs::create_dir_all(tree.join("sub")).unwrap();
    std::fs::write(tree.join("sub/own.txt"), "x").unwrap();
    std::os::unix::fs::symlink(&keep, tree.join("sub/link")).unwrap();

    block_on(fs.remove(&home(&fs, "tree"))).unwrap();

    assert!(!tree.exists());
    assert!(keep.join("file").exists());
}

fn check_rename(options: ServerOptions) {
    let (login, fs) = setup_with(options);
    std::fs::write(login.server.on_disk(&format!("{HOME}/from.txt")), "payload").unwrap();
    std::fs::write(login.server.on_disk(&format!("{HOME}/other.txt")), "victim").unwrap();
    std::fs::create_dir_all(login.server.on_disk(&format!("{HOME}/old dir/inner"))).unwrap();

    block_on(fs.rename(&home(&fs, "from.txt"), &home(&fs, "to.txt"))).unwrap();
    assert!(!login.server.on_disk(&format!("{HOME}/from.txt")).exists());
    assert_eq!(block_on(fs.read(&home(&fs, "to.txt"))).unwrap(), b"payload");

    // Like `std::fs::rename`, an existing file is replaced.
    block_on(fs.rename(&home(&fs, "to.txt"), &home(&fs, "other.txt"))).unwrap();
    assert_eq!(
        block_on(fs.read(&home(&fs, "other.txt"))).unwrap(),
        b"payload"
    );

    block_on(fs.rename(&home(&fs, "old dir"), &home(&fs, "new dir"))).unwrap();
    assert!(
        login
            .server
            .on_disk(&format!("{HOME}/new dir/inner"))
            .is_dir()
    );

    let error = block_on(fs.rename(&home(&fs, "ghost"), &home(&fs, "x"))).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
}

#[test]
fn rename_moves_files_and_directories() {
    check_rename(ServerOptions::default());
}

#[test]
fn rename_works_without_the_posix_extension_when_the_target_is_free() {
    let (login, fs) = setup_with(ServerOptions {
        no_posix_rename: true,
        ..ServerOptions::default()
    });
    std::fs::write(login.server.on_disk(&format!("{HOME}/a")), "1").unwrap();

    block_on(fs.rename(&home(&fs, "a"), &home(&fs, "b"))).unwrap();

    assert_eq!(block_on(fs.read(&home(&fs, "b"))).unwrap(), b"1");
}

#[test]
fn paths_outside_the_root_are_invalid_input() {
    let (_login, fs) = setup();
    let outside = if cfg!(windows) {
        Path::new(r"C:\Windows\win.ini")
    } else {
        Path::new("/etc/passwd")
    };

    assert_eq!(
        block_on(fs.read(outside)).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
    assert_eq!(
        block_on(fs.rename(outside, &home(&fs, "x")))
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidInput
    );
}

#[test]
fn path_helpers_follow_the_session_host() {
    let (_login, fs) = setup();
    assert!(!fs.is_local());
    assert!(crate::is_remote_path(fs.root()));
    assert_eq!(crate::alias_of(fs.root()), Some("testbox"));
    assert_eq!(fs.to_remote(fs.root()).as_deref(), Some("/"));

    let home_remote = block_on(fs.session().home_dir()).unwrap();
    assert_eq!(home_remote, HOME);
    let local = fs.to_local(&home_remote);
    assert_eq!(fs.to_remote(&local).as_deref(), Some(HOME));
    let listing = block_on(fs.read_dir(fs.root())).unwrap();
    assert_eq!(names(&listing), ["home"]);
}

#[test]
fn many_requests_share_the_channel() {
    let (login, fs) = setup();
    for index in 0..20 {
        std::fs::write(
            login.server.on_disk(&format!("{HOME}/f{index}")),
            format!("content {index}"),
        )
        .unwrap();
    }

    let results = block_on(futures::future::join_all(
        (0..20).map(|index| fs.read(&home(&fs, &format!("f{index}")))),
    ));

    for (index, result) in results.into_iter().enumerate() {
        assert_eq!(result.unwrap(), format!("content {index}").as_bytes());
    }
    assert_eq!(login.server.state.sftp_opened.load(Ordering::SeqCst), 1);
}

#[test]
fn a_dead_sftp_channel_is_replaced_while_the_session_lives() {
    let (login, fs) = setup();
    let file = home(&fs, "alive.txt");
    block_on(fs.write(&file, b"before".to_vec())).unwrap();

    login.server.kill_sftp_channels();

    assert_eq!(block_on(fs.read(&file)).unwrap(), b"before");
    block_on(fs.write(&file, b"after".to_vec())).unwrap();
    assert_eq!(block_on(fs.read(&file)).unwrap(), b"after");
    assert!(fs.session().is_connected());
    assert_eq!(login.server.state.sftp_opened.load(Ordering::SeqCst), 2);
}

#[test]
fn operations_after_disconnect_fail_cleanly() {
    let (_login, fs) = setup();
    let file = home(&fs, "x");
    block_on(fs.write(&file, vec![1])).unwrap();

    fs.session().disconnect();

    let error = block_on(fs.read(&file)).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::NotConnected);
}

#[test]
fn a_file_is_read_within_a_limit_and_a_longer_one_is_refused() {
    let (login, fs) = setup();
    std::fs::write(login.server.on_disk(&format!("{HOME}/small.json")), "{}").unwrap();
    std::fs::write(
        login.server.on_disk(&format!("{HOME}/big.json")),
        "x".repeat(100),
    )
    .unwrap();

    let small = block_on(fs.read_within(&home(&fs, "small.json"), 100)).unwrap();
    assert_eq!(small, b"{}");
    let exact = block_on(fs.read_within(&home(&fs, "big.json"), 100)).unwrap();
    assert_eq!(exact.len(), 100);
    let error = block_on(fs.read_within(&home(&fs, "big.json"), 99)).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    let error = block_on(fs.read_within(&home(&fs, "missing.json"), 99)).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
}
