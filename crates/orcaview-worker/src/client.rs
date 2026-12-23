//! Runs the Python worker as a child process without ever blocking the caller.

use std::collections::{BTreeSet, VecDeque};
use std::io::{BufRead, BufReader, BufWriter};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crate::protocol::{read_frame, write_frame, JobId, WorkerError, WorkerRequest, WorkerResponse};

/// Lines of worker stderr kept for the message shown when it stops unexpectedly.
const STDERR_TAIL_LINES: usize = 12;
/// How long a worker may take to clean up after its stdin closed before it is killed.
const SHUTDOWN_GRACE: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerLaunch {
    pub python: String,
    /// Folder that contains the `orcaview_worker` package.
    pub package_root: PathBuf,
}

#[derive(Debug)]
pub enum WorkerEvent {
    Response(WorkerResponse, Vec<u8>),
    /// The process ended by itself; `lost` lists the requests that will get no answer.
    Stopped { lost: Vec<JobId>, reason: String },
}

type Wake = Arc<dyn Fn() + Send + Sync>;
type Incoming = Result<(WorkerResponse, Vec<u8>), WorkerError>;

struct Running {
    child: Child,
    requests: Sender<(WorkerRequest, Vec<u8>)>,
    responses: Receiver<Incoming>,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
}

/// Starts the worker on the first request and again on the next request after it stopped.
pub struct WorkerClient {
    launch: WorkerLaunch,
    /// Called from a background thread whenever `poll` has something new.
    wake: Wake,
    running: Option<Running>,
    pending: BTreeSet<u64>,
    next_job: u64,
}

impl WorkerClient {
    pub fn new(launch: WorkerLaunch, wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            launch,
            wake: Arc::new(wake),
            running: None,
            pending: BTreeSet::new(),
            next_job: 1,
        }
    }

    pub fn launch(&self) -> &WorkerLaunch {
        &self.launch
    }

    /// Use another interpreter from the next request on. Stops the current process.
    pub fn set_launch(&mut self, launch: WorkerLaunch) {
        if launch != self.launch {
            self.cancel_all();
            self.launch = launch;
        }
    }

    /// Job ids are never reused, not even across restarts, so late answers cannot be mixed up.
    pub fn request(
        &mut self,
        binary: Vec<u8>,
        make: impl FnOnce(JobId) -> WorkerRequest,
    ) -> Result<JobId, WorkerError> {
        let running = match self.running.take() {
            Some(running) => running,
            None => self.start()?,
        };
        let running = self.running.insert(running);
        let id = JobId(self.next_job);
        self.next_job += 1;
        self.pending.insert(id.0);
        // A failed send means the process just ended; `poll` reports that with the lost jobs.
        let _ = running.requests.send((make(id), binary));
        Ok(id)
    }

    pub fn poll(&mut self) -> Vec<WorkerEvent> {
        let mut events = Vec::new();
        let mut ended = None;
        if let Some(running) = &self.running {
            while let Ok(incoming) = running.responses.try_recv() {
                match incoming {
                    Ok((response, binary)) => {
                        self.pending.remove(&response.job_id().0);
                        events.push(WorkerEvent::Response(response, binary));
                    }
                    Err(err) => {
                        ended = Some(err);
                        break;
                    }
                }
            }
        }
        if let Some(err) = ended {
            if let Some(running) = self.running.take() {
                events.push(WorkerEvent::Stopped {
                    lost: self.take_pending(),
                    reason: describe_exit(running, &err),
                });
            }
        }
        events
    }

    /// Stop the process together with everything it is running, and forget all open requests.
    pub fn cancel_all(&mut self) -> Vec<JobId> {
        if let Some(running) = self.running.take() {
            shut_down(running);
        }
        self.take_pending()
    }

    fn take_pending(&mut self) -> Vec<JobId> {
        std::mem::take(&mut self.pending)
            .into_iter()
            .map(JobId)
            .collect()
    }

    fn start(&self) -> Result<Running, WorkerError> {
        let mut child = Command::new(&self.launch.python)
            .args(["-m", "orcaview_worker"])
            .current_dir(&self.launch.package_root)
            .env("PYTHONIOENCODING", "utf-8")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|source| WorkerError::Launch {
                python: self.launch.python.clone(),
                source,
            })?;
        let stdin = child.stdin.take().expect("stdin is piped");
        let stdout = child.stdout.take().expect("stdout is piped");
        let stderr = child.stderr.take().expect("stderr is piped");

        // Dropping `requests` ends this thread, which closes the worker's stdin.
        let (requests, outbox) = channel::<(WorkerRequest, Vec<u8>)>();
        thread::spawn(move || {
            let mut stdin = BufWriter::new(stdin);
            for (request, binary) in outbox {
                if let Err(err) = write_frame(&mut stdin, &request, &binary) {
                    log::warn!("worker request not delivered: {err}");
                    break;
                }
            }
        });

        let stderr_tail = Arc::new(Mutex::new(VecDeque::new()));
        let tail = stderr_tail.clone();
        let mut stderr_thread = Some(thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                log::info!("worker: {line}");
                let mut tail = tail.lock().unwrap();
                if tail.len() == STDERR_TAIL_LINES {
                    tail.pop_front();
                }
                tail.push_back(line);
            }
        }));

        let (inbox, responses) = channel();
        let wake = self.wake.clone();
        thread::spawn(move || {
            let mut stdout = BufReader::new(stdout);
            loop {
                let incoming: Incoming = read_frame(&mut stdout);
                let ended = incoming.is_err();
                let exited = matches!(&incoming, Err(WorkerError::Io(err))
                    if err.kind() == std::io::ErrorKind::UnexpectedEof);
                if let (true, Some(stderr)) = (exited, stderr_thread.take()) {
                    // The traceback should be complete before the exit is reported.
                    let _ = stderr.join();
                }
                let delivered = inbox.send(incoming).is_ok();
                wake();
                if ended || !delivered {
                    break;
                }
            }
        });

        Ok(Running {
            child,
            requests,
            responses,
            stderr_tail,
        })
    }
}

impl Drop for WorkerClient {
    fn drop(&mut self) {
        self.cancel_all();
    }
}

fn shut_down(running: Running) {
    let Running {
        mut child, requests, ..
    } = running;
    drop(requests);
    thread::spawn(move || {
        thread::sleep(SHUTDOWN_GRACE);
        if !matches!(child.try_wait(), Ok(Some(_))) {
            let _ = child.kill();
        }
        let _ = child.wait();
    });
}

fn describe_exit(running: Running, err: &WorkerError) -> String {
    let tail: Vec<String> = running.stderr_tail.lock().unwrap().iter().cloned().collect();
    let Running {
        mut child, requests, ..
    } = running;
    drop(requests);
    let status = match child.try_wait() {
        Ok(Some(status)) => status.to_string(),
        // stdout broke while the process still runs: it is of no use any more.
        _ => {
            let _ = child.kill();
            let _ = child.wait();
            err.to_string()
        }
    };
    if tail.is_empty() {
        format!("Python worker 已退出（{status}）")
    } else {
        format!("Python worker 已退出（{status}）:\n{}", tail.join("\n"))
    }
}

/// Find the folder holding the `orcaview_worker` package: `ORCAVIEW_WORKER_DIR`, then `python/`
/// next to the executable or one of its parents, the working directory, and the source tree.
pub fn find_worker_package_root() -> Option<PathBuf> {
    let has_package = |dir: &Path| dir.join("orcaview_worker").join("__main__.py").is_file();
    if let Some(dir) = std::env::var_os("ORCAVIEW_WORKER_DIR").map(PathBuf::from) {
        if has_package(&dir) {
            return Some(dir);
        }
    }
    let exe = std::env::current_exe().ok();
    let from_exe = exe.iter().flat_map(|exe| exe.ancestors().skip(1));
    from_exe
        .map(Path::to_path_buf)
        .chain(std::env::current_dir().ok())
        .chain([Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")])
        .map(|dir| dir.join("python"))
        .find(|dir| has_package(dir))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn client(python: &str) -> (WorkerClient, Receiver<()>) {
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let launch = WorkerLaunch {
            python: python.into(),
            package_root: find_worker_package_root().unwrap(),
        };
        let client = WorkerClient::new(launch, move || {
            let _ = tx.lock().unwrap().send(());
        });
        (client, rx)
    }

    fn next_event(client: &mut WorkerClient, wake: &Receiver<()>) -> WorkerEvent {
        loop {
            if let Some(event) = client.poll().into_iter().next() {
                return event;
            }
            wake.recv_timeout(Duration::from_secs(30))
                .expect("no answer from the worker");
        }
    }

    fn ping(client: &mut WorkerClient) -> JobId {
        client
            .request(Vec::new(), |job_id| WorkerRequest::Ping { job_id })
            .unwrap()
    }

    #[test]
    fn answers_and_restarts_after_cancel() {
        let (mut client, wake) = client(if cfg!(windows) { "python" } else { "python3" });
        let first = ping(&mut client);
        match next_event(&mut client, &wake) {
            WorkerEvent::Response(response @ WorkerResponse::Pong { .. }, _) => {
                assert_eq!(response.job_id(), first)
            }
            other => panic!("{other:?}"),
        }

        let started = Instant::now();
        let second = ping(&mut client);
        assert_eq!(client.cancel_all(), vec![second]);
        assert!(started.elapsed() < SHUTDOWN_GRACE, "cancel must not wait for the process");

        let third = ping(&mut client);
        assert!(third.0 > second.0);
        loop {
            match next_event(&mut client, &wake) {
                WorkerEvent::Response(response, _) => {
                    assert_eq!(response.job_id(), third);
                    break;
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn missing_interpreter_is_reported() {
        let (mut client, _wake) = client("/no/such/python");
        let result = client.request(Vec::new(), |job_id| WorkerRequest::Ping { job_id });
        assert!(matches!(result, Err(WorkerError::Launch { .. })));
    }

    #[cfg(unix)]
    #[test]
    fn crash_reports_lost_jobs() {
        let (mut client, wake) = client("false");
        let job = ping(&mut client);
        match next_event(&mut client, &wake) {
            WorkerEvent::Stopped { lost, .. } => assert_eq!(lost, vec![job]),
            other => panic!("{other:?}"),
        }
    }
}
