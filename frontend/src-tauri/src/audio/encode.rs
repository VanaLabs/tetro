use super::ffmpeg::find_ffmpeg_path; // Correct path to encode module
use super::AudioDevice;
use std::io::Write;
use std::sync::Arc;
use std::{
    path::PathBuf,
    process::{Command, Stdio},
};
use tracing::{debug, error};

pub struct AudioInput {
    pub data: Arc<Vec<f32>>,
    pub sample_rate: u32,
    pub channels: u16,
    pub device: Arc<AudioDevice>,
}

pub fn encode_single_audio(
    data: &[u8],
    sample_rate: u32,
    channels: u16,
    output_path: &PathBuf,
) -> anyhow::Result<()> {
    debug!("Starting FFmpeg process for {} bytes of audio data", data.len());

    if data.is_empty() {
        return Err(anyhow::anyhow!("No audio data provided for encoding"));
    }

    let ffmpeg_path = find_ffmpeg_path().ok_or_else(|| {
        anyhow::anyhow!("FFmpeg not found. Please install FFmpeg to save recordings.")
    })?;

    debug!("Using FFmpeg at: {:?}", ffmpeg_path);

    let mut command = Command::new(ffmpeg_path);
    command
        .args([
            "-nostdin", "-n", "-loglevel", "error",
            "-f",
            "f32le",
            "-ar",
            &sample_rate.to_string(),
            "-ac",
            &channels.to_string(),
            "-i",
            "pipe:0",
            "-c:a",
            "aac",
            "-b:a",
            "192k", // Increased from 64k for better audio quality (especially for speech)
            "-profile:a",
            "aac_low", // Use AAC-LC profile for better compatibility
            "-movflags",
            "+faststart", // Optimize for web streaming
            "-f",
            "mp4",
        ])
        .arg(output_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    // Hide console window on Windows to prevent CMD popup during recording
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        command.creation_flags(CREATE_NO_WINDOW);
    }

    debug!("FFmpeg command: {:?}", command);

    let mut ffmpeg = command.spawn()?;
    // Drain diagnostics while feeding PCM. Always close stdin and reap the
    // child, including on a broken pipe or failure to start the writer.
    let mut stdin = ffmpeg.stdin.take();
    let (written, output) = std::thread::scope(|scope| {
        let writer = std::thread::Builder::new().spawn_scoped(scope, move || {
            let mut pipe = stdin.take().ok_or_else(|| anyhow::anyhow!("FFmpeg stdin unavailable"))?;
            pipe.write_all(data)?;
            Ok::<_, anyhow::Error>(())
        });
        let output = wait_bounded(ffmpeg, 60);
        let written = writer.map_err(anyhow::Error::from).and_then(|task| {
            task.join().map_err(|_| anyhow::anyhow!("FFmpeg input writer failed"))?
        });
        (written, output)
    });
    let output = output?;
    let status = output.status;
    let stderr = String::from_utf8_lossy(&output.stderr);

    debug!("FFmpeg process exited with status: {}", status);
    debug!("FFmpeg stderr: {}", stderr);

    if !status.success() {
        error!("FFmpeg process failed with status: {}", status);
        error!("FFmpeg stderr: {}", stderr);
        return Err(anyhow::anyhow!(
            "FFmpeg process failed with status: {}",
            status
        ));
    }

    written
}

/// Drain stderr concurrently, bound the captured diagnostic and always reap
/// the child. Killing a stalled encoder also unblocks the PCM pipe writer.
pub(super) fn wait_bounded(mut process:std::process::Child,seconds:u64)->std::io::Result<std::process::Output>{
    use std::{io::{Read,Error,ErrorKind},time::{Instant,Duration}};
    let reader=process.stderr.take().map(|mut pipe|std::thread::spawn(move||{
        let mut bytes=Vec::new();
        let _=(&mut pipe).take(8192).read_to_end(&mut bytes);
        let _=std::io::copy(&mut pipe,&mut std::io::sink());
        bytes
    }));
    let deadline=Instant::now()+Duration::from_secs(seconds);
    let status=loop{
        match process.try_wait(){
            Ok(Some(status))=>break Ok(status),
            Ok(None) if Instant::now()<deadline=>std::thread::sleep(Duration::from_millis(10)),
            result=>{
                let _=process.kill();
                let _=process.wait();
                break Err(result.err().unwrap_or_else(||Error::new(ErrorKind::TimedOut,"Audio processing timed out")));
            }
        }
    };
    let stderr = reader.and_then(|r| r.join().ok()).unwrap_or_default();
    Ok(std::process::Output {
        status: status?,
        stdout: Vec::new(),
        stderr,
    })
}
