#![windows_subsystem = "windows"]
#[path = "../update.rs"]
mod update;
use std::{
    os::windows::process::CommandExt, path::PathBuf, process::Command, sync::atomic::AtomicBool,
};
type Res<T> = Result<T, Box<dyn std::error::Error>>;
fn system(cmd: &str) -> Command {
    let mut c = Command::new(
        PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join("System32")
            .join(cmd),
    );
    c.creation_flags(0x08000000);
    c
}
#[link(name = "user32")]
extern "system" {
    fn MessageBoxW(owner: usize, text: *const u16, title: *const u16, flags: u32) -> i32;
}
fn message(text: &str, flags: u32) -> i32 {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    unsafe {
        MessageBoxW(
            0,
            wide(text).as_ptr(),
            wide("Обновление AveRec").as_ptr(),
            flags,
        )
    }
}
fn run() -> Res<()> {
    let path = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("Нет папки профиля")?)
        .join("AveRec/bin/AveRec.exe");
    if !path.is_file() {
        return Err(
            "Установленная AveRec не найдена. Для первой установки используйте AveRec-Setup.msi."
                .into(),
        );
    }
    let stop = AtomicBool::new(false);
    let Some(p) = update::check(&path, None, &stop)? else {
        message("Уже установлена актуальная версия.", 64);
        return Ok(());
    };
    if message(&format!("Завершите запись и закройте AveRec. Установить версию {} и запустить программу?\n\nЗагрузка с GitHub — {:.2} МБ. Модели и записи останутся на месте.",p.version,p.bytes as f32/1e6),0x24)==6{
    update::install(&path,&p,&stop,|_|{})?;
 }
    Ok(())
}
fn main() {
    unsafe {
        windows_sys::Win32::System::LibraryLoader::SetDefaultDllDirectories(0x800);
    }
    if let Err(e) = run() {
        message(&e.to_string(), 16);
    }
}
