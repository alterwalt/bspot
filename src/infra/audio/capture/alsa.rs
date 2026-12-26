//! CPAL 0.17 exposes the ALSA PCM id as `description().driver()`, not the
//! route behind it. Resolve that id with the same libasound CPAL links to.
//! Never probe a PCM for formats to discover what it records.
use std::ffi::{c_char, c_int, c_long, c_void, CStr, CString};
use std::ptr;

type Node = *mut c_void;

unsafe extern "C" {
  fn snd_config_update_ref(root: *mut Node) -> c_int;
  fn snd_config_unref(root: Node);
  fn snd_config_search_definition(
    root: Node,
    base: *const c_char,
    key: *const c_char,
    result: *mut Node,
  ) -> c_int;
  fn snd_config_delete(node: Node) -> c_int;
  fn snd_config_search(node: Node, key: *const c_char, result: *mut Node) -> c_int;
  fn snd_config_get_string(node: Node, value: *mut *const c_char) -> c_int;
  fn snd_config_get_integer(node: Node, value: *mut c_long) -> c_int;
}

pub(super) struct Routes {
  root: Node,
  modules: String,
}

impl Drop for Routes {
  fn drop(&mut self) {
    // SAFETY: we own one reference from snd_config_update_ref.
    unsafe { snd_config_unref(self.root) };
  }
}

/// An expanded PCM definition is a private copy, not a borrowed config node.
struct Definition(Node);

// Only a missing key is safe here, not a lookup error. Both callers keep
// the owning config (root or expanded definition) alive during the lookup.
fn absent(config: Node, key: &CStr) -> bool {
  let mut node = ptr::null_mut();
  // SAFETY: config is live, the key is terminated and node is writable.
  unsafe { snd_config_search(config, key.as_ptr(), &mut node) == -libc::ENOENT }
}

impl Drop for Definition {
  fn drop(&mut self) {
    // SAFETY: only a successful search_definition constructs this owner.
    unsafe { snd_config_delete(self.0) };
  }
}

impl Definition {
  fn field(&self, key: &CStr) -> Option<Node> {
    let mut node = ptr::null_mut();
    // SAFETY: the definition and key live through the call. Children are
    // borrowed from the definition and never freed independently.
    let status = unsafe { snd_config_search(self.0, key.as_ptr(), &mut node) };
    (status >= 0).then_some(node)
  }

  fn string(&self, key: &CStr) -> Option<&str> {
    let node = self.field(key)?;
    let mut value = ptr::null();
    // SAFETY: on success a non-null string is owned by the live definition.
    unsafe {
      if snd_config_get_string(node, &mut value) < 0 || value.is_null() {
        return None;
      }
      CStr::from_ptr(value).to_str().ok()
    }
  }

  fn integer(&self, key: &CStr) -> Option<c_long> {
    let node = self.field(key)?;
    let mut value = 0;
    // SAFETY: node belongs to self and value is a writable long.
    (unsafe { snd_config_get_integer(node, &mut value) } >= 0).then_some(value)
  }
}

impl Routes {
  pub(super) fn load() -> Option<Self> {
    let mut root = ptr::null_mut();
    // SAFETY: ALSA writes a referenced root on success.
    if unsafe { snd_config_update_ref(&mut root) } < 0 {
      return None;
    }
    Some(Self {
      root,
      modules: std::fs::read_to_string("/proc/asound/modules").unwrap_or_default(),
    })
  }

  fn definition(&self, pcm: &str) -> Option<Definition> {
    let key = CString::new(pcm).ok()?;
    let mut result = ptr::null_mut();
    // SAFETY: root is referenced, both keys are terminated, and the output
    // is used only when ALSA produced a new definition.
    let status = unsafe {
      snd_config_search_definition(self.root, c"pcm".as_ptr(), key.as_ptr(), &mut result)
    };
    (status >= 0).then(|| Definition(result))
  }

  pub(super) fn priority(&self, pcm: &str) -> Option<u8> {
    if !pcm.contains(':') {
      if matches!(pcm, "" | "default" | "sysdefault" | "pipewire" | "pulse")
        || !pcm
          .bytes()
          .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
      {
        return None;
      }
      // Pulse's reserved target resolves to the default sink's monitor at
      // open time. A literal source name (even *.monitor) is not a guarantee.
      let def = self.definition(pcm)?;
      return (def.string(c"type") == Some("pulse")
        && def.string(c"device") == Some("@DEFAULT_MONITOR@")
        && absent(self.root, c"pcm_type.pulse")
        && absent(def.0, c"source")
        && absent(def.0, c"fallback")
        && absent(def.0, c"server"))
      .then_some(0);
    }

    // CPAL emits numeric hw/plughw ids for physical cards as well as ALSA
    // hints. Verify both the kernel module and the expanded route: a card
    // called Loopback, or even a redefined pcm.hw, can point elsewhere.
    let (kind, address) = pcm.split_once(":CARD=")?;
    let (card, device) = address.split_once(",DEV=")?;
    if !matches!(kind, "hw" | "plughw")
      || !matches!(device, "0" | "1")
      || !absent(self.root, c"pcm_type.hw")
      || (kind == "plughw" && !absent(self.root, c"pcm_type.plug"))
      || !self.modules.lines().any(|line| {
        let mut fields = line.split_whitespace();
        fields.next() == Some(card) && fields.next() == Some("snd_aloop")
      })
    {
      return None;
    }
    let def = self.definition(pcm)?;
    let plugged = kind == "plughw";
    let (card_key, device_key) = if plugged {
      if def.string(c"type") != Some("plug") || def.string(c"slave.pcm.type") != Some("hw") {
        return None;
      }
      (c"slave.pcm.card", c"slave.pcm.device")
    } else {
      if def.string(c"type") != Some("hw") {
        return None;
      }
      (c"card", c"device")
    };
    if def.string(card_key)? != card || def.integer(device_key)? != device.parse::<c_long>().ok()? {
      return None;
    }
    // Prefer the partner of playback device 0, with format conversion for f32.
    Some(match (device, plugged) {
      ("1", true) => 1,
      ("1", false) => 2,
      (_, true) => 3,
      (_, false) => 4,
    })
  }
}

#[cfg(test)]
impl Routes {
  pub(super) fn fixture(config: &CStr, modules: &str) -> Self {
    unsafe extern "C" {
      fn snd_config_load_string(root: *mut Node, text: *const c_char, len: usize) -> c_int;
    }
    let mut root = ptr::null_mut();
    // SAFETY: load a private, referenced root from this terminated fixture.
    assert!(unsafe { snd_config_load_string(&mut root, config.as_ptr(), 0) } >= 0);
    Self {
      root,
      modules: modules.into(),
    }
  }
}
