use crate::{Backend, Model, RATE};
use anyhow::{Context, Result, bail, ensure};
use std::{fs::File, io::Write, path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdout, Command},
    time::timeout,
};

pub struct Decoder {
    pub active: Backend,
    requested: Backend,
    model: Model,
    worker: Child,
    replies: Lines<BufReader<ChildStdout>>,
    language: String,
}

pub struct Segment {
    pub start: u64,
    pub end: u64,
    pub text: String,
}

impl Segment {
    fn parse(fields: &str, window_ms: u64) -> Result<Option<Self>> {
        let (span, text) = fields.split_once(' ').context("malformed transcript")?;
        let (start, end) = span
            .split_once(':')
            .context("missing segment end, rerun ./setup")?;
        // Whisper and Silero use centiseconds. Padding must not bridge a gap.
        let ms = |value: &str| -> Result<u64> {
            Ok((u64::from(value.parse::<u32>()?) * 10).min(window_ms))
        };
        let start = ms(start)?;
        let end = ms(end)?.max(start);
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        Ok((!text.is_empty()).then_some(Self { start, end, text }))
    }
}

type Speech = Vec<Segment>;

impl Decoder {
    pub async fn new(requested: Backend, model: Model, language: &str) -> Result<Self> {
        ensure!(
            Path::new(&model.weights()).is_file(),
            "Missing {}. Run ./setup{} or select an installed model.",
            model.weights(),
            if model == Model::Turbo {
                " --turbo"
            } else {
                ""
            }
        );
        let first = if requested == Backend::Auto {
            Backend::Npu
        } else {
            requested
        };
        match Self::start(first, requested, model, language).await {
            Err(e) if requested == Backend::Auto => {
                eprintln!("NPU unavailable ({e:#}). Using local CPU.");
                Self::start(Backend::Cpu, requested, model, language).await
            }
            result => result,
        }
    }

    async fn start(
        active: Backend,
        requested: Backend,
        model: Model,
        language: &str,
    ) -> Result<Self> {
        let name = active.name();
        let log = format!("{name}-worker.log");
        let binary = Path::new(name).join("worker");
        let mut cmd = Command::new(&binary);
        if active == Backend::Npu {
            ensure!(
                Path::new(&model.encoder()).is_file(),
                "Missing {}. Run ./setup{} for NPU support.",
                model.encoder(),
                if model == Model::Turbo {
                    " --turbo"
                } else {
                    ""
                }
            );
            File::options()
                .read(true)
                .write(true)
                .open("/dev/accel/accel0")
                .context("cannot open /dev/accel/accel0")?;
            let dir = std::env::current_dir()?;
            cmd.env("XILINX_XRT", dir.join("xrt/usr"));
            cmd.env(
                "LD_LIBRARY_PATH",
                std::env::join_paths([
                    dir.join("flexmlrt/lib"),
                    dir.join("xrt/usr/lib/x86_64-linux-gnu"),
                    dir.join("python/cpython-3.12-linux-x86_64-gnu/lib"),
                ])?,
            );
        }
        let mut diagnostics = File::create(&log)?;
        let mut worker = cmd
            .arg(model.weights())
            .args(["ggml-silero-v6.2.0.bin", language])
            .env_remove("OVERRIDE_VITISAI_MODEL_PATH")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(diagnostics.try_clone()?)
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("starting {}. Run ./setup first", binary.display()))?;
        let mut replies = BufReader::new(worker.stdout.take().unwrap()).lines();
        timeout(Duration::from_secs(45), async {
            while let Some(line) = replies.next_line().await? {
                if line == format!("READY {name}") {
                    return Ok(());
                }
                // FlexML reports allocation failures on stdout, before READY.
                writeln!(diagnostics, "{line}")?;
                if line.contains("mmap(") && line.contains("err=-11") {
                    eprintln!("Check ulimit -l or try ./duplex-npu check.");
                }
            }
            bail!("failed to initialize {name}, see .local/{log}")
        })
        .await
        .context("worker startup timed out")??;
        Ok(Self {
            active,
            requested,
            model,
            worker,
            replies,
            language: language.into(),
        })
    }

    async fn infer(&mut self, pcm: &[u8]) -> Result<Speech> {
        ensure!(
            !pcm.is_empty() && pcm.len().is_multiple_of(2) && pcm.len() <= RATE * 60,
            "invalid PCM length"
        );
        let input = self.worker.stdin.as_mut().unwrap();
        input
            .write_all(&((pcm.len() / 2) as u32).to_le_bytes())
            .await?;
        input.write_all(pcm).await?;
        let mut result = Vec::new();
        while let Some(line) = self.replies.next_line().await? {
            if line == "DONE" {
                return Ok(result);
            }
            if let Some(fields) = line.strip_prefix("TEXT ")
                && let Some(segment) = Segment::parse(fields, crate::duration_ms(pcm.len()))?
            {
                result.push(segment);
            }
        }
        bail!("{} worker stopped unexpectedly", self.active.name())
    }

    async fn timed(&mut self, pcm: &[u8]) -> Result<Speech> {
        timeout(Duration::from_secs(60), self.infer(pcm))
            .await
            .context("inference timed out")?
    }

    pub async fn decode(&mut self, pcm: &[u8]) -> Result<Speech> {
        match self.timed(pcm).await {
            Ok(lines) => Ok(lines),
            Err(err) => {
                let retry = if self.requested == Backend::Auto {
                    Backend::Cpu
                } else {
                    self.active
                };
                eprintln!("{err:#}. Retrying the same audio on {}.", retry.name());
                let _ = self.worker.kill().await;
                *self = Self::start(retry, self.requested, self.model, &self.language).await?;
                self.timed(pcm).await
            }
        }
    }
}

pub async fn check(decoder: &mut Decoder) -> Result<()> {
    let mut wav = hound::WavReader::open("whisper/samples/jfk.wav")?;
    let spec = wav.spec();
    ensure!(
        spec.channels == 1 && spec.sample_rate == RATE as u32 && spec.bits_per_sample == 16,
        "unexpected test audio format"
    );
    let mut pcm = vec![];
    for sample in wav.samples::<i16>() {
        pcm.extend(sample?.to_le_bytes());
    }
    let started = std::time::Instant::now();
    let lines = decoder.decode(&pcm).await?;
    let elapsed = started.elapsed().as_secs_f64();
    let text = lines
        .into_iter()
        .map(|line| line.text)
        .collect::<Vec<_>>()
        .join(" ");
    println!(
        "Whisper {} · {} encoder · {:.1}s speech in {elapsed:.2}s\n{text}",
        decoder.model.name(),
        decoder.active.name(),
        crate::duration_ms(pcm.len()) as f64 / 1000.
    );
    ensure!(!text.is_empty(), "expected speech");
    if matches!(decoder.language.as_str(), "en" | "auto") {
        let lower = text.to_lowercase();
        ensure!(
            lower.contains("americans") && lower.matches("country").count() >= 2,
            "unexpected test transcript"
        );
    }
    pcm.fill(0);
    ensure!(
        decoder.decode(&pcm).await?.is_empty(),
        "silence produced text"
    );
    println!("Speech and silence checks passed.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_times_exclude_padding() {
        let segment = Segment::parse("32:1550 Hello   there", 15000)
            .unwrap()
            .unwrap();
        assert_eq!((segment.start, segment.end), (320, 15000));
        assert_eq!(segment.text, "Hello there");
        assert!(Segment::parse("0:70    ", 900).unwrap().is_none());
    }
}
