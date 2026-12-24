//! Alone in this file, because no other test may start a process meanwhile.
use quorum_process::child::{AgentChild, spawn};
use std::path::Path;
use tokio::io::AsyncReadExt;

async fn open_files(mut child: AgentChild) -> String {
    let mut list = String::new();
    child.stdout.read_to_string(&mut list).await.unwrap();
    child.guard.wait().await.unwrap();
    list
}

// A child that gets the input of another one keeps it open for as long as it
// runs, and the other one waits for the end of its prompt.
#[tokio::test]
async fn children_that_start_at_the_same_time_share_no_pipe() {
    let start = || spawn(Path::new("/bin/ls"), &["/dev/fd".into()], Path::new("/")).unwrap();
    let alone = open_files(start()).await;
    for _ in 0..100 {
        let start = |_| tokio::task::spawn_blocking(start);
        for child in (0..8).map(start).collect::<Vec<_>>() {
            assert_eq!(open_files(child.await.unwrap()).await, alone);
        }
    }
}
