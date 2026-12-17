use super::*;
use sha2::{Digest, Sha256};
use std::path::Path;

const FULL_MIRROR:&str="https://huggingface.co/csukuangfj/vosk-models/resolve/0f8c7eea006dc9fe0affb33abfa3fee5934e2df4/asr/ru";
const PRIMARY: &str = "https://alphacephei.com/vosk/models";
const BACKUP: &str = "https://raw.githubusercontent.com/imkita339-afk/AveRec/models-v1";

fn valid_dir(i: usize, path: &Path) -> bool {
    let files: &[&str] = if i == SPK {
        &["final.ext.raw", "mean.vec", "transform.mat", "mfcc.conf"]
    } else {
        &["am/final.mdl", "conf/mfcc.conf"]
    };
    files.iter().all(|file| {
        path.join(file)
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() > 0)
    })
}
pub fn model_dir(i: usize) -> PathBuf {
    let name = MODELS[i].0;
    if matches!(i, 0 | SPK) {
        if let Ok(exe) = std::env::current_exe() {
            let bundle = exe.with_file_name("offline").join(name);
            if valid_dir(i, &bundle) {
                return bundle;
            }
        }
    }
    models().join(name)
}
pub fn installed(i: usize) -> bool {
    valid_dir(i, &model_dir(i))
}
// Expose the same acoustic model, full graph and n-gram rescoring to Vosk
// without loading the optional recurrent rescoring model. No data copies.
pub fn recognizer_dir(i: usize, fast: bool) -> Res<PathBuf> {
    let source = model_dir(i);
    if i != 1 || !fast {
        return Ok(source);
    }
    let view = source.join("averec-fast");
    for folder in ["am", "conf", "graph", "graph/phones", "ivector", "rescore"] {
        let target = view.join(folder);
        fs::create_dir_all(&target)?;
        for item in fs::read_dir(source.join(folder))? {
            let item = item?;
            if !item.file_type()?.is_file() {
                continue;
            }
            let dest = target.join(item.file_name());
            if let Err(e) = fs::hard_link(item.path(), &dest) {
                if e.kind() != std::io::ErrorKind::AlreadyExists || !dest.is_file() {
                    return Err(format!("Не удалось включить экономный режим ({e}). Нужна файловая система с поддержкой жёстких ссылок.").into());
                }
            }
        }
    }
    Ok(view)
}
pub fn local_archive(i: usize) -> PathBuf {
    records().join(format!("{}.zip", MODELS[i].0))
}
fn valid_zip(i: usize, path: &Path) -> Res<bool> {
    if path.metadata().map(|m| m.len()).unwrap_or_default() != MODELS[i].3 {
        return Ok(false);
    }
    let mut input = fs::File::open(path)?;
    let signature = match i {
        1 => "00eb9e5ed8230492da1acf702cd3548e1282256a5fdde8f188253e77217e9429",
        0 => "961d5ff98a17f4aa6de69864d0aa71fa5bac682301d2b5d17a3f24c5c99a46d4",
        SPK => "a74d8f51144484813e16af689bb0f916b7a111e2347f467c4933c1166097b5a7",
        _ => {
            let mut ctx = md5::Context::new();
            std::io::copy(&mut input, &mut ctx)?;
            return Ok(format!("{:x}", ctx.compute()) == MODELS[i].2);
        }
    };
    let mut sha = Sha256::new();
    std::io::copy(&mut input, &mut sha)?;
    Ok(format!("{:x}", sha.finalize()) == signature)
}
fn cancelled(stop: &AtomicBool) -> bool {
    stop.load(Ordering::Relaxed)
}
fn transfer(
    i: usize,
    base: &str,
    part: &Path,
    resume: bool,
    tx: &Sender<Event>,
    stop: &AtomicBool,
) -> Res<()> {
    let (name, title, _, size) = MODELS[i];
    let mut curl = system("curl.exe");
    // Only ASCII relative filenames go through curl, even for Cyrillic Windows profiles.
    curl.current_dir(part.parent().unwrap()).args([
        "-q",
        "--fail",
        "--silent",
        "--show-error",
        "--location",
        "--proto",
        "=https",
        "--connect-timeout",
        "10",
        "--speed-limit",
        "1024",
        "--speed-time",
        if i == 1 { "65" } else { "20" },
    ]);
    if resume {
        curl.args(["-C", "-"]);
    }
    let mut child = curl
        .arg("-o")
        .arg(part.file_name().unwrap())
        .arg(format!("{base}/{name}.zip"))
        .stderr(std::process::Stdio::null())
        .spawn()?;
    loop {
        if cancelled(stop) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Загрузка отменена".into());
        }
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                let code = status.code().unwrap_or(-1);
                let why = match code {
                    6 => "не найден сервер",
                    7 => "нет соединения",
                    18 => "обрыв загрузки",
                    22 => "ошибка HTTP",
                    23 => "ошибка записи на диск",
                    28 => "тайм-аут",
                    33 => "докачка недоступна",
                    35 | 60 => "ошибка TLS",
                    _ => "ошибка сети",
                };
                return Err(format!("{why} ({code})").into());
            }
            return Ok(());
        }
        let bytes = fs::metadata(part).map(|m| m.len()).unwrap_or_default();
        let prefix = if base != PRIMARY {
            "Зеркало"
        } else {
            title
        };
        let _ = tx.send(Event::Progress(format!(
            "{prefix}   {}%",
            bytes.saturating_mul(100) / size
        )));
        thread::sleep(Duration::from_millis(220));
    }
}
fn acquire(i: usize, part: &Path, urls: &[&str], tx: &Sender<Event>, stop: &AtomicBool) -> Res<()> {
    if valid_zip(i, part)? {
        return Ok(());
    }
    let mut errors = vec![];
    for &url in urls {
        let mut retries = 0;
        let mut resume = part
            .metadata()
            .is_ok_and(|m| m.len() > 0 && m.len() < MODELS[i].3);
        loop {
            if cancelled(stop) {
                return Err("Загрузка отменена".into());
            }
            if !resume && part.is_file() {
                fs::remove_file(part)?;
            }
            let result = transfer(i, url, part, resume, tx, stop);
            if cancelled(stop) {
                return Err("Загрузка отменена".into());
            }
            match result {
                Ok(()) if valid_zip(i, part)? => return Ok(()),
                Ok(()) => {
                    errors.push("неполный или повреждённый архив".into());
                    if !resume {
                        break;
                    }
                }
                Err(e) => {
                    let reason = e.to_string();
                    if i == 1
                        && retries < 2
                        && (reason.contains("(28)") || reason.contains("(18)"))
                        && part
                            .metadata()
                            .is_ok_and(|m| m.len() > 0 && m.len() < MODELS[i].3)
                    {
                        retries += 1;
                        resume = true;
                        continue;
                    }
                    let retry = resume
                        && (reason.contains("(33)")
                            || reason.contains("(22)")
                            || reason.contains("(18)"));
                    errors.push(reason);
                    if !retry {
                        break;
                    }
                }
            }
            resume = false;
        }
    }
    Err(format!(
        "{} — {}. Можно положить {}.zip в «Мои записи» и повторить.",
        MODELS[i].1,
        errors.join(", "),
        MODELS[i].0
    )
    .into())
}
pub fn download(i: usize, tx: &Sender<Event>, stop: &AtomicBool) -> Res<()> {
    let urls: &[&str] = if matches!(i, 0 | SPK) {
        &[PRIMARY, BACKUP]
    } else if i == 1 {
        &[PRIMARY, FULL_MIRROR]
    } else {
        &[PRIMARY]
    };
    install(i, urls, tx, stop)
}
fn install(i: usize, urls: &[&str], tx: &Sender<Event>, stop: &AtomicBool) -> Res<()> {
    if installed(i) {
        return Ok(());
    }
    let dir = models();
    fs::create_dir_all(&dir)?;
    let name = MODELS[i].0;
    let part = dir.join(format!("{name}.part"));
    let local = local_archive(i);
    if local.is_file() {
        return install_zip(i, &local, tx, stop);
    }
    acquire(i, &part, urls, tx, stop)?;
    unpack(i, &part, tx, stop)?;
    let _ = fs::remove_file(part);
    Ok(())
}
pub fn install_zip(i: usize, source: &Path, tx: &Sender<Event>, stop: &AtomicBool) -> Res<()> {
    if installed(i) {
        return Ok(());
    }
    fs::create_dir_all(models())?;
    let _ = tx.send(Event::Progress("Проверка ZIP…".into()));
    // Keep the verified file locked against modification until extraction finishes.
    use std::os::windows::fs::OpenOptionsExt;
    let _guard = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(source)?;
    if !valid_zip(i, source)? {
        return Err(format!(
            "Выберите целый архив {}.zip для модели «{}».",
            MODELS[i].0, MODELS[i].1
        )
        .into());
    }
    unpack(i, source, tx, stop)
}
fn unpack(i: usize, source: &Path, tx: &Sender<Event>, stop: &AtomicBool) -> Res<()> {
    let dir = models();
    let name = MODELS[i].0;
    if cancelled(stop) {
        return Err("Загрузка отменена".into());
    }
    let _ = tx.send(Event::Progress("Распаковка…".into()));
    let stage = dir.join(format!(
        "tmp-{}-{}",
        std::process::id(),
        stamp().replace(' ', "_")
    ));
    fs::create_dir(&stage)?;
    if !system("tar.exe")
        .current_dir(&dir)
        .arg("-xf")
        .arg("-")
        .stdin(fs::File::open(source)?)
        .arg("-C")
        .arg(stage.file_name().unwrap())
        .status()?
        .success()
        || !valid_dir(i, &stage.join(name))
    {
        return Err("Ошибка распаковки. Проверьте свободное место.".into());
    }
    let target = dir.join(name);
    if target.exists() {
        fs::rename(&target, stage.join("incomplete"))?;
    }
    fs::rename(stage.join(name), target)?;
    let _ = fs::remove_dir(stage);
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires local ZIP fixtures"]
    fn local_and_resume() -> Res<()> {
        let temp = std::env::current_dir()?
            .join(".tools")
            .join(format!("Тест архива {}", stamp()));
        std::env::set_var("LOCALAPPDATA", &temp);
        fs::create_dir_all(records())?;
        fs::create_dir_all(models())?;
        let (tx, _) = mpsc::channel();
        let stop = AtomicBool::new(false);
        for i in [SPK, 0] {
            let zip = format!("{}.zip", MODELS[i].0);
            let source = PathBuf::from(".tools").join(&zip);
            let part = models().join(format!("{}.part", MODELS[i].0));
            if i == SPK {
                fs::copy(source, &part)?;
            } else {
                fs::write(&part, b"partial")?;
                fs::copy(source, local_archive(i))?;
            }
            install(i, &[], &tx, &stop)?;
            assert!(installed(i));
            if i == 0 {
                assert!(local_archive(i).is_file());
            }
        }
        Ok(())
    }
    #[test]
    #[ignore = "requires network"]
    fn mirror() -> Res<()> {
        let temp = std::env::current_dir()?
            .join(".tools")
            .join(format!("mirror {}", stamp()));
        std::env::set_var("LOCALAPPDATA", temp);
        let (tx, _) = mpsc::channel();
        fs::create_dir_all(models())?;
        fs::write(models().join(format!("{}.part", MODELS[SPK].0)), b"partial")?;
        for i in [SPK, 0] {
            install(
                i,
                &["https://127.0.0.1:1", BACKUP],
                &tx,
                &AtomicBool::new(false),
            )?;
            assert!(installed(i));
        }
        Ok(())
    }
}

pub fn pick_zip(i: usize) -> Res<Option<PathBuf>> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::UI::{Controls::Dialogs::*, Input::KeyboardAndMouse::GetActiveWindow};
    let mut path = vec![0u16; 32768];
    let filter: Vec<u16> = "Архив модели (*.zip)\0*.zip\0\0".encode_utf16().collect();
    let title: Vec<u16> = format!("Выберите {}.zip\0", MODELS[i].0)
        .encode_utf16()
        .collect();
    let mut dlg: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    dlg.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    dlg.hwndOwner = unsafe { GetActiveWindow() };
    dlg.lpstrTitle = title.as_ptr();
    dlg.lpstrFilter = filter.as_ptr();
    dlg.lpstrFile = path.as_mut_ptr();
    dlg.nMaxFile = path.len() as u32;
    dlg.Flags = OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST;
    if unsafe { GetOpenFileNameW(&mut dlg) } == 0 {
        let error = unsafe { CommDlgExtendedError() };
        if error != 0 {
            return Err(format!("Ошибка выбора файла ({error})").into());
        }
        return Ok(None);
    }
    let len = path.iter().position(|&n| n == 0).unwrap_or(path.len());
    Ok(Some(std::ffi::OsString::from_wide(&path[..len]).into()))
}
#[test]
#[ignore = "requires full model ZIP"]
fn full_import() -> Res<()> {
    let temp = std::env::current_dir()?.join(".tools/full-test");
    std::env::set_var("LOCALAPPDATA", &temp);
    let (tx, _) = mpsc::channel();
    let stop = AtomicBool::new(false);
    install_zip(SPK, Path::new(".tools/vosk-model-spk-0.4.zip"), &tx, &stop)?;
    install_zip(1, Path::new("vosk-model-ru-0.42.zip"), &tx, &stop)?;
    assert!(installed(1) && installed(SPK));
    Ok(())
}
