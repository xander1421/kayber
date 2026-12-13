// Local-only encrypted audience test. Both endpoints bind to loopback; no remote URL.
use super::*;
use std::sync::atomic::AtomicUsize;
use tokio::{io::AsyncBufReadExt, io::BufReader, task::JoinSet};
use wtransport::{ClientConfig, endpoint::ConnectOptions};

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
#[ignore = "manual local load test"]
async fn loopback_audience() -> Result<()> {
    let n: usize = env::var("RACERS")
        .unwrap_or_else(|_| "128".into())
        .parse()?;
    ensure!((1..=20000).contains(&n));
    let identity = Identity::self_signed(["127.0.0.1"])?;
    let pin = identity.certificate_chain().as_slice()[0].hash();
    let server = Endpoint::server(
        ServerConfig::builder()
            .with_bind_socket(race_socket("127.0.0.1:0")?)
            .with_identity(identity)
            .build(),
    )?;
    let delay = 6 + n as u64 / 300;
    let start = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() + delay;
    let event = Event::at(n, start)?;
    let url = format!("https://{}/{}", server.local_addr()?, event.path);
    let race = event.clone();
    let permits = Arc::new(tokio::sync::Semaphore::new(n));
    let active = Arc::new(AtomicUsize::new(0));
    let live = active.clone();
    let listener = tokio::spawn(async move {
        let lobby = Shared::default();
        loop {
            let incoming = server.accept().await;
            let Ok(slot) = permits.clone().try_acquire_owned() else {
                continue;
            };
            let session = play(incoming, lobby.clone(), true, Some(race.clone()));
            let count = live.clone();
            tokio::spawn(async move {
                let _slot = slot;
                count.fetch_add(1, Relaxed);
                let _ = session.await;
                count.fetch_sub(1, Relaxed);
            });
        }
    });
    let mut jobs = JoinSet::new();
    let began = Instant::now();
    let gate = Arc::new(tokio::sync::Semaphore::new(32));
    let mut clients = Vec::new();
    for i in 0..n {
        if i % 64 == 0 {
            clients.push(Arc::new(Endpoint::client(
                ClientConfig::builder()
                    .with_bind_address("127.0.0.1:0".parse()?)
                    .with_server_certificate_hashes([pin.clone()])
                    .build(),
            )?));
        }
        let endpoint = clients.last().unwrap().clone();
        let gate = gate.clone();
        let uri = url.clone();
        let start = event.start;
        jobs.spawn(async move {
            let permit = gate.acquire().await?;
            let options = ConnectOptions::builder(&uri)
                .add_header("origin", "http://localhost:18793")
                .build();
            let conn = endpoint.connect(options).await?;
            let (mut tx, rx) = conn.open_bi().await?.await?;
            tx.write_all(&[1]).await?;
            let mut reader = BufReader::new(rx);
            let mut state = String::new();
            ensure!(reader.read_line(&mut state).await? > 0);
            ensure!(state.contains("\"crowd\""));
            let joined = began.elapsed();
            drop(permit);
            let send_at = start + Duration::from_millis(200 + (i % 500) as u64);
            let mut seen = [false; 8];
            let mut sent = 0;
            let mut updates = 0;
            loop {
                let deadline = if sent < 8 {
                    send_at + Duration::from_secs(sent)
                } else {
                    start + Duration::from_secs(10)
                };
                tokio::select! {
                  _ = tokio::time::sleep_until(deadline.into())=>{
                     if sent==8 {break}
                     sent+=1;
                     conn.send_datagram(&[1,sent as u8,0,sent as u8])?;
                  }
                  msg=conn.receive_datagram()=>{
                     let bytes=msg?;
                     ensure!(bytes.len()==13);
                     let pos=bytes[3] as usize;
                     if (1..=8).contains(&pos) {seen[pos-1]=true}
                     if pos>0 {updates+=1;}
                  }
                }
            }
            Ok::<_, anyhow::Error>((joined, seen.into_iter().filter(|p| *p).count(), updates))
        });
    }
    tokio::time::sleep_until((event.start + Duration::from_secs(8)).into()).await;
    let simultaneous = active.load(Relaxed);
    let admitted = event.joined.load(Relaxed) as usize;
    let progressed = event.slots.iter().filter(|s| s.load(Relaxed) == 8).count();
    let memory = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let mut times = Vec::new();
    let mut distinct = 0;
    let mut received = 0;
    let mut failures = 0;
    timeout(Duration::from_secs(12), async {
        while let Some(job) = jobs.join_next().await {
            match job {
                Ok(Ok((time, seen, updates))) => {
                    times.push(time);
                    distinct += seen;
                    received += updates;
                }
                err => {
                    if failures == 0 {
                        eprintln!("first client error: {err:?}");
                    }
                    failures += 1;
                }
            }
        }
    })
    .await?;
    listener.abort();
    times.sort_unstable();
    eprintln!(
        "requested={n} admitted={admitted} active_at_8s={simultaneous} completed_test={} failures={failures} final_progress={progressed} echoed_positions={distinct}/{} datagrams_received={received} p95_join_from_launch={:?} {}",
        times.len(),
        8 * n,
        times.get(times.len() * 95 / 100),
        memory
            .lines()
            .find(|l| l.starts_with("VmHWM:"))
            .unwrap_or("")
    );
    ensure!(admitted == n && simultaneous == n && times.len() == n && distinct * 100 >= n * 8 * 99);
    Ok(())
}
