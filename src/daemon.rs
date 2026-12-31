mod startup;
use crate::{Command, DaemonAction, Request, store::Store};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
pub(crate) use startup::prepare;
use std::{fs, os::unix::fs::FileTypeExt, path::Path, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    sync::{Semaphore, mpsc, oneshot, watch},
    time::timeout,
};

type Reply = Result<Value, String>;
pub type Mailbox = mpsc::WeakSender<Envelope>;
pub enum Envelope {
    Attach(
        String,
        i64,
        oneshot::Sender<Result<crate::attach::Reader, String>>,
    ),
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

// The handshake arms the watch before the first snapshot. Subsequent bytes
// only invalidate that snapshot, so multiple commits can share a refresh.
pub async fn subscribe(home: &Path, actor: &str, auto_start: bool) -> Result<UnixStream> {
    let mut stream = startup::connect(home, auto_start)
        .await?
        .context("daemon unavailable. Run `jobctl daemon start`.")?;
    let request = Request {
        actor: actor.to_owned(),
        command: Command::Subscribe,
    };
    timeout(IO_TIMEOUT, send(&mut stream, serde_json::to_vec(&request)?)).await??;
    let ready = timeout(IO_TIMEOUT, stream.read_u8())
        .await
        .context("dashboard subscription timed out")?
        .context("Dashboard unavailable. After workers finish, run `jobctl daemon stop` and reopen jobctl to upgrade the daemon.")?;
    ensure!(
        ready == 1,
        "too many waiting clients. Close an idle dashboard or inbox waiter and retry."
    );
    Ok(stream)
}

async fn notify(mut stream: UnixStream, mut updates: watch::Receiver<()>) -> Result<()> {
    updates.borrow_and_update();
    stream.write_u8(1).await?;
    loop {
        tokio::select! {
            _ = stream.read_u8() => return Ok(()),
            changed = updates.changed() => changed?,
        }
        // Bound redraws during bursts without postponing delivery indefinitely.
        tokio::time::sleep(Duration::from_millis(50)).await;
        updates.borrow_and_update();
        timeout(IO_TIMEOUT, stream.write_u8(1)).await??;
    }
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
        Command::ReleaseTask { .. } | Command::Defer { .. } | Command::Dispatch { .. } | Command::Launch { .. } | Command::VerifiedLaunch { .. } => {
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

pub async fn serve(home: &Path, limits: crate::Limits) -> Result<()> {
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
    let database = home.join("jobctl.db");
    let mut store = Store::open(&database, limits)?;
    // One independent WAL snapshot per stats query. Keep reports off the
    // writer and bound the backlog even with many concurrent MCP clients.
    let mut reader = Store {
        db: rusqlite::Connection::open_with_flags(
            &database,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?,
        limits: store.limits.clone(),
        metrics: Default::default(),
    };
    let listener =
        UnixListener::bind(&socket).with_context(|| format!("binding {}", socket.display()))?;
    let (tx, mut rx) = mpsc::channel::<Envelope>(64);
    let (updates, watcher) = watch::channel(());
    // The store actor owns the only writer. SQLite never blocks Tokio's event loop.
    let runtime = tokio::runtime::Handle::current();
    let weak = tx.downgrade();
    let initial = store.pending()?;
    let deadline = store.limits.timeout;
    let mut controls = std::collections::HashMap::new();
    let mut feeds = crate::attach::Feeds::default();
    let spawn_jobs =
        move |jobs: Vec<crate::worker::Run>,
              feeds: &mut crate::attach::Feeds,
              controls: &mut std::collections::HashMap<i64, oneshot::Sender<()>>| {
            for job in jobs {
                feeds.register(&job.feed);
                let (cancel, rx) = oneshot::channel();
                controls.insert(job.task, cancel);
                runtime.spawn(job.supervise(weak.clone(), rx, deadline));
            }
        };
    spawn_jobs(initial, &mut feeds, &mut controls);
    let (reports, mut requests) = mpsc::channel::<(Arc<Request>, oneshot::Sender<Reply>)>(8);
    let analytics = std::thread::spawn(move || {
        while let Some((request, reply)) = requests.blocking_recv() {
            if !reply.is_closed() {
                let _ = reply.send(reader.handle(&request).map_err(|e| format!("{e:#}")));
            }
        }
    });
    let actor = std::thread::spawn(move || {
        let refill =
            |store: &mut Store, feeds: &mut crate::attach::Feeds, controls: &mut _| match store
                .pending()
            {
                Ok(jobs) => spawn_jobs(jobs, feeds, controls),
                Err(e) => eprintln!("could not claim jobs: {e:#}"),
            };
        let mut stopping = false;
        while let Some(message) = rx.blocking_recv() {
            match message {
                Envelope::Attach(actor, task, reply) => {
                    let _ = reply.send(feeds.open(&store, &actor, task).map_err(|e| e.to_string()));
                }
                Envelope::Client(request, reply) => {
                    if stopping {
                        let _ = reply.send(Err("daemon is stopping".into()));
                        continue;
                    }
                    if matches!(request.command, Command::Stats { .. }) {
                        if let Err(err) = reports.try_send((request, reply)) {
                            let (_, reply) = err.into_inner();
                            let _ = reply.send(Err("stats reader busy. Retry shortly.".into()));
                        }
                        continue;
                    }
                    let before = store.db.total_changes();
                    let result = store.handle(&request).map_err(|e| format!("{e:#}"));
                    if result.is_ok()
                        && let Command::Cancel { task }
                        | Command::Control {
                            task, retry: false, ..
                        } = request.command
                        && let Some(cancel) = controls.remove(&task)
                    {
                        let _ = cancel.send(());
                    }
                    if result.is_ok()
                        && matches!(
                            request.command,
                            Command::Control { .. }
                                | Command::Retry { .. }
                                | Command::Once { .. }
                                | Command::Cancel { .. }
                                | Command::ReleaseTask { .. }
                                | Command::Dispatch { .. }
                                | Command::Launch { .. }
                                | Command::VerifiedLaunch { .. }
                                | Command::Respond {
                                    action: crate::Decision::Answer | crate::Decision::Revise,
                                    ..
                                }
                                | Command::Answer { .. }
                                | Command::Revise { .. }
                        )
                    {
                        refill(&mut store, &mut feeds, &mut controls);
                    }
                    if result.is_ok() && store.db.total_changes() != before {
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
                        controls.remove(&task);
                        refill(&mut store, &mut feeds, &mut controls);
                    }
                    if result.is_ok() {
                        updates.send_replace(());
                    }
                    let _ = reply.send(result.map(|_| ()));
                }
            }
        }
    });
    eprintln!("jobctl listening on {}", socket.display());
    // Leave capacity for the writes and status requests that unblock waiters.
    let waiters = Arc::new(Semaphore::new(64));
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
                let waiters=waiters.clone();
                clients.spawn(async move{
                    match handle(stream,tx,watcher,waiters).await {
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
    analytics
        .join()
        .map_err(|_| anyhow::anyhow!("stats reader failed"))?;
    drop(lock);
    drop(stopped);
    Ok(())
}

async fn handle(
    mut stream: UnixStream,
    tx: mpsc::Sender<Envelope>,
    mut updates: watch::Receiver<()>,
    waiters: Arc<Semaphore>,
) -> Result<Option<UnixStream>> {
    let data = timeout(IO_TIMEOUT, receive(&mut stream, 2 * 1024 * 1024)).await??;
    let req = Arc::new(serde_json::from_slice::<Request>(&data)?);
    drop(data);
    let wait = match req.command {
        Command::Inbox { wait } => wait.min(86400),
        _ => 0,
    };
    if let Command::Attach { task, snapshot } = req.command {
        let Ok(_permit) = waiters.try_acquire() else {
            send(
                &mut stream,
                serde_json::to_vec(&Reply::Err("too many waiting clients".into()))?,
            )
            .await?;
            return Ok(None);
        };
        let (reply, rx) = oneshot::channel();
        tx.send(Envelope::Attach(req.actor.clone(), task, reply))
            .await
            .map_err(|_| anyhow::anyhow!("store unavailable"))?;
        drop(req);
        drop(tx);
        match rx.await? {
            Ok(reader) => stream_output(stream, reader, snapshot).await?,
            Err(e) => send(&mut stream, serde_json::to_vec(&Reply::Err(e))?).await?,
        }
        return Ok(None);
    }
    if matches!(req.command, Command::Subscribe) {
        let Ok(_permit) = waiters.try_acquire() else {
            stream.write_u8(0).await?;
            return Ok(None);
        };
        drop(req);
        drop(tx);
        notify(stream, updates).await?;
        return Ok(None);
    }
    let _permit = if wait > 0 {
        let Ok(permit) = waiters.try_acquire() else {
            let reply: Reply = Err("too many waiting clients. Retry with `jobctl inbox`.".into());
            send(&mut stream, serde_json::to_vec(&reply)?).await?;
            return Ok(None);
        };
        Some(permit)
    } else {
        None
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

async fn stream_output(
    mut stream: UnixStream,
    mut reader: crate::attach::Reader,
    snapshot: bool,
) -> Result<()> {
    let mut last = 0;
    loop {
        let batch: Vec<_> = reader
            .borrow_and_update()
            .iter()
            .filter(|v| v["seq"].as_u64().unwrap() > last)
            .cloned()
            .collect();
        if let Some(end) = batch.last() {
            last = end["seq"].as_u64().unwrap();
            let bytes = serde_json::to_vec(&Reply::Ok(Value::Array(batch)))?;
            timeout(IO_TIMEOUT, send(&mut stream, bytes)).await??;
        }
        if snapshot {
            break;
        }
        tokio::select! {
            _=stream.read_u8()=>return Ok(()),
            next=reader.changed()=>if next.is_err(){break;}
        }
    }
    timeout(
        IO_TIMEOUT,
        send(&mut stream, serde_json::to_vec(&Reply::Ok(Value::Null))?),
    )
    .await??;
    Ok(())
}

pub async fn attach(
    home: &Path,
    actor: String,
    auto: bool,
    task: i64,
    snapshot: bool,
    machine: bool,
) -> Result<()> {
    use std::io::Write;
    let mut stream = startup::connect(home, auto)
        .await?
        .context("daemon unavailable")?;
    let request = Request {
        actor,
        command: Command::Attach { task, snapshot },
    };
    timeout(IO_TIMEOUT, send(&mut stream, serde_json::to_vec(&request)?)).await??;
    let mut last = 0;
    loop {
        let frame = receive(&mut stream, 1024 * 1024)
            .await
            .context("output stream closed. Check the daemon version and task history")?;
        let reply = serde_json::from_slice::<Reply>(&frame)?.map_err(anyhow::Error::msg)?;
        if reply.is_null() {
            return Ok(());
        }
        let mut out = std::io::stdout().lock();
        for row in reply.as_array().context("invalid attachment data")? {
            let seq = row["seq"].as_u64().context("missing sequence")?;
            if machine {
                writeln!(out, "{row}")?;
            } else {
                if seq > last + 1 {
                    writeln!(out, "… {} earlier events omitted", seq - last - 1)?;
                }
                writeln!(
                    out,
                    "{}  {}{}",
                    crate::output::field(row, "kind"),
                    crate::output::clean(row["text"].as_str().unwrap_or("")),
                    if row["truncated"] == true { "…" } else { "" }
                )?;
            }
            last = seq;
        }
        out.flush()?;
    }
}
