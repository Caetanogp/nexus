//! The runner's connection to Gateway, and the jobs it carries.
//!
//! One outbound WebSocket, authenticated with the runner token. A ping goes out every 20 seconds. A lost connection is
//! dialled again after 1 second, doubled up to 30, plus up to a quarter more at random (the waits `nexus-host` uses),
//! and starts with a `hello` that lists the jobs still running. A job is accepted when a slot is free and runs on its
//! own task, so a job that ends while the line is down is still reported when it is back.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use serde::Serialize;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message;

use super::dial::{DialError, Socket, dial, ws_url};
use super::exec::{Limits, run_job};
use super::protocol::{
    CONNECT_PATH, CONTRACT, EXIT_UNSUPPORTED, FromGateway, FromRunner, Job, JobKind, REJECT_AT_CAPACITY, Running,
    Stream,
};

/// A ping goes out this often (Cloudflare closes a connection idle for 100 seconds).
const PING: Duration = Duration::from_secs(20);
/// A connection that has heard nothing for this long is lost.
const SILENCE: Duration = Duration::from_secs(70);

/// The waits around the connection.
#[derive(Debug, Clone, Copy)]
pub struct Waits {
    pub first: Duration,
    pub max: Duration,
    /// A connection that lasted this long starts the waits over.
    pub healthy: Duration,
    /// After Gateway refused the token, on a runner that had connected before.
    pub refused: Duration,
    /// On a stop, how long running jobs get to end before the runner leaves them.
    pub stop_grace: Duration,
}

impl Default for Waits {
    fn default() -> Waits {
        Waits {
            first: Duration::from_secs(1),
            max: Duration::from_secs(30),
            healthy: Duration::from_secs(60),
            refused: Duration::from_secs(5 * 60),
            stop_grace: Duration::from_secs(20),
        }
    }
}

/// What the runner reports about itself, for the person running it (`--json`: one object per line).
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", rename_all = "camelCase")]
pub enum Event {
    #[serde(rename_all = "camelCase")]
    Connected { url: String },
    #[serde(rename_all = "camelCase")]
    Disconnected { reason: String, retry_in_seconds: u64 },
    #[serde(rename_all = "camelCase")]
    JobStarted {
        job_id: String,
        job: JobKind,
        machine_id: String,
        attempt: u32,
    },
    /// One line of a job's output (the bootstrap token already removed).
    #[serde(rename_all = "camelCase")]
    JobLine {
        job_id: String,
        stream: Stream,
        line: String,
    },
    #[serde(rename_all = "camelCase")]
    JobDone {
        job_id: String,
        exit_code: i32,
        timed_out: bool,
    },
    /// A job that was not run, and why.
    #[serde(rename_all = "camelCase")]
    JobIgnored { job_id: String, reason: String },
}

/// Why the runner stopped by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The address is not usable.
    Url(String),
    /// Gateway refused the very first connection: the token is wrong or revoked, or this runner is too old.
    Refused(DialError),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Url(message) => f.write_str(message),
            Error::Refused(error) => error.fmt(f),
        }
    }
}

/// How to run.
pub struct Config {
    /// Gateway's address (`https://…`).
    pub gateway: String,
    /// The runner token (`nxr_…`).
    pub token: String,
    pub name: String,
    /// Jobs at once.
    pub concurrency: usize,
    /// The dispatch script.
    pub script: PathBuf,
    /// This runner's release.
    pub version: String,
    pub waits: Waits,
    pub limits: Limits,
    pub on_event: Arc<dyn Fn(Event) + Send + Sync>,
}

struct Shared {
    script: PathBuf,
    limits: Limits,
    concurrency: usize,
    running: Mutex<HashMap<String, Arc<AtomicU32>>>,
    out: mpsc::UnboundedSender<FromRunner>,
    on_event: Arc<dyn Fn(Event) + Send + Sync>,
}

impl Shared {
    fn running(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<AtomicU32>>> {
        self.running.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn report(&self) -> Vec<Running> {
        let mut jobs: Vec<Running> = self
            .running()
            .iter()
            .map(|(job_id, attempt)| Running {
                job_id: job_id.clone(),
                attempt: attempt.load(Ordering::Relaxed),
            })
            .collect();
        jobs.sort_by(|a, b| a.job_id.cmp(&b.job_id));
        jobs
    }

    fn ignore(&self, job: &Job, reason: &str) {
        (self.on_event)(Event::JobIgnored {
            job_id: job.job_id.clone(),
            reason: reason.to_string(),
        });
    }

    /// Takes a job from Gateway: accepts it and runs it, unless it is running already or there is no room.
    fn take(self: &Arc<Self>, job: Job) {
        if job.contract > CONTRACT {
            // A job of a later contract: say so the way a script would, without running anything.
            let message = format!(
                "This runner speaks contract {CONTRACT}; the job needs {}. Install a newer nexus.",
                job.contract
            );
            self.ignore(&job, &message);
            let _ = self.out.send(FromRunner::Accepted {
                job_id: job.job_id.clone(),
                attempt: job.attempt,
            });
            let _ = self.out.send(FromRunner::Done {
                job_id: job.job_id,
                attempt: job.attempt,
                exit_code: EXIT_UNSUPPORTED,
                timed_out: false,
                result: Some(super::protocol::JobResult {
                    message: Some(message.clone()),
                    ..Default::default()
                }),
                log: format!("{message}\n"),
                log_truncated: false,
            });
            return;
        }
        let attempt = {
            let mut running = self.running();
            if let Some(known) = running.get(&job.job_id) {
                // The same job again (Gateway did not hear us): it runs once. Answer for the newer attempt.
                known.store(job.attempt, Ordering::Relaxed);
                drop(running);
                let _ = self.out.send(FromRunner::Accepted {
                    job_id: job.job_id.clone(),
                    attempt: job.attempt,
                });
                self.ignore(&job, "already running");
                return;
            }
            if running.len() >= self.concurrency {
                drop(running);
                // Not accepted: say so at once, so Gateway gives it to another runner without waiting.
                let _ = self.out.send(FromRunner::Rejected {
                    job_id: job.job_id.clone(),
                    attempt: job.attempt,
                    reason: REJECT_AT_CAPACITY.to_string(),
                });
                self.ignore(&job, "all slots are busy");
                return;
            }
            let attempt = Arc::new(AtomicU32::new(job.attempt));
            running.insert(job.job_id.clone(), attempt.clone());
            attempt
        };
        let _ = self.out.send(FromRunner::Accepted {
            job_id: job.job_id.clone(),
            attempt: job.attempt,
        });
        (self.on_event)(Event::JobStarted {
            job_id: job.job_id.clone(),
            job: job.job,
            machine_id: job.machine_id.clone(),
            attempt: job.attempt,
        });
        let shared = self.clone();
        nexus_task::spawn(async move {
            let secret = job.inputs.bootstrap_token.clone().unwrap_or_default();
            let finished = run_job(&shared.script, &job, &secret, shared.limits, |stream, line, send| {
                (shared.on_event)(Event::JobLine {
                    job_id: job.job_id.clone(),
                    stream,
                    line: line.to_string(),
                });
                if send {
                    let _ = shared.out.send(FromRunner::Log {
                        job_id: job.job_id.clone(),
                        attempt: attempt.load(Ordering::Relaxed),
                        stream,
                        line: line.to_string(),
                    });
                }
            })
            .await;
            (shared.on_event)(Event::JobDone {
                job_id: job.job_id.clone(),
                exit_code: finished.exit_code,
                timed_out: finished.timed_out,
            });
            let _ = shared.out.send(FromRunner::Done {
                job_id: job.job_id.clone(),
                attempt: attempt.load(Ordering::Relaxed),
                exit_code: finished.exit_code,
                timed_out: finished.timed_out,
                result: finished.result,
                log: finished.log,
                log_truncated: finished.log_truncated,
            });
            shared.running().remove(&job.job_id);
        });
    }
}

/// `wait` plus up to a quarter more, so runners back from a Gateway restart do not dial at once.
fn jitter(wait: Duration) -> Duration {
    let random = getrandom::u32().unwrap_or(0);
    wait + wait.mul_f64(f64::from(random % 1000) / 4000.0)
}

fn headers(token: &str, version: &str) -> Vec<(String, String)> {
    vec![
        ("authorization".into(), format!("Bearer {token}")),
        ("x-nexus-client".into(), format!("runner/{version}")),
        ("user-agent".into(), format!("nexus-runner/{version}")),
    ]
}

#[derive(PartialEq)]
enum Ended {
    Lost(String),
    Stopped,
}

/// Waits `wait`, or less when the runner stops. True when it stopped.
async fn rest(wait: Duration, stop: &mut watch::Receiver<bool>) -> bool {
    let stopped = tokio::select! {
        _ = tokio::time::sleep(wait) => false,
        _ = stop.wait_for(|stopped| *stopped) => true,
    };
    stopped || *stop.borrow()
}

/// Runs until `stop` turns true, or until Gateway refuses the first connection. Running jobs get
/// [`Waits::stop_grace`] to end after a stop.
pub async fn run(config: Config, mut stop: watch::Receiver<bool>) -> Result<(), Error> {
    let url = ws_url(&config.gateway, CONNECT_PATH).map_err(Error::Url)?;
    let (out, mut queue) = mpsc::unbounded_channel();
    let shared = Arc::new(Shared {
        script: config.script.clone(),
        limits: config.limits,
        concurrency: config.concurrency.max(1),
        running: Mutex::new(HashMap::new()),
        out,
        on_event: config.on_event.clone(),
    });
    let headers = headers(&config.token, &config.version);
    let waits = config.waits;
    let mut delay = waits.first;
    let mut carry: Option<FromRunner> = None;
    let mut ever_connected = false;
    loop {
        if *stop.borrow() {
            return Ok(());
        }
        let wait = match dial(&url, &headers).await {
            Ok(socket) => {
                ever_connected = true;
                (config.on_event)(Event::Connected { url: url.clone() });
                let started = Instant::now();
                let ended = serve(socket, &config, &shared, &mut queue, &mut carry, &mut stop).await;
                let reason = match ended {
                    Ended::Stopped => return Ok(()),
                    Ended::Lost(reason) => reason,
                };
                if started.elapsed() >= waits.healthy {
                    delay = waits.first;
                }
                let wait = jitter(delay);
                (config.on_event)(Event::Disconnected {
                    reason,
                    retry_in_seconds: wait.as_secs().max(1),
                });
                wait
            }
            Err(error) if error.is_final() && !ever_connected => return Err(Error::Refused(error)),
            Err(error) => {
                let wait = if error.is_final() {
                    delay = waits.first;
                    waits.refused
                } else {
                    jitter(delay)
                };
                (config.on_event)(Event::Disconnected {
                    reason: error.to_string(),
                    retry_in_seconds: wait.as_secs().max(1),
                });
                wait
            }
        };
        if rest(wait, &mut stop).await {
            return Ok(());
        }
        delay = (delay * 2).min(waits.max);
    }
}

async fn send(socket: &mut Socket, message: &FromRunner) -> Result<(), String> {
    let text = serde_json::to_string(message).map_err(|e| e.to_string())?;
    socket.send(Message::text(text)).await.map_err(|e| e.to_string())
}

/// One connection: hello, then jobs in and messages out, until it is lost or the runner stops.
async fn serve(
    mut socket: Socket,
    config: &Config,
    shared: &Arc<Shared>,
    queue: &mut mpsc::UnboundedReceiver<FromRunner>,
    carry: &mut Option<FromRunner>,
    stop: &mut watch::Receiver<bool>,
) -> Ended {
    let hello = FromRunner::Hello {
        contract: CONTRACT,
        version: config.version.clone(),
        name: config.name.clone(),
        concurrency: u32::try_from(shared.concurrency).unwrap_or(u32::MAX),
        running: shared.report(),
    };
    if let Err(error) = send(&mut socket, &hello).await {
        return Ended::Lost(error);
    }
    let mut pings = tokio::time::interval_at(Instant::now() + PING, PING);
    let silence = tokio::time::sleep(SILENCE);
    tokio::pin!(silence);
    // Set by a stop: the time the running jobs have left.
    let mut leaving: Option<Instant> = None;
    let leave = tokio::time::sleep(Duration::from_secs(3600));
    tokio::pin!(leave);
    loop {
        if leaving.is_some() && shared.running().is_empty() && carry.is_none() && queue.is_empty() {
            let _ = socket.close(None).await;
            return Ended::Stopped;
        }
        // A message the last connection did not carry goes first.
        if let Some(message) = carry.take() {
            if let Err(error) = send(&mut socket, &message).await {
                *carry = Some(message);
                return Ended::Lost(error);
            }
            continue;
        }
        tokio::select! {
            _ = stop.changed(), if leaving.is_none() => {
                if *stop.borrow() {
                    let until = Instant::now() + config.waits.stop_grace;
                    leaving = Some(until);
                    leave.as_mut().reset(until);
                }
            }
            _ = &mut leave, if leaving.is_some() => {
                let _ = socket.close(None).await;
                return Ended::Stopped;
            }
            _ = pings.tick() => {
                if let Err(error) = socket.send(Message::Ping(Vec::new().into())).await {
                    return Ended::Lost(error.to_string());
                }
            }
            _ = &mut silence => return Ended::Lost("Gateway went quiet".into()),
            message = queue.recv() => {
                let Some(message) = message else { return Ended::Stopped };
                if let Err(error) = send(&mut socket, &message).await {
                    *carry = Some(message);
                    return Ended::Lost(error);
                }
            }
            frame = socket.next() => {
                silence.as_mut().reset(Instant::now() + SILENCE);
                match frame {
                    Some(Ok(Message::Text(text))) => match serde_json::from_str::<FromGateway>(&text) {
                        Ok(FromGateway::Job(job)) if leaving.is_none() => shared.take(job),
                        Ok(FromGateway::Job(job)) => shared.ignore(&job, "the runner is stopping"),
                        Ok(FromGateway::Unknown) => {}
                        Err(error) => (shared.on_event)(Event::JobIgnored {
                            job_id: String::new(),
                            reason: format!("a message that is not a job: {error}"),
                        }),
                    },
                    Some(Ok(Message::Close(frame))) => {
                        let reason = frame
                            .map(|frame| frame.reason.to_string())
                            .filter(|reason| !reason.is_empty())
                            .unwrap_or_else(|| "Gateway closed the connection".into());
                        return Ended::Lost(reason);
                    }
                    Some(Ok(_)) => {}
                    Some(Err(error)) => return Ended::Lost(error.to_string()),
                    None => return Ended::Lost("the connection closed".into()),
                }
            }
        }
    }
}
