//! The cloud image's systemd user unit for the host, `~/.config/systemd/user/nexus-host.service`, kept the same on
//! every cloud machine. The image writes it (scripts/cloud-image-install.sh), and that script holds the only copy of
//! its text. A machine keeps its disk across sleeps, so it never gets a newer image: at every connect, PREPARE
//! ([`crate::link::prepare`]) writes the image's current text over an older one.

/// The image's install script, which writes the unit between two `HOST_UNIT` lines.
const IMAGE_SCRIPT: &str = include_str!("../scripts/cloud-image-install.sh");
const BEGIN: &str = "<<'HOST_UNIT'\n";
const END: &str = "\nHOST_UNIT\n";

/// The unit's text as the image writes it, with its last newline. `None` when the script has no `HOST_UNIT` block.
fn text() -> Option<&'static str> {
    let start = IMAGE_SCRIPT.find(BEGIN)? + BEGIN.len();
    let length = IMAGE_SCRIPT[start..].find(END)?;
    Some(&IMAGE_SCRIPT[start..=start + length])
}

/// PREPARE's step for the unit. It changes only the image's own unit, at the default root: a unit that
/// `nexus-host service install` wrote stays as it is. `current` is pointed at the running host's version, else at
/// the newest one (the version the older unit would start), only when it is missing: the app's installer moves it.
/// `$root/service` names the unit, so the installer starts the host through it. Reports `hostUnit=`.
pub(crate) fn prepare_step() -> String {
    let Some(text) = text() else {
        return String::new();
    };
    format!(
        r##"
unit="$units/nexus-host.service"
if [ "$root" = "$HOME/.nexus/host" ] && [ -f "$unit" ] \
  && ! grep -q '^# Written by `nexus-host service install`' "$unit" 2>/dev/null; then
  if [ ! -e "$root/current" ]; then
    hpid="$(cat "$root/run/host.lock" 2>/dev/null)" || hpid=""
    hexe=""
    [ -z "$hpid" ] || hexe="$(readlink "/proc/$hpid/exe" 2>/dev/null)" || hexe=""
    case "$hexe" in
      "$root"/*/nexus-host) hdir="${{hexe#"$root"/}}"; hdir="${{hdir%/nexus-host}}" ;;
      *) hdir="$(basename "$(dirname "$(ls -1t "$root"/*/nexus-host 2>/dev/null | head -n 1)")")" ;;
    esac
    case "$hdir" in ""|.|current|*/*) ;; *) [ ! -x "$root/$hdir/nexus-host" ] || ln -s "$hdir" "$root/current" ;; esac
  fi
  if [ -x "$root/current/nexus-host" ]; then
    cat > "$unit.part" <<'NEXUS_UNIT'
{text}NEXUS_UNIT
    if cmp -s "$unit.part" "$unit"; then
      rm -f "$unit.part"; echo "hostUnit=already"
    elif mv -f "$unit.part" "$unit"; then
      systemctl --user daemon-reload >/dev/null 2>&1
      echo "hostUnit=written"
    else
      rm -f "$unit.part"; echo "hostUnit=failed"
    fi
    echo nexus-host.service > "$root/service"
  else
    echo "hostUnit=no-host"
  fi
fi
"##
    )
}
