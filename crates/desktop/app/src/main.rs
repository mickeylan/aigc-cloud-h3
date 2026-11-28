// Windows 发布版不弹控制台
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    manju_desktop_lib::run()
}
