//! A single anonymous file per active backlog. It is never created for
//! transcript-only sessions. Each queued entry owns only its byte range.
use crate::audio::AudioChunk;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    sync::{Arc, Mutex, Weak},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

pub(super) struct Pending {
    chunk: AudioChunk,
    storage: Storage,
}
enum Storage {
    Ram(OwnedSemaphorePermit),
    Disk(Arc<Mutex<File>>, u64, usize),
}
#[derive(Default)]
pub(super) struct Spool(Weak<Mutex<File>>);
impl Spool {
    pub async fn queue(
        &mut self,
        mut chunk: AudioChunk,
        budget: Arc<Semaphore>,
        allow_disk: bool,
    ) -> anyhow::Result<Pending> {
        let count = chunk.data.len();
        let storage = match budget.try_acquire_many_owned(count.try_into()?) {
            Ok(permit) => Storage::Ram(permit),
            Err(_) if allow_disk => {
                let data = std::mem::take(&mut chunk.data);
                let current = self.0.upgrade();
                let (spool, offset) = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
                    let spool = match current {
                        Some(s) => s,
                        None => Arc::new(Mutex::new(tempfile::tempfile()?)),
                    };
                    let mut file = spool
                        .lock()
                        .map_err(|_| anyhow::anyhow!("Speech buffer unavailable"))?;
                    let offset = file.seek(SeekFrom::End(0))?;
                    file.write_all(bytemuck::cast_slice(&data))?;
                    drop(file);
                    Ok((spool, offset))
                })
                .await??;
                self.0 = Arc::downgrade(&spool);
                Storage::Disk(spool, offset, count)
            }
            Err(_) => anyhow::bail!("Live transcription memory limit reached"),
        };
        Ok(Pending { chunk, storage })
    }
}
impl Pending {
    pub async fn read(mut self) -> anyhow::Result<AudioChunk> {
        match self.storage {
            Storage::Ram(permit) => drop(permit),
            Storage::Disk(spool, offset, count) => {
                self.chunk.data =
                    tokio::task::spawn_blocking(move || -> anyhow::Result<Vec<f32>> {
                        let mut file = spool
                            .lock()
                            .map_err(|_| anyhow::anyhow!("Speech buffer unavailable"))?;
                        file.seek(SeekFrom::Start(offset))?;
                        let mut data = vec![0f32; count];
                        file.read_exact(bytemuck::cast_slice_mut(&mut data))?;
                        Ok(data)
                    })
                    .await??;
            }
        }
        Ok(self.chunk)
    }
}
#[tokio::test]
async fn slow_worker_backlog_preserves_samples_order_and_privacy() {
    let mut spool = Spool::default();
    let budget = Arc::new(Semaphore::new(4));
    let chunk = |id| AudioChunk {
        data: vec![id as f32; 4],
        sample_rate: 16000,
        timestamp: id as f64,
        chunk_id: id,
        device_type: crate::audio::recording_state::DeviceType::Microphone,
    };
    let first = spool.queue(chunk(1), budget.clone(), false).await.unwrap();
    assert!(spool.queue(chunk(2), budget.clone(), false).await.is_err());
    let second = spool.queue(chunk(2), budget.clone(), true).await.unwrap();
    let third = spool.queue(chunk(3), budget.clone(), true).await.unwrap();
    assert!(second.chunk.data.is_empty());
    assert_eq!(first.read().await.unwrap().chunk_id, 1);
    assert_eq!(budget.available_permits(), 4);
    let restored = second.read().await.unwrap();
    assert_eq!(restored.data, vec![2.0; 4]);
    assert_eq!(restored.timestamp, 2.0);
    assert_eq!(third.read().await.unwrap().data, vec![3.0; 4]);
    assert!(spool.0.upgrade().is_none());
}
