use super::*;
use libloading::Library;
use std::ffi::{c_char, c_void, CStr, CString};
type Ptr = *mut c_void;
type ResultFn = unsafe extern "C" fn(Ptr) -> *const c_char;
type Free = unsafe extern "C" fn(Ptr);

pub struct Engine {
    rec: Ptr,
    model: Ptr,
    speaker: Ptr,
    accept: unsafe extern "C" fn(Ptr, *const i16, i32) -> i32,
    partial: ResultFn,
    result: ResultFn,
    end: ResultFn,
    free: Free,
    free_m: Free,
    free_s: Free,
    _dll: Library,
    profiles: Vec<Vec<f32>>,
    start: usize,
    count: usize,
}

fn identify(
    profiles: &mut Vec<Vec<f32>>,
    mut x: Vec<f32>,
    frames: u64,
    threshold: f32,
) -> Option<usize> {
    fn norm(x: &mut [f32]) {
        let n = x.iter().map(|a| a * a).sum::<f32>().sqrt().max(1e-8);
        for a in x {
            *a /= n
        }
    }
    if x.is_empty() || frames < 50 {
        return None;
    }
    norm(&mut x);
    let mut best = (-1., 0);
    for (i, p) in profiles.iter().enumerate() {
        let score = p.iter().zip(&x).map(|(a, b)| a * b).sum::<f32>();
        if score > best.0 {
            best = (score, i)
        }
    }
    if best.0 >= threshold {
        if frames >= 120 {
            let p = &mut profiles[best.1];
            for (a, b) in p.iter_mut().zip(x) {
                *a = 0.8 * *a + 0.2 * b
            }
            norm(p)
        }
        Some(best.1 + 1)
    } else if frames >= 85 || profiles.is_empty() {
        profiles.push(x);
        Some(profiles.len())
    } else {
        None
    }
}

impl Engine {
    pub fn new(id: usize, fast: bool) -> Res<Self> {
        unsafe {
            let dll = Library::new(std::env::current_exe()?.with_file_name("libvosk.dll"))?;
            macro_rules! sym {
                ($name:literal,$ty:ty) => {
                    *dll.get::<$ty>(concat!("vosk_", $name).as_bytes())?
                };
            }
            (sym!("set_log_level", unsafe extern "C" fn(i32)))(-1);
            let open = sym!("model_new", unsafe extern "C" fn(*const c_char) -> Ptr);
            let voice = sym!("spk_model_new", unsafe extern "C" fn(*const c_char) -> Ptr);
            let make = sym!(
                "recognizer_new_spk",
                unsafe extern "C" fn(Ptr, f32, Ptr) -> Ptr
            );
            let mut e = Self {
                rec: std::ptr::null_mut(),
                model: std::ptr::null_mut(),
                speaker: std::ptr::null_mut(),
                accept: sym!(
                    "recognizer_accept_waveform_s",
                    unsafe extern "C" fn(Ptr, *const i16, i32) -> i32
                ),
                partial: sym!("recognizer_partial_result", ResultFn),
                result: sym!("recognizer_result", ResultFn),
                end: sym!("recognizer_final_result", ResultFn),
                free: sym!("recognizer_free", Free),
                free_m: sym!("model_free", Free),
                free_s: sym!("spk_model_free", Free),
                _dll: dll,
                profiles: vec![],
                start: 0,
                count: 0,
            };
            let path = |i: usize| -> Res<CString> {
                Ok(CString::new(
                    models::recognizer_dir(i, fast)?
                        .to_string_lossy()
                        .as_bytes(),
                )?)
            };
            e.model = open(path(id)?.as_ptr());
            if e.model.is_null() {
                return Err("Не удалось открыть языковую модель".into());
            }
            e.speaker = voice(path(SPK)?.as_ptr());
            if e.speaker.is_null() {
                return Err("Не удалось открыть модель голосов".into());
            }
            e.rec = make(e.model, 16000., e.speaker);
            if e.rec.is_null() {
                return Err("Ошибка запуска Vosk".into());
            }
            Ok(e)
        }
    }
    pub fn feed(&mut self, buf: &[i16], threshold: f32) -> Res<Option<Event>> {
        let last = buf.is_empty();
        let done = last
            || match unsafe { (self.accept)(self.rec, buf.as_ptr(), buf.len() as i32) } {
                0 => false,
                1 => true,
                _ => return Err("Ошибка обработки речи".into()),
            };
        let previous = self.count;
        self.count += buf.len();
        if !done && previous / 4800 == self.count / 4800 {
            return Ok(None);
        }
        let f = if last {
            self.end
        } else if done {
            self.result
        } else {
            self.partial
        };
        let v: serde_json::Value =
            unsafe { serde_json::from_slice(CStr::from_ptr(f(self.rec)).to_bytes())? };
        if !done {
            return Ok(Some(Event::Draft(
                v["partial"].as_str().unwrap_or("").into(),
            )));
        }
        let start = self.start;
        self.start = self.count;
        let text = v["text"].as_str().unwrap_or("").to_string();
        if text.is_empty() {
            return Ok(Some(Event::Draft(String::new())));
        }
        let x = serde_json::from_value(v["spk"].clone()).unwrap_or_default();
        let who = identify(
            &mut self.profiles,
            x,
            v["spk_frames"].as_u64().unwrap_or_default(),
            threshold,
        );
        Ok(Some(Event::Line(Line {
            who,
            text,
            sec: start / 16000,
        })))
    }
}
impl Drop for Engine {
    fn drop(&mut self) {
        unsafe {
            if !self.rec.is_null() {
                (self.free)(self.rec)
            }
            if !self.speaker.is_null() {
                (self.free_s)(self.speaker)
            }
            if !self.model.is_null() {
                (self.free_m)(self.model)
            }
        }
    }
}
#[test]
fn speakers() {
    let mut p = vec![];
    for (x, id) in [(vec![1., 0.], 1), (vec![0., 1.], 2), (vec![0.9, 0.1], 1)] {
        assert_eq!(identify(&mut p, x, 140, 0.55), Some(id))
    }
    assert_eq!(identify(&mut p, vec![], 0, 0.55), None)
}
