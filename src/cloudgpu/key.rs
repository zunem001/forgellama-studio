//! SSH ED25519 key generation & public key lookup for Cloud GPU tunnels.

use std::path::Path;
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

pub fn public_key(key_path: &str) -> Result<String, String> {
    let trimmed = key_path.trim();
    if trimmed.is_empty() || !Path::new(trimmed).is_absolute() {
        return Err("SSH key path must be an absolute path.".to_string());
    }

    let priv_path = Path::new(trimmed);
    let pub_path_str = format!("{}.pub", trimmed);
    let pub_path = Path::new(&pub_path_str);

    if let Some(parent) = priv_path.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            return Err(format!("Could not create SSH directory: {}", e));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }

    if pub_path.exists() {
        let content = std::fs::read_to_string(pub_path)
            .map_err(|e| format!("Failed reading SSH public key: {}", e))?;
        let line = content.trim().to_string();
        if !line.is_empty() {
            return Ok(line);
        }
    }

    if !priv_path.exists() {
        let mut cmd = Command::new("ssh-keygen");
        cmd.args([
            "-t",
            "ed25519",
            "-N",
            "",
            "-C",
            "forgellama-cloud-gpu",
            "-f",
            trimmed,
        ]);
        #[cfg(windows)]
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
        let out = cmd
            .output()
            .map_err(|e| format!("Failed running ssh-keygen: {}", e))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!("ssh-keygen failed: {}", err.trim()));
        }
    } else {
        // Derive public key from existing private key
        let mut cmd = Command::new("ssh-keygen");
        cmd.args(["-y", "-f", trimmed]);
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        let out = cmd
            .output()
            .map_err(|e| format!("Failed extracting public key with ssh-keygen: {}", e))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!("ssh-keygen -y failed: {}", err.trim()));
        }
        let derived = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if derived.is_empty() {
            return Err("ssh-keygen returned an empty public key.".to_string());
        }
        let _ = std::fs::write(pub_path, format!("{}\n", derived));
        return Ok(derived);
    }

    let content = std::fs::read_to_string(pub_path)
        .map_err(|e| format!("SSH key created, but failed reading public key: {}", e))?;
    Ok(content.trim().to_string())
}
