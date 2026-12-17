use super::*;
use sha2::{Digest, Sha256};
use std::path::Path;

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
pub fn local_archive(i: usize) -> PathBuf {
    records().join(format!("{}.zip", MODELS[i].0))
}
fn valid_zip(i: usize, path: &Path) -> Res<bool> {
    if path.metadata().map(|m| m.len()).unwrap_or_default() != MODELS[i].3 {
        return Ok(false);
    }
    let mut input = fs::File::open(path)?;
    let signature = match i {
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
        "20",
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
        let prefix = if base == BACKUP {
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
    let source = local_archive(i);
    if source.is_file() {
        let _ = tx.send(Event::Progress("Проверка ZIP…".into()));
        if !valid_zip(i, &source)? {
            return Err(format!(
                "Повреждён {}.zip в «Моих записях». Замените архив или переместите его из папки.",
                MODELS[i].0
            )
            .into());
        }
        fs::copy(source, part)?;
        if valid_zip(i, part)? {
            return Ok(());
        }
        return Err("Не удалось скопировать архив".into());
    }
    let mut errors = vec![];
    for &url in urls {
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
    acquire(i, &part, urls, tx, stop)?;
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
        .arg(part.file_name().unwrap())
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
    let _ = fs::remove_file(part);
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
