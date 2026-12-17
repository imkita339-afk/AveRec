use super::*;
use std::{
    ffi::OsString,
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::Path,
};
use windows_sys::Win32::UI::{Controls::Dialogs::*, Input::KeyboardAndMouse::GetActiveWindow};

pub struct Selection {
    pub files: Vec<PathBuf>,
    pub index: usize,
    pub sound: bool,
    pub text: bool,
}
impl Selection {
    pub fn load(last: Option<&PathBuf>) -> Res<Self> {
        let mut files = vec![];
        for entry in fs::read_dir(records())? {
            let path = entry?.path();
            if path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("wav"))
                && path.is_file()
            {
                files.push(path)
            }
        }
        files.sort_unstable_by(|a, b| b.cmp(a));
        if files.is_empty() {
            return Err("Пока нет записей. Сначала запишите разговор.".into());
        }
        let index = files.iter().position(|p| Some(p) == last).unwrap_or(0);
        let text = files[index].with_extension("txt").is_file();
        Ok(Self {
            files,
            index,
            sound: true,
            text,
        })
    }
    pub fn source(&self) -> &Path {
        &self.files[self.index]
    }
    pub fn choose(&self) -> Res<Option<PathBuf>> {
        let ext = if self.sound { "wav" } else { "txt" };
        let filter = if self.sound && self.text {
            "Аудио и расшифровка (*.wav, *.txt)\0*.wav;*.txt\0\0"
        } else if self.sound {
            "Аудиозапись (*.wav)\0*.wav\0\0"
        } else {
            "Расшифровка (*.txt)\0*.txt\0\0"
        };
        let filter: Vec<u16> = filter.encode_utf16().collect();
        let title: Vec<u16> = "Сохранить копию записи\0".encode_utf16().collect();
        let mut name = vec![0u16; 32768];
        let suggested = self.source().with_extension(ext);
        for (out, ch) in name
            .iter_mut()
            .zip(suggested.file_name().unwrap().encode_wide())
        {
            *out = ch
        }
        let mut dialog: OPENFILENAMEW = unsafe { std::mem::zeroed() };
        dialog.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        dialog.hwndOwner = unsafe { GetActiveWindow() };
        dialog.lpstrTitle = title.as_ptr();
        dialog.lpstrFilter = filter.as_ptr();
        dialog.nFilterIndex = 1;
        dialog.lpstrFile = name.as_mut_ptr();
        dialog.nMaxFile = name.len() as u32;
        dialog.Flags = OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST | OFN_NOTESTFILECREATE;
        if unsafe { GetSaveFileNameW(&mut dialog) } == 0 {
            let code = unsafe { CommDlgExtendedError() };
            if code == 0 {
                return Ok(None);
            }
            return Err(format!("Не удалось открыть окно сохранения ({code})").into());
        }
        let end = name.iter().position(|&n| n == 0).unwrap_or(name.len());
        Ok(Some(PathBuf::from(OsString::from_wide(&name[..end]))))
    }
    pub fn save(&self, mut dest: PathBuf) -> Res<Vec<PathBuf>> {
        if !self.sound && !self.text {
            return Err("Выберите формат".into());
        }
        if dest
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("txt") || s.eq_ignore_ascii_case("wav"))
        {
            dest.set_extension("");
        }
        let mut created = Vec::new();
        let result = (|| -> io::Result<()> {
            for (enabled, ext) in [(self.sound, "wav"), (self.text, "txt")] {
                if !enabled {
                    continue;
                }
                let mut input = fs::File::open(self.source().with_extension(ext))?;
                let mut path = dest.clone().into_os_string();
                path.push(format!(".{ext}"));
                let path = PathBuf::from(path);
                let mut file = fs::File::create_new(&path)?;
                created.push(path);
                io::copy(&mut input, &mut file)?;
                file.sync_all()?;
            }
            Ok(())
        })();
        if let Err(e) = result {
            for p in &created {
                let _ = fs::remove_file(p);
            }
            if e.kind() == io::ErrorKind::AlreadyExists {
                return Err("Файл с таким именем уже есть. Выберите другое имя или папку.".into());
            }
            return Err(e.into());
        }
        Ok(created)
    }
}
#[test]
fn export_pair_and_conflict() -> Res<()> {
    let dir = std::env::temp_dir().join(format!("AveRec-{}-{}", std::process::id(), stamp()));
    fs::create_dir(&dir)?;
    let src = dir.join("source.wav");
    fs::write(&src, b"audio")?;
    fs::write(src.with_extension("txt"), "Участник 1")?;
    let mut s = Selection {
        files: vec![src],
        index: 0,
        sound: true,
        text: true,
    };
    let dst = dir.join("Встреча 1.2.wav");
    let pair = s.save(dst.clone())?;
    assert_eq!(fs::read(&pair[0])?, b"audio");
    assert_eq!(
        fs::read_to_string(dir.join("Встреча 1.2.txt"))?,
        "Участник 1"
    );
    fs::remove_file(&dst)?;
    assert!(s.save(dst.clone()).is_err());
    assert!(!dst.exists());
    assert_eq!(fs::read_to_string(&pair[1])?, "Участник 1");
    s.text = false;
    assert_eq!(s.save(dst.clone())?, vec![dst]);
    s.sound = false;
    s.text = true;
    assert_eq!(s.save(dir.join("Текст"))?, vec![dir.join("Текст.txt")]);
    for file in fs::read_dir(&dir)? {
        fs::remove_file(file?.path())?
    }
    fs::remove_dir(dir)?;
    Ok(())
}
