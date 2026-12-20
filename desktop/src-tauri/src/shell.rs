//! "Convert with Ultimate File Converter" context-menu integration
//! (PLATFORMS.md). Every mechanism only launches the app with the selected
//! paths as separate argv entries — no shell interpolation of file names, and
//! nothing is converted in the file manager's process. Registration is
//! per-user and fully reversible.

use serde::Serialize;
#[allow(unused_imports)] // Path is used only by the Linux implementation.
use std::path::{Path, PathBuf};

pub const LABEL: &str = "Convert with Ultimate File Converter";

#[derive(Debug, Serialize, Clone)]
pub struct Integration {
    /// e.g. "nautilus", "dolphin", "thunar", "nemo", "windows-explorer", "macos-finder".
    pub id: &'static str,
    pub name: &'static str,
    /// The file manager (or OS facility) seems to be present.
    pub detected: bool,
    /// Our entry is currently registered.
    pub installed: bool,
    pub location: Option<PathBuf>,
}

fn exe() -> std::io::Result<PathBuf> {
    // An AppImage runs from a temporary mount; the stable path is $APPIMAGE.
    if let Some(p) = std::env::var_os("APPIMAGE") {
        return Ok(PathBuf::from(p));
    }
    std::env::current_exe()
}

// ------------------------------------------------------------ Linux

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn home() -> PathBuf {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default()
    }
    fn data_home() -> PathBuf {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home().join(".local/share"))
    }
    fn config_home() -> PathBuf {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home().join(".config"))
    }
    fn on_path(bin: &str) -> bool {
        std::env::var_os("PATH")
            .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(bin).is_file()))
    }

    /// Quote for a .desktop `Exec=` key (spec: reserved characters inside double quotes).
    fn desktop_exec_quote(p: &Path) -> String {
        let s = p.to_string_lossy();
        let mut out = String::from("\"");
        for c in s.chars() {
            if matches!(c, '"' | '`' | '$' | '\\') {
                out.push('\\');
            }
            out.push(c);
        }
        out.push('"');
        // In a desktop entry, a literal % must be written %% and backslashes are escaped again.
        out.replace('%', "%%").replace('\\', "\\\\")
    }

    /// POSIX single-quoted string for the Nautilus script.
    fn sh_quote(p: &Path) -> String {
        format!("'{}'", p.to_string_lossy().replace('\'', "'\\''"))
    }

    fn xml_escape(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    }

    fn nautilus() -> PathBuf {
        data_home().join("nautilus/scripts").join(LABEL)
    }
    fn dolphin() -> PathBuf {
        data_home().join("kio/servicemenus/ultimate-file-converter.desktop")
    }
    fn nemo() -> PathBuf {
        data_home().join("nemo/actions/ultimate-file-converter.nemo_action")
    }
    fn thunar() -> PathBuf {
        config_home().join("Thunar/uca.xml")
    }
    const THUNAR_ID: &str = "ultimate-file-converter-convert";

    pub fn status() -> Vec<Integration> {
        let thunar_installed =
            std::fs::read_to_string(thunar()).is_ok_and(|s| s.contains(THUNAR_ID));
        vec![
            Integration {
                id: "nautilus",
                name: "Files (Nautilus, GNOME)",
                detected: on_path("nautilus"),
                installed: nautilus().exists(),
                location: Some(nautilus()),
            },
            Integration {
                id: "dolphin",
                name: "Dolphin (KDE)",
                detected: on_path("dolphin"),
                installed: dolphin().exists(),
                location: Some(dolphin()),
            },
            Integration {
                id: "thunar",
                name: "Thunar (Xfce)",
                detected: on_path("thunar"),
                installed: thunar_installed,
                location: Some(thunar()),
            },
            Integration {
                id: "nemo",
                name: "Nemo (Cinnamon)",
                detected: on_path("nemo"),
                installed: nemo().exists(),
                location: Some(nemo()),
            },
        ]
    }

    fn write(path: &Path, content: &str, executable: bool) -> std::io::Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(path, content)?;
        let mode = if executable { 0o755 } else { 0o644 };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
    }

    pub fn install() -> std::io::Result<Vec<PathBuf>> {
        let exe = exe()?;
        let mut done = Vec::new();
        // Nautilus: scripts receive the selection as arguments ("Scripts" submenu).
        write(
            &nautilus(),
            &format!(
                "#!/bin/sh\n# {LABEL} (installed by Ultimate File Converter; remove with --uninstall-shell-integration)\nexec {} \"$@\"\n",
                sh_quote(&exe)
            ),
            true,
        )?;
        done.push(nautilus());
        // Dolphin / KDE service menu (KF5 and KF6 read this directory; KF6 requires the executable bit).
        let exec = format!("{} %F", desktop_exec_quote(&exe));
        write(
            &dolphin(),
            &format!(
                "[Desktop Entry]\nType=Service\nMimeType=all/allfiles;\nActions=ufcConvert;\nX-KDE-Priority=TopLevel\n\n[Desktop Action ufcConvert]\nName={LABEL}\nIcon=ultimate-file-converter\nExec={exec}\n"
            ),
            true,
        )?;
        done.push(dolphin());
        // Nemo action.
        write(
            &nemo(),
            &format!(
                "[Nemo Action]\nActive=true\nName={LABEL}\nComment=Open the selected files in Ultimate File Converter\nExec={exec}\nIcon-Name=ultimate-file-converter\nSelection=notnone\nExtensions=nodirs;\n"
            ),
            false,
        )?;
        done.push(nemo());
        // Thunar custom action: edit uca.xml, preserving the user's other actions.
        let path = thunar();
        let current = std::fs::read_to_string(&path).unwrap_or_default();
        if !current.contains(THUNAR_ID) {
            let action = format!(
                "<action>\n\t<icon>ultimate-file-converter</icon>\n\t<name>{}</name>\n\t<unique-id>{THUNAR_ID}</unique-id>\n\t<command>{} %F</command>\n\t<description>Open the selected files in Ultimate File Converter</description>\n\t<patterns>*</patterns>\n\t<other-files/>\n\t<audio-files/>\n\t<image-files/>\n\t<text-files/>\n\t<video-files/>\n</action>\n",
                xml_escape(LABEL),
                xml_escape(&sh_quote(&exe)),
            );
            let updated = if let Some(i) = current.rfind("</actions>") {
                format!("{}{action}{}", &current[..i], &current[i..])
            } else if current.trim().is_empty() {
                format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<actions>\n{action}</actions>\n"
                )
            } else {
                return Err(std::io::Error::other(format!(
                    "{} is not a Thunar actions file; left unchanged",
                    path.display()
                )));
            };
            write(&path, &updated, false)?;
        }
        done.push(path);
        Ok(done)
    }

    pub fn uninstall() -> std::io::Result<Vec<PathBuf>> {
        let mut removed = Vec::new();
        for p in [nautilus(), dolphin(), nemo()] {
            if p.exists() {
                std::fs::remove_file(&p)?;
                removed.push(p);
            }
        }
        let path = thunar();
        if let Ok(s) = std::fs::read_to_string(&path)
            && let Some(id) = s.find(THUNAR_ID)
        {
            let start = s[..id].rfind("<action>");
            let end = s[id..]
                .find("</action>")
                .map(|e| id + e + "</action>".len());
            if let (Some(a), Some(b)) = (start, end) {
                let b = if s[b..].starts_with('\n') { b + 1 } else { b };
                std::fs::write(&path, format!("{}{}", &s[..a], &s[b..]))?;
                removed.push(path);
            }
        }
        Ok(removed)
    }
}

// ------------------------------------------------------------ Windows

#[cfg(windows)]
mod imp {
    //! Classic per-user shell verb under HKCU\Software\Classes\*\shell. On
    //! Windows 11 it appears under "Show more options"; the top-level menu
    //! requires an IExplorerCommand handler with package identity, which 2.0.0
    //! does not ship (see docs/PLATFORMS.md). The NSIS/MSI installers register
    //! the same keys; these functions let the app repair or remove them.
    use super::*;
    use std::process::Command;

    const KEY: &str = r"HKCU\Software\Classes\*\shell\UltimateFileConverter";
    const MACHINE_KEY: &str = r"HKLM\Software\Classes\*\shell\UltimateFileConverter";

    fn reg(args: &[&str]) -> std::io::Result<bool> {
        use std::os::windows::process::CommandExt;
        Ok(Command::new("reg.exe")
            .args(args)
            .creation_flags(0x0800_0000)
            .status()?
            .success())
    }

    pub fn status() -> Vec<Integration> {
        // A per-machine MSI registers the same verb under HKLM; report it but
        // only manage the per-user key from the app.
        let user = reg(&["query", KEY]).unwrap_or(false);
        let machine = reg(&["query", MACHINE_KEY]).unwrap_or(false);
        let mut v = vec![Integration {
            id: "windows-explorer",
            name: "File Explorer",
            detected: true,
            installed: user,
            location: None,
        }];
        if machine {
            v.push(Integration {
                id: "windows-explorer-machine",
                name: "File Explorer (all users, from the installer)",
                detected: true,
                installed: true,
                location: None,
            });
        }
        v
    }

    pub fn install() -> std::io::Result<Vec<PathBuf>> {
        let exe = exe()?;
        let exe_s = exe.to_string_lossy();
        let cmd = format!("\"{exe_s}\" \"%1\"");
        let icon = format!("\"{exe_s}\",0");
        let ok = reg(&["add", KEY, "/v", "MUIVerb", "/d", LABEL, "/f"])?
            && reg(&["add", KEY, "/v", "Icon", "/d", &icon, "/f"])?
            && reg(&["add", KEY, "/v", "MultiSelectModel", "/d", "Player", "/f"])?
            && reg(&["add", &format!(r"{KEY}\command"), "/ve", "/d", &cmd, "/f"])?;
        if ok {
            Ok(vec![])
        } else {
            Err(std::io::Error::other("reg.exe failed"))
        }
    }

    pub fn uninstall() -> std::io::Result<Vec<PathBuf>> {
        let _ = reg(&["delete", KEY, "/f"])?;
        Ok(vec![])
    }
}

// ------------------------------------------------------------ macOS

#[cfg(target_os = "macos")]
mod imp {
    //! A Finder Quick Action (Automator service) in ~/Library/Services that
    //! runs `open -a <app> <files>`; the app receives them through the
    //! standard open-documents event. Users may need to enable it once in
    //! System Settings → Keyboard → Keyboard Shortcuts → Services.
    use super::*;

    fn dir() -> PathBuf {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
            .join("Library/Services")
            .join(format!("{LABEL}.workflow"))
    }

    fn app_bundle() -> std::io::Result<PathBuf> {
        let exe = exe()?;
        exe.ancestors()
            .find(|p| p.extension().is_some_and(|e| e == "app"))
            .map(Path::to_path_buf)
            .ok_or_else(|| std::io::Error::other("not running from an .app bundle"))
    }

    fn xml(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }

    pub fn status() -> Vec<Integration> {
        vec![Integration {
            id: "macos-finder",
            name: "Finder Quick Action",
            detected: true,
            installed: dir().exists(),
            location: Some(dir()),
        }]
    }

    pub fn install() -> std::io::Result<Vec<PathBuf>> {
        let app = app_bundle()?;
        let app_q = format!("'{}'", app.to_string_lossy().replace('\'', "'\\''"));
        let script = format!("open -a {app_q} \"$@\"");
        let contents = dir().join("Contents");
        std::fs::create_dir_all(&contents)?;
        std::fs::write(
            contents.join("Info.plist"),
            format!(include_str!("../macos/Info.plist.tmpl"), label = xml(LABEL)),
        )?;
        std::fs::write(
            contents.join("document.wflow"),
            format!(
                include_str!("../macos/document.wflow.tmpl"),
                script = xml(&script)
            ),
        )?;
        Ok(vec![dir()])
    }

    pub fn uninstall() -> std::io::Result<Vec<PathBuf>> {
        if dir().exists() {
            std::fs::remove_dir_all(dir())?;
        }
        Ok(vec![dir()])
    }
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
mod imp {
    use super::*;
    pub fn status() -> Vec<Integration> {
        vec![]
    }
    pub fn install() -> std::io::Result<Vec<PathBuf>> {
        Err(std::io::Error::other(
            "no shell integration on this platform",
        ))
    }
    pub fn uninstall() -> std::io::Result<Vec<PathBuf>> {
        Ok(vec![])
    }
}

pub use imp::{install, status, uninstall};

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn install_and_uninstall_are_user_level_and_clean() {
        let t = tempfile_dir();
        // SAFETY: single-threaded test that owns these variables.
        unsafe {
            std::env::set_var("XDG_DATA_HOME", t.join("data"));
            std::env::set_var("XDG_CONFIG_HOME", t.join("config"));
        }
        let uca = t.join("config/Thunar/uca.xml");
        std::fs::create_dir_all(uca.parent().unwrap()).unwrap();
        let user_actions = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<actions>\n<action><name>Mine</name><unique-id>1</unique-id><command>echo %f</command></action>\n</actions>\n";
        std::fs::write(&uca, user_actions).unwrap();

        let files = install().unwrap();
        assert_eq!(files.len(), 4);
        assert!(status().iter().all(|i| i.installed), "{:?}", status());
        let dolphin = std::fs::read_to_string(
            t.join("data/kio/servicemenus/ultimate-file-converter.desktop"),
        )
        .unwrap();
        assert!(dolphin.contains("Exec=\"") && dolphin.contains("%F"));
        let uca_now = std::fs::read_to_string(&uca).unwrap();
        assert!(
            uca_now.contains("<name>Mine</name>")
                && uca_now.contains("ultimate-file-converter-convert")
        );
        roxml_ok(&uca_now);
        install().unwrap(); // idempotent
        assert_eq!(
            std::fs::read_to_string(&uca)
                .unwrap()
                .matches("ultimate-file-converter-convert")
                .count(),
            1
        );

        uninstall().unwrap();
        assert!(status().iter().all(|i| !i.installed));
        assert_eq!(
            std::fs::read_to_string(&uca).unwrap(),
            user_actions,
            "user's Thunar actions must be preserved exactly"
        );
        let _ = std::fs::remove_dir_all(&t);
    }

    fn tempfile_dir() -> PathBuf {
        let p = std::env::temp_dir().join(format!("ufc-shell-test-{}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn roxml_ok(s: &str) {
        assert!(s.matches("<action>").count() == s.matches("</action>").count());
    }
}
