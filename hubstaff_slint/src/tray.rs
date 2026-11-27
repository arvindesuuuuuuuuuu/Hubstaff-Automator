use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder,
    menu::{Menu, MenuItem},
};

pub fn create_tray() -> Result<(TrayIcon, MenuItem, MenuItem), Box<dyn std::error::Error>> {
    let tray_menu = Menu::new();
    let show_i = MenuItem::new("Open Widget", true, None);
    let exit_i = MenuItem::new("Exit", true, None);
    tray_menu.append(&show_i)?;
    tray_menu.append(&exit_i)?;

    const ICON_RGBA: &[u8] = include_bytes!("../icon_32.rgba");
    let icon = Icon::from_rgba(ICON_RGBA.to_vec(), 32, 32)?;

    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(tray_menu))
        .with_tooltip("Hubstaff Automator — click to open")
        .with_icon(icon)
        .build()?;

    Ok((tray, show_i, exit_i))
}
