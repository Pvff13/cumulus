//! Desktop notifications (Windows toasts, the desktop's own on Linux).

/// Shows a notification; `click` runs if it's clicked. Blocks for a moment
/// (on Linux until it's gone), so call it from a background thread.
#[cfg(windows)]
pub fn show(title: &str, body: &str, click: impl Fn() + Send + 'static) -> Result<(), String> {
    use std::sync::Mutex;
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    use windows::core::HSTRING;

    /// Kept alive so that clicking still works later.
    static SHOWN: Mutex<Vec<ToastNotification>> = Mutex::new(Vec::new());

    register_name();
    let xml = format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual><audio silent=\"true\"/></toast>",
        escape(title),
        escape(body)
    );
    let run = || -> windows::core::Result<()> {
        let doc = XmlDocument::new()?;
        doc.LoadXml(&HSTRING::from(xml))?;
        let toast = ToastNotification::CreateToastNotification(&doc)?;
        toast.Activated(&TypedEventHandler::new(move |_, _| {
            click();
            Ok(())
        }))?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(crate::APP_ID))?.Show(&toast)?;
        let mut shown = SHOWN.lock().unwrap();
        shown.push(toast);
        if shown.len() > 10 {
            shown.remove(0);
        }
        Ok(())
    };
    run().map_err(|e| e.to_string())
}

/// Whether Windows is set not to show our notifications (looked up at most
/// every few seconds, so Settings can ask on every frame).
pub fn blocked() -> bool {
    #[cfg(windows)]
    {
        use std::time::{Duration, Instant};
        use windows::UI::Notifications::{NotificationSetting, ToastNotificationManager};
        static LAST: std::sync::Mutex<Option<(Instant, bool)>> = std::sync::Mutex::new(None);
        let mut last = LAST.lock().unwrap();
        if let Some((at, blocked)) = *last {
            if at.elapsed() < Duration::from_secs(5) {
                return blocked;
            }
        }
        let id = windows::core::HSTRING::from(crate::APP_ID);
        // An error means Windows doesn't know us yet: `show` takes care of that.
        let setting = ToastNotificationManager::CreateToastNotifierWithId(&id).and_then(|n| n.Setting());
        let blocked = setting.is_ok_and(|s| s != NotificationSetting::Enabled);
        *last = Some((Instant::now(), blocked));
        blocked
    }
    #[cfg(not(windows))]
    false
}

/// Tells Windows the name and icon to show with our notifications (without
/// it, they only appear if the installer's Start-menu shortcut exists).
#[cfg(windows)]
fn register_name() {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| {
        let icon = crate::paths::data_dir().join("icon.png");
        if !icon.exists() {
            let _ = std::fs::write(&icon, include_bytes!("../assets/icon.png"));
        }
        let key = format!(r"HKCU\Software\Classes\AppUserModelId\{}", crate::APP_ID);
        crate::autostart::reg(&["add", &key, "/v", "DisplayName", "/t", "REG_SZ", "/d", "Cumulus", "/f"]);
        crate::autostart::reg(&["add", &key, "/v", "IconUri", "/t", "REG_SZ", "/d", &icon.display().to_string(), "/f"]);
    });
}

#[cfg(target_os = "linux")]
pub fn show(title: &str, body: &str, click: impl Fn() + Send + 'static) -> Result<(), String> {
    use std::collections::HashMap;
    use zbus::zvariant::Value;
    let run = || -> zbus::Result<()> {
        let bus = zbus::blocking::Connection::session()?;
        let proxy = zbus::blocking::Proxy::new(
            &bus,
            "org.freedesktop.Notifications",
            "/org/freedesktop/Notifications",
            "org.freedesktop.Notifications",
        )?;
        // Listen first, so a quick click isn't missed.
        let signals = proxy.receive_all_signals()?;
        let hints: HashMap<&str, Value<'_>> = HashMap::from([("desktop-entry", Value::from("cumulus"))]);
        let id: u32 = proxy.call(
            "Notify",
            &("Cumulus", 0u32, "cumulus", title, escape(body), vec!["default", "Open"], hints, -1i32),
        )?;
        for m in signals {
            let header = m.header();
            let member = header.member().map(|n| n.to_string()).unwrap_or_default();
            match member.as_str() {
                "ActionInvoked" if m.body().deserialize::<(u32, String)>().is_ok_and(|(i, _)| i == id) => {
                    click();
                    break;
                }
                "NotificationClosed" if m.body().deserialize::<(u32, u32)>().is_ok_and(|(i, _)| i == id) => break,
                _ => {}
            }
        }
        Ok(())
    };
    run().map_err(|e| e.to_string())
}

fn escape(s: &str) -> String {
    let clean = s.chars().filter(|c| !c.is_control() || *c == '\n').collect::<String>();
    clean.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    #[test]
    fn titles_cant_break_the_markup() {
        assert_eq!(super::escape("a <b> & \"c\"\u{0}"), "a &lt;b&gt; &amp; &quot;c&quot;");
    }

    /// Needs a notification service on the session bus that "clicks" what it
    /// gets: `dbus-run-session` with a small fake one.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore]
    fn clicks_come_back() {
        let (tx, rx) = std::sync::mpsc::channel();
        super::show("New from <someone>", "a & b", move || tx.send(()).unwrap()).unwrap();
        rx.try_recv().expect("the click");
    }
}
