//! `yardmaster label`, `pin`, `unpin`, `hide`, and `unhide`: what the tray app's port
//! rows let you keep about a port (a name, a pin, hidden), stored in the same config
//! file under the same `tcp:3000` keys (`yardmaster_core::config::port_key`).

use anyhow::bail;
use yardmaster_core::redact::strip_control;
use yardmaster_core::{Config, Protocol};

/// Which flag of a port to change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Flag {
    Pin,
    Hide,
}

pub(crate) fn protocol(udp: bool) -> Protocol {
    if udp {
        Protocol::Udp
    } else {
        Protocol::Tcp
    }
}

/// Reject port 0: it is not a valid listening port.
fn validate_port(port: u16) -> anyhow::Result<()> {
    if port == 0 {
        bail!("port must be between 1 and 65535");
    }
    Ok(())
}

/// Set (`Some(text)`) or clear (`None`) a port's label. Returns the message to print and
/// whether the config changed.
pub(crate) fn label_in(
    config: &mut Config,
    protocol: Protocol,
    port: u16,
    text: Option<&str>,
) -> anyhow::Result<(String, bool)> {
    validate_port(port)?;
    let key = yardmaster_core::config::port_key(protocol, port);
    let clean = text.map(|t| strip_control(t).trim().to_owned());
    if clean.as_deref() == Some("") {
        bail!("the label is empty; use --clear to remove it");
    }
    let changed = config.set_label(protocol, port, clean.as_deref());
    let message = match (&clean, changed) {
        (Some(label), true) => format!("{key} is now labelled \"{label}\""),
        (Some(label), false) => format!("{key} is already labelled \"{label}\""),
        (None, true) => format!("Removed the label of {key}"),
        (None, false) => format!("{key} has no label"),
    };
    Ok((message, changed))
}

/// Put the flag in the wanted state; `toggle_*` only runs when the state differs, so
/// running a command twice never flips it back.
pub(crate) fn flag_in(
    config: &mut Config,
    protocol: Protocol,
    port: u16,
    flag: Flag,
    on: bool,
) -> anyhow::Result<(String, bool)> {
    validate_port(port)?;
    let key = yardmaster_core::config::port_key(protocol, port);
    let now = match flag {
        Flag::Pin => config.is_pinned(protocol, port),
        Flag::Hide => config.is_hidden(protocol, port),
    };
    let word = match (flag, on) {
        (Flag::Pin, true) => "pinned",
        (Flag::Pin, false) => "not pinned",
        (Flag::Hide, true) => "hidden",
        (Flag::Hide, false) => "not hidden",
    };
    if now == on {
        return Ok((format!("{key} is already {word}"), false));
    }
    match flag {
        Flag::Pin => config.toggle_pin(protocol, port),
        Flag::Hide => config.toggle_hidden(protocol, port),
    };
    Ok((format!("{key} is now {word}"), true))
}

fn finish(json: bool, config: &Config, message: &str, changed: bool) -> anyhow::Result<()> {
    if changed {
        config.save()?;
    }
    if json {
        println!(
            "{}",
            serde_json::json!({ "message": message, "changed": changed })
        );
    } else {
        println!("{message}");
    }
    Ok(())
}

pub(crate) fn label(
    json: bool,
    port: u16,
    udp: bool,
    text: Option<&str>,
    clear: bool,
) -> anyhow::Result<()> {
    let mut config = Config::load()?;
    let text = if clear { None } else { text };
    if text.is_none() && !clear {
        bail!("give the label text, or --clear");
    }
    let (message, changed) = label_in(&mut config, protocol(udp), port, text)?;
    finish(json, &config, &message, changed)
}

pub(crate) fn flag(json: bool, port: u16, udp: bool, flag: Flag, on: bool) -> anyhow::Result<()> {
    let mut config = Config::load()?;
    let (message, changed) = flag_in(&mut config, protocol(udp), port, flag, on)?;
    finish(json, &config, &message, changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_set_cleared_and_idempotent() {
        let mut c = Config::default();
        let (m, changed) = label_in(&mut c, Protocol::Tcp, 3000, Some("  web \u{1b}[0m")).unwrap();
        assert!(changed, "{m}");
        assert_eq!(c.label(Protocol::Tcp, 3000), Some("web [0m"));
        let (_, changed) = label_in(&mut c, Protocol::Tcp, 3000, Some("web [0m")).unwrap();
        assert!(!changed);
        assert!(label_in(&mut c, Protocol::Tcp, 3000, Some("   ")).is_err());
        let (_, changed) = label_in(&mut c, Protocol::Tcp, 3000, None).unwrap();
        assert!(changed);
        assert_eq!(c.label(Protocol::Tcp, 3000), None);
        let (m, changed) = label_in(&mut c, Protocol::Tcp, 3000, None).unwrap();
        assert!(!changed);
        assert!(m.contains("no label"), "{m}");
    }

    #[test]
    fn pin_and_hide_go_to_the_state_asked_for() {
        let mut c = Config::default();
        assert!(
            flag_in(&mut c, Protocol::Tcp, 8080, Flag::Pin, true)
                .unwrap()
                .1
        );
        assert!(c.is_pinned(Protocol::Tcp, 8080));
        assert!(
            !flag_in(&mut c, Protocol::Tcp, 8080, Flag::Pin, true)
                .unwrap()
                .1
        );
        assert!(c.is_pinned(Protocol::Tcp, 8080));
        assert!(
            flag_in(&mut c, Protocol::Tcp, 8080, Flag::Pin, false)
                .unwrap()
                .1
        );
        assert!(!c.is_pinned(Protocol::Tcp, 8080));
        assert!(
            !flag_in(&mut c, Protocol::Tcp, 8080, Flag::Hide, false)
                .unwrap()
                .1
        );
        assert!(
            flag_in(&mut c, Protocol::Udp, 5353, Flag::Hide, true)
                .unwrap()
                .1
        );
        assert!(c.is_hidden(Protocol::Udp, 5353));
        assert!(!c.is_hidden(Protocol::Tcp, 5353));
        assert!(c.hidden.contains("udp:5353"));
    }

    #[test]
    fn port_zero_is_rejected_for_label_pin_and_hide() {
        let mut c = Config::default();
        assert!(label_in(&mut c, Protocol::Tcp, 0, Some("web")).is_err());
        assert!(label_in(&mut c, Protocol::Tcp, 0, None).is_err());
        assert!(flag_in(&mut c, Protocol::Tcp, 0, Flag::Pin, true).is_err());
        assert!(flag_in(&mut c, Protocol::Tcp, 0, Flag::Hide, true).is_err());
    }
}
