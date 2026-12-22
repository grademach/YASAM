//! GUI-side handle on a worker process.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::process::CommandExt;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use futures_channel::oneshot;

use crate::model::GameData;
use crate::worker::{Command as WorkerCommand, Request, Response};

const STOPPED: &str = "Worker stopped unexpectedly";
/// Long enough for a worker to finish storing changes after its page is closed.
const EXIT_GRACE: Duration = Duration::from_secs(30);

type Reply = Result<GameData, String>;
type Senders = HashMap<u64, oneshot::Sender<Reply>>;

/// Requests awaiting a reply; `None` once the worker is gone.
#[derive(Clone)]
struct Waiting(Arc<Mutex<Option<Senders>>>);

impl Waiting {
    fn with<T>(&self, f: impl FnOnce(&mut Option<Senders>) -> T) -> T {
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// Closing the worker's stdin, which dropping this does, makes it exit.
pub struct WorkerProxy {
    stdin: RefCell<ChildStdin>,
    next_id: Cell<u64>,
    waiting: Waiting,
}

impl WorkerProxy {
    pub fn spawn(appid: u32) -> io::Result<Self> {
        // Unlike current_exe(), this link still works after an update replaced the file.
        let mut command = Command::new("/proc/self/exe");
        command.arg0("yasam").arg("worker").arg(appid.to_string());
        Self::start(command)
    }

    fn start(mut command: Command) -> io::Result<Self> {
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        let stdin = child.stdin.take().expect("stdin is piped");
        let stdout = child.stdout.take().expect("stdout is piped");
        let waiting = Waiting(Arc::new(Mutex::new(Some(HashMap::new()))));
        thread::spawn({
            let waiting = waiting.clone();
            move || {
                read_replies(stdout, &waiting);
                // Dropping the senders tells everyone still waiting.
                waiting.with(Option::take);
                reap(child);
            }
        });
        Ok(WorkerProxy { stdin: RefCell::new(stdin), next_id: Cell::new(1), waiting })
    }

    pub fn alive(&self) -> bool {
        self.waiting.with(|w| w.is_some())
    }

    /// Sends a command right away; the returned future resolves to its reply.
    pub fn call(&self, command: WorkerCommand) -> impl Future<Output = Reply> + use<> {
        let id = self.next_id.replace(self.next_id.get() + 1);
        let (sender, receiver) = oneshot::channel();
        // If the worker is gone this drops the sender, and the reply below is the error.
        self.waiting.with(|w| w.as_mut().map(|w| w.insert(id, sender)));
        if self.send(&Request { id, command }).is_err() {
            self.waiting.with(|w| w.as_mut().map(|w| w.remove(&id)));
        }
        async move { receiver.await.unwrap_or_else(|_| Err(STOPPED.to_owned())) }
    }

    fn send(&self, request: &Request) -> io::Result<()> {
        let mut line = serde_json::to_string(request)?;
        line.push('\n');
        self.stdin.borrow_mut().write_all(line.as_bytes())
    }
}

fn read_replies(stdout: ChildStdout, waiting: &Waiting) {
    for line in BufReader::new(stdout).lines() {
        let Some(Response { id, result }) = line.ok().and_then(|l| serde_json::from_str(&l).ok()) else { return };
        if let Some(sender) = waiting.with(|w| w.as_mut()?.remove(&id)) {
            let _ = sender.send(result); // the page may be gone by now
        }
    }
}

fn reap(mut child: Child) {
    let step = Duration::from_millis(100);
    let mut waited = Duration::ZERO;
    while let Ok(None) = child.try_wait() {
        if waited >= EXIT_GRACE {
            let _ = child.kill();
            let _ = child.wait();
            return;
        }
        thread::sleep(step);
        waited += step;
    }
}

#[cfg(test)]
mod tests {
    use gtk::glib::MainContext;

    use super::*;

    fn shell(script: &str) -> WorkerProxy {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        WorkerProxy::start(command).unwrap()
    }

    fn load(proxy: &WorkerProxy) -> Reply {
        MainContext::new().block_on(proxy.call(WorkerCommand::Load))
    }

    #[test]
    fn reports_dead_worker() {
        let proxy = shell("exit 0");
        assert_eq!(load(&proxy), Err(STOPPED.to_owned()));
        assert_eq!(load(&proxy), Err(STOPPED.to_owned()));
        while proxy.alive() {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(load(&proxy), Err(STOPPED.to_owned()));
    }

    #[test]
    fn worker_dying_mid_request_is_reported() {
        assert_eq!(load(&shell("read line")), Err(STOPPED.to_owned()));
    }

    #[test]
    fn replies_reach_their_caller() {
        let proxy = shell(
            r#"read a; read b; echo '{"id":2,"result":{"Err":"two"}}'; echo '{"id":1,"result":{"Err":"one"}}'; read c"#,
        );
        let (one, two) = (proxy.call(WorkerCommand::Load), proxy.call(WorkerCommand::Load));
        let context = MainContext::new();
        assert_eq!(context.block_on(one), Err("one".to_owned()));
        assert_eq!(context.block_on(two), Err("two".to_owned()));
        assert!(proxy.alive());
    }
}
