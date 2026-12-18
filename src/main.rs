mod capture;
mod decoder;
mod offline;

use anyhow::{Context, Result, ensure};
use capture::{Source, Window};
use chrono::Local;
use clap::{Parser, ValueEnum};
use decoder::Decoder;
use std::{
    fs::{self, File},
    io::Write,
    path::PathBuf,
    time::{Duration, Instant},
};
use tokio::{
    signal::unix::{SignalKind, signal},
    sync::{mpsc, watch},
    task::JoinSet,
};

const RATE: usize = 16000;
fn duration_ms(bytes: usize) -> u64 {
    (bytes * 1000 / (2 * RATE)) as u64
}

#[derive(Clone, Copy, Debug, ValueEnum, PartialEq, Eq)]
enum Backend {
    Auto,
    Npu,
    Cpu,
}
impl Backend {
    fn name(self) -> &'static str {
        match self {
            Self::Npu => "npu",
            Self::Cpu => "cpu",
            Self::Auto => "auto",
        }
    }
}
#[derive(Clone, Copy, ValueEnum)]
enum Action {
    Record,
    Check,
    Devices,
}

/// Offline microphone and playback transcription. Press Ctrl+C to finish.
#[derive(Parser)]
#[command(version)]
struct Args {
    #[arg(value_enum, default_value = "record")]
    action: Action,
    /// Auto tries the AMD NPU first and retries failed speech on CPU.
    #[arg(long, value_enum, default_value = "auto")]
    backend: Backend,
    /// Two-letter Whisper language code, e.g. en or fr.
    #[arg(long, default_value = "auto")]
    language: String,
    /// Microphone PipeWire node name or serial.
    #[arg(long, default_value = "auto")]
    mic: String,
    /// Playback PipeWire node name or serial.
    #[arg(long, default_value = "auto")]
    sink: String,
    /// New transcript file. Defaults to transcripts/ beside the executable.
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// Stop automatically after N seconds.
    #[arg(long,value_parser=clap::value_parser!(u32).range(1..))]
    seconds: Option<u32>,
}

fn timestamp(ms: u64) -> String {
    let s = ms / 1000;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

fn append(file: &mut File, text: &str) -> Result<()> {
    writeln!(file, "{text}\n")?;
    file.sync_data()?;
    Ok(())
}

#[derive(Default)]
struct Timeline {
    through: [u64; 2],
    pending: Vec<(u64, String)>,
}

impl Timeline {
    // Independent pause boundaries can put the second source slightly behind.
    fn ready(&mut self, source: Source, through: u64) -> impl Iterator<Item = (u64, String)> {
        self.through[source as usize] = through;
        let limit = self.through[0].min(self.through[1]);
        self.pending.sort_by_key(|row| row.0);
        let count = self.pending.partition_point(|(ms, _)| *ms <= limit);
        self.pending.drain(..count)
    }
}

async fn consume(
    mut queue: mpsc::Receiver<Window>,
    decoder: &mut Decoder,
    file: &mut File,
) -> Result<()> {
    let mut timeline = Timeline::default();
    while let Some(Window {
        source,
        start,
        audio,
    }) = queue.recv().await
    {
        let label = source.label();
        let mut through = start;
        if let Some(pcm) = audio {
            let backend = decoder.active;
            let lines = decoder.decode(&pcm).await?;
            if decoder.active != backend {
                timeline
                    .pending
                    .push((start, format!("> {} · Switched to CPU.", timestamp(start))));
            }
            for (offset, text) in lines {
                let ms = start + offset;
                timeline
                    .pending
                    .push((ms, format!("**{} · {label}**  \n{text}", timestamp(ms))));
            }
            through += duration_ms(pcm.len());
        } else {
            timeline.pending.push((
                start,
                format!(
                    "> {} · {label} interrupted. Retrying capture.",
                    timestamp(start)
                ),
            ));
        }
        for (_, line) in timeline.ready(source, through) {
            append(file, &line)?;
        }
    }
    for (_, line) in timeline.pending {
        append(file, &line)?;
    }
    Ok(())
}

async fn record(args: Args, decoder: &mut Decoder, file: &mut File) -> Result<()> {
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    let mut hangup = signal(SignalKind::hangup())?;
    let (stop, rx) = watch::channel(false);
    let (tx, queue) = mpsc::channel(24);
    let mut sources = JoinSet::new();
    let origin = Instant::now();
    for (source, target) in [(Source::Mic, args.mic), (Source::Sink, args.sink)] {
        sources.spawn(capture::capture(
            source,
            target,
            tx.clone(),
            origin,
            rx.clone(),
        ));
    }
    drop(tx);
    let deadline = tokio::time::sleep(Duration::from_secs(args.seconds.unwrap_or(u32::MAX) as u64));
    let writer = consume(queue, decoder, file);
    tokio::pin!(writer);
    let first = tokio::select! {
        _ = interrupt.recv() => None,
        _ = terminate.recv() => None,
        _ = hangup.recv() => None,
        _ = deadline => None,
        ended = sources.join_next() => ended,
        result = &mut writer => {
            result?;
            while let Some(res) = sources.join_next().await {res??;}
            return Ok(());
        }
    };
    stop.send_replace(true);
    eprintln!("Stopping capture and finishing pending speech…");
    writer.await?;
    if let Some(res) = first {
        res??;
    }
    while let Some(res) = sources.join_next().await {
        res??;
    }
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args = Args::parse();
    offline::restrict()?;
    if matches!(args.action, Action::Devices) {
        ensure!(
            std::process::Command::new("wpctl")
                .args(["status", "--name"])
                .status()?
                .success(),
            "wpctl failed"
        );
        return Ok(());
    }
    ensure!(
        args.language == "auto"
            || (args.language.len() <= 3
                && !args.language.is_empty()
                && args.language.bytes().all(|c| c.is_ascii_lowercase())),
        "use a language code such as en or fr"
    );
    let exe = std::env::current_exe()?;
    let root = exe.parent().context("missing installation directory")?;
    let output = args.output.as_ref().map(std::path::absolute).transpose()?;
    std::env::set_current_dir(root.join(".local")).context("run ./setup first")?;
    let mut decoder = Decoder::new(args.backend, &args.language).await?;
    eprintln!(
        "Loaded {} encoder. Offline mode enabled.",
        decoder.active.name().to_uppercase()
    );
    if matches!(args.action, Action::Check) {
        return decoder::check(&mut decoder).await;
    }
    let now = Local::now();
    let path = output.unwrap_or_else(|| {
        root.join("transcripts")
            .join(now.format("%Y-%m-%d_%H-%M-%S.md").to_string())
    });
    fs::create_dir_all(path.parent().context("invalid output path")?)?;
    let mut file =
        File::create_new(&path).with_context(|| format!("creating new file {}", path.display()))?;
    append(
        &mut file,
        &format!(
            "# Meeting · {}\n\nWhisper small · {} encoder · {}",
            now.format("%F %T %:z"),
            decoder.active.name().to_uppercase(),
            args.language
        ),
    )?;
    eprintln!(
        "Recording microphone and playback → {}\nPress Ctrl+C to finish.",
        path.display()
    );
    if let Err(e) = record(args, &mut decoder, &mut file).await {
        append(
            &mut file,
            "> Recording incomplete. See the terminal for details.",
        )?;
        return Err(e);
    }
    append(
        &mut file,
        &format!("---\n\nFinished at {}.", Local::now().format("%T %:z")),
    )?;
    eprintln!("Saved {}", path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interleaved_sources() {
        let mut t = Timeline::default();
        t.pending.push((4200, "mic".into()));
        assert_eq!(t.ready(Source::Mic, 15000).count(), 0);
        t.pending.push((1100, "sink".into()));
        t.pending.push((16000, "later".into()));
        let rows = t
            .ready(Source::Sink, 18000)
            .map(|(_, l)| l)
            .collect::<Vec<_>>();
        assert_eq!(rows, ["sink", "mic"]);
        assert_eq!(t.pending[0].1, "later");
    }
    #[test]
    fn hours_do_not_wrap() {
        assert_eq!(timestamp(90061999), "25:01:01");
    }
}
