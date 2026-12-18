use crate::{RATE, duration_ms};
use anyhow::{Context, Result, bail, ensure};
use std::{
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{
    io::AsyncReadExt,
    process::Command,
    sync::{mpsc, watch},
    time::{sleep, timeout},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Mic,
    Sink,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Self::Mic => "Microphone",
            Self::Sink => "Speakers",
        }
    }
    async fn resolve(self, target: &str) -> Result<String> {
        if target != "auto" {
            return Ok(target.into());
        }
        let (alias, class) = match self {
            Self::Mic => ("@DEFAULT_AUDIO_SOURCE@", "Audio/Source"),
            Self::Sink => ("@DEFAULT_AUDIO_SINK@", "Audio/Sink"),
        };
        let output = timeout(
            Duration::from_secs(3),
            Command::new("wpctl")
                .args(["inspect", alias])
                .kill_on_drop(true)
                .output(),
        )
        .await??;
        let info = String::from_utf8(output.stdout)?;
        let prop = |name| {
            info.lines()
                .filter_map(|line| line.trim_start_matches([' ', '*']).split_once(" = "))
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.trim_matches('"'))
        };
        ensure!(
            output.status.success() && prop("media.class").is_some_and(|v| v.starts_with(class)),
            "no default {class}. Check wpctl status"
        );
        Ok(prop("node.name")
            .context("missing PipeWire node name")?
            .into())
    }

    fn command(self, target: &str) -> Command {
        let properties = format!(
            r#"{{"media.name":"Duplex {}","application.name":"Duplex","node.dont-fallback":true,"node.linger":true,"stream.capture.sink":{}}}"#,
            self.label(),
            self == Self::Sink
        );
        let mut cmd = Command::new("pw-record");
        cmd.args([
            "--raw",
            "--rate=16000",
            "--format=s16",
            "--channels=1",
            "--channel-map=mono",
            &format!("--target={target}"),
            &format!("--properties={properties}"),
            "-",
        ])
        .process_group(0)
        .stdout(Stdio::piped())
        .kill_on_drop(true);
        cmd
    }
}

pub struct Window {
    pub source: Source,
    pub start: u64,
    pub audio: Option<Vec<u8>>,
}

// Find a quiet 100 ms interval and cut at its midpoint without discarding samples.
fn cut(pcm: &[u8]) -> usize {
    let width = RATE * 2 / 10;
    let i = (120..150)
        .rev()
        .min_by_key(|i| {
            pcm[i * width..(i + 1) * width]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| i16::from_le_bytes([pair[0], pair[1]]).unsigned_abs() as u64)
                .sum::<u64>()
        })
        .unwrap();
    i * width + width / 2
}

fn submit(queue: &mpsc::Sender<Window>, item: Window) -> Result<()> {
    queue.try_send(item).map_err(|e| match e {
        mpsc::error::TrySendError::Full(_) => {
            anyhow::anyhow!("transcription fell several minutes behind capture")
        }
        mpsc::error::TrySendError::Closed(_) => anyhow::anyhow!("transcriber exited"),
    })
}

async fn stream(
    source: Source,
    target: &str,
    queue: &mpsc::Sender<Window>,
    origin: Instant,
    stop: &mut watch::Receiver<bool>,
) -> Result<()> {
    let device = source.resolve(target).await?;
    if *stop.borrow() {
        return Ok(());
    }
    let mut child = source
        .command(&device)
        .spawn()
        .context("starting pw-record")?;
    let mut stdout = child.stdout.take().unwrap();
    let mut data = [0u8; 6400];
    let mut buf = Vec::with_capacity(31 * RATE);
    let mut start = None;
    let result = loop {
        let n = tokio::select! {
            _ = stop.changed() => break Ok(()),
            read = timeout(Duration::from_secs(6), stdout.read(&mut data)) => match read {
                Ok(Ok(0)) => break Err(anyhow::anyhow!("pw-record disconnected")),
                Ok(Ok(n)) => n,
                Ok(Err(err)) => break Err(err.into()),
                Err(_) => break Err(anyhow::anyhow!("no audio data for six seconds")),
            }
        };
        if start.is_none() {
            eprintln!("{} connected to {device}", source.label());
            start = Some((origin.elapsed().as_millis() as u64).saturating_sub(duration_ms(n)));
        }
        buf.extend_from_slice(&data[..n]);
        if buf.len() >= 30 * RATE {
            let at = cut(&buf);
            let tail = buf.split_off(at);
            let t = start.unwrap();
            submit(
                queue,
                Window {
                    source,
                    start: t,
                    audio: Some(buf),
                },
            )?;
            start = Some(t + duration_ms(at));
            buf = tail;
        }
    };
    let _ = child.kill().await;
    buf.truncate(buf.len() & !1);
    if let Some(t) = start {
        if !buf.is_empty() {
            submit(
                queue,
                Window {
                    source,
                    start: t,
                    audio: Some(buf),
                },
            )?;
        }
    } else if result.is_ok() {
        bail!("no data from {}", source.label());
    }
    result
}

pub async fn capture(
    source: Source,
    target: String,
    queue: mpsc::Sender<Window>,
    origin: Instant,
    mut stop: watch::Receiver<bool>,
) -> Result<()> {
    let mut failures = 0;
    while !*stop.borrow() {
        let since = Instant::now();
        match stream(source, &target, &queue, origin, &mut stop).await {
            Ok(()) => break,
            Err(e) => {
                if since.elapsed() > Duration::from_secs(15) {
                    failures = 0;
                }
                failures += 1;
                if failures >= 4 || *stop.borrow() || queue.capacity() == 0 || queue.is_closed() {
                    return Err(e).with_context(|| format!("{} capture failed", source.label()));
                }
                eprintln!("{} interrupted ({e:#}). Reconnecting…", source.label());
                submit(
                    &queue,
                    Window {
                        source,
                        start: origin.elapsed().as_millis() as u64,
                        audio: None,
                    },
                )?;
                tokio::select! {
                    _ = stop.changed() => break,
                    _ = sleep(Duration::from_secs(1)) => {}
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cut_at_silence() {
        let mut audio = vec![1; RATE * 30];
        audio[RATE * 26..RATE * 26 + RATE / 5].fill(0);
        assert_eq!(cut(&audio), RATE * 26 + RATE / 10);
    }

    #[test]
    fn only_monitor_captures_output() {
        for s in [Source::Mic, Source::Sink] {
            let cmd = s.command("example");
            let args = cmd
                .as_std()
                .get_args()
                .map(|a| a.to_str().unwrap())
                .collect::<Vec<_>>();
            assert!(args.contains(&"--target=example"));
            assert!(args.contains(&"--raw"));
            assert_eq!(
                args.iter()
                    .any(|a| a.contains("\"stream.capture.sink\":true")),
                s == Source::Sink
            );
        }
    }
}
