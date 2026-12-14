// Local-only encrypted audience test. Both endpoints bind to loopback; no remote URL.
use super::*;
use tokio::task::JoinSet;
use wtransport::{ClientConfig, endpoint::ConnectOptions};

fn update_count() -> Result<usize> {
    // One new position per second. All bundled passages exceed 90 characters.
    let updates: usize = env::var("RACE_UPDATES")
        .unwrap_or_else(|_| "8".into())
        .parse()?;
    ensure!((8..=90).contains(&updates));
    Ok(updates)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "manual local load test"]
async fn loopback_audience() -> Result<()> {
    let n: usize = env::var("RACERS")
        .unwrap_or_else(|_| "128".into())
        .parse()?;
    ensure!((1..=MAX).contains(&n));
    let updates = update_count()?;
    let identity = Identity::self_signed(["127.0.0.1"])?;
    let pin = identity.certificate_chain().as_slice()[0].hash();
    let (server, _io) = race_endpoint(race_config(race_socket("127.0.0.1:0")?, identity)).await?;
    let delay = 6 + n as u64 / 500;
    let start = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() + delay;
    let event = Event::at(n, start)?;
    ensure!(updates < event.text.len());
    let server_port = server.local_addr()?.port();
    let race = event.clone();
    let permits = Arc::new(tokio::sync::Semaphore::new(n));
    let capacity = permits.clone();
    let listener = tokio::spawn(async move {
        let lobby = Shared::default();
        loop {
            let incoming = server.accept().await;
            let Ok(slot) = permits.clone().try_acquire_owned() else {
                continue;
            };
            tokio::spawn(play(
                incoming,
                lobby.clone(),
                true,
                Some(race.clone()),
                slot,
            ));
        }
    });
    // Use a different process so client CPU and allocations stay out of server metrics.
    eprintln!("binary v{STREAM_EVENT}: {updates} updates per player");
    let mut child = std::process::Command::new(std::env::current_exe()?)
        .args([
            "--ignored",
            "--exact",
            "event::load::audience_clients",
            "--nocapture",
        ])
        .env("RACERS", n.to_string())
        .env("RACE_UPDATES", updates.to_string())
        .env("TEST_PORT", server_port.to_string())
        .env("TEST_PIN", serde_json::to_string(pin.as_ref())?)
        .env("TEST_START", start.to_string())
        .spawn()?;
    if delay >= 11 {
        tokio::time::sleep_until((event.start - Duration::from_secs(10)).into()).await;
        let idle = cpu_time();
        tokio::time::sleep_until(event.start.into()).await;
        if let (Some(before), Some(after)) = (idle, cpu_time()) {
            eprintln!(
                "server CPU seconds during last ten lobby seconds: {:.3}",
                after - before
            );
        }
    } else {
        tokio::time::sleep_until(event.start.into()).await;
    }
    let cpu = cpu_time();
    tokio::time::sleep_until((event.start + Duration::from_secs(updates as u64)).into()).await;
    let simultaneous = n - capacity.available_permits();
    let admitted = event.joined.load(Relaxed) as usize;
    let progressed = event
        .slots
        .iter()
        .filter(|s| s.load(Relaxed) as usize == updates)
        .count();

    if let (Some(before), Some(after)) = (cpu, cpu_time()) {
        eprintln!(
            "server CPU seconds during first {updates} race seconds: {:.3}",
            after - before
        );
    }
    let success = loop {
        if let Some(status) = child.try_wait()? {
            break status.success();
        }
        if event.start.elapsed() > Duration::from_secs(updates as u64 + 22) {
            child.kill()?;
            child.wait()?;
            anyhow::bail!("client timeout");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    listener.abort();
    let memory = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let finished = event.finished.load(Relaxed) as usize;
    eprintln!(
        "requested={n} admitted={admitted} active_at_{updates}s={simultaneous} final_progress={progressed} finished={finished} server {}",
        memory
            .lines()
            .find(|l| l.starts_with("VmHWM:"))
            .unwrap_or("")
    );
    ensure!(success && admitted == n && simultaneous == n && finished == n);
    Ok(())
}

// Linux user and system ticks for this process, excluding the load generator.
fn cpu_time() -> Option<f64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace().skip(11);
    let user = fields.next()?.parse::<u64>().ok()?;
    let system = fields.next()?.parse::<u64>().ok()?;
    let hz = std::process::Command::new("getconf")
        .arg("CLK_TCK")
        .output()
        .ok()?;
    Some(
        (user + system) as f64
            / std::str::from_utf8(&hz.stdout)
                .ok()?
                .trim()
                .parse::<f64>()
                .ok()?,
    )
}

async fn read_state(rx: &mut wtransport::RecvStream) -> Result<Vec<u8>> {
    let len = rx.read_u16_le().await? as usize;
    // Header, audience counts and exactly two player records.
    ensure!((30..=285).contains(&len));
    let mut frame = vec![0; len];
    rx.read_exact(&mut frame).await?;
    ensure!(frame[0] == 1 && frame[2..4] == [1, 2]);
    Ok(frame)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
#[ignore = "spawned by loopback_audience"]
async fn audience_clients() -> Result<()> {
    let n: usize = env::var("RACERS")?.parse()?;
    ensure!((1..=MAX).contains(&n));
    let updates = update_count()?;
    let port: u16 = env::var("TEST_PORT")?.parse()?;
    let seconds: u64 = env::var("TEST_START")?.parse()?;
    let start = Instant::now()
        + (UNIX_EPOCH + Duration::from_secs(seconds)).duration_since(SystemTime::now())?;
    let url = format!("https://127.0.0.1:{port}/event/{seconds}");
    let pin = wtransport::tls::Sha256Digest::new(serde_json::from_str(&env::var("TEST_PIN")?)?);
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

        jobs.spawn(async move {
            let permit = gate.acquire().await?;
            let options = ConnectOptions::builder(&uri)
                .add_header("origin", "http://localhost:18793")
                .build();
            let conn = Box::pin(endpoint.connect(options)).await?;
            let (mut tx, mut rx) = conn.open_bi().await?.await?;
            tx.write_all(&[STREAM_EVENT]).await?;
            let initial = read_state(&mut rx).await?;
            ensure!(initial[1] == 2 && initial[10..14] != [0; 4]);
            let finish = (initial.len() - 30) as u8;
            ensure!(finish as usize > updates);
            drop(initial);
            let joined = began.elapsed();
            drop(permit);
            let send_at = start + Duration::from_millis(200 + (i % 500) as u64);
            let mut response = Duration::ZERO;
            let mut sent = 0;
            let mut received = 0;
            let mut previous = 0;
            let mut frame = [0; 10];
            let mut filled = 0;
            loop {
                let deadline = if sent < updates {
                    send_at + Duration::from_secs(sent as u64)
                } else {
                    start + Duration::from_secs(updates as u64 + 2)
                };
                tokio::select! {
                    _ = tokio::time::sleep_until(deadline.into()) => {
                        if sent == updates { break }
                        sent += 1;
                        tx.write_all(&[sent as u8]).await?;
                    }
                    // read() is cancellation safe even when a send timer wins.
                    result = AsyncReadExt::read(&mut rx, &mut frame[filled..]) => {
                        let size = result?;
                        ensure!(size != 0);
                        filled += size;
                        if filled != frame.len() { continue; }
                        filled = 0;
                        let serial = u16::from_le_bytes([frame[2], frame[3]]) & 0x3fff;
                        ensure!(frame[..2] == [8,0] && serial > previous);
                        previous = serial;
                        ensure!(received < sent && frame[4] as usize == received + 1);
                        response += (send_at + Duration::from_secs(received as u64)).elapsed();
                        received += 1;
                    }
                    msg = conn.receive_datagram() => {
                        // Idle refreshes must never count as reliable echoes.
                        ensure!(msg?.len() == 8);
                    }
                }
            }
            ensure!(received == updates && filled == 0);
            // All clients cross the line together on the reliable control stream.
            tx.write_all(&[finish]).await?;
            let result = read_state(&mut rx).await?;
            ensure!(result.len() == 30 && result[1] == 3 && result[19] == finish);
            let place = u32::from_le_bytes(result[14..18].try_into()?) as usize;
            ensure!((1..=n).contains(&place));
            Ok::<_, anyhow::Error>((joined, received, response, place))
        });
    }
    tokio::time::sleep_until((start + Duration::from_secs(updates as u64)).into()).await;
    let mut places = vec![false; n];
    let mut times = Vec::new();
    let mut response = Duration::ZERO;
    let mut received = 0;
    let mut failures = 0;
    timeout(Duration::from_secs(12), async {
        while let Some(job) = jobs.join_next().await {
            match job {
                Ok(Ok((time, packets, latency, place))) => {
                    assert!(!places[place - 1], "duplicate place {place}");
                    places[place - 1] = true;
                    times.push(time);
                    response += latency;
                    received += packets;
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
    times.sort_unstable();
    eprintln!(
        "mean scheduled position to first echo: {:?}",
        response.checked_div(received as u32)
    );
    eprintln!(
        "requested={n} confirmed_finishes={} failures={failures} ordered_echoes={received}/{} p95_join_from_launch={:?}",
        times.len(),
        updates * n,
        times.get(times.len() * 95 / 100),
    );
    ensure!(times.len() == n && received == n * updates);
    Ok(())
}
