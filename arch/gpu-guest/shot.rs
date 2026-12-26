//! shot <out.ppm>: the framebuffer the first lit plane shows, read as root
use drm::Device;
use drm::control::Device as ControlDevice;
use std::io::Write;
use std::os::fd::*;
struct Card(std::fs::File);
impl AsFd for Card { fn as_fd(&self) -> BorrowedFd<'_> { self.0.as_fd() } }
impl Device for Card {}
impl ControlDevice for Card {}
#[repr(C)]
struct Map { offset: u64, handle: u32, pad: u32 }
fn main() {
	let card = Card(std::fs::File::options().read(true).write(true).open("/dev/dri/card0").unwrap());
	card.set_client_capability(drm::ClientCapability::UniversalPlanes, true).unwrap();
	for handle in card.plane_handles().unwrap() {
		let plane = card.get_plane(handle).unwrap();
		let Some(framebuffer) = plane.framebuffer() else { continue };
		let info = card.get_planar_framebuffer(framebuffer).unwrap();
		let (width, height) = info.size();
		eprintln!("plane {handle:?} fb {framebuffer:?} crtc {:?} {width}x{height} {:?} modifier {:?} pitch {:?}", plane.crtc(), info.pixel_format(), info.modifier(), info.pitches());
		let mut map = Map { offset: 0, handle: u32::from(info.buffers()[0].unwrap()), pad: 0 };
		// DRM_IOWR(DRM_COMMAND_BASE + DRM_VIRTGPU_MAP, struct drm_virtgpu_map)
		let request = (3u64 << 30) | (16 << 16) | ((b'd' as u64) << 8) | 0x41;
		let answered = unsafe { libc::ioctl(card.as_fd().as_raw_fd(), request as _, &mut map) };
		assert_eq!(answered, 0, "map: {}", std::io::Error::last_os_error());
		let pitch = info.pitches()[0] as usize;
		let len = pitch * height as usize;
		let memory = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_SHARED, card.as_fd().as_raw_fd(), map.offset as _) };
		assert_ne!(memory, libc::MAP_FAILED, "mmap: {}", std::io::Error::last_os_error());
		let bytes = unsafe { std::slice::from_raw_parts(memory as *const u8, len) };
		if width < 200 {
			let drawn = bytes.chunks(4).filter(|pixel| pixel[3] != 0).count();
			// where the device draws it, which only an atomic client is told
			card.set_client_capability(drm::ClientCapability::Atomic, true).ok();
			let properties = card.get_properties(handle).unwrap();
			for (property, value) in properties.iter() {
				let info = card.get_property(*property).unwrap();
				let name = info.name().to_str().unwrap().to_string();
				if name.starts_with("CRTC_") { eprint!("{name}={value} ") }
			}
			eprintln!("pointer pixels {drawn}");
			continue;
		}
		let mut out = std::fs::File::create(std::env::args().nth(1).unwrap()).unwrap();
		write!(out, "P6 {width} {height} 255\n").unwrap();
		let pixels = bytes.chunks(pitch).flat_map(|row| row[..width as usize * 4].chunks(4).flat_map(|pixel| [pixel[2], pixel[1], pixel[0]])).collect::<Vec<_>>();
		out.write_all(&pixels).unwrap();
	}
}
