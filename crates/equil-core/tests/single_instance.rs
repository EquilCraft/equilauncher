// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::time::Duration;

use equil_core::single_instance::{Claim, Primary, Reply, Request, Secondary, Signal, claim};
use tempfile::TempDir;
use tokio::runtime::Handle;
use tokio::time::timeout;

fn primary(root: &std::path::Path) -> Primary {
    match claim(root).unwrap() {
        Claim::Primary(p) => p,
        Claim::Secondary(_) => panic!("expected the primary"),
    }
}

fn secondary(root: &std::path::Path) -> Secondary {
    match claim(root).unwrap() {
        Claim::Secondary(s) => s,
        Claim::Primary(_) => panic!("expected a secondary"),
    }
}

#[test]
fn the_first_claim_is_primary_and_the_next_secondary() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("data");
    let first = primary(&root);
    let _second = secondary(&root);
    let _third = secondary(&root);
    drop(first);
}

#[test]
fn another_root_has_its_own_primary() {
    let tmp = TempDir::new().unwrap();
    let _a = primary(&tmp.path().join("a"));
    let _b = primary(&tmp.path().join("b"));
}

#[test]
fn a_new_claim_is_primary_again_after_the_primary_drops() {
    let tmp = TempDir::new().unwrap();
    let first = primary(tmp.path());
    drop(first);
    let _again = primary(tmp.path());
}

#[tokio::test]
async fn show_reaches_the_primary() {
    let tmp = TempDir::new().unwrap();
    let primary = primary(tmp.path());
    let mut rx = primary.listen(&Handle::current()).unwrap();
    let second = secondary(tmp.path());

    second.send(Request::Show).await.unwrap();
    let got = timeout(Duration::from_secs(5), rx.recv()).await.unwrap();
    assert!(matches!(got, Some(Signal::Show)), "{got:?}");

    // Each send is its own connection.
    second.send(Request::Show).await.unwrap();
    let got = timeout(Duration::from_secs(5), rx.recv()).await.unwrap();
    assert!(matches!(got, Some(Signal::Show)), "{got:?}");
}

#[tokio::test]
async fn send_waits_for_a_primary_that_starts_listening_late() {
    let tmp = TempDir::new().unwrap();
    let primary = primary(tmp.path());
    let second = secondary(tmp.path());

    let sender = tokio::spawn(async move { second.send(Request::Show).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut rx = primary.listen(&Handle::current()).unwrap();

    sender.await.unwrap().unwrap();
    let got = timeout(Duration::from_secs(5), rx.recv()).await.unwrap();
    assert!(matches!(got, Some(Signal::Show)), "{got:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn a_stale_socket_file_does_not_stop_a_new_primary() {
    let tmp = TempDir::new().unwrap();
    let first = primary(tmp.path());
    let _rx = first.listen(&Handle::current()).unwrap();
    drop(first);
    // A crashed launcher leaves the socket file behind.
    std::fs::write(tmp.path().join("launcher.sock"), b"stale").unwrap();

    let again = primary(tmp.path());
    let mut rx = again.listen(&Handle::current()).unwrap();
    secondary(tmp.path()).send(Request::Show).await.unwrap();
    let got = timeout(Duration::from_secs(5), rx.recv()).await.unwrap();
    assert!(matches!(got, Some(Signal::Show)), "{got:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn garbage_is_ignored_and_the_listener_goes_on() {
    use tokio::io::AsyncWriteExt;
    use tokio::net::UnixStream;

    let tmp = TempDir::new().unwrap();
    let primary = primary(tmp.path());
    let mut rx = primary.listen(&Handle::current()).unwrap();
    let sock = tmp.path().join("launcher.sock");

    for junk in [
        &b"garbage\n"[..],
        &b"\xff\xfe\x00\x01\n"[..],
        &b"no newline at all"[..],
        &[b'x'; 4096][..],
        &b"\n"[..],
    ] {
        let mut stream = UnixStream::connect(&sock).await.unwrap();
        // The listener may close early on the long junk.
        let _ = stream.write_all(junk).await;
    }
    // A client that connects and leaves at once.
    drop(UnixStream::connect(&sock).await.unwrap());

    secondary(tmp.path()).send(Request::Show).await.unwrap();
    let got = timeout(Duration::from_secs(5), rx.recv()).await.unwrap();
    assert!(matches!(got, Some(Signal::Show)), "{got:?}");
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn dropping_the_receiver_stops_the_listener() {
    let tmp = TempDir::new().unwrap();
    let primary = primary(tmp.path());
    let rx = primary.listen(&Handle::current()).unwrap();
    drop(rx);
    // The primary itself keeps the lock.
    let _second = secondary(tmp.path());
}

#[cfg(unix)]
#[tokio::test]
async fn a_root_longer_than_sun_path_still_connects() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("d".repeat(120)).join("data");
    assert!(root.as_os_str().len() > 108);
    let socket = equil_core::single_instance::default_socket_path(&root);
    assert!(!socket.starts_with(&root));

    let primary = primary(&root);
    let mut rx = primary.listen(&Handle::current()).unwrap();
    assert!(socket.exists());

    secondary(&root).send(Request::Show).await.unwrap();
    let got = timeout(Duration::from_secs(5), rx.recv()).await.unwrap();
    assert!(matches!(got, Some(Signal::Show)), "{got:?}");

    let dir = socket.parent().unwrap().to_owned();
    drop(primary);
    assert!(!socket.exists());
    // The private directory goes with the socket.
    assert!(!dir.exists());
}

/// Removes the fallback directory of a test, whatever the test does.
#[cfg(unix)]
struct DirGuard(std::path::PathBuf);

#[cfg(unix)]
impl Drop for DirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A fallback directory made open to everybody, with a stray listener of
/// "another user" bound inside.
#[cfg(unix)]
fn squatted(root: &std::path::Path) -> (DirGuard, std::os::unix::net::UnixListener) {
    use std::os::unix::fs::PermissionsExt;

    let socket = equil_core::single_instance::default_socket_path(root);
    let dir = socket.parent().unwrap().to_owned();
    let guard = DirGuard(dir.clone());
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
    let stray = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    stray.set_nonblocking(true).unwrap();
    (guard, stray)
}

#[cfg(unix)]
#[tokio::test]
async fn an_open_fallback_dir_is_neither_listened_in_nor_connected_through() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("d".repeat(120)).join("data");
    let (_guard, stray) = squatted(&root);

    let primary = primary(&root);
    let error = primary.listen(&Handle::current()).unwrap_err();
    let equil_core::single_instance::SingleInstanceError::Io { source, .. } = &error;
    assert_eq!(source.kind(), std::io::ErrorKind::PermissionDenied);

    // The stray socket is still there and nobody connected to it.
    let error = secondary(&root).send(Request::Show).await.unwrap_err();
    let equil_core::single_instance::SingleInstanceError::Io { source, .. } = &error;
    assert_eq!(source.kind(), std::io::ErrorKind::PermissionDenied);
    let accepted = stray.accept();
    assert_eq!(
        accepted.unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock,
        "the secondary reached the stray listener"
    );
    drop(primary);
}

#[tokio::test]
async fn check_finished_is_forwarded_without_an_answer() {
    let tmp = TempDir::new().unwrap();
    let primary = primary(tmp.path());
    let mut rx = primary.listen(&Handle::current()).unwrap();

    let sent = secondary(tmp.path())
        .send(Request::CheckFinished)
        .await
        .unwrap();
    assert_eq!(sent, None);
    let got = timeout(Duration::from_secs(5), rx.recv()).await.unwrap();
    assert!(matches!(got, Some(Signal::CheckFinished)), "{got:?}");
}

/// Sends `close-for-update` and has the primary answer with `closing`, or
/// `None` to drop the reply.
async fn close_for_update(answer: Option<bool>) -> Option<Reply> {
    let tmp = TempDir::new().unwrap();
    let primary = primary(tmp.path());
    let mut rx = primary.listen(&Handle::current()).unwrap();
    let second = secondary(tmp.path());

    let asking = tokio::spawn(async move { second.send(Request::CloseForUpdate).await });
    let got = timeout(Duration::from_secs(5), rx.recv()).await.unwrap();
    let Some(Signal::CloseForUpdate(reply)) = got else {
        panic!("expected close-for-update, got {got:?}");
    };
    match answer {
        Some(closing) => reply.answer(closing),
        None => drop(reply),
    }
    timeout(Duration::from_secs(5), asking)
        .await
        .unwrap()
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn close_for_update_answered_closing() {
    assert_eq!(close_for_update(Some(true)).await, Some(Reply::Closing));
}

#[tokio::test]
async fn close_for_update_answered_busy() {
    assert_eq!(close_for_update(Some(false)).await, Some(Reply::Busy));
}

#[tokio::test]
async fn close_for_update_dropped_is_busy() {
    assert_eq!(close_for_update(None).await, Some(Reply::Busy));
}
