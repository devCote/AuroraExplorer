#![cfg_attr(all(windows,not(debug_assertions)),windows_subsystem="windows")]
#[cfg(not(windows))] fn main(){eprintln!("Aurora Explorer requires Windows.");}
#[cfg(windows)] mod win;
#[cfg(windows)] mod drag_drop;
#[cfg(windows)] mod dialog;
#[cfg(windows)] mod app;
#[cfg(windows)] mod edit_theme;
#[cfg(windows)] mod gallery;
#[cfg(windows)] mod text_view;
#[cfg(windows)] mod video;
#[cfg(windows)] mod music;
#[cfg(windows)] mod music_visual;
#[cfg(windows)] mod transport_icons;
#[cfg(windows)] mod music_smtc;
#[cfg(windows)] mod music_decode;
#[cfg(windows)] mod music_eq_mft;
#[cfg(windows)] mod music_eq_ui;
mod music_eq;
mod music_fade;
mod music_rg;
#[cfg(windows)] mod native_audio;
#[cfg(windows)] fn main(){
 if std::env::args_os().nth(1).as_deref()==Some(std::ffi::OsStr::new("--native-audio-qa")){
    std::process::exit(native_audio::run_cli());
 }
 if std::env::args_os().nth(1).as_deref()==Some(std::ffi::OsStr::new("--native-mix-qa")){
    std::process::exit(native_audio::run_mix_cli());
 }
 if std::env::args_os().nth(1).as_deref()==Some(std::ffi::OsStr::new("--native-control-qa")){
    std::process::exit(native_audio::run_control_cli());
 }
 if std::env::args_os().nth(1).as_deref()==Some(std::ffi::OsStr::new("--native-exclusive-qa")){
    std::process::exit(native_audio::run_exclusive_cli());
 }
 unsafe{app::run();}
}
