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
#[derive(Clone, Copy, Debug, ValueEnum, PartialEq, Eq)]
enum Model {
    Small,
    #[value(name = "large-v3-turbo", alias = "turbo")]
    Turbo,
    Parakeet,
}

impl Model {
    fn name(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Turbo => "large-v3-turbo",
            Self::Parakeet => "parakeet",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Small => "Whisper small",
            Self::Turbo => "Whisper large-v3-turbo",
            Self::Parakeet => "Parakeet TDT v3",
        }
    }

    fn weights(self) -> String {
        if self == Self::Parakeet {
            return "parakeet/model".into();
        }
        format!("ggml-{}.bin", self.name())
    }

    fn encoder(self) -> String {
        format!("ggml-{}-encoder-vitisai.rai", self.name())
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
    /// Local speech model. "turbo" is short for large-v3-turbo.
    #[arg(long, value_enum, default_value = "small")]
    model: Model,
    /// Whisper language code, including Turbo fallback. Parakeet auto-detects.
    #[arg(long, default_value = "auto")]
    language: String,
    /// Microphone PipeWire node name or serial.
    #[arg(long, default_value = "auto")]
    mic: String,
    /// Playback PipeWire node name or serial.
    #[arg(long, default_value = "auto")]
    sink: String,
    /// New transcript file. Defaults to ~/Documents/duplex/.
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
    write!(file, "{text}")?;
    file.sync_data()?;
    Ok(())
}

enum Entry {
    Speech {
        source: Source,
        end: u64,
        text: String,
    },
    Notice(String),
}

struct Turn {
    source: Source,
    end: u64,
    paragraph_start: u64,
}

#[derive(Default)]
struct Markdown {
    turn: Option<Turn>,
}

impl Markdown {
    // Parakeet timestamps individual words. Sync each ready batch once, so
    // publishing a sentence doesn't require a disk flush for every word.
    fn publish(
        &mut self,
        file: &mut File,
        entries: impl IntoIterator<Item = (u64, Entry)>,
    ) -> Result<()> {
        let mut batch = String::new();
        for (ms, entry) in entries {
            batch.push_str(&self.render(ms, entry));
        }
        if !batch.is_empty() {
            append(file, &batch)?;
        }
        Ok(())
    }

    // Emit only new bytes, even when a turn continues across capture windows.
    fn render(&mut self, start: u64, entry: Entry) -> String {
        const JOIN_MS: u64 = 2_000;
        const PARAGRAPH_MS: u64 = 30_000;

        match entry {
            Entry::Notice(message) => {
                self.turn = None;
                format!("\n\n> {} · {message}", timestamp(start))
            }
            Entry::Speech { source, end, text } => {
                if let Some(turn) = &mut self.turn
                    && turn.source == source
                    && start.saturating_sub(turn.end) <= JOIN_MS
                {
                    turn.end = turn.end.max(end);
                    if start.saturating_sub(turn.paragraph_start) >= PARAGRAPH_MS {
                        turn.paragraph_start = start;
                        return format!("\n\n{text}");
                    }
                    return format!(" {text}");
                }
                self.turn = Some(Turn {
                    source,
                    end,
                    paragraph_start: start,
                });
                format!(
                    "\n\n**{} · {}**  \n{text}",
                    timestamp(start),
                    source.label()
                )
            }
        }
    }
}

#[derive(Default)]
struct Timeline {
    through: [u64; 2],
    pending: Vec<(u64, Entry)>,
}

impl Timeline {
    // Independent pause boundaries can put the second source slightly behind.
    fn ready(&mut self, source: Source, through: u64) -> impl Iterator<Item = (u64, Entry)> {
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
    let mut markdown = Markdown::default();
    while let Some(Window {
        source,
        start,
        audio,
    }) = queue.recv().await
    {
        let mut through = start;
        if let Some(pcm) = audio {
            let backend = decoder.active;
            let model = decoder.model;
            let lines = decoder.decode(&pcm).await?;
            if decoder.model != model {
                timeline.pending.push((
                    start,
                    Entry::Notice(format!(
                        "Switched to {} · {} encoder · {}.",
                        decoder.model.title(),
                        decoder.active.name().to_uppercase(),
                        decoder.language_label()
                    )),
                ));
            } else if decoder.active != backend {
                timeline
                    .pending
                    .push((start, Entry::Notice("Switched to CPU.".into())));
            }
            for line in lines {
                timeline.pending.push((
                    start + line.start,
                    Entry::Speech {
                        source,
                        end: start + line.end,
                        text: line.text,
                    },
                ));
            }
            through += duration_ms(pcm.len());
        } else {
            timeline.pending.push((
                start,
                Entry::Notice(format!("{} interrupted. Retrying capture.", source.label())),
            ));
        }
        markdown.publish(file, timeline.ready(source, through))?;
    }
    markdown.publish(file, timeline.pending)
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
    ensure!(
        args.model != Model::Small || args.language != "yue",
        "Cantonese (yue) requires --model large-v3-turbo"
    );
    let exe = std::env::current_exe()?;
    let root = exe.parent().context("missing installation directory")?;
    let output = args.output.as_ref().map(std::path::absolute).transpose()?;
    std::env::set_current_dir(root.join(".local")).context("run ./setup first")?;
    let mut decoder = if matches!(args.action, Action::Check) {
        Decoder::new(args.backend, args.model, &args.language).await?
    } else {
        Decoder::recording(args.backend, args.model, &args.language).await?
    };
    eprintln!(
        "Loaded {} on the {} encoder. Offline mode enabled.",
        decoder.model.title(),
        decoder.active.name().to_uppercase()
    );
    if matches!(args.action, Action::Check) {
        return decoder::check(&mut decoder).await;
    }
    let now = Local::now();
    let path = match output {
        Some(path) => path,
        None => std::env::home_dir()
            .filter(|home| home.is_absolute())
            .context("cannot determine home directory, specify --output")?
            .join("Documents/duplex")
            .join(now.format("Duplex-%Y-%m-%d_%H-%M-%S.md").to_string()),
    };
    fs::create_dir_all(path.parent().context("invalid output path")?)?;
    let mut file =
        File::create_new(&path).with_context(|| format!("creating new file {}", path.display()))?;
    append(
        &mut file,
        &format!(
            "# Meeting · {}\n\n{} · {} encoder · {}",
            now.format("%F %T %:z"),
            decoder.model.title(),
            decoder.active.name().to_uppercase(),
            decoder.language_label()
        ),
    )?;
    eprintln!(
        "Recording microphone and playback → {}\nPress Ctrl+C to finish.",
        path.display()
    );
    if let Err(e) = record(args, &mut decoder, &mut file).await {
        append(
            &mut file,
            "\n\n> Recording incomplete. See the terminal for details.\n",
        )?;
        return Err(e);
    }
    append(
        &mut file,
        &format!(
            "\n\n---\n\nFinished at {}.\n",
            Local::now().format("%T %:z")
        ),
    )?;
    eprintln!("Saved {}", path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_selection() {
        let defaults = Args::try_parse_from(["duplex"]).unwrap();
        assert_eq!(defaults.model, Model::Small);
        assert_eq!(defaults.language, "auto");
        let parakeet = Args::try_parse_from(["duplex", "check", "--model", "parakeet"]).unwrap();
        assert_eq!(parakeet.model, Model::Parakeet);
        assert_eq!(parakeet.model.weights(), "parakeet/model");
        for name in ["turbo", "large-v3-turbo"] {
            let args = Args::try_parse_from([
                "duplex",
                "--backend",
                "npu",
                "record",
                "--model",
                name,
                "--language",
                "fr",
            ])
            .unwrap();
            assert_eq!(args.model, Model::Turbo);
            assert_eq!(args.model.weights(), "ggml-large-v3-turbo.bin");
            assert_eq!(
                args.model.encoder(),
                "ggml-large-v3-turbo-encoder-vitisai.rai"
            );
            assert_eq!(args.language, "fr");
        }
        assert!(Args::try_parse_from(["duplex", "--model", "../invalid"]).is_err());
    }
    fn speech(source: Source, end: u64, text: &str) -> Entry {
        Entry::Speech {
            source,
            end,
            text: text.into(),
        }
    }

    #[test]
    fn interleaved_sources() {
        let mut t = Timeline::default();
        t.pending.push((4200, speech(Source::Mic, 6000, "mic")));
        assert_eq!(t.ready(Source::Mic, 15000).count(), 0);
        t.pending.push((1100, speech(Source::Sink, 3000, "sink")));
        t.pending
            .push((16000, speech(Source::Sink, 17000, "later")));
        let rows = t
            .ready(Source::Sink, 18000)
            .map(|(ms, _)| ms)
            .collect::<Vec<_>>();
        assert_eq!(rows, [1100, 4200]);
        assert_eq!(t.pending[0].0, 16000);
    }

    #[test]
    fn join_from_previous_end_across_windows_and_final_flush() {
        let mut timeline = Timeline::default();
        let mut md = Markdown::default();
        timeline
            .pending
            .push((1000, speech(Source::Mic, 14500, "One.")));
        timeline
            .pending
            .push((16500, speech(Source::Mic, 18100, "Two.")));
        assert_eq!(timeline.ready(Source::Mic, 20000).count(), 0);
        let mut text = String::new();
        for (ms, entry) in timeline.ready(Source::Sink, 15000) {
            text.push_str(&md.render(ms, entry));
        }
        assert_eq!(text, "\n\n**00:00:01 · Microphone**  \nOne.");
        for (ms, entry) in timeline.pending {
            text.push_str(&md.render(ms, entry));
        }
        assert_eq!(text, "\n\n**00:00:01 · Microphone**  \nOne. Two.");
        assert_eq!(
            md.render(20101, speech(Source::Mic, 21000, "Three.")),
            "\n\n**00:00:20 · Microphone**  \nThree."
        );
    }

    #[test]
    fn long_turn_wraps_without_a_new_heading() {
        let mut md = Markdown::default();
        md.render(1000, speech(Source::Sink, 16000, "One."));
        assert_eq!(
            md.render(16000, speech(Source::Sink, 30000, "Two.")),
            " Two."
        );
        assert_eq!(
            md.render(31000, speech(Source::Sink, 35000, "Three.")),
            "\n\nThree."
        );
        assert_eq!(
            md.render(35100, speech(Source::Sink, 36000, "Four.")),
            " Four."
        );
    }

    #[test]
    fn speaker_changes_and_interruptions_break_turns() {
        let mut md = Markdown::default();
        md.render(0, speech(Source::Mic, 1200, "Hi."));
        assert_eq!(
            md.render(1000, speech(Source::Sink, 1500, "Yes.")),
            "\n\n**00:00:01 · Speakers**  \nYes."
        );
        let mic = || speech(Source::Mic, 2000, "OK.");
        assert!(md.render(1500, mic()).contains("Microphone"));
        assert_eq!(
            md.render(1700, Entry::Notice("Gap.".into())),
            "\n\n> 00:00:01 · Gap."
        );
        assert!(md.render(1900, mic()).contains("Microphone"));
    }

    #[test]
    fn hours_do_not_wrap() {
        assert_eq!(timestamp(90061999), "25:01:01");
    }
}
