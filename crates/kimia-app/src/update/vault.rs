//! The vault of the system: Credential Manager on Windows, Keychain on macOS.

#[cfg(windows)]
mod os {
    use windows::Win32::Security::Credentials::*;
    use windows::core::{PWSTR, w};

    const NAME: windows::core::PCWSTR = w!("Kimia/GitHub");

    pub fn save(key: &str) -> Result<(), String> {
        let (mut name, mut user) = (wide("Kimia/GitHub"), wide("kimia"));
        let mut blob = key.as_bytes().to_vec();
        let c = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(name.as_mut_ptr()),
            UserName: PWSTR(user.as_mut_ptr()),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            // Stays on this computer.
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        // SAFETY: every pointer lives until the end of the call.
        unsafe { CredWriteW(&c, 0) }.map_err(|e| e.message())
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    pub fn load() -> Option<String> {
        let mut c = std::ptr::null_mut();
        // SAFETY: the credential is freed after its only use.
        unsafe {
            CredReadW(NAME, CRED_TYPE_GENERIC, None, &mut c).ok()?;
            let b = std::slice::from_raw_parts((*c).CredentialBlob, (*c).CredentialBlobSize as usize).to_vec();
            CredFree(c.cast());
            String::from_utf8(b).ok()
        }
    }

    pub fn forget() {
        // SAFETY: plain call.
        let _ = unsafe { CredDeleteW(NAME, CRED_TYPE_GENERIC, None) };
    }
}

#[cfg(target_os = "macos")]
mod os {
    //! Through `security`: an app without a certificate changes identity at every version, and the
    //! Keychain would ask the user again after each update.
    use std::io::Write;
    use std::process::{Command, Stdio};

    fn run(line: &str) -> Option<String> {
        // Given as input, so that the key never shows in the list of processes.
        let mut c = Command::new("/usr/bin/security").arg("-i").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
        c.stdin.take()?.write_all(format!("{line}\n").as_bytes()).ok()?;
        let o = c.wait_with_output().ok()?;
        o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
    }

    pub fn save(key: &str) -> Result<(), String> {
        // The key only holds letters, digits and underscores.
        run(&format!("add-generic-password -U -s Kimia -a GitHub -w {key}"));
        // The tool does not always report a failure.
        if load().as_deref() == Some(key) { Ok(()) } else { Err("Keychain".into()) }
    }

    pub fn load() -> Option<String> {
        run("find-generic-password -s Kimia -a GitHub -w").filter(|k| !k.is_empty())
    }

    pub fn forget() {
        run("delete-generic-password -s Kimia -a GitHub");
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod os {
    pub fn save(_: &str) -> Result<(), String> {
        Err("no vault here".into())
    }
    pub fn load() -> Option<String> {
        None
    }
    pub fn forget() {}
}

pub use os::*;
