use super::*;
use std::mem::{size_of, zeroed};
use windows_sys::Win32::Media::Audio::*;
pub fn devices() -> Vec<(u32, String)> {
    let mut list = vec![(u32::MAX, "Системный микрофон".into())];
    unsafe {
        for i in 0..waveInGetNumDevs() {
            let mut caps: WAVEINCAPSW = zeroed();
            if waveInGetDevCapsW(i as _, &mut caps, size_of::<WAVEINCAPSW>() as _) == 0 {
                let name = caps.szPname;
                list.push((
                    i,
                    String::from_utf16_lossy(&name)
                        .trim_end_matches('\0')
                        .to_owned(),
                ))
            }
        }
    }
    list
}
const SIZE: u32 = size_of::<WAVEHDR>() as _;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
#[link(name = "kernel32")]
extern "system" {
    fn CreateEventW(
        attr: *const std::ffi::c_void,
        manual: i32,
        initial: i32,
        name: *const u16,
    ) -> HANDLE;
    fn WaitForSingleObject(handle: HANDLE, milliseconds: u32) -> u32;
}
struct Input {
    signal: HANDLE,
    handle: HWAVEIN,
    headers: Box<[WAVEHDR; 24]>,
    data: Vec<[i16; 1600]>,
    prepared: usize,
}
impl Drop for Input {
    fn drop(&mut self) {
        unsafe {
            if !self.handle.is_null() {
                waveInReset(self.handle);
                for h in &mut self.headers[..self.prepared] {
                    waveInUnprepareHeader(self.handle, h, SIZE);
                }
                waveInClose(self.handle);
            }
            CloseHandle(self.signal);
        }
    }
}
fn check(n: u32) -> Res<()> {
    if n != 0 {
        return Err(format!(
            "Микрофон недоступен ({n}). Проверьте устройство и разрешения Windows."
        )
        .into());
    }
    Ok(())
}
impl Input {
    fn open(id: u32) -> Res<Self> {
        unsafe {
            let fmt = WAVEFORMATEX {
                wFormatTag: 1,
                nChannels: 1,
                nSamplesPerSec: 16000,
                nAvgBytesPerSec: 32000,
                nBlockAlign: 2,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            let signal = CreateEventW(std::ptr::null(), 0, 0, std::ptr::null());
            if signal.is_null() {
                return Err(std::io::Error::last_os_error().into());
            }
            let mut s = Self {
                signal,
                handle: std::ptr::null_mut(),
                headers: Box::new(zeroed()),
                data: vec![[0; 1600]; 24],
                prepared: 0,
            };
            check(waveInOpen(
                &mut s.handle,
                id,
                &fmt,
                signal as usize,
                0,
                0x50000,
            ))?;
            for (h, b) in s.headers.iter_mut().zip(&mut s.data) {
                h.lpData = b.as_mut_ptr().cast();
                h.dwBufferLength = 3200;
                check(waveInPrepareHeader(s.handle, h, SIZE))?;
                s.prepared += 1;
                check(waveInAddBuffer(s.handle, h, SIZE))?;
            }
            check(waveInStart(s.handle))?;
            Ok(s)
        }
    }
    fn capture(
        &mut self,
        stop: &AtomicBool,
        mut consume: impl FnMut(&[i16]) -> Res<()>,
    ) -> Res<()> {
        let mut i = 0;
        let mut last = std::time::Instant::now();
        let mut draining = false;
        unsafe {
            loop {
                if !draining && stop.load(Ordering::Relaxed) {
                    check(waveInReset(self.handle))?;
                    draining = true;
                }
                let h = &raw mut self.headers[i];
                if std::ptr::addr_of!((*h).dwFlags).read_volatile() & 1 == 0 {
                    if draining {
                        break;
                    }
                    if last.elapsed().as_secs() > 4 {
                        return Err("Микрофон перестал передавать звук".into());
                    }
                    // CALLBACK_EVENT wakes us when a buffer is ready. Timeout also bounds stop latency.
                    if WaitForSingleObject(self.signal, 120) == u32::MAX {
                        return Err(std::io::Error::last_os_error().into());
                    }
                    continue;
                }
                let n = std::ptr::addr_of!((*h).dwBytesRecorded).read_volatile() as usize / 2;
                if n == 0 && draining {
                    break;
                }
                if n > 0 {
                    consume(&self.data[i][..n])?
                }
                last = std::time::Instant::now();
                if draining {
                    (*h).dwFlags &= !1;
                } else {
                    check(waveInAddBuffer(self.handle, h, SIZE))?
                }
                i = (i + 1) % 24;
            }
        }
        Ok(())
    }
}
struct Transcript {
    engine: speech::Engine,
    file: Option<fs::File>,
    path: PathBuf,
    threshold: f32,
}
impl Transcript {
    fn new(model: usize, fast: bool, threshold: f32, path: PathBuf) -> Res<Self> {
        Ok(Self {
            engine: speech::Engine::new(model, fast)?,
            file: None,
            path,
            threshold,
        })
    }
    fn feed(&mut self, chunk: &[i16], tx: &Sender<Event>, drafts: bool) -> Res<()> {
        let Some(event) = self.engine.feed(chunk, self.threshold)? else {
            return Ok(());
        };
        if let Event::Line(l) = &event {
            if self.file.is_none() {
                self.file = Some(fs::File::create(&self.path)?);
            }
            writeln!(self.file.as_mut().unwrap(), "{}", l.format())?;
        } else if !drafts {
            return Ok(());
        }
        let _ = tx.send(event);
        Ok(())
    }
}
fn after_recording(
    base: &std::path::Path,
    model: usize,
    fast: bool,
    threshold: f32,
    tx: &Sender<Event>,
    stop: &AtomicBool,
) -> Res<()> {
    stop.store(false, Ordering::Relaxed);
    let _ = tx.send(Event::Processing(None));
    let mut reader = hound::WavReader::open(base.with_extension("wav"))?;
    let total = reader.len() as usize;
    if total == 0 {
        return Ok(());
    }
    let mut transcript = Transcript::new(model, fast, threshold, base.with_extension("txt"))?;
    let mut samples = reader.samples::<i16>();
    let mut chunk = [0i16; 1600];
    let mut done = 0usize;
    let mut percent = None;
    while done < total {
        if stop.load(Ordering::Relaxed) {
            let _ = tx.send(Event::Notice(
                "Расшифровка остановлена. Аудио и готовые реплики сохранены.".into(),
            ));
            return Ok(());
        }
        let progress = done * 100 / total;
        if percent != Some(progress) {
            percent = Some(progress);
            let _ = tx.send(Event::Processing(percent));
        }
        let count = (total - done).min(chunk.len());
        for sample in &mut chunk[..count] {
            *sample = samples.next().ok_or("Неполный файл WAV")??;
        }
        transcript.feed(&chunk[..count], tx, false)?;
        done += count;
    }
    transcript.feed(&[], tx, false)?;
    let _ = tx.send(Event::Processing(Some(100)));
    Ok(())
}
pub fn run(
    device: u32,
    model: Option<usize>,
    fast: bool,
    deferred: bool,
    threshold: f32,
    tx: Sender<Event>,
    stop: Arc<AtomicBool>,
    fixture: Option<PathBuf>,
) -> Res<()> {
    let (send, recv) = mpsc::sync_channel::<Vec<i16>>(300);
    let (ready, wait) = mpsc::channel();
    let out = tx.clone();
    let base = if fixture.is_some() {
        std::env::current_dir()?.join(".tools/check")
    } else {
        records().join(stamp())
    };
    let txt = base.with_extension("txt");
    let live = model.filter(|_| !deferred);
    let worker = thread::spawn(move || -> Result<(), String> {
        let Some(id) = live else { return Ok(()) };
        let mut transcript =
            Transcript::new(id, fast, threshold, txt).map_err(|e| e.to_string())?;
        let _ = ready.send(());
        for chunk in recv.into_iter().chain(std::iter::once(vec![])) {
            transcript
                .feed(&chunk, &out, true)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    });
    if live.is_some() && wait.recv().is_err() {
        worker.join().map_err(|_| "Ошибка Vosk")??;
        return Err("Нет распознавателя".into());
    }
    if stop.load(Ordering::Relaxed) {
        return Ok(());
    }
    let mut mic = if fixture.is_none() {
        Some(Input::open(device)?)
    } else {
        None
    };
    let mut wav = hound::WavWriter::create(
        base.with_extension("wav"),
        hound::WavSpec {
            channels: 1,
            sample_rate: 16000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    let _ = tx.send(Event::Started(base.with_extension("wav")));
    let mut samples = 0;
    let mut active = live.is_some();
    let mut consume = |b: &[i16]| -> Res<()> {
        for &v in b {
            wav.write_sample(v)?
        }
        samples += b.len();
        if samples / 16000 != (samples - b.len()) / 16000 {
            wav.flush()?
        }
        let peak = b.iter().map(|x| x.unsigned_abs()).max().unwrap_or(0) as f32 / 32768.;
        let _ = tx.send(Event::Level(samples / 16000, peak));
        if active && send.try_send(b.to_vec()).is_err() {
            active = false;
            let _ = tx.send(Event::Notice(
                "Распознавание остановлено. Запись WAV продолжается.".into(),
            ));
        }
        if samples > 2_140_000_000 {
            return Err("Достигнут предел размера WAV".into());
        }
        Ok(())
    };
    let result = if let Some(path) = fixture {
        let mut r = hound::WavReader::open(path)?;
        assert_eq!(r.spec().sample_rate, 16000);
        let data = r.samples::<i16>().collect::<Result<Vec<_>, _>>()?;
        data.chunks(1600).try_for_each(&mut consume)
    } else {
        mic.as_mut().unwrap().capture(&stop, &mut consume)
    };
    drop(mic);
    drop(send);
    let _ = tx.send(Event::Finishing);
    wav.finalize()?;
    worker.join().map_err(|_| "Ошибка обработки")??;
    if let Some(id) = model.filter(|_| deferred) {
        after_recording(&base, id, fast, threshold, &tx, &stop)
            .map_err(|e| format!("WAV сохранён. Ошибка расшифровки: {e}"))?;
    }
    result
}
