//! Textures made outside the renderer that a window draws with `Window::paint_surface`: a web page's frame imported
//! from another process, for one. Added for Nexus (`desktop-gpui/vendor/README.md`); not in upstream gpui-pre.

use std::any::Any;
use std::fmt;
use std::sync::Arc;
#[cfg(not(target_family = "wasm"))]
use std::sync::Mutex;

/// The device and queue of the newest renderer context, for code that makes textures off the main thread.
#[cfg(not(target_family = "wasm"))]
static CURRENT: Mutex<Option<(Arc<wgpu::Device>, Arc<wgpu::Queue>)>> = Mutex::new(None);

// Nexus: in the browser, wgpu's WebGPU handles are neither `Send` nor `Sync`, and the page has one thread. The
// device lives in a thread local there.
#[cfg(target_family = "wasm")]
thread_local! {
    static CURRENT: std::cell::RefCell<Option<(Arc<wgpu::Device>, Arc<wgpu::Queue>)>> =
        const { std::cell::RefCell::new(None) };
}

/// The device windows draw with, and its queue: make a [`SharedTexture`]'s texture on it. `None` before the first
/// window, and on a backend other than native Vulkan, GL or Metal.
#[cfg(not(target_family = "wasm"))]
pub fn shared_device() -> Option<(Arc<wgpu::Device>, Arc<wgpu::Queue>)> {
    CURRENT.lock().ok()?.clone()
}

#[cfg(target_family = "wasm")]
pub fn shared_device() -> Option<(Arc<wgpu::Device>, Arc<wgpu::Queue>)> {
    CURRENT.with(|current| current.borrow().clone())
}

/// Called when a context is made, again after a lost device is replaced.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn publish(device: &Arc<wgpu::Device>, queue: &Arc<wgpu::Queue>) {
    if let Ok(mut current) = CURRENT.lock() {
        *current = Some((device.clone(), queue.clone()));
    }
}

// The web context never calls it: it makes its device in `from_surface`.
#[cfg(target_family = "wasm")]
#[allow(dead_code)]
pub(crate) fn publish(device: &Arc<wgpu::Device>, queue: &Arc<wgpu::Queue>) {
    CURRENT.with(|current| *current.borrow_mut() = Some((device.clone(), queue.clone())));
}

/// A texture to draw as a surface. It must be made on [`shared_device`]'s device, sampleable
/// (`TEXTURE_BINDING`), in a filterable colour format with premultiplied alpha. A window whose device is no longer
/// that one skips it rather than fail.
pub struct SharedTexture {
    pub(crate) texture: wgpu::Texture,
    pub(crate) device: Arc<wgpu::Device>,
    /// Dropped with the texture, after the last frame that draws it is built: a lease on memory another process
    /// writes, say, which hands it back on drop.
    _owner: Option<Box<dyn Any + Send + Sync>>,
}

impl SharedTexture {
    pub fn new(texture: wgpu::Texture, device: Arc<wgpu::Device>) -> Self {
        Self {
            texture,
            device,
            _owner: None,
        }
    }

    /// As [`SharedTexture::new`], with `owner` dropped when this is. The renderer may still be drawing with the
    /// texture then: an owner that lets other code write the texture's memory must wait for the device's queue first.
    pub fn with_owner(texture: wgpu::Texture, device: Arc<wgpu::Device>, owner: impl Any + Send + Sync) -> Self {
        Self {
            texture,
            device,
            _owner: Some(Box::new(owner)),
        }
    }

    /// Its size in pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.texture.width(), self.texture.height())
    }
}

impl fmt::Debug for SharedTexture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SharedTexture")
            .field("texture", &self.texture)
            .field("owned", &self._owner.is_some())
            .finish()
    }
}
