mod startup;
use crate::{Command, DaemonAction, Request, store::Store};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{fs, os::unix::fs::FileTypeExt, path::Path, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    sync::{mpsc, oneshot, watch},
    time::timeout,
};

type Reply = Result<Value, String>;
pub type Mailbox = mpsc::WeakSender<Envelope>;
pub enum Envelope {
    Client(Arc<Request>, oneshot::Sender<Reply>),
    Update(
        i64,
        String,
        crate::worker::Progress,
        oneshot::Sender<Result<(), String>>,
    ),
}
const IO_TIMEOUT: Duration = Duration::from_secs(10);

// One request per connection. Length prefix prevents unbounded reads.
async fn receive(stream: &mut UnixStream, max: usize) -> Result<Vec<u8>> {
    let len = stream.read_u32().await? as usize;
    ensure!(len <= max, "frame too large");
    let mut bytes = vec![0; len];
    stream.read_exact(&mut bytes).await?;
    Ok(bytes)
}

async fn send(stream: &mut UnixStream, data: Vec<u8>) -> Result<()> {
    stream.write_u32(u32::try_from(data.len())?).await?;
    stream.write_all(&data).await?;
    Ok(())
}

pub async fn call(home: &Path, request: Request, auto_start: bool) -> Result<Value> {
    let start = match request.command {
        Command::Daemon { action } => matches!(action, DaemonAction::Start),
        _ => auto_start,
    };
    let Some(mut stream) = startup::connect(home, start).await? else {
        if matches!(request.command, Command::Daemon { .. }) {
            return Ok(serde_json::json!({"status":"stopped"}));
        }
        anyhow::bail!(
            "daemon unavailable in '{}'. Run `jobctl serve` with the same JOBCTL_HOME.",
            home.display()
        );
    };
    let wait = match request.command {
        Command::Inbox { wait } => wait,
        _ => 0,
    };
    timeout(IO_TIMEOUT, send(&mut stream, serde_json::to_vec(&request)?)).await??;
    let frame = timeout(
        IO_TIMEOUT + Duration::from_secs(wait),
        receive(&mut stream, 8 * 1024 * 1024),
    )
    .await
    .context("daemon response timed out. Check `jobctl board` before retrying.")?
    .with_context(|| match request.command {
        Command::Dispatch { .. } | Command::Launch { .. } => {
            "dispatch response lost. Check `jobctl runs` and restart outdated daemons before retrying."
        }
        Command::Daemon { .. } => "No daemon response. If upgrading from v0.1, stop the old foreground daemon with Ctrl+C.",
        Command::Workspace { .. } => "Dashboard unavailable. After workers finish, run `jobctl daemon stop` and reopen jobctl to upgrade the daemon.",
        Command::Live => "Live view unavailable. Restart the daemon with the updated jobctl serve.",
        Command::Respond { .. } => "Response lost. Check history and restart outdated daemons.",
        _ => "daemon connection lost",
    })?;
    let reply = serde_json::from_slice::<Reply>(&frame)?.map_err(anyhow::Error::msg)?;
    if matches!(
        request.command,
        Command::Daemon {
            action: DaemonAction::Stop
        }
    ) {
        // The listener releases this stream after unlinking the socket.
        ensure!(
            timeout(IO_TIMEOUT, stream.read(&mut [0])).await?? == 0,
            "unexpected data after shutdown"
        );
    }
    Ok(reply)
}

pub async fn serve(home: &Path) -> Result<()> {
    startup::prepare(home)?;
    let lock = fs::File::options()
        .create(true)
        .write(true)
        .truncate(false)
        .open(home.join("jobctl.lock"))?;
    lock.try_lock()
        .context("jobctl is already running in this directory")?;
    let socket = home.join("jobctl.sock");
    if let Ok(meta) = socket.symlink_metadata() {
        ensure!(
            meta.file_type().is_socket(),
            "refusing to replace a non-socket"
        );
        fs::remove_file(&socket)?;
    }
    let mut store = Store::open(&home.join("jobctl.db"))?;
    let listener =
        UnixListener::bind(&socket).with_context(|| format!("binding {}", socket.display()))?;
    let (tx, mut rx) = mpsc::channel::<Envelope>(64);
    let (updates, watcher) = watch::channel(());
    // The store actor owns the only writer. SQLite never blocks Tokio's event loop.
    let runtime = tokio::runtime::Handle::current();
    let weak = tx.downgrade();
    let spawn_jobs = move |jobs: Vec<crate::worker::Run>| {
        for job in jobs {
            runtime.spawn(job.supervise(weak.clone()));
        }
    };
    spawn_jobs(store.pending(true)?);
    let actor = std::thread::spawn(move || {
        let mut stopping = false;
        while let Some(message) = rx.blocking_recv() {
            match message {
                Envelope::Client(request, reply) => {
                    if stopping {
                        let _ = reply.send(Err("daemon is stopping".into()));
                        continue;
                    }
                    let result = store.handle(&request).map_err(|e| format!("{e:#}"));
                    if result.is_ok()
                        && matches!(
                            request.command,
                            Command::Dispatch { .. }
                                | Command::Launch { .. }
                                | Command::Respond {
                                    action: crate::Decision::Answer | crate::Decision::Revise,
                                    ..
                                }
                                | Command::Answer { .. }
                                | Command::Revise { .. }
                        )
                    {
                        match store.pending(false) {
                            Ok(jobs) => spawn_jobs(jobs),
                            Err(e) => eprintln!("could not claim jobs: {e:#}"),
                        }
                    }
                    if result.is_ok()
                        && matches!(
                            request.command,
                            Command::Assign(_)
                                | Command::Start { .. }
                                | Command::Ask { .. }
                                | Command::Respond { .. }
                                | Command::Answer { .. }
                                | Command::Submit { .. }
                                | Command::Revise { .. }
                                | Command::Approve { .. }
                                | Command::Dispatch { .. }
                                | Command::Launch { .. }
                        )
                    {
                        updates.send_replace(());
                    }
                    stopping = result.is_ok()
                        && matches!(
                            request.command,
                            Command::Daemon {
                                action: DaemonAction::Stop
                            }
                        );
                    let _ = reply.send(result);
                }
                Envelope::Update(task, id, progress, reply) => {
                    let result = store
                        .progress(task, &id, progress)
                        .map_err(|e| format!("{e:#}"));
                    if matches!(result, Ok(true)) {
                        updates.send_replace(());
                    }
                    let _ = reply.send(result.map(|_| ()));
                }
            }
        }
    });
    eprintln!("jobctl listening on {}", socket.display());
    let mut clients = tokio::task::JoinSet::new();
    let shutdown = tokio::signal::ctrl_c();
    tokio::pin!(shutdown);
    let stopped = loop {
        tokio::select! {
            _=&mut shutdown=>break None,
            _=tx.closed()=>anyhow::bail!("store actor stopped"),
            Some(client) = clients.join_next() => {
                if let Ok(Some(stream)) = client {
                    break Some(stream);
                }
            },
            incoming=listener.accept(), if clients.len() < 128 => {
                let (stream,_)=incoming?;
                let tx=tx.clone();
                let watcher=watcher.clone();
                clients.spawn(async move{
                    match handle(stream,tx,watcher).await {
                        Ok(stop) => stop,
                        Err(e) => {
                            eprintln!("connection: {e:#}");
                            None
                        }
                    }
                });
            }
        }
    };
    fs::remove_file(socket)?;
    drop(tx);
    clients.shutdown().await;
    // Supervisors hold weak senders, so an idle worker cannot stall shutdown.
    actor
        .join()
        .map_err(|_| anyhow::anyhow!("store actor failed"))?;
    drop(lock);
    drop(stopped);
    Ok(())
}

async fn handle(
    mut stream: UnixStream,
    tx: mpsc::Sender<Envelope>,
    mut updates: watch::Receiver<()>,
) -> Result<Option<UnixStream>> {
    let data = timeout(IO_TIMEOUT, receive(&mut stream, 2 * 1024 * 1024)).await??;
    let req = Arc::new(serde_json::from_slice::<Request>(&data)?);
    drop(data);
    let wait = match req.command {
        Command::Inbox { wait } => wait.min(86400),
        _ => 0,
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(wait);
    let reply = loop {
        // Subscribe before reading so a commit between the read and sleep cannot be lost.
        updates.borrow_and_update();
        let (answer, rx) = oneshot::channel();
        tx.send(Envelope::Client(req.clone(), answer))
            .await
            .map_err(|_| anyhow::anyhow!("store unavailable"))?;
        let result = rx.await?;
        if wait == 0
            || !result
                .as_ref()
                .is_ok_and(|v| v.as_array().is_some_and(Vec::is_empty))
        {
            break result;
        }
        tokio::select! {
            update=updates.changed()=>{update?;}
            _=tokio::time::sleep_until(deadline)=>break result,
            // A readiness hint can be stale. Wait for actual EOF or extra input.
            _=stream.read_u8()=>return Ok(None),
        }
    };
    let sent = timeout(IO_TIMEOUT, send(&mut stream, serde_json::to_vec(&reply)?)).await;
    if reply.is_ok()
        && matches!(
            req.command,
            Command::Daemon {
                action: DaemonAction::Stop
            }
        )
    {
        // A disconnected caller must not leave the store stuck in shutdown.
        return Ok(Some(stream));
    }
    sent??;
    Ok(None)
}
