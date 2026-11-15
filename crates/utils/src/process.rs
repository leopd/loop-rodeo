use command_group::AsyncGroupChild;
#[cfg(unix)]
use nix::{
    errno::Errno,
    sys::signal::{Signal, killpg},
    unistd::{Pid, getpgid},
};
use tokio::time::Duration;

/// How long to wait for the group to be reaped once the signals have been sent.
///
/// `AsyncGroupChild::wait` blocks until the group leader exits, with no way to
/// cancel the underlying syscall. A leader wedged behind a descendant that
/// escaped the group (anything that calls `setsid`, which is how coding agents
/// spawn their own tool calls) would otherwise hang this function — and with it
/// every caller, several of which hold a lock on the child while they wait.
const REAP_TIMEOUT: Duration = Duration::from_secs(5);

pub async fn kill_process_group(child: &mut AsyncGroupChild) -> std::io::Result<()> {
    // hit the whole process group, not just the leader
    #[cfg(unix)]
    {
        if let Some(pid) = child.inner().id() {
            match getpgid(Some(Pid::from_raw(pid as i32))) {
                Ok(pgid) => {
                    for sig in [Signal::SIGINT, Signal::SIGTERM, Signal::SIGKILL] {
                        tracing::info!("Sending {:?} to process group {}", sig, pgid);
                        if let Err(e) = killpg(pgid, sig) {
                            tracing::warn!(
                                "Failed to send signal {:?} to process group {}: {}",
                                sig,
                                pgid,
                                e
                            );
                        }
                        tracing::info!("Waiting 2s for process group {} to exit", pgid);
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        if child.inner().try_wait()?.is_some() {
                            tracing::info!("Process group {} exited after {:?}", pgid, sig);
                            break;
                        }
                    }
                }
                // The leader is gone already — most likely reaped by a group
                // `waitpid` elsewhere, which leaves the handle holding a pid the
                // kernel no longer knows. There is nothing left to signal, and
                // that is the outcome we were asking for, so don't report it as a
                // failure: callers treat an error here as "the process may still
                // be running" and skip their own teardown.
                Err(Errno::ESRCH) => {
                    tracing::debug!("Process {} already gone, nothing to signal", pid);
                }
                Err(e) => return Err(std::io::Error::other(e.to_string())),
            }
        }
    }

    match tokio::time::timeout(REAP_TIMEOUT, async {
        let _ = child.kill().await;
        let _ = child.wait().await;
    })
    .await
    {
        Ok(()) => Ok(()),
        Err(_) => Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!("timed out after {REAP_TIMEOUT:?} waiting for process group to exit"),
        )),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use command_group::AsyncCommandGroup;

    use super::*;

    #[tokio::test]
    async fn kills_a_running_group() {
        let mut child = tokio::process::Command::new("sleep")
            .arg("60")
            .group_spawn()
            .expect("failed to spawn");

        kill_process_group(&mut child)
            .await
            .expect("kill should succeed");
        assert!(
            child.try_wait().expect("try_wait failed").is_some(),
            "group should have been reaped"
        );
    }

    /// A process already reaped out from under the handle used to surface as
    /// `ESRCH` from `getpgid`, which callers read as "still running" and which
    /// made them skip teardown. Being gone is success.
    #[tokio::test]
    async fn already_reaped_group_is_not_an_error() {
        let mut child = tokio::process::Command::new("true")
            .group_spawn()
            .expect("failed to spawn");

        // Reap via the group `waitpid`, the same way the exit watcher does. The
        // handle keeps reporting the (now dead) pid afterwards.
        while child.try_wait().expect("try_wait failed").is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        kill_process_group(&mut child)
            .await
            .expect("an already-dead group should not be an error");
    }
}
