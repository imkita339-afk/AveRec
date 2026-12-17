use super::{system, Res};
use ed25519_dalek::{Signature, VerifyingKey};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

const BASE: &str = "https://raw.githubusercontent.com/imkita339-afk/AveRec/main/updates";
const LIMIT: usize = 48 * 1024 * 1024;

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn number(v: &str) -> Res<[u32; 3]> {
    let parts = v
        .split('.')
        .map(str::parse)
        .collect::<Result<Vec<u32>, _>>()?;
    Ok(parts.try_into().map_err(|_| "Неверный номер версии")?)
}
pub struct Plan {
    pub version: String,
    pub bytes: usize,
    pub partial: bool,
    base: String,
    payload: String,
    result: String,
    size: usize,
}
fn fetch(
    name: &str,
    limit: usize,
    stop: &AtomicBool,
    mut progress: impl FnMut(usize),
) -> Res<Vec<u8>> {
    let path = std::env::temp_dir().join(format!(
        "averec-{}-{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    let file = fs::File::create_new(&path)?;
    let result = (|| -> Res<Vec<u8>> {
        let mut child = system("curl.exe")
            .args([
                "-q",
                "--silent",
                "--fail",
                "--proto",
                "=https",
                "--connect-timeout",
                "12",
                "--max-time",
                "120",
                "--retry",
                "1",
                "--max-filesize",
                &limit.to_string(),
            ])
            .arg(format!("{BASE}/{name}"))
            .stdout(file)
            .spawn()?;
        loop {
            let n = fs::metadata(&path)
                .map(|m| m.len() as usize)
                .unwrap_or_default();
            if stop.load(Ordering::Relaxed) || n > limit {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Загрузка отменена".into());
            }
            if let Some(status) = child.try_wait()? {
                if !status.success() {
                    return Err(
                        "Не удалось получить обновление с GitHub. Проверьте подключение.".into(),
                    );
                }
                break;
            }
            progress(n);
            thread::sleep(Duration::from_millis(180));
        }
        let bytes = fs::read(&path)?;
        if bytes.len() > limit {
            return Err("Превышен размер пакета".into());
        }
        Ok(bytes)
    })();
    let _ = fs::remove_file(path);
    result
}
fn manifest(data: &[u8]) -> Res<Value> {
    let outer: Value = serde_json::from_slice(data)?;
    let body = outer["body"].as_str().ok_or("Нет описания обновления")?;
    let hex = outer["signature"]
        .as_str()
        .filter(|s| s.is_ascii() && s.len() == 128)
        .ok_or("Нет подписи")?;
    let mut sig = [0u8; 64];
    for (i, v) in sig.iter_mut().enumerate() {
        *v = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16)?;
    }
    VerifyingKey::from_bytes(include_bytes!("../update.pub"))?
        .verify_strict(body.as_bytes(), &Signature::from_bytes(&sig))
        .map_err(|_| "Подпись обновления недействительна")?;
    Ok(serde_json::from_str(body)?)
}
fn plan(data: &[u8], current: &[u8], version: Option<&str>) -> Res<Option<Plan>> {
    let m = manifest(data)?;
    let next = m["version"].as_str().ok_or("Нет версии")?;
    if let Some(v) = version {
        if number(next)? <= number(v)? {
            return Ok(None);
        }
    }
    let base = hash(current);
    let result = m["sha"].as_str().ok_or("Нет контрольной суммы")?.to_owned();
    if result == base {
        return Ok(None);
    }
    let partial = m["patches"][&base].is_object();
    if !partial && version.is_none() {
        return Err("Эта сборка не поддерживается. Используйте последний MSI.".into());
    }
    let item = if partial {
        &m["patches"][&base]
    } else {
        &m["full"]
    };
    let payload = item["sha"]
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        .ok_or("Неверное имя пакета")?
        .to_owned();
    let size = m["size"].as_u64().unwrap_or_default() as usize;
    let bytes = item["size"].as_u64().unwrap_or_default() as usize;
    if !(1..=LIMIT).contains(&size) || !(1..=LIMIT).contains(&bytes) {
        return Err("Неверный размер обновления".into());
    }
    Ok(Some(Plan {
        version: next.to_owned(),
        base,
        partial,
        payload,
        size,
        bytes,
        result,
    }))
}
pub fn check(path: &Path, version: Option<&str>, stop: &AtomicBool) -> Res<Option<Plan>> {
    let data = fetch("latest.json", 128 * 1024, stop, |_| {})?;
    plan(&data, &fs::read(path)?, version)
}
fn apply(old: &[u8], mut patch: &[u8], size: usize) -> Res<Vec<u8>> {
    let mut out = Vec::with_capacity(size);
    while !patch.is_empty() {
        if patch.len() < 8 {
            return Err("Неполный блок".into());
        }
        let offset = u32::from_le_bytes(patch[..4].try_into()?) as usize;
        let n = u32::from_le_bytes(patch[4..8].try_into()?) as usize;
        patch = &patch[8..];
        if n == 0 || out.len() + n > size {
            return Err("Неверная длина блока".into());
        }
        if offset == u32::MAX as usize {
            out.extend_from_slice(patch.get(..n).ok_or("Блок обрезан")?);
            patch = &patch[n..];
        } else {
            out.extend_from_slice(old.get(offset..offset + n).ok_or("Нет исходного блока")?);
        }
    }
    Ok(out)
}
fn unpack(p: &Plan, old: &[u8], package: &[u8]) -> Res<Vec<u8>> {
    if hash(old) != p.base || package.len() != p.bytes || hash(package) != p.payload {
        return Err("Контрольная сумма пакета не совпадает".into());
    }
    let mut decoded = vec![];
    flate2::read::GzDecoder::new(package)
        .take((LIMIT * 2) as u64)
        .read_to_end(&mut decoded)?;
    let exe = if p.partial {
        apply(old, &decoded, p.size)?
    } else {
        decoded
    };
    if exe.len() != p.size || hash(&exe) != p.result || !exe.starts_with(b"MZ") {
        return Err("Проверка новой версии не пройдена".into());
    }
    Ok(exe)
}
pub fn install(path: &Path, p: &Plan, stop: &AtomicBool, progress: impl FnMut(usize)) -> Res<()> {
    let data = fetch(&format!("{}.bin", p.payload), p.bytes, stop, progress)?;
    let exe = unpack(p, &fs::read(path)?, &data)?;
    if stop.load(Ordering::Relaxed) {
        return Err("Обновление отменено".into());
    }
    replace(path, &exe, &p.base, |target| {
        Command::new(target)
            .current_dir(target.parent().unwrap())
            .spawn()?;
        Ok(())
    })
}
fn replace(
    path: &Path,
    exe: &[u8],
    expected: &str,
    launch: impl FnOnce(&Path) -> Res<()>,
) -> Res<()> {
    let tmp = path.with_extension(format!("{}.new", std::process::id()));
    let backup = path.with_extension(format!("{}.bak", std::process::id()));
    let mut file = fs::File::create_new(&tmp)?;
    let res = (|| -> Res<()> {
        file.write_all(exe)?;
        file.sync_all()?;
        drop(file);
        if backup.exists() || hash(&fs::read(path)?) != expected {
            return Err("Файлы изменились. Повторите проверку.".into());
        }
        fs::rename(path, &backup)?;
        if let Err(e) = fs::rename(&tmp, path) {
            fs::rename(&backup, path)?;
            return Err(e.into());
        }
        if let Err(e) = launch(path) {
            fs::rename(path, &tmp)?;
            fs::rename(&backup, path)?;
            return Err(e);
        }
        let _ = fs::remove_file(&backup);
        Ok(())
    })();
    let _ = fs::remove_file(tmp);
    res
}
#[test]
fn patch_bounds_and_recovery() -> Res<()> {
    assert!(number("1.11.0")? > number("1.9.9")?);
    assert!(manifest(br#"{"body":"{}","signature":"bad"}"#).is_err());
    assert_eq!(
        apply(
            b"abc",
            &[1, 0, 0, 0, 2, 0, 0, 0, 255, 255, 255, 255, 1, 0, 0, 0, 65],
            3
        )?,
        b"bcA"
    );
    assert!(apply(b"a", &[1, 0, 0, 0, 2, 0, 0, 0], 2).is_err());
    let dir = std::env::temp_dir().join(format!("averec-recovery-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let path = dir.join("old.exe");
    fs::write(&path, b"old")?;
    assert!(replace(&path, b"new", &hash(b"old"), |_| Err("test".into())).is_err());
    assert_eq!(fs::read(&path)?, b"old");
    fs::remove_file(path)?;
    fs::remove_dir(dir)?;
    Ok(())
}
#[test]
#[ignore = "run after publish.ps1"]
fn roundtrip() -> Res<()> {
    let data = fs::read("updates/latest.json")?;
    let current = fs::read("target/release/averec-desktop.exe")?;
    assert!(plan(&data, &current, Some(env!("CARGO_PKG_VERSION")))?.is_none());
    for base in [
        "",
        ".tools/averec-1.2.exe",
        ".tools/verify11/AveRec/bin/AveRec.exe",
    ] {
        let old = if base.is_empty() {
            vec![]
        } else {
            fs::read(base)?
        };
        let p = plan(&data, &old, Some("1.0.0"))?.unwrap();
        assert_eq!(p.partial, !old.is_empty());
        let mut pkg = fs::read(format!("updates/{}.bin", p.payload))?;
        assert_eq!(unpack(&p, &old, &pkg)?, current);
        pkg[0] ^= 1;
        assert!(unpack(&p, &old, &pkg).is_err());
    }
    Ok(())
}
